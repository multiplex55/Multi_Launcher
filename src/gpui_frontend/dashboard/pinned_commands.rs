//! Ordered projection and checked activation for the Pinned Commands card.
use super::*;
pub(super) mod dialogs;
mod saved_pin;
pub(in crate::gpui_frontend) use saved_pin::SavedPinOrigin;
use crate::gpui_frontend::scoped_jump::{self, ScopedJump};
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};
pub(in crate::gpui_frontend) type Draft = Rc<RefCell<JumpGeometryDraft>>;

const SEARCH_ORDER: u64 = u64::MAX;

#[derive(Clone)]
pub(super) enum CardControl {
    Refresh,
    Media(super::now_playing::Origin, &'static str, usize),
    Clean(super::recycle_bin::Origin),
    System(super::system_actions::Origin),
}

#[derive(Clone)]
enum JumpOrigin {
    Control(SlotIdentity, JumpScope, CardControl),
    Pin(Origin),
    Result(super::pinned_query_results::Target),
    Recent(super::recent_commands::JumpRow),
    History(super::command_history::Target),
    HistoryFilter(super::command_history::Target),
    Scratchpad(super::scratchpad::Target),
    Todo(super::todo::JumpTarget),
    Calendar(super::calendar::Target),
    Tempfile(super::tempfiles::JumpTarget),
    Timer(super::active_timers::Target),
    QuickTool(QuickToolOrigin),
    NewTimer(SlotIdentity, JumpScope),
    Search(JumpScope),
}

#[derive(Clone)]
struct QuickToolOrigin {
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    index: usize,
    occurrence: usize,
    action: Action,
}

impl JumpOrigin {
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        match self {
            Self::Control(slot, scope, control) => match control {
                CardControl::Refresh => root.dashboard_action_current(
                    scope.generation, slot, scope.epoch, scope.revision, window, cx,
                ),
                CardControl::Media(origin, ..) => origin.jump_current(root, window, cx),
                CardControl::Clean(origin) => origin.available() && origin.action_current(root, window, cx),
                CardControl::System(origin) => origin.jump_current(root, window, cx),
            },
            Self::Pin(origin) => origin.current(root, window, cx) && origin.activation(root).is_some(),
            Self::Result(target) => target.current(root, window, cx),
            Self::Recent(row) => row.current(root, window, cx),
            Self::History(row) | Self::HistoryFilter(row) => row.current(root, window, cx),
            Self::Scratchpad(target) => target.current(root, window, cx),
            Self::Todo(target) => target.current(root, window, cx),
            Self::Calendar(target) => target.current(root, window, cx),
            Self::Tempfile(target) => target.current(root, window, cx),
            Self::Timer(target) => target.current(root, window, cx),
            Self::QuickTool(origin) => {
                root.dashboard_action_current(
                    origin.generation,
                    &origin.slot,
                    origin.epoch,
                    origin.revision,
                    window,
                    cx,
                ) && root.dashboard_source.claim(|snapshot| {
                    super::matching_tool(
                        snapshot,
                        origin.generation,
                        &origin.slot,
                        origin.index,
                        origin.occurrence,
                        &origin.action,
                    )
                })
            }
            Self::NewTimer(slot, scope) => {
                root.dashboard_action_current(scope.generation, slot, scope.epoch, scope.revision, window, cx)
                    && root.dashboard_source.claim(|snapshot| {
                        snapshot.generation == scope.generation
                            && snapshot.slots.iter().any(|entry| entry.identity == *slot
                                && matches!(&entry.widget, Widget::Timers(_)))
                    })
            }
            Self::Search(scope) => {
                root.dashboard_body_owned(cx)
                    && !root.restart_admission.is_fenced()
                    && root.dashboard_epoch == scope.epoch
                    && root.root_window.is_some_and(|host| host.window_id() == scope.window
                        && scope.window == window.window_handle().window_id())
                    && window.is_window_active()
                    && root.root_visibility.active.load(Ordering::Acquire)
                    && json_utility::native_host_current(
                        &root.root_visibility, scope.revision, root.native_window, false,
                    )
                    && root.dashboard_source.snapshot().is_some_and(|snapshot| snapshot.generation == scope.generation)
            }
        }
    }
}


#[derive(Clone, Copy, PartialEq, Eq)]
struct JumpScope {
    generation: u64,
    epoch: u64,
    revision: u64,
    catalog: u64,
    window: WindowId,
}

struct PinnedJump {
    core: ScopedJump,
    status: dashboard_editor::DashboardJumpStatus,
    scope: JumpScope,
    opening_focus: Option<FocusHandle>,
    blur: Option<Subscription>,
    rows: HashMap<TargetId, (JumpOrigin, FocusHandle)>,
    timer_focuses: HashMap<SlotIdentity, FocusHandle>,
    timer_cards: HashMap<SlotIdentity, Rc<super::active_timers::Projection>>,
    focuses: HashMap<TargetId, FocusHandle>,
    history: Option<super::recent_commands::History>,
    history_pins: Option<super::recent_commands::History>,
    favorites_stamp: Option<(u64, u64)>,
}

fn stock_slot_namespace(slot: &SlotIdentity) -> String {
    let slot = match slot {
        SlotIdentity::Id { id, .. } => format!("slot-id:{id}"),
        SlotIdentity::Position { widget, row, col, .. } => {
            format!("slot-position:{widget}:{row}:{col}")
        }
    };
    format!("dashboard/{}:{slot}", slot.len())
}

pub(super) fn stock_target_name(slot: &SlotIdentity, layer: &str, local: &str) -> String {
    let namespace = stock_slot_namespace(slot);
    let discriminator = match slot {
        SlotIdentity::Id { widget, occurrence, .. }
        | SlotIdentity::Position { widget, occurrence, .. } => {
            format!("/gpui-slot:{widget}:{occurrence}")
        }
    };
    format!("{namespace}/{}:{layer}/{}:{local}{discriminator}", layer.len(), local.len())
}

fn history_filter_target(slot: &SlotIdentity) -> (String, &'static str, TargetKind, u64) {
    (stock_target_name(slot, "body", "filter"), "History filter", TargetKind::TextEntry, 0)
}

fn painted_target<T: Clone>(
    frame: Option<&JumpGeometryFrame>,
    generation: u64,
    rows: &HashMap<TargetId, T>,
    id: &TargetId,
) -> Option<T> {
    frame.filter(|frame| frame.generation == generation && frame.has_target(id))?;
    rows.get(id).cloned()
}

impl PinnedJump {
    fn measured_button(
        &self, button: Button, name: String, label: &str, order: usize, draft: Draft,
        side: query_list::BadgeSide,
    ) -> AnyElement {
        let id = self.core.id(name.clone());
        let body = div().id(SharedString::from(format!("dashboard-pinned-jump-{name}")))
            .relative().child(button).children(query_list::jump_badge(&self.core, &id, side));
        let metadata = multi_launcher::launcher::jump_mode::TargetMetadata::new(
            id, label, TargetKind::Button, order as u64,
        );
        JumpGeometryElement::new(body, metadata, draft).into_any_element()
    }

    fn command_button(
        &mut self, button: Button, name: String, label: &str, order: usize,
        origin: JumpOrigin, draft: Draft, cx: &App,
    ) -> AnyElement {
        let id = self.core.id(name.clone());
        let focus = self.focuses.entry(id.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let side = match &origin {
            JumpOrigin::Scratchpad(_) if label != "Copy" => Some(query_list::BadgeSide::Right),
            // Timer actions are emitted in Pause, Cancel pairs. Keep both
            // badges outside the pair so neither covers the other button.
            JumpOrigin::Timer(_) if order % 2 == 0 => Some(query_list::BadgeSide::Left),
            JumpOrigin::Timer(_) => Some(query_list::BadgeSide::Right),
            _ => None,
        };
        self.rows.insert(id, (origin, focus.clone()));
        if let Some(side) = side {
            return self.measured_button(button.track_focus(&focus), name, label, order, draft, side);
        }
        self.core.wrap(button.track_focus(&focus), name, label, TargetKind::Button, order as u64, Some(draft), cx)
    }

    fn retire(&mut self) -> bool {
        self.opening_focus = None;
        self.blur = None;
        self.core.controller.retire()
    }
}

use multi_launcher::actions::{ActionIdLookup, load_actions};
use multi_launcher::dashboard::widgets::{PinnedCommandsConfig, PinnedLayout, resolve_pinned_action};
use multi_launcher::plugins::fav::{FAV_FILE, FavEntry, load_favs};

#[derive(Default)]
pub(super) struct UiState {
    lookup: Option<(u64, Arc<ActionIdLookup>)>,
    jump: Option<PinnedJump>,
}

impl UiState {
    pub(super) fn wrap_card_control(
        &mut self, button: Button, slot: &SlotIdentity, control: CardControl,
        draft: Option<Draft>, cx: &App,
    ) -> AnyElement {
        let Some(draft) = draft else { return button.into_any_element(); };
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return button.into_any_element(); };
        let (layer, local, label, order) = match &control {
            CardControl::Refresh => ("header", "refresh".to_owned(), "Refresh".to_owned(), 0),
            CardControl::Clean(_) => ("body", "recycle-bin:clean".to_owned(), "Clean".to_owned(), 0),
            CardControl::Media(origin, caption, order) =>
                ("body", origin.action().action, (*caption).to_owned(), *order),
            CardControl::System(origin) => {
                let (local, label, order) = origin.jump_metadata();
                ("body", local, label, order)
            }
        };
        let name = stock_target_name(slot, layer, &local);
        let origin = JumpOrigin::Control(slot.clone(), state.scope, control);
        state.command_button(button, name, &label, order, origin, draft, cx)
    }

    pub(super) fn wrap_scratchpad_button(
        &mut self, button: Button, target: super::scratchpad::Target, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return button.into_any_element(); };
        let (name, label, order) = target.metadata();
        state.command_button(button, name, label, order, JumpOrigin::Scratchpad(target), draft, cx)
    }

    pub(super) fn wrap_scratchpad_text(
        &mut self, input: AnyElement, focus: FocusHandle, target: super::scratchpad::Target, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return input; };
        let (name, label, order) = target.metadata();
        state.rows.insert(state.core.id(name.clone()), (JumpOrigin::Scratchpad(target), focus));
        state.core.wrap(input, name, label, TargetKind::TextEntry, order as u64, Some(draft), cx)
    }

    pub(super) fn wrap_history_button(
        &mut self, button: Button, slot: &SlotIdentity, target: super::command_history::Target,
        local: &str, label: &str, order: usize, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return button.into_any_element(); };
        state.command_button(button, stock_target_name(slot, "body", local), label, order,
            JumpOrigin::History(target), draft, cx)
    }

    pub(super) fn wrap_history_filter(
        &mut self, input: AnyElement, focus: FocusHandle, slot: &SlotIdentity,
        target: super::command_history::Target, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return input; };
        let (name, label, kind, order) = history_filter_target(slot);
        state.rows.insert(state.core.id(name.clone()), (JumpOrigin::HistoryFilter(target), focus));
        state.core.wrap(input, name, label, kind, order, Some(draft), cx)
    }

    pub(super) fn wrap_result(
        &mut self, button: Button, target: super::pinned_query_results::Target, draft: Draft, cx: &App,
    ) -> (AnyElement, Option<AnyElement>) {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation)
            else { return (button.into_any_element(), None); };
        let (name, label, order) = target.metadata();
        if !target.is_query_list() {
            return (state.command_button(button, name, &label, order, JumpOrigin::Result(target), draft, cx), None);
        }
        let id = state.core.id(name.clone());
        let focus = state.focuses.entry(id.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let mut badge = query_list::jump_badge(&state.core, &id, query_list::BadgeSide::Right);
        let header = matches!(target, super::pinned_query_results::Target::Refresh(_));
        state.rows.insert(id.clone(), (JumpOrigin::Result(target), focus.clone()));
        let body = div().id(SharedString::from(format!("dashboard-pinned-jump-{name}")))
            .relative().child(button.track_focus(&focus))
            .when(header, |body| body.children(badge.take()));
        let metadata = multi_launcher::launcher::jump_mode::TargetMetadata::new(
            id, label, TargetKind::Button, order as u64,
        );
        (JumpGeometryElement::new(body, metadata, draft).into_any_element(), badge)
    }

    pub(super) fn retire_query_list_rows<'a>(&mut self, slot: &SlotIdentity, keys: impl Iterator<Item = &'a str>) {
        let Some(state) = self.jump.as_mut() else { return; };
        for key in keys {
            let id = state.core.id(stock_target_name(slot, "body", key));
            state.focuses.remove(&id);
            state.rows.remove(&id);
        }
        *state.core.frame.borrow_mut() = None;
        state.retire();
    }

    pub(super) fn wrap_recent_command(
        &mut self, button: Button, slot: &SlotIdentity, row: super::recent_commands::JumpRow,
        local: String, index: usize, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut() else { return button.into_any_element(); };
        state.command_button(button, stock_target_name(slot, "body", &local), "Recent command",
            index, JumpOrigin::Recent(row), draft, cx)
    }

    pub(super) fn bind_timer_card(
        &mut self, slot: &SlotIdentity, card: Rc<super::active_timers::Projection>, cx: &mut Context<RootWindow>,
    ) {
        let Some(state) = self.jump.as_mut() else { return; };
        if let Some(old) = state.timer_cards.insert(slot.clone(), card.clone())
            && !old.same(&card)
        {
            // Stock IDs omit occurrence generations. Do not transfer a live hint
            // or a mounted button's focus to a replacement with the same ID.
            for name in old.retired_names(&card, slot) {
                state.focuses.remove(&state.core.id(name));
            }
            *state.core.frame.borrow_mut() = None;
            if state.retire() { cx.notify(); }
        }
    }

    pub(super) fn wrap_timer_action(
        &mut self, button: Button, name: String, label: &'static str, order: usize,
        target: super::active_timers::Target, draft: Option<Draft>, cx: &App,
    ) -> AnyElement {
        let Some((state, draft)) = self.jump.as_mut().zip(draft) else {
            return button.into_any_element();
        };
        if !target.projection.available {
            // Keep a pending action's original focus owner mounted through receipt
            // delivery, without offering a cached listing as a live Jump target.
            let id = state.core.id(name);
            if let Some(focus) = state.focuses.get(&id) {
                return button.track_focus(focus).into_any_element();
            }
            return button.into_any_element();
        }
        state.command_button(button, name, label, order, JumpOrigin::Timer(target), draft, cx)
    }

    pub(super) fn wrap_tempfile(
        &mut self, button: Button, name: String, label: &'static str, order: usize,
        target: super::tempfiles::JumpTarget, focus: Option<FocusHandle>, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation) else {
            return button.into_any_element();
        };
        let origin = JumpOrigin::Tempfile(target);
        let Some(focus) = focus else {
            return state.command_button(button, name, label, order, origin, draft, cx);
        };
        state.rows.insert(state.core.id(name.clone()), (origin, focus.clone()));
        state.core.wrap(button.track_focus(&focus), name, label, TargetKind::Button, order as u64, Some(draft), cx)
    }

    pub(super) fn wrap_calendar(
        &mut self, button: Button, slot: &SlotIdentity, target: super::calendar::Target,
        focus: FocusHandle, local: &str, label: &'static str, kind: TargetKind, order: u64,
        draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation) else {
            return button.into_any_element();
        };
        let name = stock_target_name(slot, "body", local);
        state.rows.insert(state.core.id(name.clone()), (JumpOrigin::Calendar(target), focus));
        state.core.wrap(button, name, label, kind, order, Some(draft), cx)
    }

    pub(super) fn wrap_todo(
        &mut self, element: impl IntoElement, slot: &SlotIdentity, target: super::todo::JumpTarget,
        focus: FocusHandle, local: &str, label: &'static str, kind: TargetKind, order: u64,
        draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.jump.as_mut().filter(|state| state.core.generation == draft.borrow().generation) else {
            return element.into_any_element();
        };
        let name = stock_target_name(slot, "body", local);
        state.rows.insert(state.core.id(name.clone()), (JumpOrigin::Todo(target), focus));
        state.core.wrap(element, name, label, kind, order, Some(draft), cx)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PinnedRow {
    index: usize,
    occurrence: usize,
    key: String,
    action: Action,
}

#[derive(Clone)]
struct Origin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    catalog_revision: u64,
    config: Arc<PinnedCommandsConfig>,
    favorites: Arc<Vec<FavEntry>>,
    favorites_revision: Option<u64>,
    row: PinnedRow,
}

#[derive(Clone)]
enum DocumentRow {
    Pinned(Origin),
    Result(super::pinned_query_results::Origin),
    Frequent(super::frequent_commands::Origin),
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct DocumentOrigin {
    row: DocumentRow,
    canonical: Arc<[Action]>,
    catalog_epoch: Arc<AtomicU64>,
}

pub(super) fn configured(settings: &serde_json::Value) -> PinnedCommandsConfig {
    serde_json::from_value(settings.clone()).unwrap_or_default()
}

fn project(
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> Vec<PinnedRow> {
    let mut counts = HashMap::new();
    config.action_ids.iter().enumerate().filter_map(|(index, key)| {
        let action = resolve_pinned_action(actions, favorites, key)?;
        let identity = (action.action.clone(), action.args.clone(), action.label.clone());
        let count = counts.entry(identity).or_insert(0);
        let occurrence = *count;
        *count += 1;
        Some(PinnedRow { index, occurrence, key: key.clone(), action })
    }).collect()
}

fn pinned_jump_name(action: &Action, occurrence: usize) -> String {
    use multi_launcher::dashboard::widgets::{jump_action_identity, opaque_dashboard_action_identity};
    let identity = jump_action_identity(action, None, Some(&action.label), None, occurrence);
    format!("{}/run", opaque_dashboard_action_identity(&identity))
}

fn query_invocation(action: &Action) -> Option<multi_launcher::commands::CommandInvocation> {
    let invocation = parse_command(action.clone(), Some(action.label.clone()), ActivationSource::Dashboard).ok()?;
    matches!(&invocation.command, Command::Query(QueryCommand::Set { .. })).then_some(invocation)
}

fn checked_query(
    row: &PinnedRow,
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> Option<CommandOutcome> {
    if !row_is_current(row, config, actions, favorites) {
        return None;
    }
    let invocation = query_invocation(&row.action)?;
    let Command::Query(command) = &invocation.command else { return None; };
    let outcome = handle_query(command, invocation.source);
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

fn row_is_current(
    row: &PinnedRow,
    config: &PinnedCommandsConfig,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> bool {
    config.action_ids.get(row.index) == Some(&row.key)
        && project(config, actions, favorites).iter().any(|current| current == row)
}

fn saved_document_for_row(
    row: &PinnedRow,
    actions: &ActionIdLookup,
) -> Option<multi_launcher::commands::ExternalCommand> {
    // This branch owns saved Actions documents. Favorite document dispatch
    // will need its own authority, even when the path is also in Actions.
    if row.key.starts_with("fav:") || actions.get(&row.key) != Some(&row.action) {
        return None;
    }
    external_launch::saved_document(&row.action)
}

fn pinned_document(
    row: &PinnedRow,
    actions: &ActionIdLookup,
    favorites: &[FavEntry],
) -> Option<multi_launcher::commands::ExternalCommand> {
    if let Some(command) = saved_document_for_row(row, actions) {
        return Some(command);
    }
    // Stock resolution takes the first matching favorite. An ambiguous name
    // cannot establish a durable document identity.
    let mut matches = if let Some(label) = row.key.strip_prefix("fav:") {
        favorites.iter().filter(|fav| fav.label.eq_ignore_ascii_case(label)).collect::<Vec<_>>()
    } else if actions.get(&row.key).is_none() {
        favorites.iter().filter(|fav| fav.action == row.key).collect::<Vec<_>>()
    } else {
        return None;
    };
    let favorite = matches.pop()?;
    if !matches.is_empty() { return None; }
    let expected = Action { label: favorite.label.clone(), desc: "Fav".into(),
        action: favorite.action.clone(), args: favorite.args.clone() };
    if row.action != expected || resolve_pinned_action(actions, favorites, &row.key).as_ref() != Some(&expected) {
        return None;
    }
    external_launch::saved_document(&expected)
}

enum PinActivation {
    Query,
    Dialog(dialogs::Route),
    Document(multi_launcher::commands::ExternalCommand),
    Saved(SavedActionKind, multi_launcher::commands::ExternalCommand),
}

enum CheckedPin {
    Query(CommandOutcome),
    Dialog(dialogs::Route),
}

fn pin_activation(row: &PinnedRow, actions: &ActionIdLookup, favorites: &[FavEntry], verified: &[Action]) -> Option<PinActivation> {
    if let Some(command) = pinned_document(row, actions, favorites) {
        return Some(PinActivation::Document(command));
    }
    if query_invocation(&row.action).is_some() {
        return Some(PinActivation::Query);
    }
    let (kind, command) = saved_pin::command(row, actions)?;
    if !kind.available(&row.action, verified) {
        return None;
    }
    Some(PinActivation::Saved(kind, command))
}

impl Origin {
    fn activation(&self, root: &RootWindow) -> Option<PinActivation> {
        let (revision, lookup) = root.dashboard_ui.pinned_commands.lookup.as_ref()?;
        if *revision != self.catalog_revision || root.search_catalog.canonical_revision != *revision {
            return None;
        }
        if dialogs::Route::owns(&self.row.action) {
            let route = dialogs::Route::resolve(&self.row, lookup, &self.favorites, &root.search_catalog.canonical_saved)?;
            return (self.saved_favorites_current() && route.enabled(root)
                && root.search_catalog.canonical_epoch.load(Ordering::Acquire) == self.catalog_revision)
                .then_some(PinActivation::Dialog(route));
        }
        let activation = pin_activation(&self.row, lookup, &self.favorites, &root.search_catalog.verified_folders)?;
        if (matches!(activation, PinActivation::Saved(..))
            || (matches!(activation, PinActivation::Document(..)) && saved_document_for_row(&self.row, lookup).is_none()))
            && !self.saved_favorites_current()
        {
            return None;
        }
        Some(activation)
    }

    fn saved_favorites_current(&self) -> bool {
        self.favorites_revision.is_some() && self.favorites_revision == self.source.pinned_choice_revision()
    }

    fn document_uses_favorites(&self) -> bool {
        self.row.key.starts_with("fav:") || self.favorites.iter().any(|fav| fav.action == self.row.key)
    }

    fn layout_current(&self) -> bool {
        self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && snapshot.pinned_favorites.as_ref().is_some_and(|entries| entries == &self.favorites)
                && snapshot.slots.iter().any(|slot| {
                    slot.identity == self.slot
                        && matches!(&slot.widget, Widget::PinnedCommands(config) if config == self.config.as_ref())
                })
        })
    }

    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source)
            && root.search_catalog.canonical_revision == self.catalog_revision
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && self.layout_current()
    }

    fn durable_catalog(&self, expected: &[Action]) -> anyhow::Result<(ActionIdLookup, Vec<FavEntry>)> {
        self.durable_catalog_at(expected, crate::gpui_frontend::add_action::ACTIONS_FILE, FAV_FILE)
    }

    fn durable_catalog_at(&self, expected: &[Action], actions_path: &str, favorites_path: &str)
        -> anyhow::Result<(ActionIdLookup, Vec<FavEntry>)>
    {
        let layout = DashboardLayout::reload(&self.source.path(), &WidgetRegistry::with_defaults())?;
        anyhow::ensure!(super::project(&layout).iter().any(|slot| {
            slot.identity == self.slot
                && matches!(&slot.widget, Widget::PinnedCommands(config) if config == self.config.as_ref())
        }), "Pinned command slot changed.");
        let actions = load_actions(actions_path)?;
        let favorites = load_favs(favorites_path)?;
        anyhow::ensure!(actions.as_slice() == expected && favorites.as_slice() == self.favorites.as_slice(),
            "Pinned command catalog changed.");
        Ok((ActionIdLookup::new(Arc::new(actions)), favorites))
    }
}

impl DocumentOrigin {
    fn new(row: DocumentRow, root: &RootWindow) -> Self {
        Self {
            row,
            canonical: root.search_catalog.canonical_saved.clone(),
            catalog_epoch: root.search_catalog.canonical_epoch.clone(),
        }
    }

    pub(super) fn result(origin: super::pinned_query_results::Origin, root: &RootWindow) -> Self {
        Self::new(DocumentRow::Result(origin), root)
    }

    pub(super) fn frequent(origin: super::frequent_commands::Origin, root: &RootWindow) -> Self {
        Self::new(DocumentRow::Frequent(origin), root)
    }

    pub(in crate::gpui_frontend) fn revision(&self) -> u64 {
        match &self.row {
            DocumentRow::Pinned(pin) => pin.revision,
            DocumentRow::Result(row) => row.revision(),
            DocumentRow::Frequent(frequent) => frequent.revision(),
        }
    }

    pub(in crate::gpui_frontend) fn action(&self) -> &Action {
        match &self.row {
            DocumentRow::Pinned(pin) => &pin.row.action,
            DocumentRow::Result(row) => row.action(),
            DocumentRow::Frequent(frequent) => frequent.action(),
        }
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        match &self.row {
            DocumentRow::Pinned(pin) => pin.current(root, window, cx),
            DocumentRow::Result(row) => row.current(root, window, cx),
            DocumentRow::Frequent(frequent) => frequent.current(root, window, cx),
        }
    }

    pub(in crate::gpui_frontend) fn handoff_current(&self, root: &RootWindow, window: &Window) -> bool {
        match &self.row {
            DocumentRow::Result(row) => row.document_handoff_current(root, window),
            DocumentRow::Pinned(_) | DocumentRow::Frequent(_) => self.layout_current(),
        }
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        let revision = self.catalog_epoch.load(Ordering::Acquire);
        match &self.row {
            DocumentRow::Pinned(pin) => revision == pin.catalog_revision && pin.layout_current()
                && (!pin.document_uses_favorites() || pin.saved_favorites_current()),
            DocumentRow::Result(row) => row.layout_current(),
            DocumentRow::Frequent(frequent) => revision == frequent.catalog_revision() && frequent.layout_current(),
        }
    }

    pub(in crate::gpui_frontend) fn durable_document(
        &self,
        action: &Action,
        command: &multi_launcher::commands::ExternalCommand,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(action == self.action() && self.layout_current(), "Dashboard document changed.");
        match &self.row {
            DocumentRow::Frequent(frequent) => frequent.durable_document(&self.canonical, command),
            DocumentRow::Result(row) => row.durable_document(&self.canonical, command),
            DocumentRow::Pinned(pin) => {
                let (actions, favorites) = pin.durable_catalog(&self.canonical)?;
                anyhow::ensure!(row_is_current(&pin.row, &pin.config, &actions, &favorites)
                    && pinned_document(&pin.row, &actions, &favorites).as_ref() == Some(command),
                    "Pinned document changed.");
                Ok(())
            }
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn retire_dashboard_pinned_jump(&mut self) -> bool {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else { return false; };
        *state.core.frame.borrow_mut() = None;
        state.retire()
    }

    pub(super) fn begin_dashboard_pinned_jump(
        &mut self, generation: u64, epoch: u64, revision: u64, window: &Window,
    ) -> Option<Draft> {
        if !self.search_jump_mode.enabled() { return None; }
        let scope = JumpScope {
            generation, epoch, revision, catalog: self.search_catalog.canonical_revision,
            window: window.window_handle().window_id(),
        };
        let jump = &mut self.dashboard_ui.pinned_commands.jump;
        if jump.as_ref().is_none_or(|state| state.scope != scope) {
            let mut controller = self.search_jump_mode.fresh();
            if let Some(previous) = jump.as_mut() {
                controller.held_owned_vkeys = std::mem::take(&mut previous.core.controller.held_owned_vkeys);
            }
            *jump = Some(PinnedJump {
                core: ScopedJump::new("dashboard-pinned", controller),
                status: Default::default(),
                scope, opening_focus: None, blur: None, rows: HashMap::new(), focuses: HashMap::new(), timer_focuses: HashMap::new(),
                history: None, history_pins: None, favorites_stamp: None, timer_cards: HashMap::new(),
            });
        }
        let state = jump.as_mut()?;
        state.rows.clear();
        state.core.begin()
    }

    pub(super) fn bind_dashboard_command_jump(
        &mut self, history: Option<&super::recent_commands::History>, favorites_stamp: Option<(u64, u64)>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else { return; };
        // A reordered history can have precisely the same set of semantic IDs.
        // Retire that session before installing any controls from the new pass.
        let pins = self.dashboard_ui.command_history.pins.as_ref();
        if state.history.as_ref() != history || state.history_pins.as_ref() != pins || state.favorites_stamp != favorites_stamp {
            state.history = history.cloned();
            state.history_pins = pins.cloned();
            state.favorites_stamp = favorites_stamp;
            state.focuses.clear();
            *state.core.frame.borrow_mut() = None;
            if state.retire() { cx.notify(); }
        }
    }

    pub(super) fn dashboard_jump_draft_matches(&self, draft: &Draft, generation: u64) -> bool {
        self.dashboard_ui.pinned_commands.jump.as_ref().is_some_and(|state| {
            state.scope.generation == generation && state.core.generation == draft.borrow().generation
        })
    }

    pub(in crate::gpui_frontend) fn wrap_dashboard_jump_search<E: IntoElement>(
        &mut self, input: E, draft: Draft, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else {
            return input.into_any_element();
        };
        let name = "search".to_owned();
        state.rows.insert(state.core.id(name.clone()), (
            JumpOrigin::Search(state.scope), self.query.focus_handle(cx),
        ));
        state.core.wrap(input, name, "Search", TargetKind::TextEntry, SEARCH_ORDER, Some(draft), cx)
    }

    pub(super) fn wrap_dashboard_jump_new_timer(
        &mut self, button: Button, slot: &SlotIdentity, draft: Option<Draft>, cx: &App,
    ) -> AnyElement {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else {
            return button.into_any_element();
        };
        let Some(draft) = draft else { return button.into_any_element(); };
        let focus = state.timer_focuses.entry(slot.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let name = stock_target_name(slot, "header", "timer:new");
        state.rows.insert(state.core.id(name.clone()), (JumpOrigin::NewTimer(slot.clone(), state.scope), focus.clone()));
        state.measured_button(button.track_focus(&focus), name, "New Timer", 0, draft, query_list::BadgeSide::Right)
    }

    pub(super) fn wrap_dashboard_jump_quick_tool(
        &mut self,
        button: Button,
        slot: &SlotIdentity,
        generation: u64,
        epoch: u64,
        revision: u64,
        tool: &QuickTool,
        visual_order: usize,
        focus: &FocusHandle,
        draft: Option<Draft>,
        cx: &App,
    ) -> AnyElement {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else {
            return button.into_any_element();
        };
        let Some(draft) = draft else { return button.into_any_element(); };
        let name = stock_target_name(
            slot,
            "body",
            &format!("quick-tool/{}/{}", tool.index, tool.occurrence),
        );
        let action = tool.action.action.clone();
        state.rows.insert(
            state.core.id(name.clone()),
            (
                JumpOrigin::QuickTool(QuickToolOrigin {
                    slot: slot.clone(),
                    generation,
                    epoch,
                    revision,
                    index: tool.index,
                    occurrence: tool.occurrence,
                    action,
                }),
                focus.clone(),
            ),
        );
        state.core.wrap(button.track_focus(focus), name, "Quick tool", TargetKind::Button, visual_order as u64, Some(draft), cx)
    }

    pub(super) fn publish_dashboard_pinned_jump(
        &self, draft: Option<Draft>, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.dashboard_ui.pinned_commands.jump.as_ref()?;
        let scope = state.scope;
        Some(state.core.publish(draft?, cx, move |root, frame, window, cx, changed| {
            let live = root.dashboard_pinned_jump_live(window, cx);
            let Some(state) = root.dashboard_ui.pinned_commands.jump.as_mut() else { return; };
            if state.scope != scope || scope.window != window.window_handle().window_id()
                || frame.generation != state.core.generation { return; }
            let retired = if !live { state.retire() } else { state.core.controller.reconcile_frame(Some(frame)) };
            if retired || (changed && frame.matches_active_session) { cx.notify(); }
        }))
    }

    pub(in crate::gpui_frontend) fn dashboard_jump_status_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let state = self.dashboard_ui.pinned_commands.jump.as_ref()?;
        if !state.core.controller.is_active() { return None; }
        state.status.child_overlay(&state.core, cx, |root, window, app| {
            if window.has_active_dialog(app) || window.has_active_prompt()
                || !root.dashboard_body_owned(app) || !root.dashboard_pinned_jump_live(window, app)
            { return None; }
            let live = root.dashboard_ui.pinned_commands.jump.as_ref()?;
            live.core.controller.is_active().then_some((&live.status, &live.core))
        })
    }

    fn dashboard_pinned_jump_live(&self, window: &Window, cx: &App) -> bool {
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_ref() else { return false; };
        let Some(focus) = window.focused(cx) else { return false; };
        let eligible_focus = self.query.focus_handle(cx) == focus
            || state.rows.values().any(|(origin, row_focus)| match origin {
                JumpOrigin::Todo(target) => (*row_focus == focus || target.card_focused(&focus))
                    && target.current(self, window, cx),
                JumpOrigin::Control(..) | JumpOrigin::Recent(_) | JumpOrigin::History(_) | JumpOrigin::HistoryFilter(_) | JumpOrigin::Pin(_) | JumpOrigin::Result(_)
                | JumpOrigin::Timer(_) | JumpOrigin::Tempfile(_) | JumpOrigin::Calendar(_) | JumpOrigin::Scratchpad(_) => *row_focus == focus
                    && origin.current(self, window, cx),
                _ => *row_focus == focus,
            });
        eligible_focus && self.external_owner_is_current(Some(&focus), window, cx)
            && state.opening_focus.as_ref().is_none_or(|opening| opening == &focus)
            && state.scope.catalog == self.search_catalog.canonical_revision
            && state.favorites_stamp.is_none_or(|(revision, _)| self.dashboard_source.pinned_choice_revision() == Some(revision))
            && state.rows.values().any(|(origin, _)| origin.current(self, window, cx))
    }

    pub(in crate::gpui_frontend) fn handle_dashboard_pinned_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let visible = self.root_visibility.visible.load(Ordering::Acquire)
            && self.root_visibility.active.load(Ordering::Acquire);
        let host = self.root_window.is_some_and(|owner| owner.window_id() == window.window_handle().window_id());
        if !scoped_jump::host_matches(self.native_window, host, visible, window.is_window_active(), receipt) {
            return false;
        }
        let live = !window.has_active_dialog(cx) && self.dashboard_pinned_jump_live(window, cx);
        let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut() else { return false; };
        if !live {
            if state.retire() { cx.notify(); }
            return scoped_jump::consume_owned_held(&mut state.core.controller, receipt);
        }
        if receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && state.rows.values().any(|(origin, focus)| !matches!(origin, JumpOrigin::Search(_) | JumpOrigin::HistoryFilter(_))
                && !matches!(origin, JumpOrigin::Scratchpad(target) if target.is_text()) && focus.is_focused(window))
        { return true; }
        if !state.core.controller.should_process_key_down(receipt) { return false; }
        let frame_slot = state.core.frame.clone();
        let frame = frame_slot.borrow();
        let retired = state.core.controller.reconcile_frame(frame.as_ref());
        let outcome = state.core.controller.process_key_down(receipt, frame.as_ref(), state.core.generation);
        let feedback_changed = state.status.record_root(&outcome);
        let chosen = outcome.selected_target.as_ref().and_then(|target| {
            painted_target(frame.as_ref(), state.core.generation, &state.rows, target)
        });
        drop(frame);
        if state.core.controller.is_active() && state.opening_focus.is_none() {
            if let Some(focus) = window.focused(cx) {
                state.blur = Some(cx.on_blur(&focus, window, |root, _, cx| {
                    if root.retire_dashboard_pinned_jump() { cx.notify(); }
                }));
                state.opening_focus = Some(focus);
            }
        } else if !state.core.controller.is_active() {
            state.opening_focus = None;
            state.blur = None;
        }
        if let Some((origin, focus)) = chosen && origin.current(self, window, cx) {
            focus.focus(window, cx);
        }
        if retired || feedback_changed || outcome.repaint || outcome.session_transition { cx.notify(); }
        outcome.consumed
    }

    fn pinned_actions(&mut self) -> Arc<ActionIdLookup> {
        let revision = self.search_catalog.canonical_revision;
        let lookup = &mut self.dashboard_ui.pinned_commands.lookup;
        if let Some((_, actions)) = lookup.as_ref().filter(|(issued, _)| *issued == revision) {
            return actions.clone();
        }
        let actions = Arc::new(ActionIdLookup::new(Arc::new(self.search_catalog.canonical_saved.to_vec())));
        *lookup = Some((revision, actions.clone()));
        actions
    }

    pub(super) fn dashboard_pinned_commands_tile(
        &mut self,
        slot: &Slot,
        config: &PinnedCommandsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        favorites: Option<&Arc<Vec<FavEntry>>>,
        favorites_revision: Option<u64>,
        jump: Option<Draft>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let metrics = appearance::current(cx).metrics;
        let gap = px(metrics.item_spacing_x);
        let mut card = div().id("dashboard-pinned-commands").min_w_0().flex().gap_x(gap)
            .gap_y(px(metrics.item_spacing_y)).items_start();
        card = match config.layout {
            PinnedLayout::List => card.flex_col(),
            PinnedLayout::Grid => card.flex_wrap(),
        };
        if config.action_ids.is_empty() {
            return card.child(Label::new("Pick actions or favorites in the widget settings.")
                .id("dashboard-pins-empty")).into_any_element();
        }
        let Some(favorites) = favorites else {
            return card.child(Label::new("Favorites unavailable.").id("dashboard-pins-unavailable"))
                .into_any_element();
        };
        let actions = self.pinned_actions();
        let rows = project(config, &actions, favorites);
        if rows.is_empty() {
            return card.child(Label::new("Pick actions or favorites in the widget settings.")
                .id("dashboard-pins-empty")).into_any_element();
        }
        let config = Arc::new(config.clone());
        for (display_order, row) in rows.into_iter().enumerate() {
            let origin = Origin {
                source: self.dashboard_source.clone(),
                slot: slot.identity.clone(),
                generation,
                epoch,
                revision,
                catalog_revision: self.search_catalog.canonical_revision,
                config: config.clone(),
                favorites: favorites.clone(),
                favorites_revision,
                row,
            };
            let label = origin.row.action.label.clone();
            let supported = origin.activation(self).is_some();
            let click = origin.clone();
            let button = Button::new(("dashboard-pinned-command", origin.row.index))
                .small().h(px(28.)).px(px(metrics.button_padding_x))
                .max_w_full().label(label.clone()).accessibility_label(label)
                .tab_stop(supported).disabled(!supported)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if supported {
                        root.activate_dashboard_pin(click.clone(), window, cx);
                    }
                }));
            if supported
                && let Some(state) = self.dashboard_ui.pinned_commands.jump.as_mut()
                && let Some(draft) = jump.clone()
            {
                let local = pinned_jump_name(&origin.row.action, origin.row.occurrence);
                let name = stock_target_name(&origin.slot, "body", &local);
                card = card.child(state.command_button(button, name, "Pinned command",
                    display_order, JumpOrigin::Pin(origin), draft, cx));
            } else {
                card = card.child(button);
            }
        }
        card.into_any_element()
    }

    fn activate_dashboard_pin(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || !origin.current(self, window, cx) {
            return;
        }
        let dialog = match origin.activation(self) {
            Some(PinActivation::Document(command)) => {
                let origin = DocumentOrigin::new(DocumentRow::Pinned(origin), self);
                self.start_dashboard_document(command, origin, window, cx);
                return;
            }
            Some(PinActivation::Saved(kind, command)) => {
                let origin = SavedPinOrigin::new(origin, kind, self);
                self.start_dashboard_saved_pin(command, origin, window, cx);
                return;
            }
            Some(PinActivation::Dialog(route)) => Some(route),
            Some(PinActivation::Query) => None,
            None => return,
        };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let focus_lease = Arc::new(AtomicBool::new(true));
        let lease = focus_lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| {
            lease.store(false, Ordering::Release);
        });
        let host = window.window_handle();
        let request = dialogs::Request::begin(self, cx);
        let expected_actions = self.search_catalog.canonical_saved.clone();
        let reviewed = origin.clone();
        let work = cx.background_executor().spawn(async move {
            let (lookup, favorites) = reviewed.durable_catalog(&expected_actions)?;
            if let Some(route) = dialog {
                anyhow::ensure!(row_is_current(&reviewed.row, &reviewed.config, &lookup, &favorites)
                    && dialogs::Route::resolve(&reviewed.row, &lookup, &favorites, &expected_actions) == Some(route),
                    "Pinned dialog changed.");
                return Ok(CheckedPin::Dialog(route));
            }
            checked_query(&reviewed.row, &reviewed.config, &lookup, &favorites)
                .map(CheckedPin::Query)
                .ok_or_else(|| anyhow::anyhow!("Pinned command changed."))
        });
        cx.spawn(async move |root, cx| {
            let _focus_guard = focus_guard;
            let outcome = work.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !focus_lease.load(Ordering::Acquire)
                    || !focus.is_focused(window) || window.has_active_dialog(cx)
                    || !origin.current(root, window, cx)
                {
                    return;
                }
                let Some(issued_query) = request.current_query(root, window, cx) else { return; };
                match outcome {
                    Ok(CheckedPin::Dialog(route)) => {
                        if matches!(origin.activation(root), Some(PinActivation::Dialog(current)) if current == route)
                        {
                            route.open(&origin, issued_query, root, window, cx);
                        }
                    }
                    Ok(CheckedPin::Query(outcome)) => {
                        let _ = root.apply_query_set_outcome(outcome, permit, window, cx);
                    }
                    Err(error) => {
                        root.launcher_search_error = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, ActionIdLookup, FavEntry, PinnedCommandsConfig, PinnedLayout,
        checked_query, project, query_invocation};
    use multi_launcher::commands::{ActivationSource, QueryPolicy};
    use std::sync::Arc;

    #[test]
    fn dashboard_command_history_jump_keeps_filter_first_and_scopes_duplicate_slots() {
        use super::{SlotIdentity, TargetKind, history_filter_target, scoped_jump, stock_target_name};
        use multi_launcher::launcher::jump_mode::{HintMap, TargetMetadata};
        let slot = |occurrence| SlotIdentity::Id {
            widget: "command_history".into(), id: "history".into(), occurrence,
        };
        let (name, label, kind, order) = history_filter_target(&slot(0));
        assert_eq!(kind, TargetKind::TextEntry);
        assert_ne!(name, history_filter_target(&slot(1)).0);
        let id = |name| scoped_jump::target_id("dashboard-pinned", 1, name);
        let map = HintMap::assign_with_alphabet([
            TargetMetadata::new(id(stock_target_name(&slot(0), "body", "opaque/run")), "Run", TargetKind::Button, 2),
            TargetMetadata::new(id(stock_target_name(&slot(0), "body", "opaque/pin")), "Star", TargetKind::Button, 1),
            TargetMetadata::new(id(name), label, kind, order),
        ], &Default::default()).unwrap();
        assert_eq!(map.assignments().iter().map(|a| a.target().label()).collect::<Vec<_>>(),
            ["History filter", "Star", "Run"]);
    }

    #[test]
    fn dashboard_jump_command_order_uses_stock_occurrences_and_only_painted_rows() {
        use super::{SEARCH_ORDER, SlotIdentity, TargetKind, painted_target, pinned_jump_name, scoped_jump, stock_target_name};
        use crate::gpui_frontend::{JumpGeometryDraft, JumpTargetGeometry, dashboard::recent_commands};
        use gpui_kit::{Bounds, point, px, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::history::HistoryEntry;
        use multi_launcher::launcher::jump_mode::{HintMap, TargetMetadata};

        let slot = |id: &str, widget: &str| SlotIdentity::Id { id: id.into(), widget: widget.into(), occurrence: 0 };
        let pin = slot("pinned-demo", "pinned_commands");
        let recent = slot("recent-demo", "recent_commands");
        let alpha = action(r"C:\Dashboard fixtures\Alpha.txt", None);
        let beta = action(r"C:\Dashboard fixtures\Beta.txt", None);
        let fill = action("query:fixture query", None);
        let target = |slot: &SlotIdentity, local: String, label, order| TargetMetadata::new(
            scoped_jump::target_id("dashboard-pinned", 1, stock_target_name(slot, "body", &local)),
            label, TargetKind::Button, order,
        );
        let history = |action: &Action, query: &str| recent_commands::jump_name(&HistoryEntry {
            action: action.clone(), query: query.to_owned(), query_lc: query.to_lowercase(),
            timestamp: 1700000001, source: None,
        }, 0);
        let opaque = pinned_jump_name(&alpha, 0);
        assert!(!opaque.contains(&alpha.action));
        assert_ne!(opaque, pinned_jump_name(&alpha, 1));
        assert_ne!(opaque, pinned_jump_name(&beta, 0));
        let rows = [
            target(&recent, history(&beta, "original beta"), "Recent Beta", 0),
            target(&recent, history(&alpha, "original alpha"), "Recent Alpha", 1),
            target(&pin, pinned_jump_name(&fill, 0), "Fill", 0),
            target(&pin, opaque, "Pinned Alpha", 1),
            target(&pin, pinned_jump_name(&beta, 0), "Pinned Beta", 2),
            TargetMetadata::new(scoped_jump::target_id("dashboard-pinned", 1, "search"), "Search", TargetKind::TextEntry, SEARCH_ORDER),
        ];
        let map = HintMap::assign_with_alphabet(rows.clone(), &Default::default()).unwrap();
        assert_eq!(map.assignments().iter().map(|a| a.target().label()).collect::<Vec<_>>(),
            ["Fill", "Recent Beta", "Pinned Alpha", "Recent Alpha", "Pinned Beta", "Search"]);
        let mut draft = JumpGeometryDraft::new(1);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(120.), px(32.)));
        for (index, target) in rows.iter().take(2).enumerate() {
            let mut visible_bounds = bounds;
            if index == 0 { visible_bounds.size.height = px(1.); }
            draft.targets.push(JumpTargetGeometry { metadata: target.clone(), bounds, visible_bounds });
        }
        let frame = draft.finish(None, &[], &Default::default(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics);
        let actions = std::collections::HashMap::from([(rows[0].id().clone(), 0), (rows[1].id().clone(), 1)]);
        assert_eq!(painted_target(Some(&frame), 1, &actions, rows[0].id()), None);
        assert_eq!(painted_target(Some(&frame), 1, &actions, rows[1].id()), Some(1));
        assert_eq!(painted_target(Some(&frame), 2, &actions, rows[1].id()), None);
    }

    #[test]
    fn dashboard_jump_matches_stock_slot_ties_and_widget_local_order() {
        use super::{SEARCH_ORDER, TargetKind, scoped_jump};
        use multi_launcher::launcher::jump_mode::{HintMap, TargetMetadata};

        let pin = super::SlotIdentity::Id { id: "pin".into(), widget: "pinned_commands".into(), occurrence: 0 };
        let quick = super::SlotIdentity::Id { id: "quick".into(), widget: "quick_tools".into(), occurrence: 0 };
        let timer = super::SlotIdentity::Id { id: "timer".into(), widget: "timers".into(), occurrence: 0 };
        let target = |slot, layer, local, label, order| TargetMetadata::new(
            scoped_jump::target_id(
                "dashboard-pinned",
                1,
                super::stock_target_name(slot, layer, local),
            ),
            label,
            TargetKind::Button,
            order,
        );
        let map = HintMap::assign_with_alphabet([
            TargetMetadata::new(
                scoped_jump::target_id("dashboard-pinned", 1, "search"),
                "Search",
                TargetKind::TextEntry,
                SEARCH_ORDER,
            ),
            target(&quick, "body", "quick-tool/1/1", "second hash", 1),
            target(&pin, "body", &super::pinned_jump_name(&action("query:fixture", None), 0), "Pinned command", 0),
            target(&quick, "body", "quick-tool/2/0", "mkmacro", 2),
            target(&timer, "header", "timer:new", "New Timer", 0),
            target(&quick, "body", "quick-tool/0/0", "first hash", 0),
        ], &Default::default()).unwrap();
        assert_eq!(
            map.assignments().iter().map(|assignment| assignment.target().label()).collect::<Vec<_>>(),
            ["Pinned command", "first hash", "New Timer", "second hash", "mkmacro", "Search"],
        );
    }

    #[test]
    fn dashboard_jump_equal_length_slot_ids_keep_stock_semantic_order() {
        use super::{SlotIdentity, scoped_jump, stock_target_name};
        use multi_launcher::launcher::jump_mode::{HintMap, TargetKind, TargetMetadata};

        let slot_a = SlotIdentity::Id {
            id: "alpha".into(),
            widget: "quick_tools".into(),
            occurrence: 0,
        };
        let slot_b = SlotIdentity::Id {
            id: "bravo".into(),
            widget: "pinned_commands".into(),
            occurrence: 0,
        };
        let target = |slot: &SlotIdentity, label| TargetMetadata::new(
            scoped_jump::target_id("dashboard-pinned", 1, stock_target_name(slot, "body", "row/0")),
            label,
            TargetKind::Button,
            0,
        );
        let map = HintMap::assign_with_alphabet(
            [target(&slot_b, "bravo"), target(&slot_a, "alpha")],
            &Default::default(),
        )
        .unwrap();
        assert_eq!(
            map.assignments().iter().map(|assignment| assignment.target().label()).collect::<Vec<_>>(),
            ["alpha", "bravo"],
        );
    }

    #[test]
    fn dashboard_pinned_jump_resolves_only_current_painted_duplicate_occurrences() {
        use super::{JumpGeometryFrame, painted_target, scoped_jump};
        use std::collections::HashMap;

        let id = |slot, row, occurrence| {
            scoped_jump::target_id(
                "dashboard-pinned",
                42,
                format!("pin-{slot}-{row}-{occurrence}"),
            )
        };
        let first = id(0, 0, 0);
        let duplicate = id(0, 1, 1);
        let other_slot = id(1, 0, 0);
        let rows = HashMap::from([
            (first.clone(), "first"),
            (duplicate.clone(), "duplicate"),
            (other_slot.clone(), "other"),
        ]);
        let frame = JumpGeometryFrame {
            generation: 42,
            targets: Vec::new(),
            target_ids: vec![duplicate.clone()],
            target_indices: HashMap::from([(duplicate.clone(), 0)]),
            matches_active_session: true,
        };
        assert_eq!(painted_target(Some(&frame), 42, &rows, &duplicate), Some("duplicate"));
        assert_eq!(painted_target(Some(&frame), 42, &rows, &first), None);
        assert_eq!(painted_target(Some(&frame), 42, &rows, &other_slot), None);
        assert_eq!(painted_target(Some(&frame), 43, &rows, &duplicate), None);
    }

    #[::core::prelude::v1::test]
    fn dashboard_jump_card_controls_require_visible_geometry_and_exact_slot_occurrence() {
        use super::{SlotIdentity, TargetKind, painted_target, scoped_jump, stock_target_name};
        use crate::gpui_frontend::{JumpGeometryDraft, JumpTargetGeometry};
        use gpui_kit::{Bounds, point, px, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let target = |occurrence, layer, local| {
            let slot = SlotIdentity::Id { id: "bin".into(), widget: "recycle_bin".into(), occurrence };
            scoped_jump::target_id("dashboard-pinned", 4, stock_target_name(&slot, layer, local))
        };
        let first = target(0, "body", "recycle-bin:clean");
        let duplicate = target(1, "body", "recycle-bin:clean");
        let refresh = target(0, "header", "refresh");
        assert_ne!(first, duplicate);
        let mut draft = JumpGeometryDraft::new(4);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(120.), px(32.)));
        for (id, label, height) in [(&first, "Clean", 1.), (&duplicate, "Clean", 32.), (&refresh, "Refresh", 32.)] {
            let mut visible_bounds = bounds;
            visible_bounds.size.height = px(height);
            draft.targets.push(JumpTargetGeometry {
                metadata: TargetMetadata::new(id.clone(), label, TargetKind::Button, 0),
                bounds, visible_bounds,
            });
        }
        let frame = draft.finish(None, &[], &Default::default(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics);
        let rows = std::collections::HashMap::from([(first.clone(), 0), (duplicate.clone(), 1), (refresh.clone(), 2)]);
        assert_eq!(painted_target(Some(&frame), 4, &rows, &first), None);
        assert_eq!(painted_target(Some(&frame), 4, &rows, &duplicate), Some(1));
        assert_eq!(painted_target(Some(&frame), 4, &rows, &refresh), Some(2));
        assert_eq!(painted_target(Some(&frame), 5, &rows, &refresh), None);
    }

    #[test]
    fn dashboard_quick_tools_jump_resolves_only_current_painted_duplicate_occurrences() {
        use super::{JumpGeometryFrame, SlotIdentity, painted_target, scoped_jump, stock_target_name};
        use std::collections::HashMap;

        let slot = SlotIdentity::Id { id: "quick".into(), widget: "quick_tools".into(), occurrence: 0 };
        let id = |index, occurrence| scoped_jump::target_id(
            "dashboard-pinned", 42,
            stock_target_name(&slot, "body", &format!("quick-tool/{index}/{occurrence}")),
        );
        let first = id(0, 0);
        let duplicate = id(1, 1);
        let other_slot = scoped_jump::target_id(
            "dashboard-pinned", 42,
            stock_target_name(&SlotIdentity::Id { id: "other".into(), widget: "quick_tools".into(), occurrence: 0 }, "body", "quick-tool/0/0"),
        );
        let rows = HashMap::from([(first.clone(), "first"), (duplicate.clone(), "duplicate"), (other_slot.clone(), "other")]);
        // Geometry publication admitted only the second occurrence.
        let frame = JumpGeometryFrame {
            generation: 42,
            targets: Vec::new(),
            target_ids: vec![duplicate.clone()],
            target_indices: HashMap::from([(duplicate.clone(), 0)]),
            matches_active_session: true,
        };
        assert_eq!(painted_target(Some(&frame), 42, &rows, &duplicate), Some("duplicate"));
        assert_eq!(painted_target(Some(&frame), 42, &rows, &first), None);
        assert_eq!(painted_target(Some(&frame), 42, &rows, &other_slot), None);
        assert_eq!(painted_target(Some(&frame), 43, &rows, &duplicate), None);
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn favorite_document_requires_unique_exact_persisted_resolution() {
        use super::pinned_document;
        let lookup = ActionIdLookup::new(Arc::new(Vec::new()));
        let favorite = FavEntry { label: "Report".into(),
            action: r"C:\Pinned fixtures\Report.txt".into(), args: Some("--witness".into()) };
        let config = PinnedCommandsConfig { action_ids: vec!["fav:Report".into()], ..Default::default() };
        let rows = project(&config, &lookup, std::slice::from_ref(&favorite));
        let command = pinned_document(&rows[0], &lookup, std::slice::from_ref(&favorite)).unwrap();
        assert_eq!(command.target, favorite.action);
        assert_eq!(command.args, favorite.args);
        let duplicate = FavEntry { label: "REPORT".into(), ..favorite.clone() };
        assert!(pinned_document(&rows[0], &lookup, &[favorite.clone(), duplicate]).is_none());
        let changed = FavEntry { args: Some("--changed".into()), ..favorite };
        assert!(pinned_document(&rows[0], &lookup, &[changed]).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn pinned_saved_document_admits_exact_catalog_occurrence_and_rejects_favorite_aliases() {
        use super::{row_is_current, saved_document_for_row};

        let first = action(r"C:\Pinned fixtures\Café first witness.txt", None);
        let second = action(r"C:\Pinned fixtures\Café second witness.txt", Some(""));
        let lookup = ActionIdLookup::new(Arc::new(vec![first.clone(), second.clone()]));
        let favorite = FavEntry {
            label: first.label.clone(),
            action: first.action.clone(),
            args: first.args.clone(),
        };
        let config = PinnedCommandsConfig {
            action_ids: vec![first.action.clone(), second.action.clone(), first.action.clone(),
                format!("fav:{}", favorite.label)],
            layout: PinnedLayout::Grid,
        };
        let favorites = [favorite];
        let rows = project(&config, &lookup, &favorites);
        let third = &rows[2];
        assert_eq!(third.occurrence, 1);
        assert_eq!(saved_document_for_row(third, &lookup).unwrap().target, first.action);
        assert_eq!(saved_document_for_row(&rows[1], &lookup).unwrap().target, second.action);
        assert!(saved_document_for_row(&rows[3], &lookup).is_none());

        let mut changed = config;
        changed.action_ids.swap(1, 2);
        assert!(!row_is_current(third, &changed, &lookup, &favorites));
        let new_catalog = ActionIdLookup::new(Arc::new(vec![
            Action { args: Some("should-not-launch".into()), ..first },
            second,
        ]));
        let changed_rows = project(&changed, &new_catalog, &favorites);
        assert!(saved_document_for_row(third, &new_catalog).is_none());
        assert_eq!(saved_document_for_row(&changed_rows[0], &new_catalog).unwrap().args.as_deref(),
            Some("should-not-launch"));
    }

    fn action(wire: &str, args: Option<&str>) -> Action {
        Action {
            label: "Pinned witness".into(), desc: String::new(), action: wire.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn pinned_query_checks_configured_occurrence_payload_and_stock_audit_label() {
        let first = action("query:first", None);
        let second = action("query:second", Some(r#"{"query":"witness"}"#));
        let lookup = ActionIdLookup::new(Arc::new(vec![first.clone(), second.clone()]));
        let config = PinnedCommandsConfig {
            action_ids: vec![first.action.clone(), "missing".into(), second.action.clone(), first.action.clone()],
            layout: PinnedLayout::Grid,
        };
        let rows = project(&config, &lookup, &[]);
        assert_eq!(rows.iter().map(|row| (row.index, row.occurrence)).collect::<Vec<_>>(),
            [(0, 0), (2, 0), (3, 1)]);
        let outcome = checked_query(&rows[1], &config, &lookup, &[]).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("second witness".into()));
        let invocation = query_invocation(&rows[1].action).unwrap();
        assert_eq!(invocation.query_override.as_deref(), Some("Pinned witness"));
        assert_eq!(invocation.source, ActivationSource::Dashboard);
        let changed = ActionIdLookup::new(Arc::new(vec![first, action("query:second", Some(r#"{"query":"changed"}"#))]));
        assert!(checked_query(&rows[1], &config, &changed, &[]).is_none());
        let mut moved = config.clone();
        moved.action_ids.swap(0, 2);
        assert!(checked_query(&rows[1], &moved, &lookup, &[]).is_none());
        assert!(query_invocation(&action("queryexec:second", None)).is_none());
    }

    #[test]
    fn pinned_query_rejects_a_new_first_matching_favorite() {
        let lookup = ActionIdLookup::new(Arc::new(Vec::new()));
        let config = PinnedCommandsConfig { action_ids: vec!["fav:Witness".into()], ..Default::default() };
        let painted = FavEntry { label: "witness".into(), action: "query:first".into(), args: None };
        let row = project(&config, &lookup, std::slice::from_ref(&painted)).remove(0);
        let latest = [FavEntry { label: "WITNESS".into(), action: "query:other".into(), args: None }, painted];
        assert!(checked_query(&row, &config, &lookup, &latest).is_none());
    }
}
