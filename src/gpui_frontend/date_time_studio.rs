//! Retained Between mode for the G16 Date & Time Studio.
use super::*;
use chrono::{Datelike as _, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::date_arithmetic::{
    DateBetweenEndpoint, DateBetweenRequest, DateBetweenResult, DateValue, evaluate_between,
};

mod jump;
mod offset_zones;
mod schedule;
mod unit_chooser;
pub(super) use schedule::ScheduleReceipt;

const DESCRIPTION: &str = "Compare two calendar dates or local date-times. The calendar span uses clipped complete months plus an exact remainder.";
const BETWEEN_BODY: &str = "date-time-studio-between";
const START_DATE_ROW: &str = "date-time-studio-between-start-date";
const END_DATE_ROW: &str = "date-time-studio-between-end-date";
const INCLUDE_TIMES_ID: &str = "date-time-studio-between-include-times";
const START_TIME_ROW: &str = "date-time-studio-between-start-time";
const END_TIME_ROW: &str = "date-time-studio-between-end-time";
const DURATION_ID: &str = "date-time-studio-between-duration";
const DAYS_WEEKS_ID: &str = "date-time-studio-between-days-weeks";
const CALENDAR_SPAN_ID: &str = "date-time-studio-between-calendar-span";
const VALIDATION_ID: &str = "date-time-studio-between-validation";

struct GestureDateStudioOpen {
    receipt: gesture_query::GestureDateStudioReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalDateStudioOpen {
    owner: EntityId,
    created_session: bool,
    mount: utility_mount::MountReceipt,
}

fn date_gesture_popup_current(view: &BetweenPresenter, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<BetweenPresenter>) -> bool {
    let contexts = window.context_stack();
    date_gesture_popup_allowed(
        mount.is_current() && mount.matches(&view.mount) && view.mounted(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native),
        !view.rehosting && !view.composing(cx),
        window.has_active_dialog(cx) || context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog"),
        window.has_active_prompt(), context_stack_has_primary(&contexts, "PopupMenu"))
}

fn date_gesture_popup_allowed(mounted: bool, native: bool, idle: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && idle && !modal && !prompt && !menu
}

fn date_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, retired: bool) -> bool {
    current == Some(owner) && retired
}

fn refresh_current(receipt: &utility_mount::MountReceipt, mounted: &utility_mount::MountReceipt, authorized: bool) -> bool {
    authorized && receipt.is_current() && receipt.matches(mounted)
}

fn editor_current<T: PartialEq>(current: Option<&T>, emitting: &T) -> bool {
    current == Some(emitting)
}

fn close_window_ready(active: bool, prompt: bool, dialog: bool) -> bool {
    active && !prompt && !dialog
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BetweenDraft {
    start_date: String,
    end_date: String,
    include_times: bool,
    start_time: String,
    end_time: String,
}

#[derive(Clone, Copy)]
enum Field {
    StartDate,
    EndDate,
    StartTime,
    EndTime,
}

impl BetweenDraft {
    fn field(&mut self, field: Field) -> &mut String {
        match field {
            Field::StartDate => &mut self.start_date,
            Field::EndDate => &mut self.end_date,
            Field::StartTime => &mut self.start_time,
            Field::EndTime => &mut self.end_time,
        }
    }
}

/// Durable draft and current calculated result, retained by RootWindow across
/// warm remounts. A remounted body recreates only its window-local inputs.
#[derive(Clone, Debug, PartialEq)]
struct BetweenSession {
    reference: NaiveDateTime,
    help_open: bool,
    reference_refreshed: bool,
    draft: BetweenDraft,
    result: Result<DateBetweenResult, String>,
    extra: offset_zones::Draft,
    calendars: [BetweenCalendar; 2],
    copy_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BetweenCalendar {
    month: NaiveDate,
    expanded: bool,
}

#[derive(Clone, Copy)]
enum Endpoint { Start, End }

impl Endpoint {
    fn field(self) -> Field {
        match self { Self::Start => Field::StartDate, Self::End => Field::EndDate }
    }
}

impl BetweenSession {
    pub(super) fn from_reference(reference: NaiveDateTime) -> Self {
        let date = reference.date().format("%Y-%m-%d").to_string();
        let time = format_time(reference.time());
        let draft = BetweenDraft {
            start_date: date.clone(),
            end_date: date,
            include_times: false,
            start_time: time.clone(),
            end_time: time,
        };
        let result = calculate_between(&draft);
        Self {
            reference,
            help_open: false,
            reference_refreshed: false,
            draft,
            result,
            extra: offset_zones::Draft::new(reference),
            calendars: [BetweenCalendar {
                month: reference.date().with_day(1).unwrap_or(reference.date()),
                expanded: false,
            }; 2],
            copy_error: None,
        }
    }

    fn update(&mut self, draft: BetweenDraft) {
        for (index, old, new) in [(0, &self.draft.start_date, &draft.start_date), (1, &self.draft.end_date, &draft.end_date)] {
            if old != new && let Ok(date) = parse_date(new) && let Some(month) = date.with_day(1) {
                self.calendars[index].month = month;
            }
        }
        self.copy_error = None;
        self.reference_refreshed = false;
        self.result = calculate_between(&draft);
        self.draft = draft;
    }

    fn refresh_reference(&mut self, reference: NaiveDateTime) {
        self.reference = reference;
        self.reference_refreshed = true;
    }

    // Commit only the editor that raised this event. A rejected or hidden input
    // cannot leak into a later accepted edit through another editor's snapshot.
    fn edit(&mut self, field: Field, text: String, authorized: bool) -> Option<String> {
        let hidden =
            !self.draft.include_times && matches!(field, Field::StartTime | Field::EndTime);
        let mut draft = self.draft.clone();
        let accepted = draft.field(field);
        if *accepted == text {
            return None;
        }
        if !authorized || hidden {
            return Some(accepted.clone());
        }
        *accepted = text;
        self.update(draft);
        None
    }

    fn copy_difference(&mut self, draft: &BetweenDraft, result: &DateBetweenResult,
        write: impl FnOnce(&str) -> Result<(), String>) {
        if self.extra.mode != offset_zones::Mode::Between || &self.draft != draft
            || self.result.as_ref().ok() != Some(result) { return; }
        let endpoint = |value| match value {
            DateValue::Date(date) => date.format("%A, %B %-d, %Y").to_string(),
            DateValue::DateTime(time) => format!("{} {}", time.date().format("%A, %B %-d, %Y"), format_time(time.time())),
        };
        let text = format!("Between {} and {}: {}; {} days; {}.",
            endpoint(result.first), endpoint(result.second), format_signed_duration(result.exact_duration),
            format_number(result.days), format_calendar_span(result.calendar_span));
        self.copy_error = write(&text).err();
    }

    fn pick_date(&mut self, endpoint: Endpoint, expected: BetweenCalendar, source: &str,
        action: Option<offset_zones::CalendarAction>) -> Option<String> {
        use offset_zones::CalendarAction;
        let calendar = &mut self.calendars[endpoint as usize];
        if self.extra.mode != offset_zones::Mode::Between || *calendar != expected
            || self.draft.field(endpoint.field()).as_str() != source { return None; }
        match action {
            None => calendar.expanded = !calendar.expanded,
            Some(CalendarAction::Month(month)) if calendar.expanded => calendar.month = month,
            Some(CalendarAction::Day(date)) if calendar.expanded && date.with_day(1) == Some(calendar.month) => {
                let text = date.format("%Y-%m-%d").to_string();
                self.edit(endpoint.field(), text.clone(), true);
                return Some(text);
            }
            _ => {}
        }
        None
    }
}

impl Default for BetweenSession {
    fn default() -> Self {
        Self::from_reference(Local::now().naive_local())
    }
}

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::DateTimeStudio;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 900.,
    height: 720.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.,
    height: 360.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

#[derive(Default)]
pub(super) struct Host {
    owner: utility_mount::MountOwner,
    session: Option<Arc<Mutex<BetweenSession>>>,
    pub(super) view: Option<Entity<BetweenPresenter>>,
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}

impl Host {
    // Freeze the reference only on the first open. Each later attachment gets
    // fresh window-local inputs and a new receipt for that same accepted draft.
    fn begin_mount(&mut self) -> (Arc<Mutex<BetweenSession>>, utility_mount::MountReceipt) {
        let session = self
            .session
            .get_or_insert_with(|| Arc::new(Mutex::new(BetweenSession::default())));
        (session.clone(), self.owner.attach())
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
        self.view = None;
        if let Some(popup) = self.popup.take() {
            self.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
    }
}

impl utility_host::HostedUtility for BetweenPresenter {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::DateTimeStudio;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "date-time-studio";
    const TITLE: &'static str = "Date & Time Studio";
    const INITIAL: (f32, f32) = (900., 720.);
    const MINIMUM: (f32, f32) = (460., 360.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.date_time_studio.view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.date_time_studio.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.date_time_studio.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.date_time_studio.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.date_time_studio.view.clone() { view.update(cx, |view, cx| {
            if let Ok(mut session) = view.session.lock() { session.extra.error = message; } cx.notify();
        }); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(KEY); }
        else { root.sync_date_studio_mount(cx); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.date_time_studio.view.as_ref().is_some_and(|view| destination.matches(&view.read(cx).mount))
            && root.sync_date_studio_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_date_studio_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, _: &mut Context<RootWindow>) { root.date_time_studio.retire(); root.floating_workspace.unmount(KEY); }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.mount.is_current() }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        if self.gesture_open.is_some() { return self.gesture_source_current(root, window, cx, modal); }
        self.transfer_source.is_some_and(|(host, gesture, popout)| !modal && !self.composing(cx)
            && !window.has_active_prompt() && host == window.window_handle().window_id()
            && checked_native_window(window).ok().flatten() == Some(gesture.source)
            && current_foreground_identity() == Some(gesture.source.identity)
            && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
            && !root.restart_admission.is_fenced())
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.popout && self.rehosting && self.mount.is_current()
            && self.gesture_open_current(root, cx)
            && root.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host && popup.native == self.native)
            && self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity))
    }
    fn close_blocked(&self, cx: &App) -> bool { self.rehosting || self.composing(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.date_time_studio.view.as_ref().is_some_and(|view| { let v = view.read(cx); v.mount.is_current() && v.popout && v.host == id })
            && root.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.root.upgrade().is_none() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.mount.is_current() && self.host == id && self.popout == popout }
    fn replace(&mut self, _: AnyWindowHandle, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_host(window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.transfer_source = None; }
        if !value && self.provisional_open.is_some() {
            if self.popout { self.gesture_open = None; self.provisional_open = None; }
            else { self.rollback_gesture_open(cx); }
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        if self.mount.is_current() && let Ok(mut session) = self.session.lock() { session.extra.error = value; }
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        if let Ok(mut session) = self.session.lock() { session.extra.error = value; }
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_start(window, cx); }
    fn shutdown(&mut self, _: &mut Context<Self>) { self.owner.retire(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl RootWindow {
    #[cfg(windows)]
    pub(super) fn open_gesture_date_studio(&mut self, receipt: gesture_query::GestureDateStudioReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        if !receipt.current(self, cx) || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility, source.revision, Some(native), false) { return; }

        let existing = self.date_time_studio.view.clone();
        if let Some(popup) = &self.date_time_studio.popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || state.composing(cx) || !state.mounted(popup.window.window_id(), true) { return; }
            let mount = state.mount.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx|
                date_gesture_popup_current(view, &mount, target, window, cx)).unwrap_or(false);
            if !target_current || !receipt.current(self, cx)
                || !self.date_time_studio.view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.date_time_studio.popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let guard = Arc::new(AtomicU64::new(1));
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&guard, 1, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.date_studio_source_retained(&source, cx)
                    && root.date_time_studio.view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.date_time_studio.popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if date_gesture_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { view.focus_start(window, cx); }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            state.rehosting || state.gesture_open.is_some() || state.composing(cx)
                || !state.mounted(window.window_handle().window_id(), false)
                || !state.mount().is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        if let Some(view) = existing {
            self.floating_workspace.raise(KEY);
            view.update(cx, |view, cx| view.focus_start(window, cx));
            cx.notify();
            return;
        }
        let popout = UtilityToolKey::parse("date-time-studio").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        let created_session = self.date_time_studio.session.is_none();
        let (session, mount) = self.date_time_studio.begin_mount();
        let root = cx.weak_entity();
        let owner = self.date_time_studio.owner.clone();
        let controller = self.search_jump_mode.fresh();
        let view = cx.new(|cx| BetweenPresenter::new(root, session, owner, mount, controller, window, cx));
        self.date_time_studio.view = Some(view.clone());
        if !popout {
            self.sync_date_studio_mount(cx);
            self.floating_workspace.raise(KEY);
            view.update(cx, |view, cx| view.focus_start(window, cx));
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |view, cx| {
            view.rehosting = true;
            view.provisional_open = Some(ProvisionalDateStudioOpen { owner: cx.entity().entity_id(), created_session, mount: view.mount.clone() });
            view.gesture_open = Some(GestureDateStudioOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard });
            view.mount.clone()
        });
        // The Gesture caller still holds the root Window lease. The cold host
        // rechecks that window through its handle, so start after this lease ends.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && {
                    let view = view.read(cx);
                    view.rehosting && !view.popout && mount.matches(&view.mount) && view.gesture_open_current(root, cx)
                };
                if current {
                    root.start_hosted_rehost::<BetweenPresenter>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) && ((!view.rehosting && !view.popout) || !current) {
                        view.rehosting = false;
                        view.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn sync_date_studio_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.date_time_studio.view.as_ref()?.read(cx);
        if view.popout { return None; }
        let mount = view.mount()?;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((16., 16.)));
        }
        Some(mount)
    }
    pub(super) fn open_date_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if self.date_time_studio.popup.is_some() {
            self.reveal_hosted_popup::<BetweenPresenter>(window, cx);
            return;
        }
        let view = if let Some(view) = &self.date_time_studio.view {
            view.clone()
        } else {
            let (session, receipt) = self.date_time_studio.begin_mount();
            let root = cx.weak_entity();
            let owner = self.date_time_studio.owner.clone();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| BetweenPresenter::new(root, session, owner, receipt, controller, window, cx));
            self.date_time_studio.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.update(cx, |view, cx| view.focus_start(window, cx));
        let prefers_popup = UtilityToolKey::parse("date-time-studio").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if prefers_popup {
            let weak = view.downgrade();
            window.defer(cx, move |window, app| { let _ = weak.update(app, |view, cx| view.request_rehost(window, cx)); });
        }
        cx.notify();
    }

    pub(super) fn focus_date_studio(
        &mut self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.date_time_studio.popup.is_some() {
            self.reveal_hosted_popup::<BetweenPresenter>(window, cx);
            return;
        }
        if let Some(view) = &self.date_time_studio.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_date_studio(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !close_window_ready(window.is_window_active(), window.has_active_prompt(), window.has_active_dialog(cx)) {
            return false;
        }
        let Some(view) = self.date_time_studio.view.as_ref() else {
            return false;
        };
        let (popout, native, composing, rehosting, accepts, host, mount) = {
            let presenter = view.read(cx);
            (presenter.popout, presenter.native, presenter.composing(cx), presenter.rehosting,
             presenter.accepts_mount(receipt), presenter.host, presenter.mount())
        };
        if popout {
            if composing || rehosting || !accepts
                || !self.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == window.window_handle().window_id() && popup.native == native)
                || native.is_none_or(|native| checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity))
            { return false; }
            self.drain_host_geometry::<BetweenPresenter>(cx, false);
            window.remove_window();
            return true;
        }
        if !accepts
            || composing || rehosting
            || host != window.window_handle().window_id()
            || !mount
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.date_time_studio.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_date_studio_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self
            .date_time_studio
            .view
            .as_ref()
            .map(|view| view.read(cx))
        else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || [
                &view.start_date,
                &view.end_date,
                &view.start_time,
                &view.end_time,
            ]
            .iter()
            .any(|input| input.read(cx).has_active_composition())
            || view.extra.has_composition(cx)
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_date_studio(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) struct BetweenPresenter {
    jump: jump::Jump,
    unit_chooser: Option<unit_chooser::Chooser>,
    unit_popup_focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    pub(super) host: WindowId,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    session: Arc<Mutex<BetweenSession>>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    gesture_open: Option<GestureDateStudioOpen>,
    provisional_open: Option<ProvisionalDateStudioOpen>,
    start_date: Entity<InputState>,
    end_date: Entity<InputState>,
    start_time: Entity<InputState>,
    end_time: Entity<InputState>,
    _subscriptions: [Subscription; 4],
    extra: offset_zones::Inputs,
    _extra_subscriptions: Vec<Subscription>,
}

impl BetweenPresenter {
    fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount)
                && root.date_time_studio.view.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }

    fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_some_and(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && self.rehosting && !self.composing(cx) && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) { return; }
        let host = self.host;
        let native = self.native;
        let session = self.session.clone();
        self.owner.retire();
        self.gesture_open = None;
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.date_time_studio.view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !retired.is_current() && retired.matches(&view.mount)
                });
                if !date_gesture_restore_current(open.owner, root.date_time_studio.view.as_ref().map(|view| view.entity_id()), owns) { return; }
                root.date_time_studio.view = None;
                if open.created_session && root.date_time_studio.session.as_ref().is_some_and(|s| Arc::ptr_eq(s, &session)) {
                    root.date_time_studio.session = None;
                }
                root.floating_workspace.unmount(KEY);
                if root.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == host && popup.native == native)
                    && let Some(popup) = root.date_time_studio.popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.date_time_studio.retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.date_time_studio.retiring.retain(|item| item.window.window_id() != host));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
    }

    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.mount.is_current() && self.host == id && self.popout == popout
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        [&self.start_date, &self.end_date, &self.start_time, &self.end_time]
            .iter().any(|input| input.read(cx).has_active_composition()) || self.extra.has_composition(cx)
    }

    fn flush_inputs(&self, cx: &App) -> bool {
        let Ok(mut session) = self.session.lock() else { return false; };
        for (field, input) in [(Field::StartDate, &self.start_date), (Field::EndDate, &self.end_date),
            (Field::StartTime, &self.start_time), (Field::EndTime, &self.end_time)] {
            if session.edit(field, input.read(cx).value().to_string(), true).is_some() { return false; }
        }
        self.extra.flush(&mut session, cx);
        true
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || self.composing(cx) || !self.current(window, cx) || !self.flush_inputs(cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native.filter(|native| native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)) else { return; };
        let gesture = hash_dock::Gesture { source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) };
        let mount = self.mount.clone();
        let target = !self.popout;
        self.rehosting = true;
        self.transfer_source = Some((self.host, gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<BetweenPresenter>(target, Some(gesture), mount, None, None, cx));
        }).detach();
        cx.notify();
    }

    fn replace_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (rehosting, transfer, popout) = (self.rehosting, self.transfer_source, self.popout);
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.mount));
        let mount = self.owner.attach();
        let mut next = Self::new(self.root.clone(), self.session.clone(), self.owner.clone(), mount, self.jump.core.controller.fresh(), window, cx);
        next.rehosting = rehosting;
        next.transfer_source = transfer;
        next.popout = popout;
        next.gesture_open = self.gesture_open.take();
        next.provisional_open = self.provisional_open.take();
        if owns_provisional && let Some(open) = next.provisional_open.as_mut() { open.mount = next.mount.clone(); }
        *self = next;
        cx.notify();
    }

    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<Mutex<BetweenSession>>,
        owner: utility_mount::MountOwner,
        mount: utility_mount::MountReceipt,
        controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = session
            .lock()
            .map(|session| session.draft.clone())
            .unwrap_or_else(|_| empty_draft());
        let start_date = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD")
                .default_value(draft.start_date.clone())
        });
        let end_date = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD")
                .default_value(draft.end_date.clone())
        });
        let start_time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(draft.start_time.clone())
        });
        let end_time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(draft.end_time.clone())
        });
        let subscriptions = [
            (&start_date, Field::StartDate),
            (&end_date, Field::EndDate),
            (&start_time, Field::StartTime),
            (&end_time, Field::EndTime),
        ]
        .map(|(input, field)| {
            cx.subscribe_in(
                input,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.update_session(field, editor, window, cx);
                    }
                },
            )
        });
        let extra = offset_zones::Inputs::new(&session, window, cx);
        let extra_subscriptions = extra.subscribe(window, cx);
        let focus = cx.focus_handle();
        Self {
            root,
            host: window.window_handle().window_id(),
            unit_chooser: None,
            unit_popup_focus: cx.focus_handle(),
            jump: jump::Jump::new(controller, &focus, window, cx),
            focus,
            resize_focus: cx.focus_handle(),
            session,
            owner,
            mount,
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transfer_source: None,
            gesture_open: None,
            provisional_open: None,
            start_date,
            end_date,
            start_time,
            end_time,
            _subscriptions: subscriptions,
            extra,
            _extra_subscriptions: extra_subscriptions,
        }
    }

    pub(super) fn accepts_mount(&self, mount: &utility_mount::MountReceipt) -> bool {
        self.mount.is_current() && self.mount.matches(mount)
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if self.extra.focus_first(&self.session, window, cx) {
                return;
            }
            self.start_date.focus_handle(cx).focus(window, cx);
        }
    }

    // Only input delivery can read RootWindow. The host can already hold a
    // mutable root lease while attaching, focusing or rendering this presenter.
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        self.host == window.window_handle().window_id()
            && !self.rehosting
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                (if self.popout {
                    root.date_time_studio.popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host && popup.native == self.native)
                        && json_utility::native_host_current(&root.root_visibility, root.root_visibility.request_revision.load(Ordering::Acquire), self.native, true)
                } else { root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx) })
                    && !root.restart_admission.is_fenced()
                    && root.date_time_studio.view.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
            })
    }

    fn studio_help(&self, cx: &Context<Self>) -> AnyElement {
        let open = self.session.lock().is_ok_and(|session| session.help_open);
        let mount = self.mount.clone();
        let button = Button::new("date-studio-help").small()
            .label(if open { "▾ Date & Time Studio help" } else { "▸ Date & Time Studio help" })
            .on_click(cx.listener(move |view, _, window, cx| {
                if !refresh_current(&mount, &view.mount, view.current(window, cx)) { return; }
                if let Ok(mut session) = view.session.lock() && session.help_open == open {
                    session.help_open = !open;
                    cx.notify();
                }
            }));
        div().flex().flex_col().items_start().gap_1().max_w_full()
            .child(self.jump.button("help", button, cx))
            .when(open, |body| body
                .child(Label::new("Type a date or choose it on the calendar. Enter local times with the keyboard."))
                .child(Label::new("Named zones use offline IANA rules. Choose which occurrence of a repeated time to use. Skipped times are invalid."))
                .child(Label::new("Refresh now updates the frozen reference. Schedule preview creates no events or alarms.")))
            .into_any_element()
    }

    fn refresh_reference_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let receipt = self.mount.clone();
        self.jump.button("date-studio-refresh", Button::new("date-studio-refresh").small().label("Refresh now")
            .on_click(move |_, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !refresh_current(&receipt, &view.mount, view.current(window, cx)) { return; }
                    let now = Local::now().naive_local();
                    if let Ok(mut session) = view.session.lock() { session.refresh_reference(now); }
                    cx.notify();
                });
            }), cx)
    }

    fn update_session(
        &mut self,
        field: Field,
        editor: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_editor = match field {
            Field::StartDate => &self.start_date, Field::EndDate => &self.end_date,
            Field::StartTime => &self.start_time, Field::EndTime => &self.end_time,
        };
        if !editor_current(Some(current_editor), editor) || !self.mount.is_current() || self.host != window.window_handle().window_id() {
            return;
        }
        let text = editor.read(cx).value().to_string();
        let authorized = self.current(window, cx);
        let restore = self
            .session
            .lock()
            .ok()
            .and_then(|mut session| {
                let between = self.extra.between(&session);
                session.edit(field, text, authorized && between)
            });
        if let Some(accepted) = restore {
            editor.update(cx, |state, cx| state.set_value(accepted, window, cx));
        }
        cx.notify();
    }
}

impl BetweenPresenter {
    fn between_time_row(&self, field: Field, cx: &Context<Self>) -> AnyElement {
        let (id, label, input) = match field {
            Field::StartTime => (START_TIME_ROW, "Start time", &self.start_time),
            Field::EndTime => (END_TIME_ROW, "End time", &self.end_time),
            _ => return Empty.into_any_element(),
        };
        let source = input.read(cx).value().to_string();
        let expected = source.clone();
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        time_row(&self.jump, cx, id, label, input, &source, move |value, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !refresh_current(&mount, &view.mount, view.current(window, cx)) || view.composing(cx) { return; }
                let input = match field {
                    Field::StartTime => &view.start_time,
                    Field::EndTime => &view.end_time,
                    _ => return,
                };
                if input.read(cx).value().as_str() != expected.as_str() { return; }
                let accepted = view.session.lock().ok().is_some_and(|mut session| {
                    if session.extra.mode != offset_zones::Mode::Between || !session.draft.include_times
                        || session.draft.field(field).as_str() != expected.as_str() { return false; }
                    session.edit(field, value.clone(), true);
                    true
                });
                if accepted { input.update(cx, |input, cx| input.set_value(value, window, cx)); }
                cx.notify();
            });
        })
    }

    fn between_picker(&self, endpoint: Endpoint, cx: &mut Context<Self>) -> AnyElement {
        let (id, label, editor) = match endpoint {
            Endpoint::Start => (START_DATE_ROW, "Start date", &self.start_date),
            Endpoint::End => (END_DATE_ROW, "End date", &self.end_date),
        };
        let Ok(session) = self.session.lock() else { return Empty.into_any_element(); };
        let calendar = session.calendars[endpoint as usize];
        let source = match endpoint {
            Endpoint::Start => session.draft.start_date.clone(),
            Endpoint::End => session.draft.end_date.clone(),
        };
        drop(session);
        let selected = parse_date(&source).ok();
        let owner = cx.weak_entity();
        let receipt = self.mount.clone();
        let apply = move |action, window: &mut Window, app: &mut App| {
            let _ = owner.update(app, |view, cx| {
                if !refresh_current(&receipt, &view.mount, view.current(window, cx)) || view.composing(cx) { return; }
                let input = match endpoint { Endpoint::Start => &view.start_date, Endpoint::End => &view.end_date };
                if input.read(cx).value().as_str() != source.as_str() { return; }
                let value = view.session.lock().ok().and_then(|mut session| {
                    session.pick_date(endpoint, calendar, &source, action)
                });
                if let Some(value) = value {
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
                cx.notify();
            });
        };
        let toggle = apply.clone();
        let mut row = div().flex().flex_col().items_start().gap_1().w_full().min_w_0()
            .child(input_row(&self.jump, cx, id, label, editor))
            .child(self.jump.button(&format!("{id}-toggle"), Button::new(format!("{id}-toggle")).small().label("Choose date…")
                .accessibility_label(format!("Choose {label}"))
                .on_click(move |_, window, app| toggle(None, window, app)), cx));
        if calendar.expanded {
            let calendar_id = match endpoint {
                Endpoint::Start => "between-start-calendar",
                Endpoint::End => "between-end-calendar",
            };
            row = row.child(offset_zones::calendar_grid(&self.jump, cx, calendar_id, label, calendar.month, selected,
                move |action, window, app| apply(Some(action), window, app)));
        }
        row.into_any_element()
    }

    fn render_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }

        if let Some(body) = self.render_studio_modes(cx) {
            return body.into_any_element();
        }

        let (checked, result, reference, refreshed) = self
            .session
            .lock()
            .map(|session| {
                (
                    session.draft.include_times,
                    Some(session.result.clone().map(|result| (result, session.draft.clone(), session.copy_error.clone()))),
                    Some(session.reference),
                    session.reference_refreshed,
                )
            })
            .unwrap_or((false, None, None, false));
        let owner = cx.weak_entity();
        let toggle = self.jump.focus(INCLUDE_TIMES_ID, cx);
        let include_times = Checkbox::new(INCLUDE_TIMES_ID).track_focus(&toggle)
            .checked(checked)
            .accessibility_label("Include local times")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(checkbox_indicator(checked, cx))
                    .child(
                        Label::new("Include local times").id(format!("{INCLUDE_TIMES_ID}-label")),
                    ),
            )
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.current(window, cx)
                        && let Ok(mut session) = view.session.lock()
                        && session.extra.mode == offset_zones::Mode::Between
                        && session.draft.include_times == checked
                    {
                        let mut draft = session.draft.clone();
                        draft.include_times = state == CheckboxState::Checked;
                        session.update(draft);
                    }
                    cx.notify();
                });
            });

        let mut body = div()
            .id(BETWEEN_BODY)
            .role(Role::Group)
            .aria_label("Date & Time Studio Between")
            .key_context("DateTimeStudioBetween")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .child(self.studio_mode_buttons(cx))
            .child(Label::new("Between").text_size(px(16.)))
            .when_some(reference, |body, reference| {
                body.child(Label::new(format!(
                    "Frozen reference: {}",
                    reference.format("%Y-%m-%d %H:%M:%S%.f")
                )))
            })
            .child(self.refresh_reference_button(cx))
            .child(self.studio_help(cx))
            .when(refreshed, |body| body.child(Label::new("Reference refreshed. Existing inputs are unchanged.")))
            .child(
                Label::new(DESCRIPTION)
                    .id("date-time-studio-between-description")
                    .text_color(cx.theme().muted_foreground),
            )
            .child(self.between_picker(Endpoint::Start, cx))
            .child(self.between_picker(Endpoint::End, cx))
            .child(self.jump.wrap(INCLUDE_TIMES_ID, multi_launcher::launcher::jump_mode::TargetKind::Checkbox, toggle,
                div().flex().items_center().pr(self.jump.gutter(cx)).min_h(px(jump_mode::jump_badge_height(appearance::current(cx).metrics).ceil()+1.)).child(include_times), cx));

        if checked {
            body = body
                .child(self.between_time_row(Field::StartTime, cx))
                .child(self.between_time_row(Field::EndTime, cx));
        }

        match result {
            Some(Ok((result, draft, copy_error))) => {
                let owner = cx.weak_entity();
                let receipt = self.mount.clone();
                body = body
                    .child(
                        Label::new(format_signed_duration(result.exact_duration))
                            .id(DURATION_ID)
                            .text_size(px(16.0)),
                    )
                    .child(
                        Label::new(format!(
                            "{} days · {} weeks",
                            format_number(result.days),
                            format_number(result.weeks),
                        ))
                        .id(DAYS_WEEKS_ID),
                    )
                    .child(
                        Label::new(format_calendar_span(result.calendar_span)).id(CALENDAR_SPAN_ID),
                    )
                    .child(self.jump.button("date-studio-copy-between", Button::new("date-studio-copy-between").small().label("Copy difference")
                        .on_click(move |_, window, app| {
                            let _ = owner.update(app, |view, cx| {
                                if !refresh_current(&receipt, &view.mount, view.current(window, cx)) || view.composing(cx)
                                    || view.start_date.read(cx).value().as_str() != draft.start_date.as_str()
                                    || view.end_date.read(cx).value().as_str() != draft.end_date.as_str()
                                    || (draft.include_times && (view.start_time.read(cx).value().as_str() != draft.start_time.as_str()
                                        || view.end_time.read(cx).value().as_str() != draft.end_time.as_str()))
                                { return; }
                                if let Ok(mut session) = view.session.lock() {
                                    session.copy_difference(&draft, &result,
                                        |text| ArboardClipboardBackend.write_text(text).map_err(|e| e.to_string()));
                                }
                                cx.notify();
                            });
                        }), cx))
                    .when_some(copy_error, |body, error| body.child(Label::new(error).text_color(cx.theme().danger)));
            }
            Some(Err(error)) => {
                body = body.child(
                    Label::new(error)
                        .id(VALIDATION_ID)
                        .text_color(cx.theme().danger),
                );
            }
            None => {
                body = body.child(
                    Label::new("The Between result is temporarily unavailable.")
                        .id(VALIDATION_ID)
                        .text_color(cx.theme().danger),
                );
            }
        }
        div()
            .id("date-time-studio-scroll")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .child(body)
            .into_any_element()
    }
}

impl Render for BetweenPresenter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_stale_unit_chooser();
        self.jump.begin((self.mount.is_current() && !self.rehosting && self.unit_chooser.is_none()).then(|| self.session.lock().ok().map(|session|session.clone())).flatten());
        let presentation = self.jump.button("presentation",
            Button::new("date-studio-popout").small().label(if self.popout { "Dock" } else { "Pop Out" })
                .disabled(self.rehosting).on_click(cx.listener(|view, _, window, cx| view.request_rehost(window, cx))), cx);
        let body = self.render_body(cx);
        div().size_full().min_h_0().min_w_0().flex().flex_col()
            .capture_key_down(cx.listener(Self::close_key))
            .when(self.popout, |element| element.track_focus(&self.focus).key_context("DateTimeStudioPane"))
            .child(presentation)
            .child(body)
            .children(self.jump.publish(cx))
    }
}

fn field_widths(id: &str, font: f32) -> (f32, f32) {
    let em = font.max(14.);
    let editor = match id {
        "studio-zone-targets" => 28.,
        "studio-zone-source" | "studio-schedule-zone" | "studio-anchor" => 20.,
        "studio-schedule-count" | "studio-amount" => 7.,
        // A local time can include seconds and nine fractional digits.
        START_TIME_ROW | END_TIME_ROW | "studio-anchor-time" | "studio-zone-time" | "studio-schedule-time" => 14.,
        _ => 11.,
    };
    ((8.5 * em).ceil(), (editor * em).ceil())
}

fn input_row(
    jump: &jump::Jump, cx: &App,
    id: &'static str,
    label: &'static str,
    input: &Entity<InputState>,
) -> impl IntoElement {
    let metrics = appearance::current(cx).metrics;
    let (label_width, editor_width) = field_widths(id, metrics.body_text_size);
    let gutter = jump.gutter(cx);
    let editor = Input::new(input).small().w_full()
        .h(px(jump_mode::jump_badge_height(metrics).ceil().max(24.))).aria_label(label);
    div()
        .id(id)
        .flex()
        .flex_wrap()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(div().min_w(px(label_width)).max_w_full().flex_shrink_0()
            .child(Label::new(label).id(format!("{id}-label"))))
        .child(div().w(px(editor_width) + gutter).max_w_full().min_w_0()
            .child(jump.wrap(id, multi_launcher::launcher::jump_mode::TargetKind::TextEntry,
                input.focus_handle(cx), div().w_full().pr(gutter).child(editor), cx)))
}

#[derive(Clone, Copy)]
enum TimePart { Hour, Minute }

// The time controls change one component and retain seconds and fractional seconds.
fn step_time(text: &str, part: TimePart, increment: bool) -> Option<String> {
    let time = parse_time(text).ok()?;
    let step = |value: u32, max: u32| {
        if increment { value.checked_add(1).filter(|next| *next <= max) }
        else { value.checked_sub(1) }
    };
    let next = match part {
        TimePart::Hour => time.with_hour(step(time.hour(), 23)?)?,
        TimePart::Minute => time.with_minute(step(time.minute(), 59)?)?,
    };
    Some(format_time(next))
}

fn time_row(
    jump: &jump::Jump, cx: &App, id: &'static str, label: &'static str,
    input: &Entity<InputState>, text: &str,
    apply: impl Fn(String, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let mut row = div().flex().flex_col().gap_1().w_full().min_w_0()
        .child(input_row(jump, cx, id, label, input));
    if let Ok(time) = parse_time(text) {
        let mut controls = div().flex().flex_wrap().items_center().gap_1();
        for (part, name, value) in [(TimePart::Hour, "hour", time.hour()), (TimePart::Minute, "minute", time.minute())] {
            controls = controls.child(Label::new(format!("{} {value:02}", if name == "hour" { "H" } else { "M" }))
                .id(format!("{id}-{name}-value")));
            for (increment, direction, symbol) in [(false, "decrease", "−"), (true, "increase", "+")] {
                let key = format!("{id}-{name}-{direction}");
                let next = step_time(text, part, increment);
                let button = Button::new(key.clone()).small().label(symbol)
                    .accessibility_label(format!("{label} {direction} {name}"));
                if let Some(next) = next {
                    let apply = apply.clone();
                    controls = controls.child(jump.button(&key, button.on_click(move |_, window, app| {
                        apply(next.clone(), window, app);
                    }), cx));
                } else {
                    controls = controls.child(button.disabled(true));
                }
            }
        }
        row = row.child(controls);
    }
    row.into_any_element()
}

fn checkbox_indicator(checked: bool, cx: &App) -> CheckboxIndicator {
    let palette = appearance::current(cx).palette;
    CheckboxIndicator::new()
        .checked(checked)
        .size(px(16.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .when(checked, |indicator| {
            indicator
                .bg(appearance::to_hsla(palette.accent))
                .text_color(appearance::to_hsla(palette.primary_text))
        })
        .flex()
        .items_center()
        .justify_center()
        .child(if checked { "✓" } else { "" })
}

fn empty_draft() -> BetweenDraft {
    BetweenDraft {
        start_date: String::new(),
        end_date: String::new(),
        include_times: false,
        start_time: "09:00".to_owned(),
        end_time: "10:00".to_owned(),
    }
}

fn calculate_between(draft: &BetweenDraft) -> Result<DateBetweenResult, String> {
    let start_date =
        parse_date(&draft.start_date).map_err(|error| format!("Start date: {error}"))?;
    let end_date = parse_date(&draft.end_date).map_err(|error| format!("End date: {error}"))?;
    let (start_time, end_time) = if draft.include_times {
        (
            Some(parse_time(&draft.start_time).map_err(|error| format!("Start time: {error}"))?),
            Some(parse_time(&draft.end_time).map_err(|error| format!("End time: {error}"))?),
        )
    } else {
        (None, None)
    };
    evaluate_between(DateBetweenRequest {
        first: DateBetweenEndpoint {
            value: DateValue::Date(start_date),
            explicit_time: start_time,
        },
        second: DateBetweenEndpoint {
            value: DateValue::Date(end_date),
            explicit_time: end_time,
        },
    })
    .map_err(|error| error.to_string())
}

fn parse_date(input: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(input.trim(), "%Y-%m-%d")
        .map_err(|_| "Use a valid YYYY-MM-DD date.".to_owned())
}

fn parse_time(input: &str) -> Result<NaiveTime, String> {
    ["%H:%M", "%H:%M:%S%.f", "%H:%M:%S"]
        .into_iter()
        .find_map(|format| NaiveTime::parse_from_str(input.trim(), format).ok())
        .ok_or_else(|| "Use HH:MM or HH:MM:SS[.fraction].".to_owned())
}

fn format_time(time: NaiveTime) -> String {
    if time.second() == 0 && time.nanosecond() == 0 {
        return time.format("%H:%M").to_string();
    }
    let value = time.format("%H:%M:%S%.f").to_string();
    let Some((whole, fraction)) = value.split_once('.') else {
        return value;
    };
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{fraction}")
    }
}

fn format_number(value: f64) -> String {
    multi_launcher::common::number_format::format_number(value)
        .unwrap_or_else(|| "unavailable".to_owned())
}

fn format_signed_duration(duration: chrono::Duration) -> String {
    let negative = duration < chrono::Duration::zero();
    let total_seconds = duration.num_seconds().unsigned_abs();
    let nanos = duration.subsec_nanos().unsigned_abs();
    let days = total_seconds / 86_400;
    let remainder = total_seconds % 86_400;
    let hours = remainder / 3_600;
    let minutes = (remainder % 3_600) / 60;
    let seconds = remainder % 60;
    let seconds = if nanos == 0 {
        format!("{seconds}s")
    } else {
        let fraction = format!("{nanos:09}").trim_end_matches('0').to_owned();
        format!("{seconds}.{fraction}s")
    };
    let sign = if negative { "−" } else { "" };
    if days > 0 {
        format!("{sign}{days}d {hours:02}:{minutes:02}:{seconds}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds}")
    }
}

fn format_calendar_span(span: multi_launcher::date_arithmetic::CalendarSpan) -> String {
    let sign = if span.sign < 0 { "−" } else { "" };
    let months = if span.complete_months == 1 {
        "month"
    } else {
        "months"
    };
    format!(
        "Calendar span: {sign}{} complete clipped {months}, then {}",
        span.complete_months,
        format_signed_duration(span.remaining),
    )
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.date_time_studio.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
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
    let title_text = "Date & Time Studio";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("date-time-studio-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("date-time-studio-title")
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
            Button::new("date-time-studio-frame-close")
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
                        root.close_date_studio(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("date-time-studio-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("DateTimeStudioResize")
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
            "date-time-studio-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("DateTimeStudioPane")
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
        BetweenDraft, BetweenSession, Field, calculate_between, format_calendar_span,
        format_number, format_signed_duration,
    };
    use chrono::{NaiveDate, NaiveTime};
    use std::sync::{Arc, Mutex};

    #[::core::prelude::v1::test]
    fn time_step_preserves_fractional_seconds_and_respects_component_bounds() {
        use super::{TimePart, step_time};
        assert_eq!(step_time("12:34:56.123456789", TimePart::Hour, true).as_deref(), Some("13:34:56.123456789"));
        assert_eq!(step_time("12:34:56.123456789", TimePart::Minute, false).as_deref(), Some("12:33:56.123456789"));
        assert_eq!(step_time("23:59", TimePart::Hour, true), None);
        assert_eq!(step_time("23:59", TimePart::Minute, true), None);
        assert_eq!(step_time("00:00", TimePart::Hour, false), None);
        assert_eq!(step_time("invalid", TimePart::Minute, true), None);
    }

    #[::core::prelude::v1::test]
    fn date_studio_time_fields_leave_room_for_fractional_seconds_and_hints() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let font = metrics.body_text_size;
        let hint = super::jump_mode::jump_badge_width(2, metrics) + 4.;
        for id in [super::START_TIME_ROW, super::END_TIME_ROW, "studio-schedule-time",
            "studio-anchor-time", "studio-zone-time"] {
            let (label, editor) = super::field_widths(id, font);
            assert!(label >= 110.);
            assert!(editor >= "23:59:59.123456789".len() as f32 * font * 0.65 + 24.);
            assert!(label + 8. + editor + hint < super::MIN_SIZE.width - 32.);
            let (_, larger) = super::field_widths(id, font * 1.5);
            assert!(larger > editor);
        }
        let (_, zone) = super::field_widths("studio-schedule-zone", font);
        assert!(zone >= 220.);
    }

    #[::core::prelude::v1::test]
    fn gesture_popup_and_rollback_require_the_exact_idle_owner() {
        use super::{date_gesture_popup_allowed, date_gesture_restore_current};
        assert!(date_gesture_popup_allowed(true, true, true, false, false, false));
        for flags in [(false, true, true, false, false, false), (true, false, true, false, false, false),
            (true, true, false, false, false, false), (true, true, true, true, false, false),
            (true, true, true, false, true, false), (true, true, true, false, false, true)] {
            assert!(!date_gesture_popup_allowed(flags.0, flags.1, flags.2, flags.3, flags.4, flags.5));
        }
        assert!(date_gesture_restore_current(1, Some(1), true));
        assert!(!date_gesture_restore_current(1, Some(2), true));
        assert!(!date_gesture_restore_current(1, Some(1), false));
    }

    #[::core::prelude::v1::test]
    fn gesture_reopen_and_rollback_preserve_the_retained_studio_session() {
        let reference = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap().and_hms_opt(12, 34, 56).unwrap();
        let mut host = super::Host::default();
        let (session, old_mount) = host.begin_mount();
        {
            let mut retained = session.lock().unwrap();
            retained.refresh_reference(reference);
            retained.draft.start_date = "unfinished".into();
            retained.extra.fields[1] = "custom".into();
        }
        let before = session.lock().unwrap().clone();
        let (candidate, candidate_mount) = host.begin_mount();
        assert!(!old_mount.is_current());
        assert!(Arc::ptr_eq(&session, &candidate));
        host.owner.retire();
        assert!(!candidate_mount.is_current());
        let (reopened, _) = host.begin_mount();
        assert!(Arc::ptr_eq(&session, &reopened));
        assert_eq!(*reopened.lock().unwrap(), before);
    }

    #[::core::prelude::v1::test]
    fn stale_editors_and_blocked_close_are_rejected() {
        assert!(super::editor_current(Some(&2), &2));
        assert!(!super::editor_current(Some(&2), &1));
        assert!(!super::editor_current(None, &1));
        assert!(super::close_window_ready(true, false, false));
        assert!(!super::close_window_ready(false, false, false));
        assert!(!super::close_window_ready(true, true, false));
        assert!(!super::close_window_ready(true, false, true));
    }

    #[::core::prelude::v1::test]
    fn transfer_and_rollback_keep_the_same_session_in_every_mode() {
        use super::offset_zones::Mode;
        let reference = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap().and_hms_opt(12, 34, 56).unwrap();
        for mode in [Mode::Between, Mode::Offset, Mode::Zones, Mode::Schedule] {
            let mut host = super::Host::default();
            let (session, source) = host.begin_mount();
            {
                let mut draft = session.lock().unwrap();
                *draft.draft.field(Field::StartDate) = "unfinished".into();
                draft.extra.mode = mode;
                draft.extra.fields[1] = "123".into();
                draft.extra.fields[11] = "12".into();
                draft.reference = reference;
            }
            let before = session.lock().unwrap().clone();
            let destination = host.owner.attach();
            assert!(!source.is_current());
            let rollback = host.owner.attach();
            assert!(!destination.is_current());
            assert!(rollback.is_current());
            let (retained, _) = host.begin_mount();
            assert!(Arc::ptr_eq(&session, &retained));
            assert_eq!(*retained.lock().unwrap(), before);
        }
    }

    #[::core::prelude::v1::test]
    fn refresh_changes_only_the_frozen_reference_across_modes() {
        use super::offset_zones::Mode;
        let first = NaiveDate::from_ymd_opt(2024, 1, 10).unwrap().and_hms_opt(8, 30, 0).unwrap();
        let next = NaiveDate::from_ymd_opt(2025, 3, 2).unwrap().and_hms_opt(14, 15, 0).unwrap();
        for mode in [Mode::Between, Mode::Offset, Mode::Zones, Mode::Schedule] {
            let mut session = BetweenSession::from_reference(first);
            session.draft.start_date = "2023-12-31".into();
            session.draft.end_time = "unfinished".into();
            session.extra.mode = mode;
            session.extra.fields[0] = "2024-02-01 12:00".into();
            session.extra.fields[3] = "2024-11-03".into();
            let draft = session.draft.clone();
            let extra = session.extra.clone();
            session.refresh_reference(next);
            assert_eq!(session.reference, next);
            assert_eq!(session.draft, draft);
            assert_eq!(session.extra, extra);
            assert!(session.reference_refreshed);
            assert_eq!(session.clone().reference, next); // Retained session on reopen.
        }
    }

    #[::core::prelude::v1::test]
    fn retired_mount_cannot_refresh_reference() {
        let owner = super::utility_mount::MountOwner::default();
        let old = owner.attach();
        assert!(super::refresh_current(&old, &old, true));
        assert!(!super::refresh_current(&old, &old, false));
        let new = owner.attach();
        assert!(!super::refresh_current(&old, &new, true));
    }

    fn draft(start_date: &str, end_date: &str) -> BetweenDraft {
        BetweenDraft {
            start_date: start_date.to_owned(),
            end_date: end_date.to_owned(),
            include_times: false,
            start_time: "09:00".to_owned(),
            end_time: "10:00".to_owned(),
        }
    }

    #[test]
    fn rejected_between_edits_restore_the_accepted_field_and_never_leak_to_the_next_change() {
        let reference = NaiveDate::from_ymd_opt(2024, 1, 10)
            .unwrap()
            .and_hms_opt(8, 30, 0)
            .unwrap();
        let mut session = BetweenSession::from_reference(reference);
        let before = session.clone();
        assert_eq!(
            session.edit(Field::StartDate, "2024-02-03".into(), false),
            Some("2024-01-10".into())
        );
        assert_eq!(
            session.edit(Field::EndTime, "27:00".into(), true),
            Some("08:30".into())
        );
        assert_eq!(session, before);
        assert_eq!(
            session.edit(Field::EndDate, "2024-01-13".into(), true),
            None
        );
        assert_eq!(
            session.result.unwrap().exact_duration,
            chrono::Duration::days(3)
        );
    }

    #[test]
    fn between_calendars_keep_independent_months_and_repair_only_the_chosen_date() {
        use super::{Endpoint, offset_zones::{CalendarAction, Mode}};
        let february = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
        let leap_day = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let reference = february.and_hms_opt(8, 30, 0).unwrap();
        let mut session = BetweenSession::from_reference(reference);
        session.update(draft("invalid", "2024-03-05"));
        let [start, end] = session.calendars;
        assert_eq!(start.month, february);
        assert_eq!(end.month, NaiveDate::from_ymd_opt(2024, 3, 1).unwrap());
        session.pick_date(Endpoint::Start, start, "invalid", None);
        session.pick_date(Endpoint::End, end, "2024-03-05", None);
        let [open_start, open_end] = session.calendars;
        assert!(open_start.expanded && open_end.expanded);
        let select = Some(CalendarAction::Day(leap_day));
        assert_eq!(session.pick_date(Endpoint::Start, start, "invalid", select), None);
        assert_eq!(session.pick_date(Endpoint::Start, open_start, "stale", select), None);
        assert_eq!(session.pick_date(Endpoint::End, open_end, "2024-03-05", select), None);
        session.pick_date(Endpoint::End, open_end, "2024-03-05", Some(CalendarAction::Month(february)));
        assert_eq!(session.calendars[1].month, february);
        assert_eq!(session.draft.end_date, "2024-03-05");
        let moved_end = session.calendars[1];
        session.pick_date(Endpoint::End, open_end, "2024-03-05", Some(CalendarAction::Month(open_end.month)));
        assert_eq!(session.calendars[1], moved_end);
        session.extra.mode = Mode::Zones;
        assert_eq!(session.pick_date(Endpoint::Start, open_start, "invalid", select), None);
        assert!(session.result.is_err());
        session.extra.mode = Mode::Between;
        assert_eq!(session.pick_date(Endpoint::Start, open_start, "invalid", select).as_deref(), Some("2024-02-29"));
        assert_eq!(session.draft.end_date, "2024-03-05");
        assert_eq!(session.calendars[1], moved_end);
        assert_eq!(session.reference, reference);
        assert_eq!(session.result.unwrap().days, 5.);
    }

    #[test]
    fn between_copy_requires_current_valid_result_and_preserves_stock_text() {
        use super::offset_zones::Mode;
        let mut session = BetweenSession::from_reference(
            NaiveDate::from_ymd_opt(2024, 1, 10).unwrap().and_hms_opt(0, 0, 0).unwrap());
        let mut values = draft("2024-01-10", "2024-01-09");
        values.include_times = true;
        values.start_time = "08:30:00".into();
        values.end_time = "07:00".into();
        session.update(values.clone());
        let result = session.result.clone().unwrap();
        let mut copies = Vec::new();
        let mut sink = |text: &str| { copies.push(text.to_owned()); Ok(()) };
        session.copy_difference(&values, &result, &mut sink);
        session.extra.mode = Mode::Offset;
        session.copy_difference(&values, &result, &mut sink);
        session.extra.mode = Mode::Between;
        let mut stale = values.clone();
        stale.start_time = "08:30".into();
        session.copy_difference(&stale, &result, &mut sink);
        session.update(draft("2024-02-28", "2024-02-29"));
        let leap = session.draft.clone();
        session.copy_difference(&leap, &result, &mut sink);
        let leap_result = session.result.clone().unwrap();
        session.copy_difference(&leap, &leap_result, |_| Err("busy".into()));
        assert_eq!(session.copy_error.as_deref(), Some("busy"));
        session.copy_difference(&leap, &leap_result, &mut sink);
        assert!(session.copy_error.is_none());
        session.update(draft("invalid", "2024-02-29"));
        session.copy_difference(&session.draft.clone(), &leap_result, &mut sink);
        assert_eq!(copies, [
            "Between Wednesday, January 10, 2024 08:30 and Tuesday, January 9, 2024 07:00: −1d 01:30:0s; -1.0625 days; Calendar span: −0 complete clipped months, then 1d 01:30:0s.",
            "Between Wednesday, February 28, 2024 and Thursday, February 29, 2024: 1d 00:00:0s; 1 days; Calendar span: 0 complete clipped months, then 1d 00:00:0s.",
        ]);
    }

    #[test]
    fn between_date_only_matches_the_stock_calendar_span() {
        let result = calculate_between(&draft("2024-01-10", "2024-01-13")).unwrap();
        assert_eq!(format_signed_duration(result.exact_duration), "3d 00:00:0s");
        assert_eq!(format_number(result.days), "3");
        assert_eq!(format_number(result.weeks), "0.428571");
        assert_eq!(
            format_calendar_span(result.calendar_span),
            "Calendar span: 0 complete clipped months, then 3d 00:00:0s",
        );
    }

    #[test]
    fn between_local_times_keep_signed_output_and_exact_validation() {
        let mut values = draft("2024-01-10", "2024-01-09");
        values.include_times = true;
        values.start_time = "08:30:00".to_owned();
        values.end_time = "07:00:00".to_owned();
        let result = calculate_between(&values).unwrap();
        assert_eq!(
            format_signed_duration(result.exact_duration),
            "−1d 01:30:0s"
        );
        assert_eq!(format_number(result.days), "-1.0625");
        assert_eq!(format_number(result.weeks), "-0.151786");
        assert_eq!(
            format_calendar_span(result.calendar_span),
            "Calendar span: −0 complete clipped months, then 1d 01:30:0s",
        );

        values.end_time = "27:00:00".to_owned();
        assert_eq!(
            calculate_between(&values).unwrap_err(),
            "End time: Use HH:MM or HH:MM:SS[.fraction].",
        );
    }

    #[test]
    fn attached_date_studio_close_revokes_input_and_preserves_the_frozen_session() {
        let mut host = super::Host::default();
        let (first, receipt) = host.begin_mount();
        let mut retained = first.lock().unwrap();
        retained.update(draft("2024-01-10", "2024-01-13"));
        let expected = retained.clone();
        drop(retained);
        host.retire();
        assert!(!receipt.is_current());
        let (second, new_receipt) = host.begin_mount();
        assert!(!new_receipt.matches(&receipt));
        assert!(new_receipt.is_current());
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(*second.lock().unwrap(), expected);
    }

    #[test]
    fn session_keeps_current_draft_and_result_across_warm_remounts() {
        let reference = NaiveDate::from_ymd_opt(2024, 1, 10)
            .unwrap()
            .and_time(NaiveTime::from_hms_opt(8, 30, 0).unwrap());
        let session = Arc::new(Mutex::new(BetweenSession::from_reference(reference)));
        {
            let mut retained = session.lock().unwrap();
            let mut values = retained.draft.clone();
            values.end_date = "2024-01-09".to_owned();
            values.include_times = true;
            values.start_time = "08:30:00".to_owned();
            values.end_time = "07:00:00".to_owned();
            retained.update(values);
        }

        let warm_remount = Arc::clone(&session);
        let retained = warm_remount.lock().unwrap();
        assert_eq!(retained.draft.start_date, "2024-01-10");
        assert_eq!(retained.draft.end_date, "2024-01-09");
        assert!(retained.draft.include_times);
        assert_eq!(
            retained.result.as_ref().map(|result| result.exact_duration),
            Ok(chrono::Duration::hours(-25) - chrono::Duration::minutes(30)),
        );
    }
}
