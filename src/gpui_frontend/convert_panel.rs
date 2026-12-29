//! Attached conversion workspace. Draft and calculations are shared with the stock panel.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::convert_panel::{
    ConversionDraft, MAX_TARGETS, PanelCategory, PanelUnit, TargetResult, category_options,
    filtered_favorites, filtered_units,
    preferences::{DisplayPreferences, PreferencesState},
};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::convert_panel::ConvertPanelPlugin;
use utility_mount::{MountOwner, MountReceipt};

mod copy;
mod digits;
mod jump;
mod prefs;
mod reveal;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ConvertPanel;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.,
    height: 590.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 390.,
    height: 300.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Dialog(DialogCommand::Convert))
        )
        && search_providers::search_routed(
            [&ConvertPanelPlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "convert_panel" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "convert_panel" && current_row(query, &result.action, enabled, capabilities)
}

fn gesture_convert_panel_row_current(
    results: &LauncherSearchResults,
    query: &str,
    expected: &LauncherSearchResult,
    generation: u64,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    // The stock panel accepts the entire case-insensitive prefix family, including suffixes.
    (multi_launcher::common::strip_prefix_ci(effective.trim(), "convert").is_some()
        || multi_launcher::common::strip_prefix_ci(effective.trim(), "conv").is_some())
        && results.resolve_result(generation, 0, query).is_some_and(|row| {
            row == *expected
                && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "convert_panel")
                && row.action.action == "convert:panel"
                && row.action.args.is_none()
                && current_row(query, &row.action, enabled, caps)
                && multi_launcher::common::query::action_matches_filters(
                    &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action),
                    &filters,
                )
        })
}

fn gesture_convert_dock_matches(
    view: Option<MountIdentity>,
    dock: Option<MountIdentity>,
    owner_current: bool,
    host_current: bool,
) -> bool {
    owner_current && dock.is_none_or(|mount| view == Some(mount) && host_current)
}

fn mount_identity(receipt: &MountReceipt) -> MountIdentity {
    MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

#[derive(Clone, Copy)]
enum Field {
    Value,
    From,
    To,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Category(PanelCategory),
    From(PanelUnit),
    Target(usize, PanelUnit),
    Swap(usize),
    Remove(usize),
    Add,
    Preference(prefs::Edit),
}

// GPUI retains PopupMenu items while rebuilding the popover's dismissal callback
// on each render. Both callbacks must use the same retained selection and the
// item must carry the revision from when its choices were actually built.
#[derive(Clone, Default)]
struct MenuSelection(std::rc::Rc<std::cell::RefCell<Option<Choice>>>);

struct Choice {
    id: SharedString,
    mount: MountIdentity,
    revision: u64,
    change: Change,
}

impl MenuSelection {
    fn select(&self, id: SharedString, mount: MountIdentity, revision: u64, change: Change) {
        *self.0.borrow_mut() = Some(Choice {
            id,
            mount,
            revision,
            change,
        });
    }

    fn dismiss(&self, id: &SharedString, mount: MountIdentity) -> Option<Choice> {
        let mut pending = self.0.borrow_mut();
        if pending
            .as_ref()
            .is_some_and(|choice| choice.id == *id && choice.mount == mount)
        {
            pending.take()
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Session {
    draft: ConversionDraft,
    results: Vec<TargetResult>,
    revision: u64,
}

impl Session {
    fn refresh(&mut self, preferences: &DisplayPreferences) {
        self.revision = self.revision.wrapping_add(1);
        self.reformat(preferences);
    }

    fn reformat(&mut self, preferences: &DisplayPreferences) {
        self.results = self.draft.results(preferences);
    }

    fn apply(&mut self, revision: u64, change: Change, preferences: &DisplayPreferences) -> bool {
        if revision != self.revision {
            return false;
        }
        let draft = &mut self.draft;
        let previous_count = draft.targets.len();
        match change {
            Change::Category(value) => draft.select_category(value),
            Change::From(unit) if unit.belongs_to(draft.category) => draft.from = Some(unit),
            Change::Target(index, unit)
                if unit.belongs_to(draft.category) && index < draft.targets.len() =>
            {
                draft.targets[index] = Some(unit)
            }
            Change::Swap(index) => draft.swap(index),
            Change::Remove(index) => draft.remove_target(index),
            Change::Add => draft.add_target(),
            _ => return false,
        }
        let targets_changed = matches!(change, Change::Add | Change::Remove(_))
            && previous_count != draft.targets.len();
        self.refresh(preferences);
        targets_changed
    }

    fn field(&mut self, field: Field) -> &mut String {
        match field {
            Field::Value => &mut self.draft.input,
            Field::From => &mut self.draft.from_filter,
            Field::To => &mut self.draft.to_filter,
        }
    }
}

struct Editors {
    receipt: MountReceipt,
    host: WindowId,
    value: Entity<InputState>,
    from: Entity<InputState>,
    to: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct ConvertPanel {
    root: WeakEntity<RootWindow>,
    owner: MountOwner,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    editors: Option<Editors>,
    digits: Option<digits::Digits>,
    jump: jump::Jump,
    selection: MenuSelection,
    session: Session,
    preferences: PreferencesState,
    loading_preferences: bool,
    saving_preferences: bool,
    copy: copy::State,
    reveal: reveal::State,
}

impl ConvertPanel {
    fn new(root: WeakEntity<RootWindow>, controller: JumpModeController, cx: &mut Context<Self>) -> Self {
        let mut session = Session::default();
        session.draft.reconcile_selections();
        Self {
            root,
            owner: MountOwner::default(),
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            editors: None,
            digits: None,
            jump: jump::Jump::new(controller),
            selection: MenuSelection::default(),
            session,
            preferences: PreferencesState::default(),
            loading_preferences: true,
            saving_preferences: false,
            copy: copy::State::default(),
            reveal: reveal::State::new(cx),
        }
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.editors
            .as_ref()
            .filter(|e| e.receipt.is_current())
            .map(|e| mount_identity(&e.receipt))
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount().is_some()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    // Root is only borrowed during event delivery, never during initial focus or rendering.
    fn current(&self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mount() == Some(mount)
            && self
                .editors
                .as_ref()
                .is_some_and(|e| e.host == window.window_handle().window_id())
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && window.is_window_active()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) -> MountIdentity {
        if let Some(mount) = self.mount() {
            return mount;
        }
        let receipt = self.owner.attach();
        let mount = mount_identity(&receipt);
        let host = window.window_handle().window_id();
        let mut subscriptions = Vec::new();
        let mut field = |which: Field, placeholder: &'static str| {
            let text = self.session.field(which).clone();
            let editor = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text)
                    .placeholder(placeholder)
            });
            subscriptions.push(cx.subscribe_in(
                &editor,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) || view.mount() != Some(mount) {
                        return;
                    }
                    let text = editor.read(cx).value().to_string();
                    if *view.session.field(which) == text {
                        return;
                    }
                    if !view.current(mount, window, cx) {
                        let old = view.session.field(which).clone();
                        editor.update(cx, |state, cx| state.set_value(old, window, cx));
                        return;
                    }
                    view.copy.invalidate();
                    *view.session.field(which) = text;
                    if matches!(which, Field::Value) {
                        view.session.refresh(&view.preferences.current);
                    } else {
                        view.session.revision = view.session.revision.wrapping_add(1);
                    }
                    cx.notify();
                },
            ));
            editor
        };
        let value = field(Field::Value, "Enter a value or supported expression");
        let from = field(Field::From, "unit or alias");
        let to = field(Field::To, "unit or alias");
        subscriptions.push(cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
            if view.jump.retire() { cx.notify(); }
        }));
        subscriptions.push(cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() && view.jump.retire() { cx.notify(); }
        }));
        self.editors = Some(Editors {
            receipt,
            host,
            value,
            from,
            to,
            _subscriptions: subscriptions,
        });
        cx.notify();
        mount
    }

    fn focus_value(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &self.editors
            && e.receipt.is_current()
            && e.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            e.value.focus_handle(cx).focus(window, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.copy.invalidate();
        self.owner.retire();
        self.reveal = reveal::State::new(cx);
        self.editors = None;
        self.digits = None;
        self.jump.reset();
        self.jump.popup = None;
        self.selection = MenuSelection::default();
        cx.notify();
    }

    fn apply(
        &mut self,
        mount: MountIdentity,
        revision: u64,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current(mount, window, cx) && revision == self.session.revision {
            self.copy.invalidate();
            if let Change::Preference(edit) = change {
                if self.loading_preferences || self.saving_preferences {
                    return;
                }
                self.session.edit_preferences(&mut self.preferences, edit);
                if matches!(edit, prefs::Edit::Digits(_) | prefs::Edit::Format(_)) {
                    self.sync_digits(window, cx);
                }
            } else if self.session.apply(revision, change, &self.preferences.current) {
                if matches!(change, Change::Remove(_)) {
                    self.reveal.add.focus(window, cx);
                }
                self.reveal.reveal_add_after_layout();
            }
            cx.notify();
        }
    }
}

impl ConvertPanel {
    fn choices(
        &self,
        id: String,
        label: &'static str,
        current: Option<Change>,
        options: Vec<(&'static str, Change)>,
        mount: MountIdentity,
        cx: &Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let revision = self.session.revision;
        let selection = self.selection.clone();
        let pending = selection.clone();
        let id = SharedString::from(id);
        let menu_id = id.clone();
        let format = matches!(current, Some(Change::Preference(prefs::Edit::Format(_))));
        let enabled = !options.is_empty();
        let name = id.to_string();
        let focus = if format { self.reveal.format.clone() } else { self.jump.selector_focus(&name, cx) };
        let menu = Button::new(id.clone())
            .track_focus(&focus)
            .small()
            .label(format!("{label}  ▾"))
            .disabled(options.is_empty())
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.max_h(px(260.)).scrollable(true);
                for (label, change) in options.iter().copied() {
                    let pending = pending.clone();
                    let menu_id = menu_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(Some(change) == current)
                            .on_click(move |_, _, _| {
                                pending.select(menu_id.clone(), mount, revision, change)
                            }),
                    );
                }
                menu
            })
            .on_open_change(move |open, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.mount() != Some(mount) { return; }
                    if *open {
                        view.jump.popup = Some(id.clone());
                        view.jump.reset();
                    } else if view.jump.popup.as_ref() == Some(&id) {
                        view.jump.popup = None;
                    }
                    cx.notify();
                });
                if *open { return; }
                let Some(choice) = selection.dismiss(&id, mount) else {
                    return;
                };
                let owner = owner.clone();
                window.defer(app, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        view.apply(choice.mount, choice.revision, choice.change, window, cx)
                    });
                });
            })
            .into_any_element();
        let menu = self.reveal_wrapper(&focus, false, mount, cx).child(menu);
        self.jump.wrap(&name, label, multi_launcher::launcher::jump_mode::TargetKind::ComboBox,
            focus, menu, enabled, cx)
    }

    fn units(
        &self,
        index: Option<usize>,
        selected: Option<PanelUnit>,
        mount: MountIdentity,
        cx: &Context<Self>,
    ) -> AnyElement {
        let draft = &self.session.draft;
        let filter = if index.is_some() {
            &draft.to_filter
        } else {
            &draft.from_filter
        };
        let id = index.map_or_else(
            || "convert-from".to_owned(),
            |index| format!("convert-target-{index}"),
        );
        let change = |unit| index.map_or(Change::From(unit), |index| Change::Target(index, unit));
        let project = |units: Vec<PanelUnit>| {
            units
                .into_iter()
                .map(|unit| (unit.label(), change(unit)))
                .collect()
        };
        let favorites = filtered_favorites(&self.preferences.current, draft.category);
        let units = filtered_units(draft.category, filter);
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(self.choices(
                id.clone(),
                selected.map_or("Select unit", PanelUnit::label),
                selected.map(change),
                project(units.clone()),
                mount,
                cx,
            ));
        if units.is_empty() {
            row = row.child("No matching units");
        }
        if !favorites.is_empty() {
            row = row.child(self.choices(
                format!("{id}-favorites"),
                "Favorites",
                selected.map(change),
                project(favorites),
                mount,
                cx,
            ));
        }
        if let Some(unit) = selected {
            row = row.child(self.favorite_button(id, index, unit, mount, cx));
        }
        row.into_any_element()
    }
}

impl Render for ConvertPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_digits(window, cx);
        let Some(mount) = self.mount() else { return Empty.into_any_element(); };
        self.begin_jump(mount, cx);
        let Some(editors) = &self.editors else { return Empty.into_any_element(); };
        self.reveal.begin_frame(window.focused(cx));
        let draft = &self.session.draft;
        let revision = self.session.revision;
        let border = cx.theme().border;
        let danger = cx.theme().danger;
        let row = || div().flex().items_center().flex_wrap().gap_2();
        let group = || {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .border_1()
                .border_color(border)
                .rounded_md()
                .p_1()
                .max_w_full()
                .self_start()
        };
        let action = |id: String, label: &'static str, change: Change, focus: &FocusHandle| {
            let button = Button::new(SharedString::from(id.clone()))
                .track_focus(focus)
                .disabled(change == Change::Add && draft.targets.len() >= MAX_TARGETS)
                .small()
                .label(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(mount, revision, change, window, cx)
                }));
            self.jump.button(&id, label, focus, self.reveal_wrapper(focus, false, mount, cx).child(button),
                change != Change::Add || draft.targets.len() < MAX_TARGETS, cx)
        };
        let category = self.choices(
            "convert-category".into(),
            draft.category.label(),
            Some(Change::Category(draft.category)),
            category_options()
                .map(|item| (item.label(), Change::Category(item)))
                .collect(),
            mount,
            cx,
        );
        let heading = row()
            .child("Category")
            .child(category)
            .child(self.format_controls(mount, cx));
        let value = row()
            .border_t_1()
            .border_color(border)
            .pt_1()
            .child("Value")
            .child(
                div()
                    .flex_1()
                    .min_w(px(100.))
                    .child(self.jump.input("Value", editors.value.focus_handle(cx),
                            Input::new(&editors.value).small().aria_label("Value"), true, cx)),
            );
        let source = group().child("From").child(
            row()
                .child("Search")
                .child(
                    div()
                        .w(px(140.))
                        .max_w_full()
                        .child(self.jump.input("From Search", editors.from.focus_handle(cx),
                            Input::new(&editors.from).small().aria_label("From Search"), true, cx)),
                )
                .child(self.units(None, draft.from, mount, cx)),
        );
        let mut targets = group().child(
            row()
                .child(format!(
                    "To   {} of {MAX_TARGETS} targets",
                    draft.targets.len()
                ))
                .child("Search")
                .child(
                    div()
                        .w(px(160.))
                        .max_w_full()
                        .child(self.jump.input("To Search", editors.to.focus_handle(cx),
                            Input::new(&editors.to).small().aria_label("To Search"), true, cx)),
                ),
        );
        for (index, target) in draft.targets.iter().copied().enumerate() {
            targets = targets.child(
                row()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .p_1()
                    .child(format!("Target {}", index + 1))
                    .child(self.units(Some(index), target, mount, cx))
                    .child(action(
                        format!("convert-swap-{index}"),
                        "Swap",
                        Change::Swap(index),
                        &self.reveal.swap[index],
                    ))
                    .when(draft.targets.len() > 1, |row| {
                        row.child(action(
                            format!("convert-remove-{index}"),
                            "Remove",
                            Change::Remove(index),
                            &self.reveal.remove[index],
                        ))
                    }),
            );
        }
        targets = targets.child(action(
            "convert-add".into(), "Add target", Change::Add, &self.reveal.add,
        ));
        let mut results = div()
            .id("convert-results")
            .max_h(px(220.))
            .overflow_y_scroll()
            .track_scroll(&self.reveal.results)
            .flex()
            .flex_col()
            .gap_1();
        if self.session.results.is_empty() {
            results = results.child("Enter a value to see converted results.");
        }
        for (index, result) in self.session.results.iter().enumerate() {
            let line = row()
                .flex_shrink_0()
                .border_1()
                .border_color(border)
                .p_1()
                .rounded_md()
                .self_start()
                .max_w_full()
                .child(result.target.label());
            results = results.child(match &result.value {
                Ok(value) => line
                    .child(value.display().to_owned())
                    .when(value.is_approximate(), |line| {
                        line.child("approximate duration")
                    })
                    .child(self.copy_button(mount, revision, index, cx)),
                Err(error) => line.child(div().text_color(danger).child(error.to_string())),
            });
        }
        let body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .w_full()
            .child(heading)
            .child(value)
            .child(source)
            .child(targets)
            .child(
                div()
                    .border_t_1()
                    .border_color(border)
                    .pt_1()
                    .child("Results"),
            )
            .children(self.copy_feedback())
            .when(!self.loading_preferences, |body| body.child(results.vertical_scrollbar(&self.reveal.results)))
            .child(self.preference_footer(mount, cx))
            .when_some(self.preferences.load_error.clone(), |body, error| {
                body.child(div().text_color(danger).child(error))
                    .child("Fix the file and restart the app to load it; saving is blocked until then.")
            });
        div()
            .id("convert-body")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.reveal.body)
            .child(body)
            .children(self.jump.publish(cx))
            .vertical_scrollbar(&self.reveal.body)
            .into_any_element()
    }
}

impl RootWindow {
    pub(super) fn gesture_convert_panel_current(
        &self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App,
    ) -> bool {
        !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "convert_panel")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_convert_panel_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    fn gesture_convert_panel_dock_current(&self, host: WindowId, owner: EntityId, cx: &App) -> bool {
        let (mount, owner_current, host_current) = self.convert_panel.as_ref().map_or(
            (None, true, true),
            |view| {
                let panel = view.read(cx);
                (panel.mount(),
                    panel.root.upgrade().is_some_and(|root| root.entity_id() == owner),
                    panel.editors.as_ref().is_some_and(|editors| editors.host == host))
            },
        );
        gesture_convert_dock_matches(mount, self.floating_workspace.mounted_identity(KEY), owner_current, host_current)
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_convert_panel(
        &mut self, receipt: gesture_query::GestureConvertPanelReceipt,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let owner = cx.entity().entity_id();
        let host = window.window_handle().window_id();
        if !receipt.current(self, cx) || !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|root| root.window_id() != host)
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack())
            || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !self.gesture_convert_panel_dock_current(host, owner, cx) { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        let claimed = self.restart_admission.claim_if_unfenced(|| self.root_visibility.claim_without_visibility_request(||
            receipt.claim_admitted(&self.root_visibility))).flatten();
        if claimed != Some(true) { return; }
        // An unmounted retained panel can have editors bound to an earlier host.
        // Rebind those editors through the same session only when no dock competes.
        if self.floating_workspace.mounted_identity(KEY).is_none()
            && let Some(view) = self.convert_panel.as_ref()
            && view.read(cx).editors.as_ref().is_some_and(|editors| editors.receipt.is_current() && editors.host != host)
        {
            view.update(cx, |panel, cx| panel.close(cx));
        }
        self.open_convert_panel(window, cx);
        let Some(view) = self.convert_panel.clone() else { return; };
        let Some(mount) = view.read(cx).mount() else { return; };
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let Some(root) = root.upgrade() else { return; };
            if !receipt.current(root.read(app), app) || !window.is_window_active()
                || window.has_active_dialog(app) || window.has_active_prompt()
                || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) { return; }
            let root = root.read(app);
            if !root.gesture_convert_panel_dock_current(host, owner, app)
                || !root.convert_panel.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                || !root.floating_workspace.is_mounted(KEY, mount) { return; }
            if root.floating_workspace.focused_window() != Some(KEY) || !view.read(app).owns_focus(window, app) {
                tracing::debug!("Gesture Convert Panel focus did not settle");
            }
        });
    }

    pub(super) fn open_convert_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let view = if let Some(view) = &self.convert_panel {
            view.clone()
        } else {
            let root = cx.weak_entity();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| ConvertPanel::new(root, controller, cx));
            self.convert_panel = Some(view.clone());
            // Preferences belong to the retained panel and profile, across editor remounts.
            // A late read can only reformat this session's latest input, never restore a draft.
            let owner = view.entity_id();
            let profile = self.app_data_root.clone();
            let load = cx.background_executor().spawn(async move {
                let preferences = PreferencesState::with_data_root(&profile);
                (profile, preferences)
            });
            cx.spawn(async move |root, cx| {
                let (profile, preferences) = load.await;
                let _ = root.update(cx, |root, cx| {
                    let Some(panel) = root.convert_panel.as_ref() else {
                        return;
                    };
                    if panel.entity_id() != owner || root.app_data_root != profile {
                        return;
                    }
                    panel.update(cx, |view, cx| {
                        view.copy.invalidate();
                        view.preferences = preferences;
                        view.loading_preferences = false;
                        view.session.reformat(&view.preferences.current);
                        if view.mount().is_some() {
                            cx.notify();
                        }
                    });
                });
            })
            .detach();
            view
        };
        let mount = view.update(cx, |view, cx| view.attach(window, cx));
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.update(cx, |view, cx| view.focus_value(window, cx));
        cx.notify();
    }

    pub(super) fn focus_convert_panel(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.convert_panel
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_value(window, cx);
                }
            });
        }
    }

    fn close_convert_panel(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.convert_panel else {
            return false;
        };
        if !receipt.is_current()
            || !self.floating_workspace_host_is_current()
            || !self.floating_workspace_mount_is_current(KEY, mount_identity(receipt), cx)
            || !view.read(cx).editors.as_ref().is_some_and(|e| {
                e.receipt.matches(receipt) && e.host == window.window_handle().window_id()
            })
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        view.update(cx, |view, cx| view.close(cx));
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_convert_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.convert_panel.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        let Some(e) = &view.editors else { return false };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || [&e.value, &e.from, &e.to]
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        {
            return false;
        }
        let receipt = e.receipt.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_convert_panel(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}
pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.convert_panel.as_ref()?;
    let state = view.read(cx);
    let receipt = state.editors.as_ref()?.receipt.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Convert";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("convert-panel-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("convert-panel-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("convert-panel-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_convert_panel(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("convert-panel-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ConvertPanelResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "convert-panel-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("ConvertPanelPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Change, DisplayPreferences, Field, PanelCategory, PanelUnit, Session, category_options,
        filtered_units,
    };
    use multi_launcher::convert_panel::BaseUnit;
    use multi_launcher::unit_conversion::Unit;

    #[::core::prelude::v1::test]
    fn gesture_convert_requires_exact_published_panel_and_stock_filters() {
        use super::{gesture_convert_panel_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults, ConvertPanelPlugin};
        use multi_launcher::plugin::Plugin as _;
        use std::collections::{HashMap, HashSet};

        let row = LauncherSearchResult {
            action: ConvertPanelPlugin.search("conv").remove(0),
            origin: LauncherResultOrigin::Provider("convert_panel".into()),
            display_label: None,
            hide_description: false,
        };
        for query in ["conv", "  CoNvErT  ", "convanything", "convert 10 km to mi", "kind:convert conv extra"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions = vec![row.clone()];
            assert!(gesture_convert_panel_row_current(&results, query, &row, 7, None, None));
            assert!(!gesture_convert_panel_row_current(&results, query, &row, 6, None, None));
            assert!(!gesture_convert_panel_row_current(&results, query, &row, 7, Some(&HashSet::new()), None));
            let caps = HashMap::from([("convert_panel".into(), Vec::new())]);
            assert!(!gesture_convert_panel_row_current(&results, query, &row, 7, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_convert_panel_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_convert_panel_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Provider("unit_convert".into());
            results.actions = vec![forged.clone(), row.clone()];
            assert!(!gesture_convert_panel_row_current(&results, query, &forged, 7, None, None));
            assert!(!gesture_convert_panel_row_current(&results, query, &row, 7, None, None));
        }
        for query in ["other", "conv !id:convert:panel", "conv kind:unrelated"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions.push(row.clone());
            assert!(!gesture_convert_panel_row_current(&results, query, &row, 7, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_convert_allows_retained_session_only_without_a_competing_dock() {
        use super::{gesture_convert_dock_matches, MountIdentity};
        let retained = MountIdentity { generation: 1, session_epoch: 3 };
        let other = MountIdentity { generation: 2, session_epoch: 3 };
        assert!(gesture_convert_dock_matches(None, None, true, false));
        assert!(gesture_convert_dock_matches(Some(retained), None, true, false));
        assert!(gesture_convert_dock_matches(Some(retained), Some(retained), true, true));
        assert!(!gesture_convert_dock_matches(Some(retained), Some(other), true, true));
        assert!(!gesture_convert_dock_matches(Some(retained), Some(retained), true, false));
        assert!(!gesture_convert_dock_matches(None, Some(retained), true, true));
        assert!(!gesture_convert_dock_matches(Some(retained), None, false, false));
    }

    #[test]
    fn convert_panel_menu_choice_survives_rerender_and_dismisses_once_for_the_opening_revision() {
        use super::{MenuSelection, MountIdentity, SharedString};
        let mut session = Session::default();
        session.draft.reconcile_selections();
        session.draft.input = "10".into();
        session.draft.from_filter = "kilometer".into();
        let prefs = DisplayPreferences::default();
        session.refresh(&prefs);
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 42,
        };
        let id = SharedString::from("convert-from");
        let selection = MenuSelection::default();
        let item = selection.clone();
        let rerendered = selection.clone();
        let km = Change::From(PanelUnit::Physical(Unit::Kilometer));
        item.select(id.clone(), mount, session.revision, km);
        assert!(
            rerendered
                .dismiss(&"convert-target-0".into(), mount)
                .is_none()
        );
        assert!(
            rerendered
                .dismiss(
                    &id,
                    MountIdentity {
                        generation: 2,
                        ..mount
                    }
                )
                .is_none()
        );
        let choice = rerendered.dismiss(&id, mount).unwrap();
        session.apply(choice.revision, choice.change, &prefs);
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "10000 m"
        );
        assert!(rerendered.dismiss(&id, mount).is_none());
        item.select(
            id.clone(),
            mount,
            choice.revision,
            Change::From(PanelUnit::Physical(Unit::Meter)),
        );
        let stale = rerendered.dismiss(&id, mount).unwrap();
        session.apply(stale.revision, stale.change, &prefs);
        assert_eq!(
            session.draft.from,
            Some(PanelUnit::Physical(Unit::Kilometer))
        );
    }

    #[test]
    fn convert_panel_late_preferences_reformat_the_latest_retained_draft() {
        use multi_launcher::convert_panel::preferences::NumberFormat;

        let mut session = Session::default();
        session.draft.reconcile_selections();
        session.draft.input = "10".into();
        session.draft.from_filter = "kilometer".into();
        session.draft.to_filter = "mile".into();
        session.apply(
            0,
            Change::From(PanelUnit::Physical(Unit::Kilometer)),
            &DisplayPreferences::default(),
        );
        session.apply(
            1,
            Change::Target(0, PanelUnit::Physical(Unit::Mile)),
            &DisplayPreferences::default(),
        );
        let draft = session.draft.clone();
        let revision = session.revision;
        session.reformat(&DisplayPreferences {
            number_format: NumberFormat::Fixed,
            decimal_places: 2,
            ..Default::default()
        });
        assert_eq!(session.draft, draft);
        assert_eq!(session.revision, revision);
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "6.21 mi"
        );
    }

    #[test]
    fn convert_panel_target_reveal_only_follows_committed_add_and_remove() {
        let mut session = Session::default();
        let prefs = DisplayPreferences::default();
        assert!(!session.apply(session.revision, Change::Remove(0), &prefs));
        let stale = session.revision;
        assert!(session.apply(stale, Change::Add, &prefs));
        assert!(!session.apply(stale, Change::Remove(0), &prefs));
        assert!(!session.apply(session.revision, Change::Swap(0), &prefs));
        assert!(session.apply(session.revision, Change::Remove(0), &prefs));
        for _ in 1..super::MAX_TARGETS {
            assert!(session.apply(session.revision, Change::Add, &prefs));
        }
        assert!(!session.apply(session.revision, Change::Add, &prefs));
        assert!(!session.apply(session.revision, Change::Category(PanelCategory::Base), &prefs));
    }

    #[test]
    fn convert_panel_projection_preserves_filters_and_rejects_stale_target_actions() {
        let mut session = Session::default();
        let prefs = DisplayPreferences::default();
        session.draft.reconcile_selections();
        assert_eq!(category_options().count(), 18);
        *session.field(Field::Value) = "10".into();
        *session.field(Field::From) = "kilometer".into();
        *session.field(Field::To) = "mile".into();
        let distance = session.draft.category;
        let km = PanelUnit::Physical(Unit::Kilometer);
        let mi = PanelUnit::Physical(Unit::Mile);
        assert!(filtered_units(distance, &session.draft.from_filter).contains(&km));
        assert!(filtered_units(distance, &session.draft.to_filter).contains(&mi));
        session.apply(session.revision, Change::From(km), &prefs);
        session.apply(session.revision, Change::Target(0, mi), &prefs);
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "6.21371 mi"
        );
        session.apply(session.revision, Change::Add, &prefs);
        let old = session.revision;
        session.apply(old, Change::Swap(0), &prefs);
        session.apply(old, Change::Remove(1), &prefs);
        assert_eq!(
            session
                .results
                .iter()
                .map(|r| r.value.as_ref().unwrap().display())
                .collect::<Vec<_>>(),
            ["16.0934 km", "16093.4 m"]
        );
        session.apply(
            session.revision,
            Change::Category(PanelCategory::Base),
            &prefs,
        );
        assert_eq!(session.draft.input, "10");
        assert_eq!(session.draft.from_filter, "kilometer");
        assert_eq!(session.draft.to_filter, "mile");
        assert_eq!(
            session.draft.targets,
            [Some(PanelUnit::Base(BaseUnit::Decimal))]
        );
        *session.field(Field::Value) = "-42".into();
        session.apply(
            session.revision,
            Change::Target(0, PanelUnit::Base(BaseUnit::Hexadecimal)),
            &prefs,
        );
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "ffffffffffffffd6 hex"
        );
        *session.field(Field::Value) = "not a number".into();
        session.refresh(&prefs);
        assert!(session.results[0].value.is_err());
    }
}
