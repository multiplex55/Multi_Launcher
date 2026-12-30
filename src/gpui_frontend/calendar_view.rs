//! Retained Calendar Day/Week agenda and event editing.
#[path = "calendar_event_editor.rs"]
mod editor;
#[path = "calendar_child.rs"]
pub(super) mod child;
mod month;
mod inbox;
mod jump;
#[path = "calendar_child_jump.rs"]
mod child_jump;
use super::*;
use editor::{Editor, EditorAction};
use chrono::{Duration as ChronoDuration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::calendar::{
    CalendarEvent, CalendarMutation, CheckedCalendarOwner, CheckedCalendarSnapshot, EventInstance,
    RecurrenceScope, expand_instances,
};
use super::utility_host::HostedUtility;
use super::utility_mount::MountReceipt;
use floating_workspace::{MountIdentity, PointerKind};

pub(super) const KEY: floating_workspace::FloatingWindowKey = floating_workspace::FloatingWindowKey::Calendar;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 440., height: 350. };
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize { width: 2400., height: 1600. };
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 800., height: 650. };

#[derive(Default)]
pub(super) struct Host {
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}

impl Host {
    pub(super) fn blocks_close(&self) -> bool {
        self.retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
    }
}

type OwnerSlot = Arc<Mutex<Option<Result<Arc<CheckedCalendarOwner>, String>>>>;

#[derive(Clone)]
pub(super) struct OpenAuthority {
    slot: OwnerSlot,
    owner: Arc<CheckedCalendarOwner>,
    snapshot: Arc<CheckedCalendarSnapshot>,
}

impl OpenAuthority {
    pub(super) fn capture(root: &RootWindow) -> Option<Self> {
        let slot = root.calendar_owner.clone();
        let owner = slot.try_lock().ok()?.as_ref()?.as_ref().ok()?.clone();
        let snapshot = owner.snapshot();
        let authority = Self { slot, owner, snapshot };
        authority.current().then_some(authority)
    }

    pub(super) fn source(&self) -> (Arc<CheckedCalendarOwner>, Arc<CheckedCalendarSnapshot>) {
        (self.owner.clone(), self.snapshot.clone())
    }

    pub(super) fn current(&self) -> bool {
        // The checked write holds the owner operation gate. Shutdown can hold
        // the slot while waiting for that gate, so contention revokes admission.
        self.snapshot.actionable && self.slot.try_lock().ok().and_then(|slot| {
            slot.as_ref().and_then(|owner| owner.as_ref().ok()).cloned()
        }).is_some_and(|owner| Arc::ptr_eq(&owner, &self.owner)
            && Arc::ptr_eq(&owner.snapshot(), &self.snapshot))
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slot, &other.slot) && Arc::ptr_eq(&self.owner, &other.owner)
            && Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }

    pub(super) fn matches(&self, owner: &Arc<CheckedCalendarOwner>, snapshot: &Arc<CheckedCalendarSnapshot>) -> bool {
        Arc::ptr_eq(&self.owner, owner) && Arc::ptr_eq(&self.snapshot, snapshot) && self.current()
    }
}

fn open_stamp_current(lease: &AtomicBool, issued: u64, current: u64) -> bool {
    lease.load(Ordering::Acquire) && issued == current
}

fn calendar_open_terminal_current(
    owns_worker: bool, same_mount: bool, lease_current: bool, native_current: bool,
    view_current: bool, gesture_current: bool,
) -> bool {
    owns_worker && same_mount && lease_current && native_current && view_current && gesture_current
}

fn preserve_calendar_presentation(open: bool, editing: bool, mutation_pending: bool) -> bool {
    open && (editing || mutation_pending)
}

fn reminder_refresh_due(actionable: bool, revision: u64, sent: Option<u64>) -> bool {
    // Revision one is the initial load. The Inbox worker reads that on startup.
    // Multiple watcher notifications may refer to the same published revision.
    actionable && revision > 1 && sent != Some(revision)
}

fn calendar_transfer_allowed(open: bool, mounted: bool, rehosting: bool, busy: bool,
    editor: bool, details: bool, prefill: bool, mutation: bool) -> bool {
    open && mounted && !rehosting && !busy && !editor && !details && !prefill && !mutation
}

fn calendar_membership_view_busy(open: bool, rehosting: bool, busy: bool,
    editor: bool, details: bool, pending_open: bool, mutation: bool) -> bool {
    open || rehosting || busy || editor || details || pending_open || mutation
}

fn editor_action_allowed(composing: bool, confirming: bool, action: EditorAction) -> bool {
    !composing && if confirming { matches!(action, EditorAction::Keep | EditorAction::Discard) }
        else { !matches!(action, EditorAction::Keep | EditorAction::Discard) }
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

fn requested_view_toast(action: &Action) -> Option<String> {
    use multi_launcher::commands::CalendarCommand;
    match parse_action(action) {
        Ok(Command::Calendar(CalendarCommand::Open { view })) if view != "default" =>
            Some(format!("Opened calendar ({view} view)")),
        _ => None,
    }
}

fn bare_open_row_current(
    results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    query.trim().eq_ignore_ascii_case("cal") && row.action.action == "calendar:open"
        && row.action.args.is_none()
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "calendar")
        && results.resolve_result(generation, 0, query).as_ref() == Some(row)
        && current_provider(query, &row.action, enabled, caps)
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

fn saved_editor_receipt(
    snapshot: Arc<CheckedCalendarSnapshot>,
    id: &str,
    saved_at: NaiveDateTime,
    day: NaiveDate,
    mode: AgendaMode,
) -> Option<AgendaReceipt> {
    if !snapshot.actionable { return None; }
    let mut matching = snapshot.events.iter().filter(|event| event.id == id);
    let source = matching.next()?;
    if matching.next().is_some() || source.updated_at != Some(saved_at) { return None; }
    // A series edit may have started on a later occurrence. Prefer that day
    // over the series origin, unless the edit moved it to another date.
    let occurrence_on = |date| agenda_instances(&snapshot.events, date, mode).into_iter()
        .filter(move |instance| instance.source_event_id == id && instance.start.date() == date);
    let mut candidates = occurrence_on(day).peekable();
    if candidates.peek().is_none() && source.start.date() != day {
        candidates = occurrence_on(source.start.date()).peekable();
    }
    let instance = candidates.next()?;
    if candidates.next().is_some() { return None; }
    let selected_day = instance.start.date();
    let (range_start, range_end) = agenda_range(selected_day, mode)?;
    Some(AgendaReceipt { snapshot, selected_day, mode, range_start, range_end, instance })
}

// Duplicate leaves the selected occurrence unchanged. Snooze changes it and
// retires Details when the original occurrence is no longer current.
fn rebound_duplicate_receipt(
    previous: &AgendaReceipt,
    snapshot: Arc<CheckedCalendarSnapshot>,
    result_id: &str,
    saved_at: NaiveDateTime,
) -> Option<AgendaReceipt> {
    if snapshot.revision != previous.snapshot.revision.wrapping_add(1).max(1)
        || Arc::ptr_eq(&previous.snapshot, &snapshot)
        || !painted_receipt_is_current(&previous.snapshot, previous)
        || !snapshot.actionable
    { return None; }
    let before = unique_event(&previous.snapshot, &previous.instance)?;
    let after = unique_event(&snapshot, &previous.instance)?;
    if result_id == before.id.as_str() || after != before { return None; }
    let mut duplicates = snapshot.events.iter().filter(|event| event.id == result_id);
    let duplicate = duplicates.next()?;
    if duplicates.next().is_some() || duplicate.created_at != saved_at
        || duplicate.start != previous.instance.start { return None; }
    let selected_day = previous.instance.start.date();
    let (range_start, range_end) = agenda_range(selected_day, previous.mode)?;
    let mut candidates = agenda_instances(&snapshot.events, selected_day, previous.mode)
        .into_iter().filter(|instance| same_occurrence(instance, &previous.instance));
    let instance = candidates.next()?;
    if candidates.next().is_some() { return None; }
    let receipt = AgendaReceipt { snapshot, selected_day, mode: previous.mode, range_start, range_end, instance };
    details_receipt_is_current(&receipt.snapshot, selected_day, receipt.mode, &receipt).then_some(receipt)
}

enum MutationPresentation {
    Editor(Option<AgendaReceipt>),
    Details { previous: AgendaReceipt, rebound: Option<AgendaReceipt> },
    Close,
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

fn retire_stale_details(
    mutation_pending: bool,
    snapshot: Option<&Arc<CheckedCalendarSnapshot>>,
    day: NaiveDate,
    mode: AgendaMode,
    receipt: &AgendaReceipt,
) -> bool {
    !mutation_pending && snapshot.is_none_or(|live| !details_receipt_is_current(live, day, mode, receipt))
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

fn details_close_blocked(lease: &AtomicBool, confirming_delete: bool, composing: bool) -> bool {
    lease.load(Ordering::Acquire) && (confirming_delete || composing)
}

fn rebind_details_lease(lease: &mut Arc<AtomicBool>) {
    let live = lease.swap(false, Ordering::AcqRel);
    *lease = Arc::new(AtomicBool::new(live));
}

fn same_child_close_lease(current: Option<&Arc<AtomicBool>>, expected: Option<&Arc<AtomicBool>>) -> bool {
    match (current, expected) {
        (Some(current), Some(expected)) => Arc::ptr_eq(current, expected),
        (None, None) => true,
        _ => false,
    }
}

struct Details {
    receipt: AgendaReceipt,
    snooze_minutes: Entity<InputState>,
    error: Option<String>,
    edit_scope: RecurrenceScope,
    delete_scope: RecurrenceScope,
    confirming_delete: bool,
    lease: Arc<AtomicBool>,
}
#[derive(Clone, Copy)]
enum DetailsAction {
    Snooze,
    EditScope(RecurrenceScope),
    DeleteScope(RecurrenceScope),
    Edit,
    Duplicate,
    RequestDelete,
    CancelDelete,
    Delete,
}

fn snooze_mutation(instance: &EventInstance, text: &str) -> Result<CalendarMutation, &'static str> {
    let minutes = text.trim().parse::<i64>().ok()
        .filter(|value| (1..=1440).contains(value))
        .ok_or("Enter a whole number of minutes from 1 to 1440.")?;
    Ok(CalendarMutation::Snooze { occurrence: instance.clone(), minutes })
}

fn details_time(instance: &EventInstance) -> String {
    if instance.all_day {
        format!("{} (all day)", instance.start.format("%Y-%m-%d"))
    } else {
        format!("{} – {}", instance.start.format("%Y-%m-%d %H:%M"), instance.end.format("%Y-%m-%d %H:%M"))
    }
}
#[derive(Clone)]
enum OpenRoute {
    Inbox(inbox::Request),
    Search { action: Action, origin: LauncherResultOrigin, generation: u64 },
    Gesture(Arc<super::gesture_query::GestureOmniReceipt>),
    GestureDirect(Arc<super::gesture_query::GestureCalendarOpenReceipt>),
    Dashboard(dashboard::CalendarOpenOrigin),
    Pinned(dashboard::PinnedResultOrigin),
}
impl OpenRoute {
    fn is_gesture(&self) -> bool { matches!(self, Self::Gesture(_) | Self::GestureDirect(_)) }

    fn direct(&self) -> Option<Arc<super::gesture_query::GestureCalendarOpenReceipt>> {
        match self { Self::GestureDirect(source) => Some(source.clone()), _ => None }
    }

    fn current_without_host(&self, query: &str, root: &RootWindow, cx: &App) -> bool {
        if root.restart_admission.is_fenced() || root.query.read(cx).value().as_str() != query { return false; }
        match self {
            Self::Gesture(receipt) => receipt.root_current(root, cx),
            Self::GestureDirect(receipt) => receipt.root_current(root, cx),
            Self::Inbox(request) => request.current(root, cx),
            Self::Dashboard(origin) => origin.current(root, cx),
            Self::Pinned(origin) => origin.calendar_detached_current(root),
            Self::Search { action, origin, generation } => root.launcher_results.query == query
                && (*generation == root.launcher_results.generation || matches!(origin, LauncherResultOrigin::Omni(_)))
                && root.launcher_results.actions.iter().any(|r| &r.action == action && &r.origin == origin)
                && match origin {
                    LauncherResultOrigin::Provider(name) if name == "calendar" =>
                        root.calendar_direct_current(query, action),
                    LauncherResultOrigin::Omni(multi_launcher::plugins::omni_search::OmniSource::Calendar) =>
                        root.omni_search_enabled()
                        && root.search_catalog.providers.omni.settings().include_calendar
                        && root.search_catalog.providers.omni.projection(query).and_then(|p| p.calendar_for(action)).is_some(),
                    _ => false,
                },
        }
    }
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
    jump: jump::ParentJump,
    child_jump: child_jump::Jump,
    pub open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    owner: OwnerSlot,
    mount_owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    restore_popout: bool,
    rendering_child: bool,
    rendering_inline_parent: bool,
    render_child_mount: Option<utility_mount::MountReceipt>,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    gesture_restore: Option<Arc<super::gesture_query::GestureCalendarOpenReceipt>>,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    details_focus: FocusHandle,
    child_panel_focus: FocusHandle,
    day: NaiveDate,
    month: month::Picker,
    mode: AgendaMode,
    mode_select: Entity<SelectState<Vec<AgendaModeChoice>>>,
    mode_trigger: FocusHandle,
    _mode_subscription: Subscription,
    details: Option<Details>,
    editor: Option<Editor>,
    mutation_lease: Option<Arc<AtomicBool>>,
    pending_open: Option<OpenReceipt>,
    opening_worker: Option<Arc<AtomicBool>>,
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
    fn child_close_lease(&self) -> Option<&Arc<AtomicBool>> {
        self.editor.as_ref().map(|editor| &editor.lease)
            .or_else(|| self.details.as_ref().map(|details| &details.lease))
    }

    fn child_close_lease_current(&self, expected: Option<&Arc<AtomicBool>>) -> bool {
        same_child_close_lease(self.child_close_lease(), expected)
    }

    fn child_current(&self, kind: child::Kind, window: &Window, cx: &App) -> bool {
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.calendar_child_host.view.as_ref().is_some_and(|child| child.read(cx).current(root, window, cx, kind))
        })
    }
    fn child_transfer_ready(&self, cx: &App, kind: child::Kind) -> bool {
        let actual = if self.editor.is_some() { Some(child::Kind::Editor) }
            else if self.details.as_ref().is_some_and(|d| d.lease.load(Ordering::Acquire)) {
                Some(child::Kind::Details)
            } else { None };
        child::transfer_allowed(kind, actual, self.busy, self.pending_open.is_some(), self.mutation_lease.is_some(),
            self.editor.as_ref().is_some_and(|e| e.composing(cx))
                || self.details.as_ref().is_some_and(|d| d.snooze_minutes.read(cx).has_active_composition()),
            self.editor.as_ref().is_some_and(|e| e.confirming_discard)
                || self.details.as_ref().is_some_and(|d| d.confirming_delete))
    }
    fn child_close_blocked(&self) -> bool {
        self.busy || self.pending_open.is_some() || self.mutation_lease.is_some()
    }
    fn child_can_open(&self, kind: child::Kind, transition: bool, cx: &App) -> bool {
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            !root.restart_admission.is_fenced() && root.calendar_child_host.can_admit(cx, kind, transition)
        })
    }
    fn rebind_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor { editor.rebind(window, cx); }
        if let Some(details) = &mut self.details {
            let minutes = details.snooze_minutes.read(cx).value().to_string();
            details.snooze_minutes = cx.new(|cx| InputState::new(window, cx).default_value(minutes));
            rebind_details_lease(&mut details.lease);
        }
        self.details_focus = cx.focus_handle();
        self.child_panel_focus = cx.focus_handle();
        cx.notify();
    }
    fn open_child(&mut self, kind: child::Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.jump.invalidate();
        let Some(root) = self.root.upgrade() else { return; };
        let parent = cx.entity().downgrade();
        let _ = root.update(cx, |root, cx| root.open_calendar_child(parent, kind, window, cx));
        cx.notify();
    }
    fn child_mount_current(&self, mount: &utility_mount::MountReceipt, cx: &App) -> bool {
        mount.is_current() && self.root.upgrade().is_some_and(|root| root.read(cx).calendar_child_host.view.as_ref()
            .is_some_and(|child| mount.matches(&child.read(cx).receipt_for_parent())))
    }
    fn request_child_rehost(&self, mount: utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.child_mount_current(&mount, cx) { return; }
        if let Some(root) = self.root.upgrade()
            && let Some(child) = root.read(cx).calendar_child_host.view.clone() {
            let child = child.downgrade();
            window.defer(cx, move |window, app| {
                let _ = child.update(app, |child, cx| {
                    if mount.is_current() { child.request_rehost(window, cx); }
                });
            });
        }
    }
    fn close_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.child_close_blocked() { return; }
        let kind = if self.editor.is_some() { child::Kind::Editor } else { child::Kind::Details };
        if !self.child_current(kind, window, cx) || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        if self.editor.as_ref().is_some_and(|e| e.composing(cx) || e.confirming_discard)
            || self.details.as_ref().is_some_and(|d| details_close_blocked(&d.lease, d.confirming_delete,
                d.snooze_minutes.read(cx).has_active_composition())) { return; }
        if let Some(editor) = &mut self.editor && editor.dirty(cx) {
            editor.confirm_discard(window, cx); cx.notify(); return;
        }
        self.finish_child(window, cx);
    }
    fn finish_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() { editor.lease.store(false, Ordering::Release); }
        if let Some(details) = self.details.take() { details.lease.store(false, Ordering::Release); }
        let child_popup = self.root.upgrade().is_some_and(|root| root.read(cx).calendar_child_host.popup.as_ref()
            .is_some_and(|p| p.window.window_id() == window.window_handle().window_id()));
        let source_host = window.window_handle();
        let source_native = checked_native_window(window).ok().flatten();
        let target_host = self.host;
        let target_native = self.native;
        let parent_mount = self.mount.clone();
        let visibility = self.root.upgrade().map(|root| root.read(cx).root_visibility.clone());
        let _ = self.root.update(cx, |root, cx| root.retire_calendar_child(cx));
        if target_host.window_id() == source_host.window_id() { self.focus.focus(window, cx); }
        else if let (Some(source), Some(target), Some(visibility)) = (source_native, target_native, visibility) {
            let revision = visibility.request_revision.load(Ordering::Acquire);
            cx.spawn(async move |weak, cx| {
                let guard = AtomicU64::new(1);
                let activated = parent_mount.is_current() && current_foreground_identity() == Some(source.identity)
                    && activate_for_secondary_window_if(&guard, 1, target, Some(source.identity), &||
                        parent_mount.is_current() && visibility.request_revision.load(Ordering::Acquire) == revision
                            && native_window_is_valid(target) && native_window_is_valid(source));
                if activated {
                    for _ in 0..100 {
                        if current_foreground_identity() == Some(target.identity) { break; }
                        if !parent_mount.is_current() || visibility.request_revision.load(Ordering::Acquire) != revision { break; }
                        cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
                    }
                }
                if let Some(parent) = weak.upgrade() {
                    if activated && parent_mount.is_current() && current_foreground_identity() == Some(target.identity)
                        && visibility.request_revision.load(Ordering::Acquire) == revision {
                        let _ = update_kit_window_content(target_host, &parent, cx, |view, window, cx| {
                            if view.current(window, cx) { view.focus.focus(window, cx); }
                        });
                    }
                    if child_popup && native_window_is_valid(source) {
                        let _ = update_kit_window_content(source_host, &parent, cx, |_, window, _| window.remove_window());
                    }
                }
            }).detach();
        } else if child_popup { window.remove_window(); }
        cx.notify();
    }
    fn render_child_panel(&mut self, window: &mut Window, cx: &mut Context<Self>, mount: utility_mount::MountReceipt) -> AnyElement {
        self.rendering_child = true;
        self.render_child_mount = Some(mount);
        let panel = self.render(window, cx).into_any_element();
        self.rendering_child = false;
        self.render_child_mount = None;
        panel
    }
    fn child_owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.child_panel_focus.is_focused(window) || self.child_panel_focus.contains_focused(window, cx)
            || self.editor.as_ref().is_some_and(|e| {
            let focus = e.focus_handle(cx);
            focus.is_focused(window) || focus.contains_focused(window, cx)
        }) || self.details_focus.is_focused(window) || self.details_focus.contains_focused(window, cx)
    }
    fn focus_child_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.child_owns_focus(window, cx) { return; }
        if let Some(editor) = &self.editor { editor.focus(window, cx); }
        else if self.details.is_some() { self.details_focus.focus(window, cx); }
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout
    }
    pub(super) fn receipt(&self) -> MountReceipt { self.mount.clone() }
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) { self.focus_presentation(window, cx); }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
            || self.details_focus.is_focused(window) || self.details_focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn blocks_root_close(&self) -> bool {
        self.close_blocked() || (self.open && (self.editor.is_some() || self.details.is_some()))
    }
    fn preserve_presentation(&self) -> bool {
        preserve_calendar_presentation(self.open, self.editor.is_some() || self.details.is_some(),
            self.busy || self.pending_open.is_some() || self.mutation_lease.is_some())
    }
    fn focus_presentation(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owns_focus(window, cx) { return; }
        if let Some(editor) = &self.editor { editor.focus(window, cx); }
        else if self.details.is_some() { self.details_focus.focus(window, cx); }
        else { self.focus.focus(window, cx); }
    }
    fn callback_current(&self, mount: MountIdentity, window: &Window, cx: &App) -> bool {
        self.mount_identity() == mount && self.current(window, cx)
    }
    fn prepare_editor(&mut self, snapshot: Arc<CheckedCalendarSnapshot>, local: NaiveDateTime,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.transfer_ready() || !self.child_can_open(child::Kind::Editor, false, cx)
            || !self.current(window, cx) || window.has_active_dialog(cx)
            || window.has_active_prompt() || !snapshot.actionable
            || !self.owner.lock().ok().and_then(|slot| slot.clone()).and_then(Result::ok)
                .is_some_and(|owner| Arc::ptr_eq(&snapshot, &owner.snapshot())) { return; }
        self.month.selected_event = None;
        self.day = local.date();
        self.editor = Some(Editor::new_at(snapshot, self.day, self.mode, self.mount.clone(),
            None, None, RecurrenceScope::All, Some(local), window, cx));
        self.feedback = None;
        self.open_child(child::Kind::Editor, window, cx);
        self.editor.as_ref().unwrap().focus(window, cx);
        cx.notify();
    }
    pub(super) fn mount_identity(&self) -> MountIdentity {
        MountIdentity { generation: self.mount.generation(), session_epoch: self.mount.owner_identity() }
    }
    fn transfer_ready(&self) -> bool {
        calendar_transfer_allowed(self.open, self.mount.is_current(), self.rehosting, self.busy,
            self.editor.is_some(), self.details.is_some(), self.pending_open.is_some(), self.mutation_lease.is_some())
    }
    pub(super) fn close_blocked(&self) -> bool {
        self.rehosting || self.busy || self.mutation_lease.is_some() || self.pending_open.is_some()
    }
    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transfer_ready() || !self.current(window, cx) || window.has_active_prompt() || window.has_active_dialog(cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native.filter(|n| native_window_is_valid(*n) && current_foreground_identity() == Some(n.identity)) else { return; };
        let gesture = hash_dock::Gesture { source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) };
        let receipt = self.mount.clone();
        let target = !self.popout;
        self.rehosting = true;
        self.transfer_source = Some((self.host.window_id(), gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<CalendarView>(target, Some(gesture), receipt, None, None, cx));
        }).detach();
        cx.notify();
    }
    fn replace_host(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.mount = self.mount_owner.attach();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.jump = jump::ParentJump::new(self.jump.core.controller.fresh(), &self.focus, window, cx);
        self.month.focus = cx.focus_handle();
        self.details_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        let (selector, subscription) = Self::mode_selector(&self.mount, self.mode, window, cx);
        self.mode_trigger = selector.read(cx).focus_handle(cx);
        self.mode_select = selector;
        self._mode_subscription = subscription;
        self.focus_guard = None;
        self.activation_guard = None;
        cx.notify();
    }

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
                        view.month.selected_event = None;
                        view.jump.invalidate();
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
            && !self.rehosting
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
        controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let mode = AgendaMode::Day;
        let (mode_select, mode_subscription) = Self::mode_selector(&mount, mode, window, cx);
        let focus = cx.focus_handle();
        Self {
            child_jump: child_jump::Jump::new(controller.fresh(), cx),
            jump: jump::ParentJump::new(controller, &focus, window, cx),
            open: true,
            root,
            host: window.window_handle(),
            owner,
            mount_owner,
            mount,
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            restore_popout: false,
            rendering_child: false,
            rendering_inline_parent: false,
            render_child_mount: None,
            transfer_source: None,
            gesture_restore: None,
            resize_focus: cx.focus_handle(),
            focus,
            details_focus: cx.focus_handle(),
            child_panel_focus: cx.focus_handle(),
            day: now.date(),
            month: month::Picker::new(cx.focus_handle()),
            mode,
            mode_trigger: mode_select.read(cx).focus_handle(cx),
            mode_select,
            _mode_subscription: mode_subscription,
            details: None,
            editor: None,
            mutation_lease: None,
            pending_open: None,
            opening_worker: None,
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
    fn release_open_worker(&mut self, completed: &Arc<AtomicBool>) -> bool {
        if !self.opening_worker.as_ref().is_some_and(|worker| Arc::ptr_eq(worker, completed)) { return false; }
        if self.lease.as_ref().is_some_and(|lease| Arc::ptr_eq(lease, completed)) {
            self.restore_popout = false;
            self.lease = None;
            self.focus_guard = None;
            self.activation_guard = None;
        }
        self.opening_worker = None;
        self.busy = false;
        true
    }
    fn finish_gesture_calendar_query(&self, source: &super::gesture_query::GestureCalendarOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        let Some(host) = root.read(cx).root_window else { return; };
        if host.window_id() == window.window_handle().window_id() {
            root.update(cx, |root, cx| root.finish_gesture_calendar_query(source, window, cx));
        } else {
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                root.finish_gesture_calendar_query(source, window, cx);
            });
        }
    }
    pub(super) fn retire_omni_open(&mut self) {
        if self.open_omni { self.revoke_open(); }
    }
    fn arm_open(&mut self, receipt: OpenReceipt, window: &mut Window, cx: &mut Context<Self>) {
        self.revoke_open();
        self.open_query = Some(receipt.query.clone());
        if let OpenRoute::Search { action, origin, .. } = &receipt.route {
            self.open_action = Some(action.clone());
            self.open_omni = matches!(origin, LauncherResultOrigin::Omni(_));
        }
        if let OpenRoute::Gesture(source) = &receipt.route {
            self.open_action = Some(source.action.clone());
            self.open_omni = true;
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
    fn refresh_details(&mut self) {
        let Some(details) = &self.details else { return };
        let current = self.owner.lock().ok().and_then(|slot| {
            slot.as_ref()?.as_ref().ok().map(|owner| owner.snapshot())
        });
        // A checked write can wake the watcher before its completion callback.
        // Only that callback owns child teardown and parent focus during a write.
        if retire_stale_details(self.mutation_lease.is_some(), current.as_ref(), self.day, self.mode, &details.receipt) {
            // Keep the child mounted as stale until its own Close runs. The
            // parent must remain blocked while the Details host still exists.
            details.lease.store(false, Ordering::Release);
            self.revoke_details();
            self.month.selected_event = None;
        }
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
        self.root.upgrade().is_some_and(|root| self.current_in_root(root.read(cx), window, cx))
    }
    fn current_in_root(&self, root: &RootWindow, window: &Window, _: &App) -> bool {
        self.open
            && self.mount.is_current()
            && !self.rehosting
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "Dialog")
            && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
            && !root.restart_admission.is_fenced()
                    && root.action_sheet.is_none()
                    && self.native.is_some_and(|native| {
                        if checked_native_window(window).ok().flatten() != Some(native) { return false; }
                        if self.popout {
                            return root.calendar_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id() && p.native == Some(native))
                                && json_utility::native_host_current(&root.root_visibility,
                                    root.root_visibility.request_revision.load(Ordering::Acquire), Some(native), true);
                        }
                        root.floating_workspace.is_mounted(KEY, self.mount_identity())
                            && root.native_window == Some(native) &&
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
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.close_blocked() || self.editor.is_some() || self.details.is_some() {
            return;
        }
        if self.popout {
            let root = self.root.clone();
            let mount = self.mount.clone();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.calendar_view.as_ref().is_some_and(|v| {
                        let view = v.read(cx);
                        view.mount.matches(&mount) && view.current_in_root(root, window, cx) && !view.close_blocked()
                    }) {
                        root.drain_host_geometry::<CalendarView>(cx, false);
                        window.remove_window();
                    }
                });
            });
            return;
        }
        let focused = self.owns_focus(window, cx);
        self.revoke_open();
        self.open = false;
        self.mount_owner.retire();
        self.focus_guard = None;
        self.activation_guard = None;
        let _ = self.root.update(cx, |root, cx| {
            root.floating_workspace.unmount(KEY);
            if focused
                && window.is_window_active()
                && root
                    .native_window
                    .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            {
                root.focus_focused_floating_window(window, cx);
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
                        self.popout,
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
            && (!origin.calendar_source_current() || if self.popout {
                !origin.calendar_detached_current(root)
            } else { !origin.current(root, window, cx) })
        {
            return;
        }
        if let OpenRoute::Search { action, origin, generation } = &receipt.route
            && (root.launcher_results.query != receipt.query
            || (*generation != root.launcher_results.generation && matches!(origin, LauncherResultOrigin::Provider(_)))
            || !root
                .launcher_results
                .actions
                .iter()
                .any(|result| &result.action == action && &result.origin == origin)
            || match origin {
                LauncherResultOrigin::Provider(name) if name == "calendar" =>
                    !root.calendar_direct_current(&receipt.query, action),
                LauncherResultOrigin::Omni(
                    multi_launcher::plugins::omni_search::OmniSource::Calendar,
                ) => {
                    !root.omni_search_enabled()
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
        if let OpenRoute::Gesture(source) = &receipt.route
            && (!source.root_current(root, cx)
                || source.source != multi_launcher::plugins::omni_search::OmniSource::Calendar
                || source.projection.calendar_for(&source.action).is_none_or(|(_, snapshot, scope, revision)| {
                    receipt.source.as_ref().is_none_or(|(expected, old_scope, old_revision, catalog)|
                        !Arc::ptr_eq(&snapshot, expected) || !Arc::ptr_eq(&scope, old_scope)
                        || revision != *old_revision || !catalog.load(Ordering::Acquire))
                }))
        { return; }
        if let OpenRoute::GestureDirect(source) = &receipt.route
            && !source.root_current(root, cx) { return; }
        let Some(native) = self.native.filter(|native| *native == receipt.native)
        else {
            return;
        };
        if !json_utility::native_host_current(
            &root.root_visibility,
            receipt.revision,
            Some(native),
            self.popout,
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
        let popout = self.popout;
        let snapshot = owner.snapshot();
        if let OpenRoute::Inbox(request) = receipt.route {
            self.open_inbox_occurrence(request, snapshot, window, cx);
            return;
        }
        if let OpenRoute::GestureDirect(source) = &receipt.route
            && !source.matches_owner(&owner, &snapshot) { return; }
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
        let completion_gesture = match &receipt.route {
            OpenRoute::Gesture(source) => Some(source.clone()),
            _ => None,
        };
        let completion_direct = match &receipt.route {
            OpenRoute::GestureDirect(source) => Some(source.clone()),
            _ => None,
        };
        let requested_view = match &receipt.route {
            OpenRoute::Search { action, origin: LauncherResultOrigin::Provider(name), .. }
                if name == "calendar" => requested_view_toast(action),
            _ => None,
        };
        self.opening_worker = Some(lease.clone());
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
                        OpenRoute::Gesture(source) => source.identity_current(),
                        OpenRoute::GestureDirect(source) => source.worker_current(&visibility),
                        OpenRoute::Search { .. } => true,
                        OpenRoute::Inbox(_) => false,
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
                    && visibility.request_revision.load(Ordering::Acquire) == revision
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout)
            })
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            if let Some(view) = weak.upgrade() {
                let updated = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    let owns_worker = view.opening_worker.as_ref()
                        .is_some_and(|lease| Arc::ptr_eq(lease, &completion_lease));
                    if !owns_worker { return; }
                    let same_mount = mount.is_current() && mount.matches(&view.mount);
                    let owns_lease = view.lease.as_ref()
                        .is_some_and(|lease| Arc::ptr_eq(lease, &completion_lease));
                    let gesture_current = completion_gesture.as_ref().is_none_or(|source|
                        view.root.upgrade().is_some_and(|root| source.root_current(root.read(cx), cx)))
                        && completion_direct.as_ref().is_none_or(|source|
                            view.root.upgrade().is_some_and(|root| source.root_current(root.read(cx), cx)));
                    let terminal_current = calendar_open_terminal_current(
                        owns_worker, same_mount, owns_lease && completion_lease.load(Ordering::Acquire),
                        json_utility::native_host_current(&completion_visibility, revision, Some(native), popout),
                        view.native == Some(native) && view.current(window, cx)
                            && !window.has_active_dialog(cx) && !window.has_active_prompt(),
                        gesture_current,
                    );
                    let restore = result.is_ok() && view.restore_popout && mount.matches(&view.mount)
                        && ((completion_gesture.is_none() && completion_direct.is_none()) || terminal_current);
                    view.release_open_worker(&completion_lease);
                    if result.is_ok() && terminal_current && let Some(source) = &completion_direct {
                        view.finish_gesture_calendar_query(source, window, cx);
                        if restore { view.gesture_restore = Some(source.clone()); }
                    }
                    let feedback_current = if completion_gesture.is_some() || completion_direct.is_some() { terminal_current } else {
                        same_mount && view.current(window, cx) && completion_lease.load(Ordering::Acquire)
                            && json_utility::native_host_current(&completion_visibility, revision, Some(native), popout)
                    };
                    if result.is_ok() && terminal_current && let Some(message) = requested_view
                        && let Some(root) = view.root.upgrade()
                    {
                        root.update(cx, |root, cx| {
                            static NEXT: AtomicU64 = AtomicU64::new(1);
                            if root.external_launch_preferences.enable_toasts {
                                root.external_notification(NEXT.fetch_add(1, Ordering::Relaxed) | (1 << 62),
                                    0, message, false, root.external_launch_preferences.toast_duration, window, cx);
                            }
                        });
                    }
                    if feedback_current {
                        if let Err(error) = result
                        {
                            view.feedback = Some(format!("Calendar state error: {error}"));
                        }
                        cx.notify();
                    }
                    view.try_open(window, cx);
                    if restore && view.transfer_ready() && view.current(window, cx) {
                        view.request_rehost(window, cx);
                    }
                });
                if updated.is_err() {
                    let _ = view.update(cx, |view, cx| {
                        if view.release_open_worker(&completion_lease) { cx.notify(); }
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }
    fn editor_current(&self, lease: &Arc<AtomicBool>, window: &Window, cx: &App) -> bool {
        self.child_current(child::Kind::Editor, window, cx) && lease.load(Ordering::Acquire)
            && self.editor.as_ref().is_some_and(|editor| Arc::ptr_eq(&editor.lease, lease)
                && editor.mount.is_current() && editor.mount.matches(&self.mount)
                && editor.day == self.day && editor.mode == self.mode)
    }

    fn editor_action(&mut self, lease: &Arc<AtomicBool>, action: EditorAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.editor_current(lease, window, cx) || window.has_active_dialog(cx) || window.has_active_prompt() {
            return;
        }
        let Some(editor) = &mut self.editor else { return; };
        if !editor_action_allowed(editor.composing(cx), editor.confirming_discard, action) { return; }
        match action {
            EditorAction::Cancel if editor.dirty(cx) => editor.confirm_discard(window, cx),
            EditorAction::Keep => editor.keep_editing(window, cx),
            EditorAction::Cancel | EditorAction::Discard => { self.finish_child(window, cx); }
            other => {
                editor.action(other);
                editor.recheck(cx);
            }
        }
        cx.notify();
    }

    fn save_editor(&mut self, lease: &Arc<AtomicBool>, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.editor_current(lease, window, cx) || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.editor.as_ref().is_some_and(|e| e.composing(cx) || e.confirming_discard) {
            return;
        }
        let editor = self.editor.as_mut().expect("checked editor");
        let snapshot = editor.snapshot.clone();
        editor.clear_validation();
        match editor.mutation(cx) {
            Ok(mutation) => self.commit_mutation(snapshot, mutation, window, cx),
            Err(error) => {
                editor.show_validation(error, window, cx);
                cx.notify();
            }
        }
    }

    fn details_action(&mut self, receipt: &AgendaReceipt, lease: &Arc<AtomicBool>, action: DetailsAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_lease.is_some() || !self.child_current(child::Kind::Details, window, cx) || window.has_active_dialog(cx)
            || window.has_active_prompt() || self.editor.is_some() || !lease.load(Ordering::Acquire)
            || !self.details.as_ref().is_some_and(|d| Arc::ptr_eq(&d.lease, lease)) { return; }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let snapshot = owner.snapshot();
        if !self.details.as_ref().is_some_and(|details| same_agenda_receipt(&details.receipt, receipt))
            || !details_receipt_is_current(&snapshot, self.day, self.mode, receipt) { return; }
        let Some(event) = unique_event(&snapshot, &receipt.instance).cloned() else { return; };
        let details = self.details.as_ref().expect("checked details");
        if details.snooze_minutes.read(cx).has_active_composition() { return; }
        if details.confirming_delete && !matches!(action, DetailsAction::Delete | DetailsAction::CancelDelete) { return; }
        let edit_scope = details.edit_scope;
        let delete_scope = details.delete_scope;
        let confirming_delete = details.confirming_delete;
        match action {
            DetailsAction::Snooze => {
                let minutes = details.snooze_minutes.read(cx).value().to_string();
                match snooze_mutation(&receipt.instance, &minutes) {
                    Ok(mutation) => self.commit_mutation(snapshot, mutation, window, cx),
                    Err(error) => self.details.as_mut().unwrap().error = Some(error.into()),
                }
            }
            DetailsAction::EditScope(scope) => self.details.as_mut().unwrap().edit_scope = scope,
            DetailsAction::DeleteScope(scope) => self.details.as_mut().unwrap().delete_scope = scope,
            DetailsAction::RequestDelete => {
                self.details.as_mut().unwrap().confirming_delete = true;
                self.child_jump.cancel_delete.focus(window, cx);
            }
            DetailsAction::CancelDelete => {
                self.details.as_mut().unwrap().confirming_delete = false;
                self.details_focus.focus(window, cx);
            }
            DetailsAction::Edit => {
                if !self.child_can_open(child::Kind::Editor, true, cx) { return; }
                let scope = if event.recurrence.is_some() { edit_scope } else { RecurrenceScope::All };
                self.editor = Some(Editor::new(snapshot, self.day, self.mode, self.mount.clone(),
                    Some(event), Some(receipt.instance.clone()), scope, window, cx));
                if let Some(details) = self.details.take() { details.lease.store(false, Ordering::Release); }
                self.open_child(child::Kind::Editor, window, cx);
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
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else { return; };
        let Some(root_entity) = self.root.upgrade() else { return; };
        let root = root_entity.read(cx);
        let Some(child_mount) = root.calendar_child_host.view.as_ref().map(|child| child.read(cx).receipt_for_parent()) else { return; };
        if !child_mount.is_current() { return; }
        let Some(native) = checked_native_window(window).ok().flatten() else { return; };
        let popout = root.native_window != Some(native);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let lease = Arc::new(AtomicBool::new(true));
        self.mutation_lease = Some(lease.clone());
        if let Some(details) = &mut self.details { details.error = None; }
        self.feedback = None;
        let worker_lease = lease.clone();
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let worker_child = child_mount.clone();
        let day = self.day;
        let mode = self.mode;
        let duplicate_details = self.details.as_ref().and_then(|details| {
            let CalendarMutation::Duplicate { occurrence } = &mutation else { return None; };
            (details.lease.load(Ordering::Acquire)
                && Arc::ptr_eq(&details.receipt.snapshot, &snapshot)
                && same_occurrence(&details.receipt.instance, occurrence))
                .then(|| details.receipt.clone())
        });
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let editor_save = matches!(&mutation, CalendarMutation::Create(_) | CalendarMutation::Edit { .. });
            // Calendar timestamps are stored to whole seconds.
            let now = Local::now().naive_local();
            let saved_at = now.with_nanosecond(0).unwrap_or(now);
            owner.mutate_if_current(&snapshot, mutation, saved_at, || {
                worker_lease.load(Ordering::Acquire) && worker_mount.is_current() && worker_child.is_current()
                    && !admission.is_fenced() && current_foreground_identity() == Some(native.identity)
                    && visibility.request_revision.load(Ordering::Acquire) == revision
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout)
            }).map(|id| {
                let updated = owner.snapshot();
                if editor_save {
                    let receipt = id.as_deref().and_then(|id| {
                        (!Arc::ptr_eq(&updated, &snapshot)).then(|| saved_editor_receipt(updated.clone(), id, saved_at, day, mode)).flatten()
                    });
                    MutationPresentation::Editor(receipt)
                } else if let Some(previous) = duplicate_details {
                    let rebound = id.as_deref().and_then(|id| rebound_duplicate_receipt(&previous, updated, id, saved_at));
                    MutationPresentation::Details { previous, rebound }
                } else {
                    MutationPresentation::Close
                }
            }).map_err(|error| error.to_string())
        });
        let host = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            if let Some(view) = weak.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.mutation_lease.as_ref().is_some_and(|live| Arc::ptr_eq(live, &lease)) {
                        return;
                    }
                    lease.store(false, Ordering::Release);
                    view.mutation_lease = None;
                    if !mount.is_current() || !mount.matches(&view.mount) || !view.child_mount_current(&child_mount, cx) {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(presentation) => {
                            let current_snapshot = view.owner.try_lock().ok().and_then(|slot| slot.clone())
                                .and_then(Result::ok).map(|owner| owner.snapshot());
                            let receipt_current = |receipt: &AgendaReceipt| current_snapshot.as_ref()
                                .is_some_and(|live| painted_receipt_is_current(live, receipt));
                            if let MutationPresentation::Details { previous, rebound: Some(receipt) } = &presentation {
                                let retain = view.day == day && view.mode == mode
                                    && view.editor.is_none() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                                    && view.child_current(child::Kind::Details, window, cx)
                                    && view.details.as_ref().is_some_and(|details| details.lease.load(Ordering::Acquire)
                                        && same_agenda_receipt(&details.receipt, previous))
                                    && receipt_current(receipt);
                                if retain {
                                    let details = view.details.as_mut().expect("checked details");
                                    rebind_details_lease(&mut details.lease);
                                    details.receipt = receipt.clone();
                                    details.error = None;
                                    details.confirming_delete = false;
                                    view.day = receipt.selected_day;
                                    view.month.selected_event = Some(receipt.clone());
                                    view.feedback = Some("Calendar updated.".into());
                                    cx.notify();
                                    return;
                                }
                            }
                            view.month.selected_event = match presentation {
                                MutationPresentation::Editor(saved) => saved.filter(|receipt| {
                                    view.day == day && view.mode == mode && receipt_current(receipt)
                                }),
                                _ => None,
                            };
                            if let Some(receipt) = &view.month.selected_event {
                                view.day = receipt.selected_day;
                            }
                            view.feedback = Some("Calendar updated.".into());
                            view.finish_child(window, cx);
                        }
                        Err(error) => {
                            view.refresh_details();
                            if let Some(editor) = &mut view.editor { editor.error = Some(error); }
                            else if let Some(details) = &mut view.details { details.error = Some(error); }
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
        self.select_checked(receipt, None, window, cx);
    }

    fn select_checked(&mut self, receipt: AgendaReceipt, inbox: Option<inbox::Request>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.details.is_some()
            || self.editor.is_some()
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
        let Some(native) = self.native else {
            return;
        };
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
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
                && visibility.request_revision.load(Ordering::Acquire) == revision
                && json_utility::native_host_current(&visibility, revision, Some(native), popout)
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
                        && inbox.as_ref().is_none_or(|request| view.inbox_receipt_current(request, &receipt, cx))
                        && lease.load(Ordering::Acquire)
                        && view.child_can_open(child::Kind::Details, false, cx)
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
                        view.month.selected_event = Some(receipt.clone());
                        view.details = Some(Details {
                            snooze_minutes: cx.new(|cx| InputState::new(window, cx).default_value("15")),
                            error: None,
                            receipt: receipt.clone(),
                            edit_scope: RecurrenceScope::All,
                            delete_scope: RecurrenceScope::This,
                            confirming_delete: false,
                            lease: Arc::new(AtomicBool::new(true)),
                        });
                        view.open_child(child::Kind::Details, window, cx);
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

impl HostedUtility for CalendarView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Calendar;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "calendar";
    const TITLE: &'static str = "Calendar";
    const INITIAL: (f32, f32) = (800., 650.);
    const MINIMUM: (f32, f32) = (440., 350.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.calendar_view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.calendar_host.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.calendar_host.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.calendar_host.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.calendar_view.clone() { view.update(cx, |view, cx| { view.feedback = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(KEY); }
        else { root.sync_calendar_mount(cx); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.calendar_view.as_ref().is_some_and(|v| destination.matches(&v.read(cx).mount)) && root.sync_calendar_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_calendar_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.calendar_view { view.update(cx, |view, cx| view.shutdown(cx)); }
        if let Some(popup) = root.calendar_host.popup.take() {
            root.calendar_host.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popout)| !modal && !window.has_active_prompt()
            && host == window.window_handle().window_id() && checked_native_window(window).ok().flatten() == Some(gesture.source)
            && current_foreground_identity() == Some(gesture.source.identity)
            && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
            && !root.restart_admission.is_fenced() && self.editor.is_none() && self.details.is_none()
            && self.gesture_restore.as_ref().is_none_or(|source| source.settlement_current(root, cx))
            && self.pending_open.is_none() && self.mutation_lease.is_none() && !self.busy)
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.open && self.popout && self.rehosting && self.mount.is_current()
            && self.gesture_restore.as_ref().is_none_or(|source| source.settlement_current(root, cx))
            && root.calendar_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id() && p.native == self.native)
            && self.native.is_some_and(|n| native_window_is_valid(n) && current_foreground_identity() == Some(n.identity))
    }
    fn close_blocked(&self, _: &App) -> bool { CalendarView::close_blocked(self) || self.editor.is_some() || self.details.is_some() }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.calendar_view.as_ref().is_some_and(|v| { let v = v.read(cx); v.open && v.popout && v.host.window_id() == id && v.mount.is_current() })
            && root.calendar_host.popup.as_ref().is_some_and(|p| p.window.window_id() == id && p.native == native)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.root.upgrade().is_none() }
    fn receipt(&self) -> MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_host(host, native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.jump.invalidate();
        self.rehosting = value;
        if !value { self.transfer_source = None; self.gesture_restore = None; }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.feedback = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.feedback = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus.focus(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.jump.invalidate();
        self.revoke_open();
        self.revoke_details();
        self.open = false;
        self.gesture_restore = None;
        self.mount_owner.retire();
        self.focus_guard = None;
        self.activation_guard = None;
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl RootWindow {
    pub(super) fn calendar_membership_enabled(&self) -> bool {
        self.plugin_membership_pending.is_none_or(|plugin| plugin.id() != "calendar")
            && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("calendar"))
    }

    pub(super) fn calendar_membership_blocked(&self, cx: &App) -> bool {
        self.calendar_host.popup.is_some() || self.calendar_host.blocks_close()
            || self.calendar_child_host.blocks_membership(cx)
            || self.calendar_results.is_pending() || self.calendar_results.has_replacement()
            || self.calendar_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                calendar_membership_view_busy(view.open, view.rehosting, view.busy, view.editor.is_some(),
                    view.details.is_some(), view.pending_open.is_some(), view.mutation_lease.is_some())
            })
    }

    pub(super) fn calendar_direct_current(&self, query: &str, action: &Action) -> bool {
        self.calendar_membership_enabled()
            && current_provider(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn gesture_calendar_open_current(
        &self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App,
    ) -> Option<OpenAuthority> {
        if self.plugin_membership_uncertain || !self.calendar_membership_enabled()
            || self.plugin_editor.as_ref().is_some_and(|editor| editor.read(cx).pending)
            || !bare_open_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        { return None; }
        OpenAuthority::capture(self)
    }
    pub(super) fn sync_calendar_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.calendar_view.as_ref()?.read(cx);
        if !view.open || view.popout || !view.mount.is_current() { return None; }
        let mount = view.mount_identity();
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((16., 16.)));
        }
        Some(mount)
    }
    pub(super) fn focus_calendar(&self, resize: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.calendar_view {
            view.update(cx, |view, cx| {
                if resize { view.resize_focus.focus(window, cx); } else { view.focus(window, cx); }
            });
        }
    }
    pub(super) fn handle_calendar_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        let modal = window.has_active_dialog(cx);
        let Some(view) = self.calendar_view.as_ref() else { return false; };
        let v = view.read(cx);
        if !v.current_in_root(self, window, cx) || !v.owns_focus(window, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu") { return false; }
        if !held {
            self.pane_escape_latched = true;
            if !modal && !self.restart_admission.is_fenced() && !v.close_blocked() {
                let mount = v.mount_identity();
                let view = view.downgrade();
                window.defer(cx, move |window, app| {
                    let _ = view.update(app, |view, cx| {
                        if view.callback_current(mount, window, cx) && !window.has_active_prompt() { view.close(window, cx); }
                    });
                });
            }
        }
        true
    }
    fn close_calendar_frame(&mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) { return; }
        if let Some(view) = &self.calendar_view {
            let view = view.downgrade();
            window.defer(cx, move |window, app| {
                let _ = view.update(app, |view, cx| {
                    if view.callback_current(mount, window, cx) { view.close(window, cx); }
                });
            });
        }
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_calendar_mount(cx)?;
    Some(AttachedFrame { root: cx.weak_entity(), mount, metrics, palette }.into_any_element())
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}
impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.update(app, |root, cx| {
            if !root.floating_workspace_mount_is_current(KEY, self.mount, cx) { return None; }
            build_frame(root, self.mount, cx, self.metrics, self.palette)
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}
fn build_frame(
    root: &mut RootWindow, mount: MountIdentity, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.calendar_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root.root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div().id("calendar-title-drag").flex().flex_1().h_full()
        .items_center().justify_center().child(Label::new("Calendar").id("calendar-drag-title").text_size(px(metrics.heading_text_size)));
    let title = div().flex().flex_shrink_0().h(px(36.)).items_center().px_2()
        .child(floating_workspace::pointer_region(title_drag, movement, fitted, cx))
        .child(Button::new("calendar-close").label("×").accessibility_label("Close Calendar").tab_stop(false)
            .on_click(cx.listener(move |root, _, window, cx| root.close_calendar_frame(mount, window, cx))));
    let grip = div().id("calendar-resize").absolute().bottom_0().right_0().size(px(20.))
        .cursor(CursorStyle::ResizeUpLeftDownRight).role(Role::Button).aria_label("Resize Calendar")
        .track_focus(&resize_focus).tab_index(0).key_context("CalendarPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(KEY, mount, event.keystroke.key.as_str(), window, cx)
            { cx.stop_propagation(); }
        })).child(Label::new("↘").id("calendar-resize-icon"));
    let body = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.))
        .child(view).child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(floating_workspace::floating_frame("calendar-floating-frame".into(), "Calendar", fitted,
        appearance::to_hsla(palette.panel_surface), appearance::to_hsla(palette.control_border),
        metrics.corner_radius, title, body)
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
        }))
        .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(KEY, &payload, event.event.position, cx);
        })).into_any_element())
}

impl Render for CalendarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.rendering_child && !self.rendering_inline_parent && self.popout {
            let inline = self.root.upgrade().and_then(|root| root.read(cx).calendar_child_host.view.as_ref()
                .filter(|v| v.read(cx).is_inline_in(window.window_handle().window_id()))
                .map(|v| v.read(cx).receipt_for_parent()));
            if let Some(mount) = inline {
                self.rendering_inline_parent = true;
                let agenda = self.render(window, cx).into_any_element();
                self.rendering_inline_parent = false;
                let child = self.render_child_panel(window, cx, mount);
                return div().relative().size_full().child(agenda)
                    .child(div().absolute().top(px(8.)).right(px(8.)).w(px(400.)).max_w_full().max_h_full()
                        .bg(appearance::to_hsla(appearance::current(cx).palette.panel_surface))
                        .child(child)).into_any_element();
            }
        }
        let close = self.mount.clone();
        let escape = self.mount.clone();
        let rendering_child = self.rendering_child;
        let child_mount = self.render_child_mount.clone();
        let child_escape = child_mount.clone();
        let mut panel = div()
            .id(if self.rendering_child { "calendar-child-view" } else { "calendar-view" })
            .role(Role::Group)
            .aria_label(if self.rendering_child { "Calendar Event" } else { "Calendar" })
            .key_context(if self.rendering_child { "CalendarChildPane" } else { "CalendarPane" })
            .track_focus(if self.rendering_child { &self.child_panel_focus } else { &self.focus })
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .gap_2()
            .p_3()
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if rendering_child {
                        if child_escape.as_ref().is_some_and(|mount| view.child_mount_current(mount, cx))
                            && view.child_owns_focus(window, cx) && !window.has_active_dialog(cx) {
                            view.close_child(window, cx); cx.stop_propagation();
                        }
                        return;
                    }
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
            .when(self.rendering_child, |panel| panel.child(Label::new("Calendar Event").id("calendar-panel-title")));
        if self.rendering_child {
            return self.render_calendar_child(panel, window, cx);
        }
        let state = self.owner.lock().ok().and_then(|slot| slot.clone());
        let source = state.as_ref().and_then(|result| result.as_ref().ok());
        let snapshot = source.map(|owner| owner.snapshot());
        self.begin_parent_jump(source, snapshot.as_ref());
        let presentation = Button::new(if self.popout { "calendar-dock" } else { "calendar-popout" })
            .label(if self.popout { "Dock" } else { "Pop Out" })
            .disabled(!self.transfer_ready())
            .on_click({ let mount = self.mount_identity(); cx.listener(move |view, _, window, cx| {
                if view.callback_current(mount, window, cx) { view.request_rehost(window, cx); }
            }) });
        panel = panel.child(div().flex().gap_2().items_center().child(Label::new("Calendar").id("calendar-panel-title"))
            .child(self.jump.button(presentation, jump::Control::Presentation, "Dock or pop out", None, None, cx)));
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
            let button = Button::new(id).label(label).disabled(!self.transfer_ready()).on_click(cx.listener(
                move |view, _, window, cx| {
                    if mount.is_current()
                        && mount.matches(&view.mount)
                        && view.transfer_ready()
                        && view.mode_change_current(window, cx)
                        && view.day == rendered_day
                        && view.mode == rendered_mode
                    {
                        let next = if offset == 0 {
                            Some(Local::now().naive_local().date())
                        } else {
                            view.day.checked_add_signed(ChronoDuration::days(offset))
                        };
                        if let Some(day) = next { view.select_day(day, cx); }
                    }
                },
            ));
            nav = nav.child(self.jump.button(button, jump::Control::Day(offset), label, None, None, cx));
        }
        nav = nav.child(
            div()
                .id("calendar-mode-selector")
                .flex()
                .items_center()
                .gap_1()
                .child(Label::new("View").id("calendar-view-mode-label"))
                .child(self.jump.selector(
                    Select::new(&self.mode_select)
                        .id("calendar-view-mode")
                        .accessibility_label("Calendar view")
                        .w(px(88.))
                        .small(),
                    self.mode_trigger.clone(), cx,
                )),
        );
        panel = panel
            .child(nav)
            .child(
                Label::new(format!("{}", self.day.format("%A, %B %-d, %Y")))
                    .id("calendar-selected-date"),
            )
            .child(self.jump.button(
                Button::new("calendar-close")
                    .label("Close")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if close.is_current() && close.matches(&view.mount) {
                            view.close(window, cx);
                        }
                    })),
                jump::Control::Close, "Close", None, None, cx,
            ));
        if let Some(error) = &self.feedback {
            panel = panel.child(Label::new(error.clone()).id("calendar-feedback"));
        }
        let owner = match state {
            None => return panel.child(Label::new("Loading Calendar…").id("calendar-loading")).into_any_element(),
            Some(Err(error)) => {
                return panel.child(Label::new(format!("Could not load Calendar: {error}")).id("calendar-load-error")).into_any_element();
            }
            Some(Ok(owner)) => owner,
        };
        let Some(snapshot) = snapshot else { return panel.into_any_element(); };
        if let Some(status) = &snapshot.status {
            panel = panel.child(Label::new(status.clone()).id("calendar-snapshot-status"));
        }
        let mut agenda = div()
            .id("calendar-agenda")
            .flex()
            .flex_col()
            .min_w(px(0.))
            .gap_1()
            .max_h(px(220.))
            .overflow_y_scroll();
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
            let jump_receipt = receipt.clone();
            let button = Button::new(SharedString::from(format!(
                    "calendar-occurrence-{}-{}-{}-{index}",
                    snapshot.revision,
                    self.day.format("%Y%m%d"),
                    self.mode.id(),
                )))
                .label(label.clone())
                .disabled(!allowed)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.select(receipt.clone(), window, cx);
                    }
                }));
            agenda = agenda.child(if allowed {
                self.jump.button(button, jump::Control::Occurrence(index), &label, None, Some(jump_receipt), cx)
            } else {
                button.into_any_element()
            });
        }
        panel = self.with_month_picker(panel, agenda, owner, snapshot, cx);
        panel.children(self.publish_parent_jump(cx)).into_any_element()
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
            view.rehosting || view.editor.is_some() || view.details.is_some() || view.busy
                || view.pending_open.is_some() || view.mutation_lease.is_some()
        }) {
            receipt.report_error(self, cx, "Close the open Calendar editor or details before preparing an entry.".into());
            return;
        }
        if !self.calendar_child_host.can_admit(cx, child::Kind::Editor, false) {
            receipt.report_error(self, cx, "Wait for the Calendar event window to close before preparing an entry.".into());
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
        if self.calendar_host.popup.is_some() {
            let origin = receipt.clone();
            self.reveal_hosted_popup_if::<CalendarView>(window, cx,
                move |root, cx| origin.source_current(root, cx),
                move |view, window, cx| {
                    let current = view.root.upgrade().is_some_and(|root| receipt.source_current(root.read(cx), cx));
                    if current { view.prepare_editor(snapshot, local, window, cx); }
                });
            return;
        }
        let now = Local::now().naive_local();
        let view = if let Some(view) = &self.calendar_view {
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let owner = self.calendar_owner.clone();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| CalendarView::new(root, owner, now, controller, window, cx));
            self.calendar_view = Some(view.clone());
            view
        };
        view.update(cx, |view, cx| {
            if !view.open || !view.mount.is_current() {
                view.revoke_open();
                view.replace_host(window.window_handle(), checked_native_window(window).ok().flatten(), window, cx);
                view.popout = false;
                view.rehosting = false;
                view.transfer_source = None;
                view.open = true;
            }
            view.month.selected_event = None;
            view.day = local.date();
            view.editor = Some(Editor::new_at(snapshot, view.day, view.mode, view.mount.clone(),
                None, None, RecurrenceScope::All, Some(local), window, cx));
            view.feedback = None;
            view.editor.as_ref().unwrap().focus(window, cx);
            cx.notify();
        });
        self.open_calendar_child(view.downgrade(), child::Kind::Editor, window, cx);
        self.sync_calendar_mount(cx);
        self.floating_workspace.raise(KEY);
        cx.notify();
    }
    pub(super) fn start_calendar_wake(&mut self, cx: &mut Context<Self>) {
        let wake = self.calendar_wake.clone();
        cx.spawn(async move |root, cx| {
            let mut reminder_revision = None;
            while wake.wait().await {
                let view = root
                    .update(cx, |root, cx| {
                        let source = root.calendar_owner.lock().ok().and_then(|slot| {
                            slot.as_ref()
                                .and_then(|result| result.as_ref().ok())
                                .map(|owner| (owner.clone(), owner.snapshot()))
                        });
                        // Checked editor mutations, dashboard adds and external event
                        // changes share this publication after the disk write succeeds.
                        if let Some((_, snapshot)) = &source
                            && reminder_refresh_due(snapshot.actionable, snapshot.revision, reminder_revision)
                            && root.timer_session.as_ref().is_some_and(|session| session.calendar_changed())
                        {
                            reminder_revision = Some(snapshot.revision);
                        }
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
                            && root.omni_search_enabled()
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
                        view.refresh_details();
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
        let generation = self.launcher_results.generation;
        self.mount_calendar_view(query, OpenRoute::Search { action, origin, generation }, source, window, cx);
    }

    pub(super) fn open_gesture_calendar(
        &mut self, query: String, receipt: Arc<super::gesture_query::GestureOmniReceipt>,
        snapshot: Arc<CheckedCalendarSnapshot>, scope: Arc<AtomicU64>, revision: u64, catalog: Arc<AtomicBool>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if receipt.presentation_current(self, window, cx) {
            self.mount_calendar_view(query, OpenRoute::Gesture(receipt), Some((snapshot, scope, revision, catalog)), window, cx);
        }
    }

    pub(super) fn open_gesture_calendar_direct(
        &mut self, query: String, receipt: Arc<super::gesture_query::GestureCalendarOpenReceipt>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if receipt.claim_presentation(self, window, cx) {
            self.mount_calendar_view(query, OpenRoute::GestureDirect(receipt), None, window, cx);
        }
    }

    fn finish_gesture_calendar_query(&mut self, source: &super::gesture_query::GestureCalendarOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_source.enabled() && source.begin_clear(self, cx) {
            self.query_history.reset();
            self.search_completion.clear_for_query_replacement();
            self.query.update(cx, |state, cx| state.replace_all(String::new(), window, cx));
        }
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
            || window.has_active_prompt()
            || !window.is_window_active()
            || !route.current_without_host(&query, self, cx)
        {
            return;
        }
        if let Some(child) = self.calendar_child_host.view.clone()
            && child.read(cx).is_attached_root(self) {
            if let OpenRoute::Pinned(origin) = &route && !origin.current(self, window, cx) { return; }
            if !route.current_without_host(&query, self, cx) { return; }
            if let Some(mount) = self.sync_calendar_child_mount(cx) {
                self.floating_workspace.raise(child::KEY);
                self.focus_calendar_child(false, window, cx);
                self.raise_floating_workspace_window(child::KEY, mount, window, cx);
                if let Some(source) = route.direct() { self.finish_gesture_calendar_query(&source, window, cx); }
                cx.notify();
            }
            return;
        }
        if self.calendar_child_host.popup.is_some() {
            if let OpenRoute::Pinned(origin) = &route && !origin.current(self, window, cx) { return; }
            let strict_gesture = route.is_gesture();
            let direct = route.direct();
            let root = cx.entity().downgrade();
            let root_host = self.root_window;
            self.reveal_hosted_popup_if_with_source::<child::CalendarChild>(
                window, cx, strict_gesture, move |root, cx| route.current_without_host(&query, root, cx),
                move |view, window, cx| {
                    if window.has_active_prompt() || window.has_active_dialog(cx) { return; }
                    utility_host::HostedUtility::focus(view, window, cx);
                    if let (Some(source), Some(host), Some(root)) = (direct, root_host, root.upgrade()) {
                        let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.finish_gesture_calendar_query(&source, window, cx);
                        });
                    }
                });
            return;
        }
        if self.calendar_host.popup.is_some() {
            if self.calendar_view.as_ref().is_none_or(|view| {
                let view = view.read(cx);
                !view.open || view.rehosting || !view.mount.is_current()
            }) { return; }
            if let OpenRoute::Pinned(origin) = &route && !origin.current(self, window, cx) { return; }
            let checked_route = route.clone();
            let checked_query = query.clone();
            let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
            let strict_gesture = route.is_gesture();
            self.reveal_hosted_popup_if_with_source::<CalendarView>(window, cx, strict_gesture,
                move |root, cx| checked_route.current_without_host(&checked_query, root, cx),
                move |view, window, cx| {
                    if !view.current(window, cx) { return; }
                    if view.preserve_presentation() {
                        view.focus_presentation(window, cx);
                        if let Some(source) = route.direct() { view.finish_gesture_calendar_query(&source, window, cx); }
                        return;
                    }
                    if !view.transfer_ready() { return; }
                    let Some(native) = view.native else { return; };
                    let receipt = OpenReceipt { query, route, source, now: Local::now().naive_local(),
                        native, revision, lease: Arc::new(AtomicBool::new(true)) };
                    view.focus.focus(window, cx);
                    view.arm_open(receipt, window, cx);
                    let weak = cx.entity().downgrade();
                    window.defer(cx, move |window, app| { let _ = weak.update(app, |view, cx| view.try_open(window, cx)); });
                });
            return;
        }
        if let Some(view) = self.calendar_view.clone()
            && view.read(cx).preserve_presentation()
        {
            let calendar = view.read(cx);
            if calendar.current_in_root(self, window, cx) {
                self.floating_workspace.raise(KEY);
                view.update(cx, |view, cx| view.focus_presentation(window, cx));
                if let Some(source) = route.direct() { self.finish_gesture_calendar_query(&source, window, cx); }
                cx.notify();
            }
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
        let fresh = self.calendar_view.as_ref().is_none_or(|view| !view.read(cx).open);
        let view = if let Some(view) = &self.calendar_view {
            view.update(cx, |view, cx| {
                view.revoke_open();
                view.revoke_details();
                view.replace_host(window.window_handle(), Some(native), window, cx);
                view.popout = false;
                view.rehosting = false;
                view.transfer_source = None;
                view.gesture_restore = None;
                view.open = true;
                view.month.selected_event = None;
                view.day = now.date();
                view.details = None;
                view.feedback = None;
                cx.notify();
            });
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let owner = self.calendar_owner.clone();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| CalendarView::new(root, owner, now, controller, window, cx));
            self.calendar_view = Some(view.clone());
            view
        };
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        let restore = fresh && UtilityToolKey::parse("calendar").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        view.update(cx, |view, cx| { view.restore_popout = restore; view.arm_open(receipt, window, cx); });
        if let Some(mount) = self.sync_calendar_mount(cx) { self.raise_floating_workspace_window(KEY, mount, window, cx); }
        let weak = view.downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| view.try_open(window, cx));
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn calendar_reminder_refresh_skips_startup_failed_loads_and_duplicate_wakes() {
        use super::reminder_refresh_due;
        assert!(!reminder_refresh_due(false, 0, None));
        assert!(!reminder_refresh_due(true, 1, None));
        assert!(reminder_refresh_due(true, 2, None));
        assert!(!reminder_refresh_due(true, 2, Some(2)));
        assert!(!reminder_refresh_due(false, 3, Some(2)));
        assert!(reminder_refresh_due(true, 4, Some(2)));
    }

    #[test]
    fn calendar_membership_blocks_live_parent_and_each_pending_activity() {
        use super::calendar_membership_view_busy as busy;
        assert!(!busy(false, false, false, false, false, false, false));
        assert!(busy(true, false, false, false, false, false, false));
        assert!(busy(false, true, false, false, false, false, false));
        assert!(busy(false, false, true, false, false, false, false));
        assert!(busy(false, false, false, true, false, false, false));
        assert!(busy(false, false, false, false, true, false, false));
        assert!(busy(false, false, false, false, false, true, false));
        assert!(busy(false, false, false, false, false, false, true));
    }
    use super::{
        AgendaMode, AgendaReceipt, agenda_instances, agenda_range, agenda_receipt_is_current,
        current_provider, details_receipt_is_current, open_stamp_current, same_occurrence,
        unique_event, preserve_calendar_presentation, calendar_transfer_allowed,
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
    fn calendar_stale_details_rehost_never_restores_actions_or_blocks_close() {
        use super::{AtomicBool, Ordering, details_close_blocked, rebind_details_lease};
        let mut lease = Arc::new(AtomicBool::new(true));
        let original = lease.clone();
        rebind_details_lease(&mut lease);
        assert!(!original.load(Ordering::Acquire));
        assert!(lease.load(Ordering::Acquire));
        assert!(details_close_blocked(&lease, true, false));
        assert!(details_close_blocked(&lease, false, true));
        lease.store(false, Ordering::Release);
        rebind_details_lease(&mut lease);
        assert!(!lease.load(Ordering::Acquire));
        assert!(!details_close_blocked(&lease, true, true));
        assert!(!calendar_transfer_allowed(true, true, false, false, false, true, false, false));
        assert!(preserve_calendar_presentation(true, true, false));
    }

    #[test]
    fn calendar_child_close_cannot_close_a_rebound_details_presentation() {
        use super::{AtomicBool, Ordering, rebind_details_lease, same_child_close_lease};
        let mut current = Arc::new(AtomicBool::new(true));
        let painted = current.clone();
        assert!(same_child_close_lease(Some(&current), Some(&painted)));
        rebind_details_lease(&mut current);
        assert!(!painted.load(Ordering::Acquire));
        assert!(!same_child_close_lease(Some(&current), Some(&painted)));
        assert!(same_child_close_lease(Some(&current), Some(&current)));
        assert!(!same_child_close_lease(Some(&current), None));
        assert!(same_child_close_lease(None, None));
    }

    #[test]
    fn calendar_editor_save_retains_enter_selection_only_for_checked_write() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        ).unwrap();
        let owner = multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let before = owner.snapshot();
        let created = event("meeting", time(5, 9, 30), time(5, 10, 15), false, None);
        let saved_at = time(4, 12, 0);
        let id = owner.mutate_if_current(&before, super::CalendarMutation::Create(created), saved_at, || true)
            .unwrap().unwrap();
        let saved = owner.snapshot();
        let receipt = super::saved_editor_receipt(saved.clone(), &id, saved_at, date(5), AgendaMode::Day).unwrap();
        let enter = super::month::editor_source;
        let (mut selected, occurrence) = enter(&saved, date(5), AgendaMode::Day, Some(&receipt)).unwrap().unwrap();
        assert_eq!(selected.id, id);
        assert_eq!(occurrence.start, time(5, 9, 30));
        assert!(super::saved_editor_receipt(before, &id, saved_at, date(5), AgendaMode::Day).is_none());
        assert!(super::saved_editor_receipt(saved.clone(), "other", saved_at, date(5), AgendaMode::Day).is_none());
        selected.start = time(6, 10, 0);
        selected.end = Some(time(6, 10, 45));
        let edited_at = time(4, 12, 5);
        let edit = super::CalendarMutation::Edit {
            occurrence, scope: super::RecurrenceScope::All, event: selected,
        };
        let edited_id = owner.mutate_if_current(&saved, edit, edited_at, || true).unwrap().unwrap();
        let edited = owner.snapshot();
        assert!(enter(&edited, date(5), AgendaMode::Day, Some(&receipt)).is_err());
        assert!(super::saved_editor_receipt(edited.clone(), &id, saved_at, date(5), AgendaMode::Day).is_none());
        let moved = super::saved_editor_receipt(edited.clone(), &edited_id, edited_at, date(5), AgendaMode::Day).unwrap();
        assert_eq!(moved.selected_day, date(6));
        assert_eq!(enter(&edited, date(6), AgendaMode::Day, Some(&moved)).unwrap().unwrap().1.start, time(6, 10, 0));
        owner.shutdown();
    }

    #[test]
    fn calendar_details_snooze_validates_range_and_preserves_occurrence() {
        let event = event("meeting", time(5, 9, 30), time(5, 10, 15), false, None);
        let instance = agenda_instances(&[event], date(5), AgendaMode::Day).remove(0);
        assert_eq!(super::details_time(&instance), "2026-12-05 09:30 – 2026-12-05 10:15");
        for (input, expected) in [("1", 1), (" 15 ", 15), ("1440", 1440)] {
            let super::CalendarMutation::Snooze { occurrence, minutes } =
                super::snooze_mutation(&instance, input).unwrap() else { panic!("expected snooze") };
            assert_eq!(minutes, expected);
            assert!(same_occurrence(&occurrence, &instance));
        }
        for input in ["", "0", "-1", "1.5", "bad", "1441", "99999999999999999999999"] {
            assert!(super::snooze_mutation(&instance, input).is_err());
        }
        let mut all_day = instance;
        all_day.all_day = true;
        assert_eq!(super::details_time(&all_day), "2026-12-05 (all day)");
    }

    #[test]
    fn calendar_details_rebinds_original_after_duplicate_and_closes_on_snooze() {
        use super::{CalendarMutation, rebound_duplicate_receipt};
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        ).unwrap();
        let owner = multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let source = event("meeting", time(5, 23, 50), time(6, 0, 10), false, None);
        owner.mutate_if_current(&owner.snapshot(), CalendarMutation::Create(source), time(4, 12, 0), || true).unwrap();
        let snapshot = owner.snapshot();
        // A Week row can originate in a range anchored before the occurrence.
        let (range_start, range_end) = agenda_range(date(4), AgendaMode::Week).unwrap();
        let instance = agenda_instances(&snapshot.events, date(4), AgendaMode::Week).remove(0);
        let original = AgendaReceipt { snapshot, selected_day: date(4), mode: AgendaMode::Week,
            range_start, range_end, instance };
        let duplicated_at = time(4, 12, 1);
        let duplicate_id = owner.mutate_if_current(&original.snapshot,
            CalendarMutation::Duplicate { occurrence: original.instance.clone() }, duplicated_at, || true).unwrap().unwrap();
        let duplicated = owner.snapshot();
        let retained = rebound_duplicate_receipt(&original, duplicated.clone(), &duplicate_id, duplicated_at).unwrap();
        assert_eq!(retained.instance.source_event_id, "meeting");
        assert_eq!(retained.selected_day, date(5));
        assert!(same_occurrence(&retained.instance, &original.instance));
        assert!(!details_receipt_is_current(&duplicated, date(5), AgendaMode::Week, &original));
        assert!(rebound_duplicate_receipt(&original, duplicated.clone(), "meeting", duplicated_at).is_none());
        assert!(rebound_duplicate_receipt(&original, original.snapshot.clone(), &duplicate_id, duplicated_at).is_none());

        let again_at = time(4, 12, 2);
        let again_id = owner.mutate_if_current(&duplicated, CalendarMutation::Duplicate {
            occurrence: retained.instance.clone(),
        }, again_at, || true).unwrap().unwrap();
        let duplicated_again = owner.snapshot();
        let retained_again = rebound_duplicate_receipt(&retained, duplicated_again.clone(), &again_id, again_at).unwrap();
        assert!(same_occurrence(&retained_again.instance, &original.instance));
        // A later snapshot cannot authorize an earlier duplicate completion.
        assert!(rebound_duplicate_receipt(&original, duplicated_again.clone(), &duplicate_id, duplicated_at).is_none());

        let snoozed_at = time(4, 12, 3);
        let source_id = owner.mutate_if_current(&duplicated_again,
            CalendarMutation::Snooze { occurrence: retained_again.instance.clone(), minutes: 15 }, snoozed_at, || true).unwrap().unwrap();
        let snoozed = owner.snapshot();
        let source = unique_event(&snoozed, &retained_again.instance).unwrap();
        assert_eq!(source.id, source_id);
        assert_eq!(source.start, time(6, 0, 5));
        assert_eq!(source.end, Some(time(6, 0, 25)));
        assert!(!multi_launcher::plugins::calendar::calendar_occurrence_is_current(
            source, retained_again.instance.start, Some(retained_again.instance.end)));
        assert!(!details_receipt_is_current(&snoozed, date(5), AgendaMode::Week, &retained_again));
        assert!(rebound_duplicate_receipt(&retained_again, snoozed, &source_id, snoozed_at).is_none());
        owner.shutdown();
    }

    #[test]
    fn calendar_details_snoozes_the_selected_later_series_occurrence() {
        use super::CalendarMutation;
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        ).unwrap();
        let owner = multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let rule = RecurrenceRule { frequency: RecurrenceFrequency::Daily, interval: 1,
            weekly_days: vec![], nth_weekday: None, end: RecurrenceEnd::Never, custom_unit: None };
        let source = event("series", time(2, 23, 50), time(3, 0, 10), false, Some(rule));
        owner.mutate_if_current(&owner.snapshot(), CalendarMutation::Create(source), time(1, 12, 0), || true).unwrap();
        let snapshot = owner.snapshot();
        let (range_start, range_end) = agenda_range(date(5), AgendaMode::Day).unwrap();
        let instance = agenda_instances(&snapshot.events, date(5), AgendaMode::Day).into_iter()
            .find(|instance| instance.start.date() == date(5)).unwrap();
        let original = AgendaReceipt { snapshot, selected_day: date(5), mode: AgendaMode::Day,
            range_start, range_end, instance };
        let saved_at = time(1, 12, 1);
        let id = owner.mutate_if_current(&original.snapshot, CalendarMutation::Snooze {
            occurrence: original.instance.clone(), minutes: 15,
        }, saved_at, || true).unwrap().unwrap();
        let snoozed = owner.snapshot();
        let source = unique_event(&snoozed, &original.instance).unwrap();
        assert_eq!(source.id, id);
        assert_eq!(source.start, time(3, 0, 5));
        assert!(!multi_launcher::plugins::calendar::calendar_occurrence_is_current(
            source, original.instance.start, Some(original.instance.end)));
        assert!(!details_receipt_is_current(&snoozed, date(5), AgendaMode::Day, &original));
        owner.shutdown();
    }

    #[test]
    fn reopening_preserves_editor_and_inflight_mutation() {
        assert!(preserve_calendar_presentation(true, true, false));
        assert!(preserve_calendar_presentation(true, false, true));
        assert!(!preserve_calendar_presentation(true, false, false));
        assert!(!preserve_calendar_presentation(false, true, true));
    }

    #[::core::prelude::v1::test]
    fn transfer_requires_an_idle_current_calendar_and_revokes_old_callbacks() {
        assert!(calendar_transfer_allowed(true, true, false, false, false, false, false, false));
        for blocker in 0..6 {
            let mut flags = [false; 6];
            flags[blocker] = true;
            assert!(!calendar_transfer_allowed(true, true, flags[0], flags[1], flags[2], flags[3], flags[4], flags[5]));
        }
        assert!(!calendar_transfer_allowed(false, true, false, false, false, false, false, false));
        assert!(!calendar_transfer_allowed(true, false, false, false, false, false, false, false));
        let owner = super::utility_mount::MountOwner::default();
        let attached = owner.attach();
        let popup = owner.attach();
        assert!(!attached.is_current());
        assert!(popup.is_current());
        let docked = owner.attach();
        assert!(!popup.is_current());
        assert!(docked.is_current());
    }

    #[::core::prelude::v1::test]
    fn calendar_position_is_independent_of_presentation_receipts() {
        let owner = super::utility_mount::MountOwner::default();
        let day = date(17);
        let mode = AgendaMode::Week;
        let range = super::agenda_range(day, mode);
        let _attached = owner.attach();
        let _popup = owner.attach();
        let _docked = owner.attach();
        assert_eq!(super::agenda_range(day, mode), range);
    }

    #[::core::prelude::v1::test]
    fn editor_confirmation_rejects_stale_save_and_discard_actions() {
        use super::{editor_action_allowed, EditorAction};
        assert!(editor_action_allowed(false, false, EditorAction::Cancel));
        assert!(!editor_action_allowed(false, false, EditorAction::Discard));
        assert!(!editor_action_allowed(false, true, EditorAction::Repeat(true)));
        assert!(editor_action_allowed(false, true, EditorAction::Keep));
        assert!(editor_action_allowed(false, true, EditorAction::Discard));
        assert!(!editor_action_allowed(true, false, EditorAction::Cancel));
        assert!(!editor_action_allowed(true, true, EditorAction::Discard));
    }

    #[test]
    fn delayed_open_requires_original_revision_and_unrevoked_lease() {
        let lease = std::sync::atomic::AtomicBool::new(true);
        assert!(open_stamp_current(&lease, 7, 7));
        assert!(!open_stamp_current(&lease, 7, 8));
        lease.store(false, std::sync::atomic::Ordering::Release);
        assert!(!open_stamp_current(&lease, 7, 7));
    }

    #[::core::prelude::v1::test]
    fn calendar_open_terminal_cannot_restore_after_gesture_or_host_replacement() {
        let current = super::calendar_open_terminal_current;
        assert!(current(true, true, true, true, true, true));
        assert!(!current(false, true, true, true, true, true));
        assert!(!current(true, false, true, true, true, true));
        assert!(!current(true, true, false, true, true, true));
        assert!(!current(true, true, true, false, true, true));
        assert!(!current(true, true, true, true, false, true));
        // A later gesture can retain the same query after the write succeeds.
        assert!(!current(true, true, true, true, true, false));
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
    fn calendar_direct_find_and_upcoming_without_omni() {
        use multi_launcher::commands::{Command, QueryPolicy, ResultsPolicy, parse_action};
        let enabled = HashSet::from(["calendar".to_owned()]);
        let events = [event("Weekly fixture", time(10, 9, 0), time(10, 10, 0), false, None)];
        for query in ["cal find Weekly fixture", "cal upcoming"] {
            let action = super::search_providers::CalendarBare.search(query).pop().unwrap();
            assert!(current_provider(query, &action, Some(&enabled), None));
            let Command::Calendar(command) = parse_action(&action).unwrap() else { panic!() };
            let outcome = super::calendar_results::query_outcome(command, &events, time(9, 9, 0)).unwrap();
            assert_eq!(outcome.query, QueryPolicy::Set(query.into()));
            let ResultsPolicy::Replace(rows) = outcome.results else { panic!() };
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].action, "calendar:jump:2026-12-10");
            assert!(!current_provider(query, &rows[0], Some(&enabled), None));
        }
    }

    #[test]
    fn calendar_direct_stock_routes_match_exact_actions() {
        let enabled = HashSet::from(["calendar".to_owned()]);
        let disabled = std::collections::HashMap::from([("calendar".to_owned(), Vec::new())]);
        for query in ["cal", "CaL day", "cal week", "cal month", "cal upcoming", "cal find Weekly fixture"] {
            let mut action = multi_launcher::plugins::calendar::CalendarPlugin.search(query).pop().unwrap();
            assert!(current_provider(query, &action, Some(&enabled), None), "{query}");
            assert!(!current_provider(query, &action, Some(&enabled), Some(&disabled)));
            action.label.push('!');
            assert!(!current_provider(query, &action, Some(&enabled), None));
        }
    }

    #[test]
    fn calendar_direct_excludes_mutating_and_incomplete_commands() {
        for query in ["cal add tomorrow 10:00 meeting", "cal snooze 5m x", "cal jump today",
            "cal day x", "cal upcoming later", "cal default", "cal finder", "cal find  ",
            "cal find after:nonsense", "calweek", "calendar", "cal open"] {
            assert!(super::search_providers::CalendarBare.search(query).is_empty(), "{query}");
        }
    }

    #[test]
    fn calendar_direct_view_routes_preserve_bare_gesture_boundary() {
        use super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        for view in ["day", "week", "month"] {
            let query = format!("cal {view}");
            let action = super::search_providers::CalendarBare.search(&query).pop().unwrap();
            assert_eq!(super::requested_view_toast(&action), Some(format!("Opened calendar ({view} view)")));
            let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("calendar".into()),
                display_label: None, hide_description: false };
            let results = LauncherSearchResults { generation: 3, query: query.clone(),
                actions: vec![row.clone()], ..Default::default() };
            assert!(!super::bare_open_row_current(&results, &query, &row, 3, None, None));
        }
    }

    #[test]
    fn gesture_bare_open_requires_exact_first_published_row() {
        use super::{bare_open_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let action = multi_launcher::plugins::calendar::CalendarPlugin.search("cal").pop().unwrap();
        let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("calendar".into()),
            display_label: None, hide_description: false };
        let mut results = LauncherSearchResults { generation: 7, query: "CaL".into(),
            actions: vec![row.clone()], ..Default::default() };
        assert!(bare_open_row_current(&results, "CaL", &row, 7, None, None));
        assert!(!bare_open_row_current(&results, "CaL", &row, 8, None, None));
        assert!(!bare_open_row_current(&results, "cal", &row, 7, None, None));
        assert!(!bare_open_row_current(&results, "CaL", &row, 7, Some(&HashSet::new()), None));
        let mut other = row.clone();
        other.origin = LauncherResultOrigin::Saved;
        results.actions.insert(0, other.clone());
        assert!(!bare_open_row_current(&results, "CaL", &row, 7, None, None));
        assert!(!bare_open_row_current(&results, "CaL", &other, 7, None, None));
        results.actions[0] = row.clone();
        results.actions[0].action.action = "calendar:open:week".into();
        assert!(!bare_open_row_current(&results, "CaL", &results.actions[0], 7, None, None));
    }

    #[test]
    fn gesture_calendar_state_write_rejects_replaced_owner_or_snapshot() {
        use super::{OpenAuthority, OwnerSlot};
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json")).unwrap();
        std::fs::create_dir(temp.path().join("calendar")).unwrap();
        let events = temp.path().join("calendar/events.json");
        std::fs::write(&events, b"[]").unwrap();
        let owner = multi_launcher::plugins::calendar::CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let slot: OwnerSlot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let authority = OpenAuthority { slot: slot.clone(), owner: owner.clone(), snapshot: snapshot.clone() };
        let now = date(17).and_hms_opt(9, 30, 0).unwrap();
        assert!(authority.current());
        let held_slot = slot.lock().unwrap();
        assert!(!authority.current());
        drop(held_slot);
        assert!(authority.current());
        owner.write_state_if_current(&snapshot, now.date(), now, || authority.current()).unwrap();
        let state = temp.path().join("calendar/state.json");
        let written = std::fs::read(&state).unwrap();
        *slot.lock().unwrap() = None;
        assert!(!authority.current());
        assert!(owner.write_state_if_current(&snapshot, now.date(), now, || authority.current()).is_err());
        assert_eq!(std::fs::read(&state).unwrap(), written);
        *slot.lock().unwrap() = Some(Ok(owner.clone()));
        std::fs::write(events, b"invalid").unwrap();
        owner.refresh().unwrap();
        assert!(!authority.current());
        assert!(owner.write_state_if_current(&snapshot, now.date(), now, || authority.current()).is_err());
        assert_eq!(std::fs::read(state).unwrap(), written);
        owner.shutdown();
    }

    #[test]
    fn month_markers_follow_recurring_agenda_and_deduplicate_shared_dates() {
        let weekly = RecurrenceRule {
            frequency: RecurrenceFrequency::Weekly,
            interval: 1,
            weekly_days: vec![Weekday::Wed],
            nth_weekday: None,
            end: RecurrenceEnd::Never,
            custom_unit: None,
        };
        let events = [
            event("weekly", time(2, 11, 0), time(2, 11, 20), false, Some(weekly)),
            event("other", time(16, 9, 0), time(16, 9, 30), false, None),
        ];
        let markers = super::month::marker_dates(&events, date(1));
        assert_eq!(markers, [date(2), date(9), date(16), date(23), date(30)]);
        assert_eq!(agenda_instances(&events, markers[2], AgendaMode::Day).len(), 2);
        assert_eq!(agenda_instances(&events, markers[2], AgendaMode::Week).len(), 2);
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
        let source = super::month::editor_source;
        assert!(source(&snapshot, occurrence_day, AgendaMode::Week, None).unwrap().is_none());
        let (selected, occurrence) =
            source(&snapshot, occurrence_day, AgendaMode::Week, Some(&receipt)).unwrap().unwrap();
        assert_eq!(selected.title, "Meeting");
        assert!(same_occurrence(&occurrence, &receipt.instance));
        assert!(source(&snapshot, day, AgendaMode::Week, Some(&receipt)).is_err());
        assert!(source(&snapshot, occurrence_day, AgendaMode::Day, Some(&receipt)).is_err());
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
        for (pending, live, retire) in [
            (true, Some(&changed_snapshot), false),
            (true, None, false),
            (false, Some(&changed_snapshot), true),
            (false, None, true),
            (false, Some(&snapshot), false),
        ] {
            assert_eq!(super::retire_stale_details(pending, live, occurrence_day, AgendaMode::Week, &receipt), retire);
        }
        assert!(source(&changed_snapshot, occurrence_day, AgendaMode::Week, Some(&receipt)).is_err());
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
