//! Retained Calendar Day/Week agenda and event editing.
#[path = "calendar_event_editor.rs"]
mod editor;
use super::*;
use editor::{Editor, EditorAction};
use chrono::{Duration as ChronoDuration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::calendar::{
    CalendarEvent, CalendarMutation, CheckedCalendarOwner, CheckedCalendarSnapshot, EventInstance,
    RecurrenceScope, expand_instances,
};

type OwnerSlot = Arc<Mutex<Option<Result<Arc<CheckedCalendarOwner>, String>>>>;

fn open_stamp_current(lease: &AtomicBool, issued: u64, current: u64) -> bool {
    lease.load(Ordering::Acquire) && issued == current
}

fn preserve_calendar_presentation(open: bool, editing: bool, mutation_pending: bool) -> bool {
    open && (editing || mutation_pending)
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("calendar"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "calendar")
        && search_providers::search_routed(
            [&search_providers::CalendarBare as &dyn Plugin],
            query,
            enabled,
            caps,
        )
        .iter()
        .any(|(name, row)| name == "calendar" && row == action)
}

fn same_occurrence(a: &EventInstance, b: &EventInstance) -> bool {
    a.instance_id == b.instance_id
        && a.source_event_id == b.source_event_id
        && a.start == b.start
        && a.end == b.end
        && a.all_day == b.all_day
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgendaMode {
    Day,
    Week,
}

impl AgendaMode {
    fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Week => "Week",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
        }
    }

    fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
        }
    }
}

#[derive(Clone)]
struct AgendaModeChoice(AgendaMode);

impl SelectItem for AgendaModeChoice {
    type Value = AgendaMode;

    fn value(&self) -> &AgendaMode {
        &self.0
    }

    fn title(&self) -> SharedString {
        self.0.label().into()
    }
}

fn agenda_mode_choices() -> Vec<AgendaModeChoice> {
    vec![
        AgendaModeChoice(AgendaMode::Day),
        AgendaModeChoice(AgendaMode::Week),
    ]
}

fn agenda_range(day: NaiveDate, mode: AgendaMode) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let midnight = NaiveTime::from_hms_opt(0, 0, 0)?;
    let start = NaiveDateTime::new(day, midnight);
    let end = start.checked_add_signed(ChronoDuration::days(mode.days()))?;
    Some((start, end))
}

fn agenda_instances(
    events: &[CalendarEvent],
    day: NaiveDate,
    mode: AgendaMode,
) -> Vec<EventInstance> {
    let Some((start, end)) = agenda_range(day, mode) else {
        return Vec::new();
    };
    expand_instances(events, start, end, 64)
}
fn unique_event<'a>(
    snapshot: &'a CheckedCalendarSnapshot,
    instance: &EventInstance,
) -> Option<&'a multi_launcher::plugins::calendar::CalendarEvent> {
    let mut events = snapshot
        .events
        .iter()
        .filter(|event| event.id == instance.source_event_id);
    let event = events.next()?;
    events.next().is_none().then_some(event)
}

#[derive(Clone)]
struct AgendaReceipt {
    snapshot: Arc<CheckedCalendarSnapshot>,
    selected_day: NaiveDate,
    mode: AgendaMode,
    range_start: NaiveDateTime,
    range_end: NaiveDateTime,
    instance: EventInstance,
}

fn agenda_receipt_is_current(
    snapshot: &Arc<CheckedCalendarSnapshot>,
    selected_day: NaiveDate,
    mode: AgendaMode,
    receipt: &AgendaReceipt,
) -> bool {
    receipt.selected_day == selected_day
        && receipt.mode == mode
        && painted_receipt_is_current(snapshot, receipt)
}

fn details_receipt_is_current(
    snapshot: &Arc<CheckedCalendarSnapshot>,
    selected_day: NaiveDate,
    mode: AgendaMode,
    receipt: &AgendaReceipt,
) -> bool {
    selected_day == receipt.instance.start.date()
        && mode == receipt.mode
        && painted_receipt_is_current(snapshot, receipt)
}

fn painted_receipt_is_current(
    snapshot: &Arc<CheckedCalendarSnapshot>,
    receipt: &AgendaReceipt,
) -> bool {
    let Some((range_start, range_end)) = agenda_range(receipt.selected_day, receipt.mode) else {
        return false;
    };
    receipt.range_start == range_start
        && receipt.range_end == range_end
        && snapshot.actionable
        && Arc::ptr_eq(snapshot, &receipt.snapshot)
        && unique_event(snapshot, &receipt.instance).is_some()
        && agenda_instances(&snapshot.events, receipt.selected_day, receipt.mode)
            .iter()
            .any(|instance| same_occurrence(instance, &receipt.instance))
}

fn same_agenda_receipt(a: &AgendaReceipt, b: &AgendaReceipt) -> bool {
    Arc::ptr_eq(&a.snapshot, &b.snapshot)
        && a.selected_day == b.selected_day
        && a.mode == b.mode
        && a.range_start == b.range_start
        && a.range_end == b.range_end
        && same_occurrence(&a.instance, &b.instance)
}

struct Details {
    receipt: AgendaReceipt,
    edit_scope: RecurrenceScope,
    delete_scope: RecurrenceScope,
    confirming_delete: bool,
}
#[derive(Clone, Copy)]
enum DetailsAction {
    EditScope(RecurrenceScope),
    DeleteScope(RecurrenceScope),
    Edit,
    Duplicate,
    RequestDelete,
    CancelDelete,
    Delete,
}
enum OpenRoute {
    Search { action: Action, origin: LauncherResultOrigin },
    Dashboard(dashboard::CalendarOpenOrigin),
    Pinned(dashboard::PinnedResultOrigin),
}

struct OpenReceipt {
    query: String,
    route: OpenRoute,
    source: Option<(
        Arc<CheckedCalendarSnapshot>,
        Arc<AtomicU64>,
        u64,
        Arc<AtomicBool>,
    )>,
    now: NaiveDateTime,
    native: NativeWindow,
    revision: u64,
    lease: Arc<AtomicBool>,
}

pub(super) struct CalendarView {
    pub open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    owner: OwnerSlot,
    mount_owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    details_focus: FocusHandle,
    day: NaiveDate,
    mode: AgendaMode,
    mode_select: Entity<SelectState<Vec<AgendaModeChoice>>>,
    _mode_subscription: Subscription,
    details: Option<Details>,
    editor: Option<Editor>,
    mutation_lease: Option<Arc<AtomicBool>>,
    pending_open: Option<OpenReceipt>,
    open_query: Option<String>,
    open_action: Option<Action>,
    open_omni: bool,
    lease: Option<Arc<AtomicBool>>,
    busy: bool,
    feedback: Option<String>,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
    details_lease: Option<Arc<AtomicBool>>,
    details_focus_guard: Option<Subscription>,
    details_activation_guard: Option<Subscription>,
}
impl CalendarView {
    fn mode_selector(
        mount: &utility_mount::MountReceipt,
        selected: AgendaMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<SelectState<Vec<AgendaModeChoice>>>, Subscription) {
        let choices = agenda_mode_choices();
        let index = choices
            .iter()
            .position(|choice| choice.0 == selected)
            .map(IndexPath::new);
        let selector = cx.new(|cx| SelectState::new(choices, index, window, cx));
        let receipt = mount.clone();
        let subscription = cx.subscribe_in(
            &selector,
            window,
            move |view: &mut Self,
                  selector: &Entity<SelectState<Vec<AgendaModeChoice>>>,
                  event: &SelectEvent<Vec<AgendaModeChoice>>,
                  window,
                  cx| {
                if !receipt.is_current()
                    || !receipt.matches(&view.mount)
                    || view.host.window_id() != window.window_handle().window_id()
                    || view.mode_select != *selector
                {
                    return;
                }
                if let SelectEvent::Confirm(Some(selected)) = event
                    && selector.read(cx).selected_value() == Some(selected)
                    && view.mode_change_current(window, cx)
                {
                    if view.mode != *selected {
                        view.revoke_details();
                        view.details = None;
                        view.mode = *selected;
                        cx.notify();
                    }
                } else {
                    view.sync_mode_selector(selector, window, cx);
                }
            },
        );
        (selector, subscription)
    }

    fn mode_change_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && self.current(window, cx)
            && self.details.is_none()
            && self.editor.is_none()
            && self.mutation_lease.is_none()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
    }

    fn sync_mode_selector(
        &self,
        selector: &Entity<SelectState<Vec<AgendaModeChoice>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selector.read(cx).selected_value() != Some(&self.mode) {
            let selected = self.mode;
            selector.update(cx, |state, cx| {
                state.set_selected_value(&selected, window, cx);
                cx.notify();
            });
        }
    }

    fn new(
        root: WeakEntity<RootWindow>,
        owner: OwnerSlot,
        now: NaiveDateTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let mode = AgendaMode::Day;
        let (mode_select, mode_subscription) = Self::mode_selector(&mount, mode, window, cx);
        Self {
            open: true,
            root,
            host: window.window_handle(),
            owner,
            mount_owner,
            mount,
            focus: cx.focus_handle(),
            details_focus: cx.focus_handle(),
            day: now.date(),
            mode,
            mode_select,
            _mode_subscription: mode_subscription,
            details: None,
            editor: None,
            mutation_lease: None,
            pending_open: None,
            open_query: None,
            open_action: None,
            open_omni: false,
            lease: None,
            busy: false,
            feedback: None,
            focus_guard: None,
            activation_guard: None,
            details_lease: None,
            details_focus_guard: None,
            details_activation_guard: None,
        }
    }
    pub(super) fn revoke_open(&mut self) {
        if let Some(receipt) = self.pending_open.take() {
            receipt.lease.store(false, Ordering::Release);
        }
        self.open_query = None;
        self.open_action = None;
        self.open_omni = false;
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
    }
    fn arm_open(&mut self, receipt: OpenReceipt, window: &mut Window, cx: &mut Context<Self>) {
        self.revoke_open();
        self.open_query = Some(receipt.query.clone());
        if let OpenRoute::Search { action, origin } = &receipt.route {
            self.open_action = Some(action.clone());
            self.open_omni = matches!(origin, LauncherResultOrigin::Omni(_));
        }
        let lease = receipt.lease.clone();
        self.lease = Some(lease.clone());
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                lease.store(false, Ordering::Release);
            }
        }));
        self.pending_open = Some(receipt);
    }
    fn revoke_details(&mut self) {
        if let Some(lease) = self.details_lease.take() {
            lease.store(false, Ordering::Release);
        }
        self.details_focus_guard = None;
        self.details_activation_guard = None;
    }
    fn reveal(&self, cx: &mut Context<Self>) {
        let id = self.host.window_id();
        let _ = self.root.update(cx, |root, cx| {
            let index = root.todo_scroll_item(id, cx);
            root.root_scroll.scroll_to_top_of_item(index);
        });
    }
    pub(super) fn search_refreshed(
        &mut self,
        query: &str,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) {
        if self
            .open_query
            .as_deref()
            .is_some_and(|issued| issued != query)
            || (!self.open_omni
                && self
                    .open_action
                    .as_ref()
                    .is_some_and(|action| !current_provider(query, action, enabled, caps)))
            || (self.open_omni
                && (enabled.is_some_and(|set| !set.contains("omni_search"))
                    || !multi_launcher::settings::provider_search_capability_enabled(
                        caps,
                        "omni_search",
                    )))
        {
            self.revoke_open();
        }
    }
    fn current(&self, window: &Window, cx: &App) -> bool {
        self.open
            && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.action_sheet.is_none()
                    && root.native_window.is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(
                                &root.root_visibility,
                                root.root_visibility
                                    .request_revision
                                    .load(Ordering::Acquire),
                                Some(native),
                                false,
                            )
                    })
            })
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || window.has_active_dialog(cx) || self.mutation_lease.is_some() {
            return;
        }
        if let Some(editor) = &self.editor {
            let lease = editor.lease.clone();
            self.editor_action(&lease, EditorAction::Cancel, window, cx);
            return;
        }
        self.revoke_details();
        if self.details.take().is_some() {
            self.reveal(cx);
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        let focused = self.focus.is_focused(window) || self.focus.contains_focused(window, cx);
        self.revoke_open();
        self.open = false;
        self.mount_owner.retire();
        self.focus_guard = None;
        self.activation_guard = None;
        let _ = self.root.update(cx, |root, cx| {
            if focused
                && window.is_window_active()
                && root
                    .native_window
                    .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
    fn try_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_open.is_none() {
            return;
        }
        let live = self.pending_open.as_ref().is_some_and(|receipt| {
            self.root.upgrade().is_some_and(|root| {
                open_stamp_current(
                    &receipt.lease,
                    receipt.revision,
                    root.read(cx)
                        .root_visibility
                        .request_revision
                        .load(Ordering::Acquire),
                )
            }) && current_foreground_identity() == Some(receipt.native.identity)
                && self.root.upgrade().is_some_and(|root| {
                    json_utility::native_host_current(
                        &root.read(cx).root_visibility,
                        receipt.revision,
                        Some(receipt.native),
                        false,
                    )
                })
        });
        if !live
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx))
        {
            self.revoke_open();
            return;
        }
        let state = self.owner.lock().ok().and_then(|slot| slot.clone());
        let owner = match state {
            None => return,
            Some(Err(error)) => {
                self.revoke_open();
                self.feedback = Some(format!("Could not load Calendar: {error}"));
                cx.notify();
                return;
            }
            Some(Ok(owner)) => owner,
        };
        let Some(receipt) = self.pending_open.take() else {
            return;
        };
        if !receipt.lease.load(Ordering::Acquire)
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx))
        {
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let root = root_entity.read(cx);
        if root.query.read(cx).value().as_str() != receipt.query {
            return;
        }
        if let OpenRoute::Dashboard(origin) = &receipt.route
            && !origin.current(root, cx)
        {
            return;
        }
        if let OpenRoute::Pinned(origin) = &receipt.route
            && (!origin.calendar_source_current() || !origin.current(root, window, cx))
        {
            return;
        }
        if let OpenRoute::Search { action, origin } = &receipt.route
            && (root.launcher_results.query != receipt.query
            || !root
                .launcher_results
                .actions
                .iter()
                .any(|result| &result.action == action && &result.origin == origin)
            || match origin {
                LauncherResultOrigin::Provider(name) if name == "calendar" => !current_provider(
                    &receipt.query,
                    action,
                    root.enabled_plugins.as_ref(),
                    root.enabled_capabilities.as_ref(),
                ),
                LauncherResultOrigin::Omni(
                    multi_launcher::plugins::omni_search::OmniSource::Calendar,
                ) => {
                    root.enabled_plugins
                        .as_ref()
                        .is_some_and(|enabled| !enabled.contains("omni_search"))
                        || !multi_launcher::settings::provider_search_capability_enabled(
                            root.enabled_capabilities.as_ref(),
                            "omni_search",
                        )
                        || !root
                            .search_catalog
                            .providers
                            .omni
                            .settings()
                            .include_calendar
                        || root
                            .search_catalog
                            .providers
                            .omni
                            .projection(&receipt.query)
                            .and_then(|p| p.calendar_for(action))
                            .is_none_or(|(_, snapshot, scope, revision)| {
                                receipt.source.as_ref().is_none_or(
                                    |(expected, old_scope, old_revision, catalog)| {
                                        !Arc::ptr_eq(&snapshot, expected)
                                            || !Arc::ptr_eq(&scope, old_scope)
                                            || revision != *old_revision
                                            || !catalog.load(Ordering::Acquire)
                                    },
                                )
                            })
                }
                _ => true,
            })
        {
            return;
        }
        let Some(native) = root
            .native_window
            .filter(|native| *native == receipt.native)
        else {
            return;
        };
        if !json_utility::native_host_current(
            &root.root_visibility,
            receipt.revision,
            Some(native),
            false,
        ) {
            return;
        }
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = receipt.revision;
        let completion_visibility = visibility.clone();
        let admission = root.restart_admission.clone();
        let snapshot = owner.snapshot();
        if let OpenRoute::Dashboard(origin) = &receipt.route
            && !origin.source_current(&snapshot)
        {
            return;
        }
        if let OpenRoute::Pinned(origin) = &receipt.route
            && (!snapshot.actionable || !origin.calendar_source_current())
        {
            return;
        }
        if receipt
            .source
            .as_ref()
            .is_some_and(|(expected, scope, revision, catalog)| {
                !Arc::ptr_eq(expected, &snapshot)
                    || scope.load(Ordering::Acquire) != *revision
                    || !catalog.load(Ordering::Acquire)
            })
        {
            return;
        }
        let lease = receipt.lease.clone();
        let completion_lease = lease.clone();
        self.busy = true;
        self.feedback = None;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.write_state_if_current(&snapshot, receipt.now.date(), receipt.now, || {
                lease.load(Ordering::Acquire)
                    && match &receipt.route {
                        OpenRoute::Dashboard(origin) => origin.source_current(&snapshot),
                        OpenRoute::Pinned(origin) => origin.calendar_source_current(),
                        OpenRoute::Search { .. } => true,
                    }
                    && receipt
                        .source
                        .as_ref()
                        .is_none_or(|(_, scope, revision, catalog)| {
                            scope.load(Ordering::Acquire) == *revision
                                && catalog.load(Ordering::Acquire)
                        })
                    && worker_mount.is_current()
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
            })
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            if let Some(view) = weak.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    view.busy = false;
                    if view
                        .lease
                        .as_ref()
                        .is_some_and(|lease| Arc::ptr_eq(lease, &completion_lease))
                    {
                        view.lease = None;
                        view.focus_guard = None;
                        view.activation_guard = None;
                    }
                    if mount.is_current() && mount.matches(&view.mount) {
                        if let Err(error) = result
                            && view.current(window, cx)
                            && completion_lease.load(Ordering::Acquire)
                            && json_utility::native_host_current(
                                &completion_visibility,
                                revision,
                                Some(native),
                                false,
                            )
                        {
                            view.feedback = Some(format!("Calendar state error: {error}"));
                        }
                        cx.notify();
                    }
                    view.try_open(window, cx);
                });
            }
        })
        .detach();
        cx.notify();
    }
    fn editor_current(&self, lease: &Arc<AtomicBool>, window: &Window, cx: &App) -> bool {
        self.current(window, cx) && lease.load(Ordering::Acquire)
            && self.editor.as_ref().is_some_and(|editor| Arc::ptr_eq(&editor.lease, lease)
                && editor.mount.is_current() && editor.mount.matches(&self.mount)
                && editor.day == self.day && editor.mode == self.mode)
    }

    fn editor_action(&mut self, lease: &Arc<AtomicBool>, action: EditorAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.editor_current(lease, window, cx) || window.has_active_dialog(cx) {
            return;
        }
        let Some(editor) = &mut self.editor else { return; };
        match action {
            EditorAction::Cancel if editor.dirty(cx) => editor.confirming_discard = true,
            EditorAction::Cancel | EditorAction::Discard => {
                editor.lease.store(false, Ordering::Release);
                self.editor = None;
                self.reveal(cx);
                self.focus.focus(window, cx);
            }
            other => editor.action(other),
        }
        cx.notify();
    }

    fn save_editor(&mut self, lease: &Arc<AtomicBool>, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.editor_current(lease, window, cx) || window.has_active_dialog(cx) {
            return;
        }
        let editor = self.editor.as_ref().expect("checked editor");
        let snapshot = editor.snapshot.clone();
        match editor.mutation(cx) {
            Ok(mutation) => self.commit_mutation(snapshot, mutation, window, cx),
            Err(error) => {
                self.editor.as_mut().expect("checked editor").error = Some(error);
                cx.notify();
            }
        }
    }

    fn details_action(&mut self, receipt: &AgendaReceipt, action: DetailsAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.current(window, cx) || window.has_active_dialog(cx)
            || window.has_active_prompt() || self.editor.is_some() { return; }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let snapshot = owner.snapshot();
        if !self.details.as_ref().is_some_and(|details| same_agenda_receipt(&details.receipt, receipt))
            || !details_receipt_is_current(&snapshot, self.day, self.mode, receipt) { return; }
        let Some(event) = unique_event(&snapshot, &receipt.instance).cloned() else { return; };
        let details = self.details.as_ref().expect("checked details");
        let edit_scope = details.edit_scope;
        let delete_scope = details.delete_scope;
        let confirming_delete = details.confirming_delete;
        match action {
            DetailsAction::EditScope(scope) => self.details.as_mut().unwrap().edit_scope = scope,
            DetailsAction::DeleteScope(scope) => self.details.as_mut().unwrap().delete_scope = scope,
            DetailsAction::RequestDelete => self.details.as_mut().unwrap().confirming_delete = true,
            DetailsAction::CancelDelete => self.details.as_mut().unwrap().confirming_delete = false,
            DetailsAction::Edit => {
                let scope = if event.recurrence.is_some() { edit_scope } else { RecurrenceScope::All };
                self.editor = Some(Editor::new(snapshot, self.day, self.mode, self.mount.clone(),
                    Some(event), Some(receipt.instance.clone()), scope, window, cx));
                self.details = None;
                self.reveal(cx);
                self.editor.as_ref().unwrap().focus(window, cx);
            }
            DetailsAction::Duplicate => self.commit_mutation(snapshot, CalendarMutation::Duplicate {
                occurrence: receipt.instance.clone(),
            }, window, cx),
            DetailsAction::Delete if confirming_delete => self.commit_mutation(snapshot,
                CalendarMutation::Delete { occurrence: receipt.instance.clone(), scope: delete_scope }, window, cx),
            DetailsAction::Delete => {}
        }
        cx.notify();
    }

    fn commit_mutation(&mut self, snapshot: Arc<CheckedCalendarSnapshot>, mutation: CalendarMutation,
        _window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let Some(root_entity) = self.root.upgrade() else { return; };
        let root = root_entity.read(cx);
        let Some(native) = root.native_window else { return; };
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let lease = Arc::new(AtomicBool::new(true));
        self.mutation_lease = Some(lease.clone());
        self.feedback = None;
        let worker_lease = lease.clone();
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.mutate_if_current(&snapshot, mutation, Local::now().naive_local(), || {
                worker_lease.load(Ordering::Acquire) && worker_mount.is_current()
                    && !admission.is_fenced() && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
            }).map_err(|error| error.to_string())
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            if let Some(view) = weak.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.mutation_lease.as_ref().is_some_and(|live| Arc::ptr_eq(live, &lease)) {
                        return;
                    }
                    lease.store(false, Ordering::Release);
                    view.mutation_lease = None;
                    if !mount.is_current() || !mount.matches(&view.mount) {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(_) => {
                            if let Some(editor) = view.editor.take() { editor.lease.store(false, Ordering::Release); }
                            view.details = None;
                            view.feedback = Some("Calendar updated.".into());
                            if view.current(window, cx) { view.reveal(cx); view.focus.focus(window, cx); }
                        }
                        Err(error) => {
                            if let Some(editor) = &mut view.editor { editor.error = Some(error); }
                            else { view.feedback = Some(error); }
                        }
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }

    fn select(&mut self, receipt: AgendaReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.details.is_some()
            || self.day != receipt.selected_day
            || self.mode != receipt.mode
        {
            return;
        }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        let current_snapshot = owner.snapshot();
        if !agenda_receipt_is_current(&current_snapshot, self.day, self.mode, &receipt) {
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let root = root_entity.read(cx);
        let Some(native) = root.native_window else {
            return;
        };
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        self.revoke_details();
        self.focus.focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        self.details_lease = Some(lease.clone());
        let blur = lease.clone();
        self.details_focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let active = lease.clone();
        self.details_activation_guard =
            Some(cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            }));
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let worker_snapshot = receipt.snapshot.clone();
        let worker_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.snapshot_is_current(&worker_snapshot)
                && worker_lease.load(Ordering::Acquire)
                && worker_mount.is_current()
                && !admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let valid = task.await;
            if let Some(view) = weak.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    let exact = view
                        .details_lease
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &lease));
                    if !exact {
                        return;
                    }
                    let current = view.owner.lock().ok().and_then(|slot| {
                        slot.as_ref()
                            .and_then(|result| result.as_ref().ok())
                            .map(|owner| owner.snapshot())
                    });
                    if valid
                        && lease.load(Ordering::Acquire)
                        && mount.is_current()
                        && mount.matches(&view.mount)
                        && view.day == receipt.selected_day
                        && view.mode == receipt.mode
                        && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                        && !window.has_active_prompt()
                        && current.as_ref().is_some_and(|live| {
                            agenda_receipt_is_current(live, view.day, view.mode, &receipt)
                        })
                    {
                        view.day = receipt.instance.start.date();
                        view.details = Some(Details {
                            receipt: receipt.clone(),
                            edit_scope: RecurrenceScope::All,
                            delete_scope: RecurrenceScope::This,
                            confirming_delete: false,
                        });
                        view.reveal(cx);
                        view.details_focus.focus(window, cx);
                    }
                    view.revoke_details();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
}

impl Render for CalendarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let close = self.mount.clone();
        let escape = self.mount.clone();
        let mut panel = div()
            .id("calendar-view")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if escape.is_current()
                        && escape.matches(&view.mount)
                        && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                        && (view.focus.is_focused(window)
                            || view.focus.contains_focused(window, cx))
                    {
                        view.close(window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .child(Label::new("Calendar"));
        let state = self.owner.lock().ok().and_then(|slot| slot.clone());
        if let Some(editor) = &self.editor {
            return panel.child(editor.render(self.mutation_lease.is_some(), cx));
        }
        if let (Some(details), Some(Ok(owner))) = (&self.details, &state) {
            let snapshot = owner.snapshot();
            if details_receipt_is_current(&snapshot, self.day, self.mode, &details.receipt)
                && let Some(event) = unique_event(&snapshot, &details.receipt.instance)
            {
                let close = self.mount.clone();
                let expected_receipt = details.receipt.clone();
                let owner = owner.clone();
                let mut body = div()
                    .id("calendar-details-body")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .child(Label::new(event.title.clone()))
                    .child(Label::new(format!(
                        "{} – {}",
                        details.receipt.instance.start.format("%Y-%m-%d %H:%M"),
                        details.receipt.instance.end.format("%Y-%m-%d %H:%M")
                    )))
                    .children(event.notes.as_ref().map(|notes| Label::new(notes.clone())))
                    .child(Label::new(format!("Tags: {}", event.tags.join(", "))));
                if event.recurrence.is_some() {
                    for (index, (kind, selected)) in [("Edit", details.edit_scope), ("Delete", details.delete_scope)].into_iter().enumerate() {
                        let mut row = div().id(("calendar-scope", index)).flex().flex_wrap().gap_1()
                            .child(Label::new(format!("{kind} scope")).id(("calendar-scope-label", index)));
                        for scope in [RecurrenceScope::This, RecurrenceScope::ThisAndFollowing, RecurrenceScope::All] {
                            let receipt = details.receipt.clone();
                            let action = if kind == "Edit" { DetailsAction::EditScope(scope) } else { DetailsAction::DeleteScope(scope) };
                            row = row.child(Button::new(format!("calendar-{kind}-scope-{}", scope.label()))
                                .label(format!("{}{}", if scope == selected { "✓ " } else { "" }, scope.label()))
                                .disabled(self.mutation_lease.is_some() || details.confirming_delete)
                                .on_click(cx.listener(move |view, _, window, cx| view.details_action(&receipt, action, window, cx))));
                        }
                        body = body.child(row);
                    }
                }
                if details.confirming_delete {
                    let receipt = details.receipt.clone();
                    let cancel = receipt.clone();
                    body = body.child(Label::new("Delete this calendar selection?"))
                        .child(Button::new("calendar-confirm-delete").label("Confirm delete")
                            .disabled(self.mutation_lease.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| view.details_action(&receipt, DetailsAction::Delete, window, cx))))
                        .child(Button::new("calendar-cancel-delete").label("Cancel")
                            .disabled(self.mutation_lease.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| view.details_action(&cancel, DetailsAction::CancelDelete, window, cx))));
                } else {
                    let edit = details.receipt.clone();
                    let duplicate = edit.clone();
                    let delete = edit.clone();
                    body = body.child(div().flex().gap_2()
                        .child(Button::new("calendar-edit-event").label("Edit").disabled(self.mutation_lease.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| view.details_action(&edit, DetailsAction::Edit, window, cx))))
                        .child(Button::new("calendar-duplicate-event").label("Duplicate").disabled(self.mutation_lease.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| view.details_action(&duplicate, DetailsAction::Duplicate, window, cx))))
                        .child(Button::new("calendar-delete-event").label("Delete").disabled(self.mutation_lease.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| view.details_action(&delete, DetailsAction::RequestDelete, window, cx)))));
                }
                return panel.child(
                    div()
                        .id("calendar-details")
                        .track_focus(&self.details_focus)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Button::new("calendar-details-close")
                                .label("Close details")
                            .disabled(self.mutation_lease.is_some())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let live = owner.snapshot();
                                    if view.mutation_lease.is_none() && close.is_current()
                                        && close.matches(&view.mount)
                                        && view.current(window, cx)
                                        && !window.has_active_dialog(cx)
                                        && view.details.as_ref().is_some_and(|details| {
                                            same_agenda_receipt(&details.receipt, &expected_receipt)
                                                && details_receipt_is_current(
                                                    &live,
                                                    view.day,
                                                    view.mode,
                                                    &expected_receipt,
                                                )
                                        })
                                    {
                                        view.revoke_details();
                                        view.details = None;
                                        view.reveal(cx);
                                        view.focus.focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(body),
                );
            }
        }
        let mut nav = div()
            .id("calendar-navigation")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2();
        for (id, label, offset) in [
            ("calendar-previous", "Previous day", -1_i64),
            ("calendar-today", "Today", 0),
            ("calendar-next", "Next day", 1),
        ] {
            let mount = self.mount.clone();
            let rendered_day = self.day;
            let rendered_mode = self.mode;
            nav = nav.child(Button::new(id).label(label).on_click(cx.listener(
                move |view, _, window, cx| {
                    if mount.is_current()
                        && mount.matches(&view.mount)
                        && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                        && view.details.is_none()
                        && view.day == rendered_day
                        && view.mode == rendered_mode
                    {
                        let next = if offset == 0 {
                            Some(Local::now().naive_local().date())
                        } else {
                            view.day.checked_add_signed(ChronoDuration::days(offset))
                        };
                        if let Some(day) = next.filter(|day| *day != view.day) {
                            view.revoke_details();
                            view.day = day;
                            view.details = None;
                            cx.notify();
                        }
                    }
                },
            )));
        }
        nav = nav.child(
            div()
                .id("calendar-mode-selector")
                .flex()
                .items_center()
                .gap_1()
                .child(Label::new("View").id("calendar-view-mode-label"))
                .child(
                    Select::new(&self.mode_select)
                        .id("calendar-view-mode")
                        .accessibility_label("Calendar view")
                        .w(px(88.))
                        .small(),
                ),
        );
        panel = panel
            .child(nav)
            .child(
                Label::new(format!("{}", self.day.format("%A, %B %-d, %Y")))
                    .id("calendar-selected-date"),
            )
            .child(
                Button::new("calendar-close")
                    .label("Close")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if close.is_current() && close.matches(&view.mount) {
                            view.close(window, cx);
                        }
                    })),
            );
        if let Some(error) = &self.feedback {
            panel = panel.child(Label::new(error.clone()));
        }
        let owner = match state {
            None => return panel.child(Label::new("Loading Calendar…")),
            Some(Err(error)) => {
                return panel.child(Label::new(format!("Could not load Calendar: {error}")));
            }
            Some(Ok(owner)) => owner,
        };
        let snapshot = owner.snapshot();
        if let Some(status) = &snapshot.status {
            panel = panel.child(Label::new(status.clone()));
        }
        let mount = self.mount.clone();
        let day = self.day;
        let mode = self.mode;
        let painted = snapshot.clone();
        panel = panel.child(Button::new("calendar-new-event").label("New event")
            .disabled(!snapshot.actionable)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) || !view.current(window, cx)
                    || window.has_active_dialog(cx) || window.has_active_prompt() || view.editor.is_some()
                    || view.details.is_some() || view.day != day || view.mode != mode { return; }
                let current = view.owner.lock().ok().and_then(|slot| slot.clone())
                    .and_then(Result::ok).map(|owner| owner.snapshot());
                if !painted.actionable || !current.as_ref().is_some_and(|live| Arc::ptr_eq(live, &painted)) { return; }
                view.editor = Some(Editor::new(painted.clone(), day, mode, mount.clone(), None, None,
                    RecurrenceScope::All, window, cx));
                view.feedback = None;
                view.reveal(cx);
                view.editor.as_ref().unwrap().focus(window, cx);
                cx.notify();
            })));
        let mut agenda = div()
            .id("calendar-agenda")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(220.))
            .overflow_y_scroll()
            .child(
                Label::new(match self.mode {
                    AgendaMode::Day => "Agenda",
                    AgendaMode::Week => "Week agenda",
                })
                .id("calendar-agenda-title"),
            );
        let range = agenda_range(self.day, self.mode);
        let instances = agenda_instances(&snapshot.events, self.day, self.mode);
        if instances.is_empty() {
            agenda = agenda.child(Label::new("No events").id("calendar-agenda-empty"));
        }
        for (index, instance) in instances.into_iter().enumerate() {
            let title = snapshot
                .events
                .iter()
                .rev()
                .find(|event| event.id == instance.source_event_id)
                .map(|event| event.title.as_str())
                .unwrap_or("Event");
            let time = if instance.all_day {
                "All day".to_owned()
            } else {
                format!(
                    "{} - {}",
                    instance.start.format("%H:%M"),
                    instance.end.format("%H:%M")
                )
            };
            let label = format!("{title} ({time})");
            let allowed = snapshot.actionable && unique_event(&snapshot, &instance).is_some();
            let mount = self.mount.clone();
            let Some((range_start, range_end)) = range else {
                continue;
            };
            let receipt = AgendaReceipt {
                snapshot: snapshot.clone(),
                selected_day: self.day,
                mode: self.mode,
                range_start,
                range_end,
                instance,
            };
            agenda = agenda.child(
                Button::new(SharedString::from(format!(
                    "calendar-occurrence-{}-{}-{}-{index}",
                    snapshot.revision,
                    self.day.format("%Y%m%d"),
                    self.mode.id(),
                )))
                .label(label)
                .disabled(!allowed)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.select(receipt.clone(), window, cx);
                    }
                })),
            );
        }
        panel = panel.child(agenda);
        panel
    }
}

impl RootWindow {
    pub(super) fn prepare_studio_calendar(
        &mut self,
        receipt: date_time_studio::ScheduleReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !receipt.current(self, window, cx) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            return;
        }
        if self.calendar_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.editor.is_some() || view.details.is_some() || view.busy
                || view.pending_open.is_some() || view.mutation_lease.is_some()
        }) {
            receipt.report_error(self, cx, "Close the open Calendar editor or details before preparing an entry.".into());
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        let owner = self.calendar_owner.lock().ok().and_then(|slot| slot.clone());
        let Some(Ok(owner)) = owner else {
            receipt.report_error(self, cx, "Calendar is unavailable or still loading.".into());
            return;
        };
        let snapshot = owner.snapshot();
        if !snapshot.actionable {
            receipt.report_error(self, cx, "Calendar is unavailable for editing.".into());
            return;
        }
        let local = receipt.local();
        let now = Local::now().naive_local();
        let view = if let Some(view) = &self.calendar_view {
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let owner = self.calendar_owner.clone();
            let view = cx.new(|cx| CalendarView::new(root, owner, now, window, cx));
            self.calendar_view = Some(view.clone());
            view
        };
        view.update(cx, |view, cx| {
            if !view.open || !view.mount.is_current() {
                view.revoke_open();
                let mount = view.mount_owner.attach();
                view.mount = mount.clone();
                let (selector, subscription) = CalendarView::mode_selector(&mount, view.mode, window, cx);
                view.mode_select = selector;
                view._mode_subscription = subscription;
                view.open = true;
            }
            view.day = local.date();
            view.editor = Some(Editor::new_at(snapshot, view.day, view.mode, view.mount.clone(),
                None, None, RecurrenceScope::All, Some(local), window, cx));
            view.feedback = None;
            view.editor.as_ref().unwrap().focus(window, cx);
            cx.notify();
        });
        let index = self.todo_scroll_item(window.window_handle().window_id(), cx);
        self.root_scroll.scroll_to_top_of_item(index);
        cx.notify();
    }
    pub(super) fn start_calendar_wake(&mut self, cx: &mut Context<Self>) {
        let wake = self.calendar_wake.clone();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                let view = root
                    .update(cx, |root, cx| {
                        let source = root.calendar_owner.lock().ok().and_then(|slot| {
                            slot.as_ref()
                                .and_then(|result| result.as_ref().ok())
                                .map(|owner| (owner.clone(), owner.snapshot()))
                        });
                        root.calendar_results.observe_source(source);
                        if root.dashboard_body_owned(cx) {
                            cx.notify();
                        }
                        if root.calendar_results.invalidate_source() {
                            let query = root.query.read(cx).value().to_string();
                            let layout = root
                                .search_catalog
                                .resolve_result_layout(&query, root.enabled_plugins.as_ref());
                            root.launcher_results.replace(
                                query.clone(),
                                Vec::new(),
                                layout,
                                root.search_catalog.page_jump,
                            );
                            root.reconcile_note_remove_results(&query);
                            root.fresh_search_enter = None;
                            root.launcher_results_scroll = Default::default();
                        }
                        let query = root.query.read(cx).value().to_string();
                        let relevant = omni_search::is_omni_query(&query)
                            && root
                                .enabled_plugins
                                .as_ref()
                                .is_none_or(|enabled| enabled.contains("omni_search"))
                            && multi_launcher::settings::provider_search_capability_enabled(
                                root.enabled_capabilities.as_ref(),
                                "omni_search",
                            )
                            && root
                                .search_catalog
                                .providers
                                .omni
                                .settings()
                                .include_calendar;
                        if relevant
                            && root.calendar_results.source_dirty()
                            && !root.calendar_results.is_pending()
                            && !root.external_launch.defer_notes_wake_for_omni()
                        {
                            root.refresh_launcher_results_with_viewport(query, false, cx);
                        } else if !relevant {
                            root.calendar_results.acknowledge_source();
                        }
                        root.calendar_view
                            .as_ref()
                            .map(|view| (view.clone(), view.read(cx).host))
                    })
                    .ok()
                    .flatten();
                if let Some((view, host)) = view {
                    let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                        if let Some(details) = &view.details {
                            let current = view.owner.lock().ok().and_then(|slot| {
                                slot.as_ref()
                                    .and_then(|result| result.as_ref().ok())
                                    .map(|owner| owner.snapshot())
                            });
                            if current.as_ref().is_none_or(|snapshot| {
                                !details_receipt_is_current(
                                    snapshot,
                                    view.day,
                                    view.mode,
                                    &details.receipt,
                                )
                            }) {
                                let focused = view.details_focus.is_focused(window)
                                    || view.details_focus.contains_focused(window, cx);
                                view.revoke_details();
                                view.details = None;
                                if focused
                                    && view.current(window, cx)
                                    && !window.has_active_dialog(cx)
                                {
                                    view.reveal(cx);
                                    view.focus.focus(window, cx);
                                }
                            }
                        }
                        view.try_open(window, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
    pub(super) fn open_calendar_view(
        &mut self,
        query: String,
        action: Action,
        origin: LauncherResultOrigin,
        source: Option<(
            Arc<CheckedCalendarSnapshot>,
            Arc<AtomicU64>,
            u64,
            Arc<AtomicBool>,
        )>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mount_calendar_view(query, OpenRoute::Search { action, origin }, source, window, cx);
    }

    pub(super) fn open_dashboard_calendar(
        &mut self,
        origin: dashboard::CalendarOpenOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if origin.current(self, cx) {
            let query = self.query.read(cx).value().to_string();
            self.mount_calendar_view(query, OpenRoute::Dashboard(origin), None, window, cx);
        }
    }

    pub(super) fn open_pinned_calendar(
        &mut self,
        origin: dashboard::PinnedResultOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if origin.calendar_source_current() && origin.current(self, window, cx) {
            let query = self.query.read(cx).value().to_string();
            self.mount_calendar_view(query, OpenRoute::Pinned(origin), None, window, cx);
        }
    }

    fn mount_calendar_view(
        &mut self,
        query: String,
        route: OpenRoute,
        source: Option<(Arc<CheckedCalendarSnapshot>, Arc<AtomicU64>, u64, Arc<AtomicBool>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            return;
        }
        if let Some(view) = &self.calendar_view
            && preserve_calendar_presentation(view.read(cx).open, view.read(cx).editor.is_some(), view.read(cx).mutation_lease.is_some())
        {
            let (id, focus) = {
                let view = view.read(cx);
                let focus = view.editor.as_ref().map(|editor| editor.focus_handle(cx))
                    .unwrap_or_else(|| view.details_focus.clone());
                (view.host.window_id(), focus)
            };
            let index = self.todo_scroll_item(id, cx);
            self.root_scroll.scroll_to_top_of_item(index);
            focus.focus(window, cx);
            return;
        }
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
        {
            return;
        }
        let now = Local::now().naive_local();
        let receipt = OpenReceipt {
            query,
            route,
            source,
            now,
            native,
            revision,
            lease: Arc::new(AtomicBool::new(true)),
        };
        let view = if let Some(view) = &self.calendar_view {
            view.update(cx, |view, cx| {
                view.revoke_open();
                view.revoke_details();
                let mount = view.mount_owner.attach();
                view.mount = mount.clone();
                let (mode_select, mode_subscription) =
                    CalendarView::mode_selector(&mount, view.mode, window, cx);
                view.mode_select = mode_select;
                view._mode_subscription = mode_subscription;
                view.open = true;
                view.day = now.date();
                view.details = None;
                view.feedback = None;
                cx.notify();
            });
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let owner = self.calendar_owner.clone();
            let view = cx.new(|cx| CalendarView::new(root, owner, now, window, cx));
            self.calendar_view = Some(view.clone());
            view
        };
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        view.update(cx, |view, cx| view.arm_open(receipt, window, cx));
        let id = window.window_handle().window_id();
        let index = self.todo_scroll_item(id, cx);
        self.root_scroll.scroll_to_top_of_item(index);
        let weak = view.downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| view.try_open(window, cx));
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgendaMode, AgendaReceipt, agenda_instances, agenda_range, agenda_receipt_is_current,
        current_provider, details_receipt_is_current, open_stamp_current, same_occurrence,
        unique_event, preserve_calendar_presentation,
    };
    use chrono::{Duration as ChronoDuration, NaiveDate, NaiveDateTime, NaiveTime, Weekday};
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::calendar::{
        CalendarEvent, RecurrenceEnd, RecurrenceFrequency, RecurrenceRule,
    };
    use std::collections::HashSet;
    use std::sync::Arc;

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn time(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        date(day).and_hms_opt(hour, minute, 0).unwrap()
    }

    fn event(
        id: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
        all_day: bool,
        recurrence: Option<RecurrenceRule>,
    ) -> CalendarEvent {
        CalendarEvent {
            id: id.to_owned(),
            title: id.to_owned(),
            start,
            end: Some(end),
            duration_minutes: None,
            all_day,
            notes: None,
            recurrence,
            reminders: Vec::new(),
            tags: Vec::new(),
            category: None,
            created_at: start,
            updated_at: None,
            entity_refs: Vec::new(),
        }
    }

    #[test]
    fn reopening_preserves_editor_and_inflight_mutation() {
        assert!(preserve_calendar_presentation(true, true, false));
        assert!(preserve_calendar_presentation(true, false, true));
        assert!(!preserve_calendar_presentation(true, false, false));
        assert!(!preserve_calendar_presentation(false, true, true));
    }

    #[test]
    fn delayed_open_requires_original_revision_and_unrevoked_lease() {
        let lease = std::sync::atomic::AtomicBool::new(true);
        assert!(open_stamp_current(&lease, 7, 7));
        assert!(!open_stamp_current(&lease, 7, 8));
        lease.store(false, std::sync::atomic::Ordering::Release);
        assert!(!open_stamp_current(&lease, 7, 7));
    }

    #[test]
    fn bare_calendar_route_requires_exact_stock_action_and_search_capability() {
        let action = multi_launcher::plugins::calendar::CalendarPlugin
            .search("cal")
            .pop()
            .unwrap();
        assert!(current_provider("CaL", &action, None, None));
        assert!(!current_provider("cal upcoming", &action, None, None));
        assert!(!current_provider(
            "cal",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let mut changed = action.clone();
        changed.label.push('!');
        assert!(!current_provider("cal", &changed, None, None));
    }

    #[test]
    fn week_agenda_uses_seven_local_days_from_selected_date() {
        let selected = date(13);
        let weekly = RecurrenceRule {
            frequency: RecurrenceFrequency::Weekly,
            interval: 1,
            weekly_days: vec![Weekday::Wed],
            nth_weekday: None,
            end: RecurrenceEnd::Never,
            custom_unit: None,
        };
        let events = vec![
            event("selected-day", time(13, 9, 0), time(13, 9, 30), false, None),
            event("all-day", time(15, 0, 0), time(16, 0, 0), true, None),
            event(
                "weekly",
                time(2, 11, 0),
                time(2, 11, 20),
                false,
                Some(weekly),
            ),
            event("day-seven", time(19, 14, 0), time(19, 14, 30), false, None),
            event("boundary", time(20, 9, 0), time(20, 9, 30), false, None),
        ];

        let (start, end) = agenda_range(selected, AgendaMode::Week).unwrap();
        assert_eq!(start.date(), selected);
        assert_eq!(start.time(), NaiveTime::from_hms_opt(0, 0, 0).unwrap());
        assert_eq!(end.date(), date(20));

        let week = agenda_instances(&events, selected, AgendaMode::Week);
        let ids = week
            .iter()
            .map(|instance| instance.source_event_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["selected-day", "all-day", "weekly", "day-seven"]);
        assert!(
            week.iter()
                .any(|instance| { instance.source_event_id == "all-day" && instance.all_day })
        );
        assert!(week.iter().any(|instance| {
            instance.source_event_id == "weekly" && instance.start == time(16, 11, 0)
        }));
        assert!(week.iter().any(|instance| {
            instance.source_event_id == "day-seven" && instance.start == time(19, 14, 0)
        }));
        assert!(
            !week
                .iter()
                .any(|instance| instance.source_event_id == "boundary")
        );

        let day = agenda_instances(&events, selected, AgendaMode::Day);
        assert_eq!(
            day.iter()
                .map(|instance| instance.source_event_id.as_str())
                .collect::<Vec<_>>(),
            ["selected-day"]
        );
    }

    #[test]
    fn details_require_exact_occurrence_snapshot_mode_and_date() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        )
        .unwrap();
        std::fs::create_dir(temp.path().join("calendar")).unwrap();
        let path = temp.path().join("calendar/events.json");
        std::fs::write(&path, br#"[{"id":"a","title":"Meeting","start":"2026-09-06T09:30:00","created_at":"2026-09-01T00:00:00","recurrence":{"frequency":"Daily","end":{"AfterCount":{"count":3}}}}]"#).unwrap();
        let owner =
            multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {}))
                .unwrap();
        let snapshot = owner.snapshot();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 6).unwrap();
        let instances = agenda_instances(&snapshot.events, day, AgendaMode::Week);
        assert_eq!(instances.len(), 3);
        assert!(same_occurrence(&instances[1], &instances[1].clone()));
        assert_eq!(instances[1].start.date(), day.succ_opt().unwrap());
        assert_eq!(
            unique_event(&snapshot, &instances[1]).unwrap().title,
            "Meeting"
        );
        let (range_start, range_end) = agenda_range(day, AgendaMode::Week).unwrap();
        let receipt = AgendaReceipt {
            snapshot: snapshot.clone(),
            selected_day: day,
            mode: AgendaMode::Week,
            range_start,
            range_end,
            instance: instances[1].clone(),
        };
        assert!(agenda_receipt_is_current(
            &snapshot,
            day,
            AgendaMode::Week,
            &receipt
        ));
        assert!(!agenda_receipt_is_current(
            &snapshot,
            day.succ_opt().unwrap(),
            AgendaMode::Week,
            &receipt
        ));
        assert!(!agenda_receipt_is_current(
            &snapshot,
            day,
            AgendaMode::Day,
            &receipt
        ));
        let occurrence_day = receipt.instance.start.date();
        assert!(details_receipt_is_current(
            &snapshot,
            occurrence_day,
            AgendaMode::Week,
            &receipt
        ));
        assert!(!details_receipt_is_current(
            &snapshot,
            day,
            AgendaMode::Week,
            &receipt
        ));
        assert!(!details_receipt_is_current(
            &snapshot,
            occurrence_day.succ_opt().unwrap(),
            AgendaMode::Week,
            &receipt
        ));
        assert!(!details_receipt_is_current(
            &snapshot,
            occurrence_day,
            AgendaMode::Day,
            &receipt
        ));
        let mut changed_datetime = receipt.clone();
        changed_datetime.instance.start += ChronoDuration::minutes(1);
        assert!(!agenda_receipt_is_current(
            &snapshot,
            day,
            AgendaMode::Week,
            &changed_datetime
        ));
        assert!(owner.snapshot_is_current(&snapshot));
        std::fs::write(&path, b"[]").unwrap();
        owner.refresh().unwrap();
        let changed_snapshot = owner.snapshot();
        assert!(!owner.snapshot_is_current(&snapshot));
        assert!(!agenda_receipt_is_current(
            &changed_snapshot,
            day,
            AgendaMode::Week,
            &receipt
        ));
        owner.shutdown();
    }
}
