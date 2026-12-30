//! Retained timer form and exact session completion presentation.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::timer_session::{TimerKind, TimerRow, TimerSession};
mod authoring;
mod jump;
mod picker;
mod scrub;
mod sound_chooser;
mod floating;
pub(super) const WAIT: &str = "Wait for the Timer or Alarm operation to finish.";
pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::Timer;
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 320.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 300.0,
    height: 220.0,
};

pub(super) struct TypedTimerLane {
    pub(super) busy: Arc<AtomicBool>,
    wake: Arc<HashWakeSignal>,
    released: AtomicBool,
}
impl TypedTimerLane {
    pub fn acquire(busy: Arc<AtomicBool>, wake: Arc<HashWakeSignal>) -> Option<Arc<Self>> {
        busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Arc::new(Self {
            busy,
            wake,
            released: AtomicBool::new(false),
        }))
    }
    pub fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            self.busy.store(false, Ordering::Release);
            self.wake.notify();
        }
    }
}
impl Drop for TypedTimerLane {
    fn drop(&mut self) {
        self.release();
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("timer"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "timer")
        && matches!(
            parse_action(action),
            Ok(Command::Timer(
                multi_launcher::commands::TimerCommand::TimerDialog
                    | multi_launcher::commands::TimerCommand::AlarmDialog
                    | multi_launcher::commands::TimerCommand::Start { .. }
                    | multi_launcher::commands::TimerCommand::AlarmSet { .. }
            ))
        )
        && search_providers::search_routed(
            [&search_providers::TimerBare as &dyn Plugin],
            query,
            enabled,
            caps,
        )
        .into_iter()
        .any(|(name, row)| name == "timer" && row == *action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GuidedOpen { Timer, Alarm }

fn guided_open(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> Option<GuidedOpen> {
    use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters, split_action_filters};
    let (effective, filters) = split_action_filters(query);
    let kind = if effective.trim().eq_ignore_ascii_case("timer") { GuidedOpen::Timer }
        else if effective.trim().eq_ignore_ascii_case("alarm") { GuidedOpen::Alarm }
        else { return None; };
    if !action_matches_filters(&ActionFilterMetadata::from_action(action), &filters)
        || !current_provider(&effective, action, enabled, caps) { return None; }
    match (kind, parse_action(action).ok()?) {
        (GuidedOpen::Timer, Command::Timer(multi_launcher::commands::TimerCommand::TimerDialog))
        | (GuidedOpen::Alarm, Command::Timer(multi_launcher::commands::TimerCommand::AlarmDialog)) => Some(kind),
        _ => None,
    }
}

fn guided_row_current(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<GuidedOpen> {
    let first = results.resolve_result(generation, 0, query)?;
    if first != *row || !matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "timer") { return None; }
    guided_open(query, &first.action, enabled, caps)
}

impl RootWindow {
    pub(super) fn gesture_timer_guided_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> Option<GuidedOpen> {
        if self.plugin_membership_uncertain || self.plugin_membership_pending.is_some()
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        guided_row_current(&self.launcher_results, query, row, generation, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn gesture_timer_create_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> Option<multi_launcher::commands::TimerCommand> {
        if self.plugin_membership_uncertain || self.plugin_membership_pending.is_some()
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query
            || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "timer")
            || self.launcher_results.resolve_result(generation, 0, query).as_ref() != Some(row) { return None; }
        gesture_timer_command(query, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

fn gesture_timer_command(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> Option<multi_launcher::commands::TimerCommand> {
    if !current_provider(query, action, enabled, caps) { return None; }
    let Ok(Command::Timer(command @ (multi_launcher::commands::TimerCommand::Start { .. }
        | multi_launcher::commands::TimerCommand::AlarmSet { .. }))) = parse_action(action) else { return None; };
    Some(command)
}

pub(super) struct TimerView {
    pub open: bool,
    pub session: Arc<TimerSession>,
    busy: Arc<AtomicBool>,
    alarm: bool,
    view_id: gpui::EntityId,
    pub(super) root: WeakEntity<RootWindow>,
    visibility: RootVisibility,
    host: AnyWindowHandle,
    pub(super) host_native: Option<NativeWindow>,
    pub(super) host_popout: bool,
    pub(super) rehosting: bool,
    transition_generation: u64,
    accepted_dock_visibility_revision: Option<u64>,
    transfer_ticket: Option<timer_host::TransferTicket>,
    pending_transfer: Option<timer_host::PreparedTransfer>,
    lost_recovery_pending: bool,
    native_close_requested: bool,
    lost_host: Option<timer_host::HostReceipt>,
    requested_focus: Option<timer_host::FocusTarget>,
    operation_generation: u64,
    tick_running: bool,
    host_visibility_revision: u64,
    owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    frame_focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    jump: jump::TimerJump,
    body_scroll: ScrollHandle,
    collapsed: bool,
    duration: Entity<InputState>,
    _duration_sub: Subscription,
    picker_hours: Entity<InputState>,
    picker_minutes: Entity<InputState>,
    picker_seconds: Entity<InputState>,
    _field_subs: Vec<Subscription>,
    picker_parts: picker::Parts,
    picker_scrub: Option<scrub::PickerScrub>,
    picker_projection: [String; 3],
    observed_duration: Option<String>,
    label: Entity<InputState>,
    sound: usize,
    pub(super) feedback: Option<String>,
    form_error: Option<String>,
    pause_lease: Option<Arc<AtomicBool>>,
    pause_focus_guard: Option<Subscription>,
    pause_active_guard: Option<Subscription>,
    painted_rows: Vec<TimerRow>,
    selected_row: Option<(super::timer_search::Occurrence, FocusHandle)>,
}

impl TimerView {
    fn new(
        root: WeakEntity<RootWindow>,
        session: Arc<TimerSession>,
        busy: Arc<AtomicBool>,
        alarm: bool,
        visibility: RootVisibility,
        host_native: Option<NativeWindow>,
        host_visibility_revision: u64,
        jump_controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let inputs = Self::create_inputs(window, cx, ["", "", "", "", ""]);
        let (duration_sub, picker_subs) = Self::subscribe_inputs(&inputs, window, cx);
        let focus = cx.focus_handle();
        let jump = jump::TimerJump::new(jump_controller, &focus, window, cx);
        Self {
            open: true,
            session,
            busy,
            alarm,
            view_id: cx.entity_id(),
            root,
            visibility,
            host: window.window_handle(),
            host_native,
            host_popout: false,
            rehosting: false,
            transition_generation: 0,
            accepted_dock_visibility_revision: None,
            transfer_ticket: None,
            pending_transfer: None,
            lost_recovery_pending: false,
            native_close_requested: false,
            lost_host: None,
            requested_focus: None,
            operation_generation: 0,
            tick_running: false,
            host_visibility_revision,
            owner,
            mount,
            focus,
            frame_focus: cx.focus_handle(),
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            jump,
            body_scroll: ScrollHandle::default(),
            collapsed: false,
            duration: inputs.duration,
            _duration_sub: duration_sub,
            picker_hours: inputs.hours,
            picker_minutes: inputs.minutes,
            picker_seconds: inputs.seconds,
            _field_subs: picker_subs,
            picker_parts: picker::Parts::default(),
            picker_scrub: None,
            picker_projection: Default::default(),
            observed_duration: None,
            label: inputs.label,
            sound: default_sound(),
            feedback: None,
            form_error: None,
            pause_lease: None,
            pause_focus_guard: None,
            pause_active_guard: None,
            painted_rows: Vec::new(),
            selected_row: None,
        }
    }

    pub(super) fn select_checked_row(
        &mut self,
        occurrence: super::timer_search::Occurrence,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.selected_row = Some((occurrence, focus));
        self.collapsed = false;
        self.body_scroll.scroll_to_top_of_item(
            index + 1 + usize::from(self.feedback.is_some()) + usize::from(self.form_error.is_some()),
        );
        cx.notify();
    }

    fn create_inputs(
        window: &mut Window,
        cx: &mut Context<Self>,
        values: [&str; 5],
    ) -> timer_host::Inputs {
        let duration = cx.new(|cx| InputState::new(window, cx).default_value(values[0]));
        let label = cx.new(|cx| InputState::new(window, cx).default_value(values[1]));
        let hours = cx.new(|cx| InputState::new(window, cx).default_value(values[2]).placeholder("Hours"));
        let minutes = cx.new(|cx| InputState::new(window, cx).default_value(values[3]).placeholder("Minutes"));
        let seconds = cx.new(|cx| InputState::new(window, cx).default_value(values[4]).placeholder("Seconds"));
        timer_host::Inputs { duration, label, hours, minutes, seconds }
    }

    pub(super) fn reset_fresh_form(&mut self, alarm: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_row = None;
        self.mount = self.owner.attach();
        self.jump = jump::TimerJump::new(self.jump.core.controller.fresh(), &self.focus, window, cx);
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.open = true;
        self.alarm = alarm;
        if self.host_popout && self.host.window_id() == window.window_handle().window_id() {
            window.set_window_title(self.form_title());
        }
        self.collapsed = false;
        self.picker_parts = picker::Parts::default();
        self.picker_scrub = None;
        self.picker_projection = Default::default();
        self.observed_duration = None;
        self.duration.update(cx, |input, cx| input.set_value("", window, cx));
        self.label.update(cx, |input, cx| input.set_value("", window, cx));
        self.picker_hours.update(cx, |input, cx| input.set_value("", window, cx));
        self.picker_minutes.update(cx, |input, cx| input.set_value("", window, cx));
        self.picker_seconds.update(cx, |input, cx| input.set_value("", window, cx));
        self.sound = default_sound();
        self.feedback = None;
        self.form_error = None;
        self.body_scroll.scroll_to_top_of_item(0);
        self.requested_focus = Some(timer_host::FocusTarget::Duration);
        self.lost_host = None;
        self.lost_recovery_pending = false;
        self.native_close_requested = false;
        self.pending_transfer = None;
        self.transfer_ticket = None;
        self.accepted_dock_visibility_revision = None;
        self.rehosting = false;
        self.revoke_pause();
        self.pause_lease = None;
        self.pause_focus_guard = None;
        self.pause_active_guard = None;
        self.duration.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn reopen_attached_fresh(
        &mut self,
        alarm: bool,
        native: Option<NativeWindow>,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A closed native editor's InputStates retain subscriptions and focus
        // handles owned by its destroyed Window. A fresh Open starts a new
        // draft, so recreate only those controls while keeping the session and
        // its active rows in this retained TimerView.
        let inputs = Self::create_inputs(window, cx, ["", "", "", "", ""]);
        let (duration_sub, picker_subs) = Self::subscribe_inputs(&inputs, window, cx);
        self.duration = inputs.duration;
        self.label = inputs.label;
        self.picker_hours = inputs.hours;
        self.picker_minutes = inputs.minutes;
        self.picker_seconds = inputs.seconds;
        self._duration_sub = duration_sub;
        self._field_subs = picker_subs;
        self.host = window.window_handle();
        self.host_native = native;
        self.host_popout = false;
        self.host_visibility_revision = visibility_revision;
        self.focus = cx.focus_handle();
        self.frame_focus = cx.focus_handle();
        self.title_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.body_scroll = ScrollHandle::default();
        self.reset_fresh_form(alarm, window, cx);
    }

    pub(super) fn claim_native_fresh_open(
        &mut self,
        host: WindowId,
        native: NativeWindow,
    ) -> Option<(timer_host::HostReceipt, u64)> {
        if self.host.window_id() != host
            || self.host_native != Some(native)
            || !self.host_popout
            || (self.open && !self.mount.is_current())
            || self.rehosting
            || self.busy.load(Ordering::Acquire)
            || self.lost_recovery_pending
            || self.native_close_requested
        {
            return None;
        }
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        Some((self.host_receipt(self.host_visibility_revision), self.operation_generation))
    }

    pub(super) fn native_fresh_open_current(
        &self,
        source: &timer_host::HostReceipt,
        attempt: u64,
        host: WindowId,
        native: NativeWindow,
    ) -> bool {
        timer_host::native_fresh_open_current(
            source,
            &self.host_receipt(self.host_visibility_revision),
            attempt,
            self.operation_generation,
            self.open,
            self.mount.is_current(),
            self.busy.load(Ordering::Acquire),
            self.rehosting,
            self.lost_recovery_pending,
            self.native_close_requested,
        ) && self.host.window_id() == host && self.host_native == Some(native)
    }

    fn subscribe_inputs(
        inputs: &timer_host::Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Subscription, Vec<Subscription>) {
        let duration_id = inputs.duration.entity_id();
        let duration_sub = cx.subscribe_in(&inputs.duration, window, move |view: &mut Self, input, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change)
                && !view.rehosting
                && view.duration.entity_id() == duration_id
                && input.entity_id() == duration_id
                && view.host.window_id() == window.window_handle().window_id()
            {
                view.sync_picker(window, cx);
                cx.notify();
            }
        });
        let ids = [inputs.hours.entity_id(), inputs.minutes.entity_id(), inputs.seconds.entity_id()];
        let mut field_subs: Vec<_> = [&inputs.hours, &inputs.minutes, &inputs.seconds]
            .into_iter()
            .enumerate()
            .map(|(index, input)| {
                let expected_id = ids[index];
                cx.subscribe_in(input, window, move |view: &mut Self, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change)
                        || view.rehosting
                        || input.entity_id() != expected_id
                        || view.host.window_id() != window.window_handle().window_id()
                    { return; }
                    let live_id = match index {
                        0 => view.picker_hours.entity_id(),
                        1 => view.picker_minutes.entity_id(),
                        _ => view.picker_seconds.entity_id(),
                    };
                    if live_id == expected_id
                        && (index != 2 || !view.alarm)
                        && input.focus_handle(cx).is_focused(window)
                        && view.picker_changed(cx)
                    {
                        view.form_error = None;
                        view.sync_picker(window, cx);
                        if view.picker_changed(cx) { view.apply_picker(window, cx, false); }
                    }
                    cx.notify();
                })
            })
            .collect();
        let label_id = inputs.label.entity_id();
        field_subs.push(cx.subscribe_in(&inputs.label, window, move |view: &mut Self, input, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change)
                && !view.rehosting
                && view.label.entity_id() == label_id
                && input.entity_id() == label_id
                && view.host.window_id() == window.window_handle().window_id()
                && input.focus_handle(cx).is_focused(window)
            {
                view.form_error = None;
                cx.notify();
            }
        }));
        (duration_sub, field_subs)
    }

    fn inputs(&self) -> timer_host::Inputs {
        timer_host::Inputs {
            duration: self.duration.clone(),
            label: self.label.clone(),
            hours: self.picker_hours.clone(),
            minutes: self.picker_minutes.clone(),
            seconds: self.picker_seconds.clone(),
        }
    }

    fn settled_readonly(&self, cx: &App) -> [bool; 5] {
        let picker_readonly = !self.jump_scope(cx).picker_enabled;
        [false, false, picker_readonly, picker_readonly, picker_readonly]
    }
    fn sync_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.duration.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) { return; }
        let text = self.duration.read(cx).value().to_string();
        if self.observed_duration.as_ref() == Some(&text) { return; }
        self.form_error = None;
        self.observed_duration = Some(text.clone());
        if self.alarm { self.picker_parts.observe_alarm(&text); }
        else { self.picker_parts.observe_timer(&text); }
        self.picker_projection = [self.picker_parts.hours.to_string(), self.picker_parts.minutes.to_string(), self.picker_parts.seconds.to_string()];
        self.picker_hours.update(cx, |input, cx| input.set_value(self.picker_projection[0].clone(), window, cx));
        self.picker_minutes.update(cx, |input, cx| input.set_value(self.picker_projection[1].clone(), window, cx));
        self.picker_seconds.update(cx, |input, cx| input.set_value(self.picker_projection[2].clone(), window, cx));
    }
    fn apply_picker(&mut self, window: &mut Window, cx: &mut Context<Self>, report: bool) -> bool {
        if self.busy.load(Ordering::Acquire) || !self.current(window, cx) || !window.is_window_active()
            || window.has_active_dialog(cx) { return false; }
        if self.duration.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.picker_hours.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.picker_minutes.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || (!self.alarm && self.picker_seconds.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) { return false; }
        let hours = self.picker_hours.read(cx).value().to_string();
        let minutes = self.picker_minutes.read(cx).value().to_string();
        let seconds = self.picker_seconds.read(cx).value().to_string();
        let Some(parts) = picker::parse_parts(&hours, &minutes, (!self.alarm).then_some(seconds.as_str()), self.alarm) else {
            if report { self.form_error = Some("Enter whole numbers within the shown ranges.".into()); cx.notify(); } return false;
        };
        let current = self.duration.read(cx).value().to_string();
        let text = if self.alarm { picker::alarm_text(parts, &current) } else { Some(picker::timer_text(parts)) };
        let Some(text) = text else { if report { self.form_error = Some("Enter a valid alarm date and time first.".into()); cx.notify(); } return false; };
        self.commit_picker_projection(parts, [hours, minutes, seconds], text, window, cx);
        true
    }

    fn commit_picker_projection(
        &mut self,
        parts: picker::Parts,
        values: [String; 3],
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker_parts = parts;
        self.picker_projection = values;
        self.observed_duration = Some(text.clone());
        self.duration.update(cx, |input, cx| input.set_value(text, window, cx));
        self.form_error = None;
        cx.notify();
    }

    fn picker_changed(&self, cx: &App) -> bool {
        picker::fields_changed(&self.picker_projection, [self.picker_hours.read(cx).value().as_str(),
            self.picker_minutes.read(cx).value().as_str(), self.picker_seconds.read(cx).value().as_str()], self.alarm)
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.host_popout
            && (window.has_active_dialog(cx)
                || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                || context_stack_has_primary(&window.context_stack(), "Dialog")
                || context_stack_has_primary(&window.context_stack(), "AlertDialog"))
        {
            return false;
        }
        self.host_current(window, cx, true)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && (self.host_popout || root.action_sheet.is_none())
            })
    }

    fn host_receipt(&self, visibility_revision: u64) -> timer_host::HostReceipt {
        timer_host::HostReceipt {
            mount: self.mount.clone(),
            window: self.host.window_id(),
            native: self.host_native,
            popout: self.host_popout,
            transition: self.transition_generation,
            visibility_revision,
        }
    }

    pub(super) fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        modal: bool,
    ) -> bool {
        let Some(ticket) = self.transfer_ticket.as_ref() else { return false; };
        let Some(prepared) = self.pending_transfer.as_ref() else { return false; };
        if !self.open || !self.rehosting || self.busy.load(Ordering::Acquire) || modal
            || ticket.id != prepared.ticket
            || !ticket.source.mount.matches(&prepared.source.mount)
            || !prepared.destination.is_current()
            || !prepared.destination.matches(&self.mount)
            || prepared.destination_window.window_id() != self.host.window_id()
            || prepared.target_popout != ticket.target_popout
        {
            return false;
        }
        if ticket.source.popout {
            let Some(native) = ticket.source.native else { return false; };
            root.timer_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == ticket.source.window && popup.native == Some(native)
            }) && native_window_is_valid(native)
                && checked_hash_popup_visible(native)
                && current_foreground_identity() == Some(native.identity)
        } else {
            ticket.source.window == window.window_handle().window_id()
                && root.root_window.is_some_and(|host| host.window_id() == ticket.source.window)
                && root.native_window == ticket.source.native
                && ticket.source.native.is_some_and(|native| {
                    native_window_is_valid(native)
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(
                            &self.visibility,
                            ticket.source.visibility_revision,
                            Some(native),
                            false,
                        )
                })
                && window.is_window_active()
        }
    }

    pub(super) fn transfer_commit_current(&self, root: &RootWindow, _cx: &App) -> bool {
        let (Some(ticket), Some(prepared)) = (&self.transfer_ticket, &self.pending_transfer) else {
            return false;
        };
        if !self.open || !self.rehosting || self.busy.load(Ordering::Acquire)
            || ticket.id != prepared.ticket
            || !ticket.source.matches(&prepared.source)
            || !prepared.destination.is_current()
            || !prepared.destination.matches(&self.mount)
            || prepared.destination_window.window_id() != self.host.window_id()
            || prepared.target_popout != ticket.target_popout
        {
            return false;
        }
        if prepared.target_popout {
            let Some(native) = prepared.native else { return !cfg!(windows); };
            // Installing the staged destination retires the source mount.
            // The transfer ticket still identifies the exact source host.
            let source_attached_current = !ticket.source.popout
                && root.root_window.is_some_and(|host| host.window_id() == ticket.source.window)
                && root.native_window == ticket.source.native
                && ticket.source.native.is_some_and(|source_native| {
                    json_utility::native_host_current(
                        &self.visibility,
                        ticket.source.visibility_revision,
                        Some(source_native),
                        false,
                    )
                });
            source_attached_current && root.timer_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id() && popup.native == Some(native)
            }) && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
        } else {
            let Some(native) = prepared.native else { return false; };
            root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
                && root.native_window == Some(native)
                && root.floating_workspace.is_mounted(FLOATING_KEY, self.floating_mount_identity())
                && self.visibility.request_revision.load(Ordering::Acquire) != 0
                && json_utility::native_host_current(
                    &self.visibility,
                    self.visibility.request_revision.load(Ordering::Acquire),
                    Some(native),
                    false,
                )
                && current_foreground_identity() == Some(native.identity)
                && root.timer_view.as_ref().is_some_and(|view| view.entity_id() == self.view_id)
                && self.mount.is_current()
                && root.floating_workspace.is_mounted(FLOATING_KEY, self.floating_mount_identity())
        }
    }

    pub(super) fn dock_destination_current(&self, receipt: &utility_mount::MountReceipt, window: WindowId) -> bool {
        self.open && self.rehosting && self.host_popout == false
            && self.host.window_id() == window
            && self.mount.is_current() && receipt.matches(&self.mount)
            && self.pending_transfer.as_ref().is_some_and(|prepared| {
                prepared.destination.is_current()
                    && prepared.destination.matches(receipt)
                    && prepared.destination_window.window_id() == window
                    && !prepared.target_popout
            })
    }

    pub(super) fn record_dock_visibility_revision(&mut self, revision: u64) {
        if revision != 0 && self.pending_transfer.as_ref().is_some_and(|prepared| {
            !prepared.target_popout
                && prepared.destination.is_current()
                && prepared.destination.matches(&self.mount)
                && prepared.destination_window.window_id() == self.host.window_id()
        }) {
            self.accepted_dock_visibility_revision = Some(revision);
        }
    }

    pub(super) fn begin_editor_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
        target_popout: bool,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if !self.open || !self.rehosting || self.busy.load(Ordering::Acquire)
            || self.transfer_ticket.is_some() || !source.is_current() || !source.matches(&self.mount)
        {
            return Err("Timer cannot change windows while an operation or transition is active.".into());
        }
        self.transition_generation = self.transition_generation.wrapping_add(1).max(1);
        let id = self.transition_generation;
        self.accepted_dock_visibility_revision = None;
        let inputs = self.inputs();
        // The rendered inputs are read-only while rehosting. Transfer the
        // settled form's editability rather than that transient state.
        let readonly = self.settled_readonly(cx);
        let focus = self.requested_focus.take().unwrap_or(timer_host::FocusTarget::Duration);
        let source_host = self.host_receipt(self.visibility.request_revision.load(Ordering::Acquire));
        self.transfer_ticket = Some(timer_host::TransferTicket {
            id,
            source: source_host,
            target_popout,
            focus,
            inputs,
            readonly,
            scroll_offset: self.body_scroll.offset(),
        });
        Ok(Some(id))
    }

    pub(super) fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = ticket.ok_or_else(|| "Timer transition ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_ref().ok_or_else(|| "Timer transition was superseded.".to_owned())?;
        if active.id != id || !active.source.mount.matches(source)
            || !destination.is_current() || !destination.matches(&self.mount)
            || self.host.window_id() != window.window_handle().window_id()
            || self.host_popout != target_popout
            || cfg!(windows) && target_popout && native.is_none()
        {
            return Err("Timer changed while preparing the destination window.".into());
        }
        let values = active.inputs.ordered().map(|input| input.read(cx).value().to_string());
        let inputs = Self::create_inputs(window, cx, [
            values[0].as_str(), values[1].as_str(), values[2].as_str(), values[3].as_str(), values[4].as_str(),
        ]);
        for (index, input) in inputs.ordered().into_iter().enumerate() {
            let readonly = active.readonly[index];
            input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
        let scroll = ScrollHandle::new();
        scroll.set_offset(active.scroll_offset);
        let subscriptions = Self::subscribe_inputs(&inputs, window, cx);
        let prepared = timer_host::prepare_transfer(
            id,
            active.source.clone(),
            destination.clone(),
            window.window_handle(),
            target_popout,
            native,
            active.inputs.clone(),
            inputs,
            scroll,
            subscriptions,
            true,
            cx,
        )?;
        self.pending_transfer = Some(prepared);
        Ok(())
    }

    pub(super) fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = ticket.ok_or_else(|| "Timer transition ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_ref().ok_or_else(|| "Timer transition was superseded.".to_owned())?;
        let prepared = self.pending_transfer.as_ref().ok_or_else(|| "Timer destination controls were not prepared.".to_owned())?;
        if !self.open || !self.rehosting || self.busy.load(Ordering::Acquire)
            || active.id != id || prepared.ticket != id
            || !active.source.mount.matches(source)
            || !prepared.destination.is_current() || !prepared.destination.matches(destination)
            || !destination.is_current() || !destination.matches(&self.mount)
            || prepared.destination_window.window_id() != window.window_handle().window_id()
            || self.host.window_id() != window.window_handle().window_id()
            || self.host_popout != target_popout || prepared.target_popout != target_popout
            || prepared.native != native
            || cfg!(windows) && target_popout && native.is_none()
            || native.is_some_and(|native| !native_window_is_valid(native))
            || target_popout && native.is_some_and(|native| current_foreground_identity() != Some(native.identity))
        {
            return Err("Timer transition no longer owns its checked destination.".into());
        }
        let recovering_lost_host = self.lost_recovery_pending;
        if !target_popout {
            let Some(native) = native else { return Err("The launcher HWND is unavailable for Dock.".into()); };
            if !recovering_lost_host {
                let Some(revision) = self.accepted_dock_visibility_revision else {
                    return Err("The launcher did not accept the Timer Dock destination.".into());
                };
                if !timer_host::positive_dock_ack_current(
                    revision,
                    self.visibility.request_revision.load(Ordering::Acquire),
                    json_utility::native_host_current(&self.visibility, revision, Some(native), false),
                    current_foreground_identity() == Some(native.identity),
                ) {
                    return Err("The launcher Dock acknowledgement is no longer current.".into());
                }
            }
        }
        let readonly = active.readonly;
        let focus = active.focus;
        let Some(prepared) = self.pending_transfer.take() else {
            return Err("Timer destination controls were retired before commit.".into());
        };
        let transfer = timer_host::validate_transfer(prepared, cx)?;
        let applied = timer_host::apply_transfer(transfer, cx)?;
        for (index, input) in applied.inputs.ordered().into_iter().enumerate() {
            let readonly = readonly[index];
            input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
        self.duration = applied.inputs.duration;
        self.label = applied.inputs.label;
        self.picker_hours = applied.inputs.hours;
        self.picker_minutes = applied.inputs.minutes;
        self.picker_seconds = applied.inputs.seconds;
        self._duration_sub = applied.subscriptions.0;
        self._field_subs = applied.subscriptions.1;
        self.body_scroll = applied.scroll;
        self.host = window.window_handle();
        self.host_native = native;
        self.host_popout = target_popout;
        if !target_popout {
            self.host_visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        }
        self.requested_focus = Some(focus);
        self.transfer_ticket = None;
        self.lost_host = None;
        self.lost_recovery_pending = false;
        if !target_popout && !recovering_lost_host {
            self.focus_host(window, cx);
        }
        self.accepted_dock_visibility_revision = None;
        cx.notify();
        Ok(())
    }

    pub(super) fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = ticket.ok_or_else(|| "Timer rollback ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_ref().ok_or_else(|| "Timer rollback was superseded.".to_owned())?;
        if active.id != id || !active.source.mount.matches(source)
            || active.source.window != window.window_handle().window_id()
            || !restored.is_current() || !restored.matches(&self.mount)
        {
            return Err("Timer rollback no longer owns its original window.".into());
        }
        self.pending_transfer = None;
        self.host = window.window_handle();
        self.host_popout = active.source.popout;
        self.host_native = active.source.native;
        self.host_visibility_revision = active.source.visibility_revision;
        self.accepted_dock_visibility_revision = None;
        self.requested_focus = Some(active.focus);
        self.transfer_ticket = None;
        cx.notify();
        Ok(())
    }

    pub(super) fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        source_host_lost: bool,
        source_native: Option<NativeWindow>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !source_host_lost || !self.transfer_ticket.as_ref().is_some_and(|active| {
            active.source.popout && active.source.native == source_native
                && active.source.mount.matches(source)
        }) || !restored.matches(&self.mount) || self.host_popout
        {
            return Err("Timer lost-host recovery no longer owns the exact native source.".into());
        }
        if source_host_lost { self.lost_recovery_pending = true; }
        if self.prepare_editor_transfer(ticket, source, restored, false, native, window, cx).is_err() {
            let active = self.transfer_ticket.as_ref().ok_or_else(|| "Timer recovery ticket was superseded.".to_owned())?;
            let values = active.inputs.ordered().map(|input| input.read(cx).value().to_string());
            let inputs = Self::create_inputs(window, cx, [values[0].as_str(), values[1].as_str(), values[2].as_str(), values[3].as_str(), values[4].as_str()]);
            let scroll = ScrollHandle::new();
            scroll.set_offset(active.scroll_offset);
            let subscriptions = Self::subscribe_inputs(&inputs, window, cx);
            self.pending_transfer = Some(timer_host::prepare_transfer(
                ticket.unwrap_or_default(), active.source.clone(), restored.clone(), window.window_handle(),
                false, native, active.inputs.clone(), inputs, scroll, subscriptions, false, cx,
            )?);
            self.feedback = Some("Timer was recovered, but a native editor receipt was stale; its visible field text was kept without the previous undo history or caret.".into());
        }
        self.commit_editor_transfer(ticket, source, restored, false, native, window, cx)?;
        Ok(true)
    }

    pub(super) fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        if self.transfer_ticket.as_ref().is_some_and(|active| Some(active.id) == ticket && active.source.mount.matches(source)) {
            self.pending_transfer = None;
            self.transfer_ticket = None;
            self.accepted_dock_visibility_revision = None;
            self.rehosting = false;
        }
    }

    fn host_current(&self, window: &Window, cx: &App, foreground: bool) -> bool {
        if !self.open
            || self.rehosting
            || !self.mount.is_current()
            || self.host.window_id() != window.window_handle().window_id()
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        if !root.timer_view.as_ref().is_some_and(|view| view.entity_id() == self.view_id) {
            return false;
        }
        if self.host_popout {
            let Some(native) = self.host_native else { return false; };
            root.timer_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id()
                    && popup.native == Some(native)
            })
                && native_window_is_valid(native)
                && checked_hash_popup_visible(native)
                && (!foreground || current_foreground_identity() == Some(native.identity))
        } else {
            root.root_window.is_some_and(|handle| handle.window_id() == self.host.window_id())
                && root.native_window == self.host_native
                && root.floating_workspace
                    .is_mounted(FLOATING_KEY, self.floating_mount_identity())
                && self.host_native.is_some_and(|native| {
                    json_utility::native_host_current(
                        &root.root_visibility,
                        root.root_visibility.request_revision.load(Ordering::Acquire),
                        Some(native),
                        false,
                    ) && (!foreground || current_foreground_identity() == Some(native.identity))
                })
        }
    }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host_popout == popout
            && self.host.window_id() == id
    }

    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mount = self.owner.attach();
        self.host = host;
        self.host_native = native;
        self.host_visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.focus = cx.focus_handle();
        self.jump = jump::TimerJump::new(self.jump.core.controller.fresh(), &self.focus, window, cx);
        self.frame_focus = cx.focus_handle();
        self.title_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
    }

    pub(super) fn set_hosted_popout(&mut self, value: bool) { self.host_popout = value; }
    pub(super) fn set_hosted_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        cx.notify();
    }
    pub(super) fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }
    pub(super) fn is_busy(&self) -> bool { self.busy.load(Ordering::Acquire) }
    pub(super) fn recovery_pending(&self) -> bool { self.lost_recovery_pending }

    pub(super) fn outer_scroll_for_window(&self, window: WindowId) -> Option<ScrollHandle> {
        if let Some(prepared) = self.pending_transfer.as_ref()
            && prepared.destination_window.window_id() == window
            && prepared.destination.is_current()
        {
            return Some(prepared.scroll.clone());
        }
        (self.host.window_id() == window && self.mount.is_current()).then(|| self.body_scroll.clone())
    }

    pub(super) fn focus_dock_frame(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.frame_focus.focus(window, cx);
        self.frame_focus.is_focused(window)
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let window_id = window.window_handle().window_id();
        let staged = self.rehosting && self.pending_transfer.as_ref().is_some_and(|prepared| {
            prepared.destination_window.window_id() == window_id && prepared.destination.is_current()
        });
        if !staged && !self.is_mounted_in(window_id, self.host_popout) { return; }
        if !window.is_window_active() || self.host_native.is_none_or(|native| {
            !native_window_is_valid(native) || current_foreground_identity() != Some(native.identity)
        }) { return; }
        if !staged && self.host_popout {
            self.deliver_pending_popout_focus(window, cx);
            return;
        }
        let target = if staged {
            self.transfer_ticket.as_ref().map(|ticket| ticket.focus)
                .unwrap_or(timer_host::FocusTarget::Duration)
        } else {
            self.requested_focus.take().unwrap_or(timer_host::FocusTarget::Duration)
        };
        if let Some(prepared) = self.pending_transfer.as_ref().filter(|_| staged) {
            self.focus_input_target(target, &prepared.inputs, window, cx);
        } else {
            self.focus_input_target(target, &self.inputs(), window, cx);
        }
    }

    pub(super) fn deliver_pending_popout_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.requested_focus else { return; };
        let contexts = window.context_stack();
        if !self.host_popout || self.rehosting || self.busy.load(Ordering::Acquire)
            || self.lost_recovery_pending || self.native_close_requested
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
            || !self.host_current(window, cx, true)
            || !self.root.upgrade().is_some_and(|root| !root.read(cx).restart_admission.is_fenced())
        {
            return;
        }
        let focus = self.focus_handle_for(target, &self.inputs(), cx);
        if !timer_host::pending_focus_available(window.focused(cx).as_ref(), &focus, &self.focus) {
            // A newer control has already acquired focus in this window.
            self.requested_focus = None;
            return;
        }
        focus.focus(window, cx);
        if focus.is_focused(window) {
            self.requested_focus = None;
        }
    }

    fn focus_input_target(
        &self,
        target: timer_host::FocusTarget,
        inputs: &timer_host::Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle_for(target, inputs, cx).focus(window, cx);
    }

    fn focus_handle_for(
        &self,
        target: timer_host::FocusTarget,
        inputs: &timer_host::Inputs,
        cx: &App,
    ) -> FocusHandle {
        let target = if self.host_popout { target.in_popout() } else { target };
        match target {
            timer_host::FocusTarget::Duration => inputs.duration.read(cx).focus_handle(cx),
            timer_host::FocusTarget::Label => inputs.label.read(cx).focus_handle(cx),
            timer_host::FocusTarget::Hours => inputs.hours.read(cx).focus_handle(cx),
            timer_host::FocusTarget::Minutes => inputs.minutes.read(cx).focus_handle(cx),
            timer_host::FocusTarget::Seconds => inputs.seconds.read(cx).focus_handle(cx),
            timer_host::FocusTarget::Host => self.jump.host.clone(),
            timer_host::FocusTarget::Sound => self.jump.sound.clone(),
            timer_host::FocusTarget::Play => self.jump.play.clone(),
            timer_host::FocusTarget::Start => self.jump.start.clone(),
            timer_host::FocusTarget::Cancel => self.jump.cancel.clone(),
            timer_host::FocusTarget::Panel => self.focus.clone(),
            timer_host::FocusTarget::Title => self.title_focus.clone(),
            timer_host::FocusTarget::Resize => self.resize_focus.clone(),
        }
    }

    fn focus_target(&self, window: &Window, cx: &App) -> timer_host::FocusTarget {
        if self.duration.read(cx).focus_handle(cx).is_focused(window) { timer_host::FocusTarget::Duration }
        else if self.label.read(cx).focus_handle(cx).is_focused(window) { timer_host::FocusTarget::Label }
        else if self.picker_hours.read(cx).focus_handle(cx).is_focused(window) { timer_host::FocusTarget::Hours }
        else if self.picker_minutes.read(cx).focus_handle(cx).is_focused(window) { timer_host::FocusTarget::Minutes }
        else if self.picker_seconds.read(cx).focus_handle(cx).is_focused(window) { timer_host::FocusTarget::Seconds }
        else if self.jump.host.is_focused(window) { timer_host::FocusTarget::Host }
        else if self.jump.sound.is_focused(window) { timer_host::FocusTarget::Sound }
        else if self.jump.play.is_focused(window) { timer_host::FocusTarget::Play }
        else if self.jump.start.is_focused(window) { timer_host::FocusTarget::Start }
        else if self.jump.cancel.is_focused(window) { timer_host::FocusTarget::Cancel }
        else if self.resize_focus.is_focused(window) { timer_host::FocusTarget::Resize }
        else if self.title_focus.is_focused(window) { timer_host::FocusTarget::Title }
        else { timer_host::FocusTarget::Panel }
    }

    pub(super) fn frame_should_render(&self, root_window: WindowId) -> bool {
        (self.open && !self.host_popout && self.host.window_id() == root_window)
            || (self.open && self.rehosting && self.pending_transfer.as_ref().is_some_and(|prepared| {
                !prepared.target_popout && prepared.destination_window.window_id() == root_window
            }))
    }

    pub(super) fn host_retired(&mut self, cx: &mut Context<Self>) -> Option<timer_host::HostReceipt> {
        if self.native_close_requested {
            self.native_close_requested = false;
            return None;
        }
        if !self.open || !self.host_popout || self.rehosting { return None; }
        let receipt = self.host_receipt(self.host_visibility_revision);
        self.lost_host = Some(receipt.clone());
        self.lost_recovery_pending = true;
        cx.notify();
        Some(receipt)
    }

    pub(super) fn lost_host_still_current(&self, receipt: &timer_host::HostReceipt) -> bool {
        self.open && self.lost_recovery_pending && self.host_popout
            && self.lost_host.as_ref().is_some_and(|current| current.matches(receipt))
            && self.host.window_id() == receipt.window && self.host_native == receipt.native
    }

    pub(super) fn lost_host_recovery_ready(&self, receipt: &timer_host::HostReceipt) -> bool {
        self.lost_host_still_current(receipt) && !self.busy.load(Ordering::Acquire) && !self.rehosting
    }

    pub(super) fn begin_lost_host_recovery(
        &mut self,
        receipt: &timer_host::HostReceipt,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        if !self.lost_host_recovery_ready(receipt) {
            return Err("Timer is still using its native window or recovery was superseded.".into());
        }
        self.transition_generation = self.transition_generation.wrapping_add(1).max(1);
        let id = self.transition_generation;
        self.accepted_dock_visibility_revision = None;
        let inputs = self.inputs();
        let readonly = self.settled_readonly(cx);
        self.transfer_ticket = Some(timer_host::TransferTicket {
            id, source: receipt.clone(), target_popout: false,
            focus: timer_host::FocusTarget::Duration, inputs, readonly,
            scroll_offset: self.body_scroll.offset(),
        });
        self.rehosting = true;
        self.pending_transfer = None;
        Ok(id)
    }

    pub(super) fn close_from_native(&mut self, id: WindowId) {
        if !self.is_mounted_in(id, true) { return; }
        self.native_close_requested = true;
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.open = false;
        self.owner.retire();
        self.revoke_pause();
    }

    pub(super) fn shutdown_host(&mut self, _cx: &mut Context<Self>) {
        self.native_close_requested = self.host_popout;
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.open = false;
        self.owner.retire();
        self.revoke_pause();
    }

    fn request_rehost(&mut self, target_popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.load(Ordering::Acquire) || self.rehosting || !self.current(window, cx)
            || !window.is_window_active() { return; }
        let inputs = self.inputs().ordered();
        if inputs.iter().any(|input| input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) {
            self.feedback = Some("Finish the active Timer field composition before changing windows.".into());
            cx.notify();
            return;
        }
        let Some(source_native) = self.host_native else {
            self.feedback = Some("The current Timer window cannot be checked.".into());
            cx.notify();
            return;
        };
        if !native_window_is_valid(source_native)
            || current_foreground_identity() != Some(source_native.identity) { return; }
        let gesture = hash_dock::Gesture {
            source: source_native,
            foreground_authorized: true,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        };
        let source = self.mount.clone();
        self.requested_focus = Some(self.focus_target(window, cx));
        self.rehosting = true;
        self.feedback = None;
        let root = self.root.clone();
        let view_id = self.view_id;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.timer_view.as_ref().is_some_and(|view| {
                    view.entity_id() == view_id && view.read(cx).mount.matches(&source)
                        && view.read(cx).rehosting
                }) {
                    root.start_timer_rehost(target_popout, Some(gesture), source, cx);
                }
            });
        }).detach();
        cx.notify();
    }

    fn presentation_visible(&self, cx: &App) -> bool {
        if !self.open || !self.mount.is_current() || self.rehosting {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        if !root.timer_view.as_ref().is_some_and(|view| view.entity_id() == self.view_id) {
            return false;
        }
        if self.host_popout {
            let Some(native) = self.host_native else { return false; };
            root.timer_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id()
                    && popup.native == Some(native)
            }) && native_window_is_valid(native) && checked_hash_popup_visible(native)
        } else {
            root.root_window.is_some_and(|handle| handle.window_id() == self.host.window_id())
                && root.native_window == self.host_native
                && root.floating_workspace
                    .is_mounted(FLOATING_KEY, self.floating_mount_identity())
                && root.root_visibility.active.load(Ordering::Acquire)
                && root.root_visibility.visible.load(Ordering::Acquire)
        }
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.load(Ordering::Acquire) || !self.current(window, cx) {
            return;
        }
        self.retire_form(window, cx);
    }

    fn retire_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mount = self.floating_mount_identity();
        let focused = self.owns_floating_focus(window, cx);
        let retire_native_host = self.host_popout
            && self.host.window_id() == window.window_handle().window_id()
            && self.host_native.is_some_and(|native| {
                native_window_is_valid(native)
                    && self.root.upgrade().is_some_and(|root| {
                        root.read(cx).timer_popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == self.host.window_id()
                                && popup.native == Some(native)
                        })
                    })
            });
        if retire_native_host {
            self.native_close_requested = true;
        }
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.open = false;
        self.owner.retire();
        self.revoke_pause();
        let _ = self.root.update(cx, |root, cx| {
            let current_frame = root.floating_workspace.is_mounted(FLOATING_KEY, mount);
            if current_frame {
                root.floating_workspace.unmount(FLOATING_KEY);
            }
            if current_frame
                && focused
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && root.action_sheet.is_none()
                && root
                    .native_window
                    .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        if retire_native_host {
            window.remove_window();
        }
        cx.notify();
    }

    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }

    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open
            && self.mount.is_current()
            && self.mount.generation() == mount.generation
            && self.mount.owner_identity() == mount.session_epoch
    }

    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.focus.contains_focused(window, cx)
            || self.frame_focus.is_focused(window)
            || self.frame_focus.contains_focused(window, cx)
            || self.title_focus.is_focused(window)
            || self.title_focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window)
    }

    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut App) {
        if self.owns_floating_focus(window, cx) {
            return;
        }
        if self.collapsed {
            self.title_focus.focus(window, cx);
        } else {
            self.duration.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn resize_focus_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(super) fn focus_resize(&self, window: &mut Window, cx: &mut App) {
        self.resize_focus.focus(window, cx);
    }

    pub(super) fn body_scroll_handle(&self) -> ScrollHandle {
        self.body_scroll.clone()
    }

    pub(super) fn collapsed(&self) -> bool {
        self.collapsed
    }

    pub(super) fn toggle_collapsed(&mut self, mount: floating_workspace::MountIdentity) {
        if self.floating_mount_is_current(mount) {
            self.jump.chooser = None;
            self.jump.invalidate();
            self.collapsed = !self.collapsed;
        }
    }

    pub(super) fn close_for_workspace(
        &mut self,
        mount: floating_workspace::MountIdentity,
        window: &Window,
        cx: &App,
    ) -> Option<bool> {
        if self.busy.load(Ordering::Acquire)
            || !self.floating_mount_is_current(mount)
            || self.host.window_id() != window.window_handle().window_id()
        {
            return None;
        }
        let owns_focus = self.owns_floating_focus(window, cx);
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        self.open = false;
        self.owner.retire();
        self.revoke_pause();
        Some(owns_focus)
    }
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        if self.duration.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.label.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.picker_hours.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.picker_minutes.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || (!self.alarm && self.picker_seconds.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) {
            self.form_error = Some("Finish composing the current field before starting.".into());
            cx.notify();
            return;
        }
        self.sync_picker(window, cx);
        if self.picker_changed(cx) && !self.apply_picker(window, cx, true) { return; }
        let duration = self.duration.read(cx).value().to_string();
        if let Some(error) = picker::submission_error(&duration, self.alarm) {
            self.form_error = Some(error.into());
            cx.notify();
            return;
        }
        self.form_error = None;
        let label = self.label.read(cx).value().to_string();
        let sound = multi_launcher::sound::SOUND_NAMES[self.sound].to_owned();
        self.run_operation(
            TimerOperation::Start {
                duration,
                label,
                sound,
                alarm: self.alarm,
            },
            cx,
        );
    }

    pub(super) fn revoke_pause(&mut self) {
        if let Some(lease) = &self.pause_lease {
            lease.store(false, Ordering::Release);
        }
    }

    fn set_paused(&mut self, id: u64, generation: u64, paused: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.load(Ordering::Acquire) || !self.current(window, cx)
            || !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        if !self.painted_rows.iter().any(|row| row.id == id && row.generation == generation
            && row.kind == TimerKind::Countdown && row.paused == paused) {
            return;
        }
        if !self.focus.contains_focused(window, cx)
            && !self.frame_focus.contains_focused(window, cx)
        {
            return;
        }
        let Some(focus) = window.focused(cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(native) = self.host_native else { return; };
        if !self.host_popout && !state.external_owner_is_current(Some(&focus), window, cx) {
            return;
        }
        let visibility = state.root_visibility.clone();
        let host = self.host_receipt(
            state.root_visibility.request_revision.load(Ordering::Acquire),
        );
        let revision = host.visibility_revision;
        let admission = state.restart_admission.clone();
        let wake = state.timer_wake.clone();
        if !json_utility::native_host_current(&visibility, revision, Some(native), host.popout) {
            return;
        }
        let Some(permit) = admission.admit() else { return; };
        if self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.pause_focus_guard = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let inactive = lease.clone();
        self.pause_active_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.store(false, Ordering::Release); }
        }));
        self.pause_lease = Some(lease.clone());
        self.feedback = None;
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        let operation_generation = self.operation_generation;
        let operation = timer_host::OperationReceipt {
            host: host.clone(),
            operation: operation_generation,
        };
        let worker_operation = operation.clone();
        let mount = self.mount.clone();
        let transition = self.transition_generation;
        let worker_lease = lease.clone();
        let session = self.session.clone();
        let busy = self.busy.clone();
        let task = cx.background_executor().spawn(async move {
            session.set_countdown_paused_if(id, generation, paused, || {
                worker_operation.host.mount.is_current()
                    && worker_operation.host.mount.matches(&mount)
                    && worker_operation.host.transition == transition
                    && worker_lease.load(Ordering::Acquire)
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), worker_operation.host.popout)
            })
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            busy.store(false, Ordering::Release);
            let _ = weak.update(cx, |view, cx| {
                if !timer_host::operation_settlement_current(
                    &operation,
                    &view.mount,
                    view.operation_generation,
                    view.transition_generation,
                ) {
                    return;
                }
                view.pause_lease = None;
                view.pause_focus_guard = None;
                view.pause_active_guard = None;
                match result {
                    Ok(true) if lease.load(Ordering::Acquire) => view.feedback = None,
                    Ok(false) if lease.load(Ordering::Acquire) => {
                        view.feedback = Some("Timer changed; try again.".into())
                    }
                    Err(error) => view.feedback = Some(error),
                    _ => {}
                }
                cx.notify();
            });
            wake.notify();
        }).detach();
        cx.notify();
    }

    fn run_operation(&mut self, operation: TimerOperation, cx: &mut Context<Self>) {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let permit = self
            .root
            .update(cx, |root, _| root.restart_admission.admit())
            .ok()
            .flatten();
        let Some(permit) = permit else {
            self.busy.store(false, Ordering::Release);
            return;
        };
        let session = self.session.clone();
        let busy = self.busy.clone();
        let wake = self
            .root
            .upgrade()
            .map(|root| root.read(cx).timer_wake.clone());
        self.operation_generation = self.operation_generation.wrapping_add(1).max(1);
        let operation_generation = self.operation_generation;
        let visibility_revision = self.root.upgrade().map_or(self.host_visibility_revision, |root| {
            root.read(cx).root_visibility.request_revision.load(Ordering::Acquire)
        });
        let operation_receipt = timer_host::OperationReceipt {
            host: self.host_receipt(visibility_revision),
            operation: operation_generation,
        };
        let settlement_receipt = operation_receipt.clone();
        let view_id = self.view_id;
        let floating_mount = self.floating_mount_identity();
        let host_handle = self.host;
        let outcome_is_start = matches!(&operation, TimerOperation::Start { .. });
        let task = cx.background_executor().spawn(async move {
            match operation {
                TimerOperation::Start {
                    duration,
                    label,
                    sound,
                    alarm,
                } => {
                    if alarm {
                        session.start_alarm(&duration, &label, &sound).map(|_| true)
                    } else {
                        session.start_timer(&duration, &label, &sound).map(|_| true)
                    }
                }
                TimerOperation::Cancel { id, generation } => {
                    session.cancel(id, generation).map(|_| false)
                }
            }
        });
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let wake = wake.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let outcome = task.await;
            let retired_start = weak.update(cx, |view, cx| {
                if !timer_host::operation_settlement_current(
                    &settlement_receipt,
                    &view.mount,
                    view.operation_generation,
                    view.transition_generation,
                ) {
                    return None;
                }
                match outcome {
                    Ok(true) if outcome_is_start => {
                        view.feedback = None;
                        view.form_error = None;
                        view.open = false;
                        view.owner.retire();
                        view.revoke_pause();
                        cx.notify();
                        Some(true)
                    }
                    Ok(false) | Ok(true) => {
                        cx.notify();
                        Some(false)
                    }
                    Err(error) => {
                        if outcome_is_start {
                            view.form_error = Some(error);
                        } else {
                            view.feedback = Some(error);
                        }
                        cx.notify();
                        Some(false)
                    }
                }
            }).ok().flatten().unwrap_or(false);
            busy.store(false, Ordering::Release);
            if retired_start && outcome_is_start {
                let _ = root.update(cx, |root, cx| {
                    if root.timer_view.as_ref().is_some_and(|view| view.entity_id() == view_id)
                        && root.floating_workspace.is_mounted(FLOATING_KEY, floating_mount)
                    {
                        root.floating_workspace.unmount(FLOATING_KEY);
                        cx.notify();
                    }
                });
                // Closing the native shell is presentation-only. The retained
                // TimerView has already committed its success above, so a lost
                // or inactive popup cannot strand the completed operation.
                if let Some(view) = weak.upgrade() {
                    let _ = update_kit_window_content(host_handle, &view, cx, |view, window, cx| {
                        let source_still_owns_host = view.view_id == view_id
                            && view.operation_generation == operation_generation
                            && !view.open
                            && view.host.window_id() == operation_receipt.host.window
                            && view.host_native == operation_receipt.host.native
                            && view.host_popout == operation_receipt.host.popout
                            && view.transition_generation == operation_receipt.host.transition
                            && window.window_handle().window_id() == operation_receipt.host.window;
                        if !source_still_owns_host || window.has_active_dialog(cx) {
                            return;
                        }
                        if operation_receipt.host.popout {
                            if operation_receipt.host.native.is_some_and(|native| {
                                native_window_is_valid(native)
                            }) {
                                view.native_close_requested = true;
                                window.remove_window();
                            }
                        } else if view.owns_floating_focus(window, cx)
                            && window.is_window_active()
                            && operation_receipt.host.native.is_some_and(|native| {
                                current_foreground_identity() == Some(native.identity)
                            })
                        {
                            let _ = root.update(cx, |root, cx| {
                                let Some(native) = operation_receipt.host.native else { return; };
                                let visibility = root.root_visibility.clone();
                                if root.timer_view.as_ref().is_some_and(|view| view.entity_id() == view_id)
                                    && root.root_window.is_some_and(|handle| handle.window_id() == operation_receipt.host.window)
                                    && root.native_window == Some(native)
                                    && root.root_visibility.request_revision.load(Ordering::Acquire)
                                        == operation_receipt.host.visibility_revision
                                    && root.action_sheet.is_none()
                                    && json_utility::native_host_current(
                                        &visibility,
                                        operation_receipt.host.visibility_revision,
                                        Some(native),
                                        false,
                                    )
                                    && current_foreground_identity() == Some(native.identity)
                                {
                                    root.query.focus_handle(cx).focus(window, cx);
                                }
                            });
                        }
                    });
                }
            }
            if let Some(wake) = wake {
                wake.notify();
            }
        })
        .detach();
        cx.notify();
    }
}

enum TimerOperation {
    Start {
        duration: String,
        label: String,
        sound: String,
        alarm: bool,
    },
    Cancel {
        id: u64,
        generation: u64,
    },
}

fn timer_close_chord(key: &str, modifiers: Modifiers, chooser_open: bool, jumping: bool) -> bool {
    let ctrl = Modifiers { control: true, ..Modifiers::default() };
    key == "w" && modifiers == ctrl && !chooser_open && !jumping
}

fn default_sound() -> usize {
    multi_launcher::sound::SOUND_NAMES
        .iter()
        .position(|name| *name == "None")
        .unwrap_or(0)
}

fn displayed_rows(busy: bool, pause_pending: bool, painted: &mut Vec<TimerRow>, live: impl FnOnce() -> Option<Vec<TimerRow>>) -> Vec<TimerRow> {
    if busy && !pause_pending {
        return Vec::new();
    }
    if !busy {
        if let Some(rows) = live() {
            *painted = rows;
        }
    }
    painted.clone()
}

fn pause_button_id(id: u64) -> SharedString {
    SharedString::from(format!("timer-pause-{id}"))
}

impl Render for TimerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.rehosting { self.sync_picker(window, cx); }
        let staged_inputs = self.pending_transfer.as_ref().and_then(|prepared| {
            (prepared.destination_window.window_id() == window.window_handle().window_id()
                && prepared.destination.is_current())
                .then(|| prepared.inputs.clone())
        });
        let inputs = staged_inputs.unwrap_or_else(|| self.inputs());
        let keys = self.mount.clone();
        let input_escape = self.mount.clone();
        let mut panel = div()
            .id("timer-pane")
            .key_context("TimerWindow")
            .track_focus(&self.focus)
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if input_escape.is_current()
                        && input_escape.matches(&view.mount)
                        && view.current(window, cx)
                        && !window.has_active_dialog(cx)
                        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                        && (view.focus.is_focused(window)
                            || view.focus.contains_focused(window, cx))
                    {
                        let latched = view
                            .root
                            .update(cx, |root, _| {
                                let was = root.pane_escape_latched;
                                root.pane_escape_latched = true;
                                was
                            })
                            .unwrap_or(true);
                        if !latched {
                            view.close(window, cx);
                        }
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !keys.is_current()
                    || !keys.matches(&view.mount)
                    || !view.current(window, cx)
                    || window.has_active_dialog(cx)
                    || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    || !(view.focus.is_focused(window) || view.focus.contains_focused(window, cx))
                {
                    return;
                }
                if view.host_popout && !window.has_active_prompt() && !window.default_prevented()
                    && timer_close_chord(&event.keystroke.key, event.keystroke.modifiers,
                        view.jump.chooser.is_some(), view.jump.core.controller.is_active())
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        view.close(window, cx);
                    }
                    return;
                }
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        let _ = view
                            .root
                            .update(cx, |root, _| root.pane_escape_latched = true);
                        view.close(window, cx);
                    }
                }
            }))
            .flex()
            .flex_col()
            .gap_1()
            .p_2();
        if self.open {
            let busy = self.busy.load(Ordering::Acquire);
            let scope = self.jump_scope(cx);
            let draft = self.jump.begin(scope);
            panel = panel.child(self.render_authoring(&inputs, busy, scope, draft.clone(), cx));
            if let Some(draft) = draft {
                panel = panel.child(self.jump.publish(draft, self.mount.clone(), scope, cx));
            }
            if let Some(error) = &self.feedback {
                panel = panel.child(Label::new(error.clone()));
            }
            if let Some(error) = &self.form_error {
                panel = panel.child(Label::new(error.clone()));
            }
            if busy {
                panel = panel.child(Label::new("Working with timers and alarms…"));
            }
            let session = self.session.clone();
            for row in displayed_rows(busy, self.pause_lease.is_some(), &mut self.painted_rows, || session.try_rows()) {
                let mount = self.mount.clone();
                let pause_mount = mount.clone();
                let id = row.id;
                let generation = row.generation;
                let paused = row.paused;
                let countdown = row.kind == TimerKind::Countdown;
                let mut item = div()
                    .id(SharedString::from(format!("timer-row-{id}")))
                    .flex()
                    .gap_2()
                    .child(Label::new(if paused {
                        format!("{} (Paused · {}s left)", row.label, row.remaining.as_secs())
                    } else {
                        format!("{} ({}s left)", row.label, row.remaining.as_secs())
                    }));
                if let Some((selected, focus)) = &self.selected_row
                    && *selected == super::timer_search::Occurrence::from(&row)
                {
                    item = item.track_focus(focus).child(Label::new("Selected"));
                }
                if countdown {
                    item = item.child(Button::new(pause_button_id(id))
                        .label(if paused { "Resume" } else { "Pause" })
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if pause_mount.is_current() && pause_mount.matches(&view.mount) {
                                view.set_paused(id, generation, paused, window, cx);
                            }
                        })));
                }
                panel = panel.child(item.child(
                    Button::new(SharedString::from(format!("timer-cancel-{id}-{generation}")))
                        .label("Cancel")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if mount.is_current() && mount.matches(&view.mount)
                                && view.current(window, cx) && !window.has_active_dialog(cx) {
                                view.run_operation(TimerOperation::Cancel { id, generation }, cx);
                            }
                        })),
                ));
            }
        }
        panel
    }
}

pub(super) enum TimerOpenOrigin {
    Gesture((gesture_query::GestureTimerGuidedReceipt, utility_host::ColdUtilityOrigin)),
    Inbox(super::notification_inbox::related::Origin),
}

impl RootWindow {
    pub(super) fn show_timer_checked(
        &mut self,
        occurrence: super::timer_search::Occurrence,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.timer_session.clone() else { return false; };
        if super::timer_search::current_occurrence(&session, occurrence).is_none() { return false; }
        let Some(native) = self.native_window else { return false; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if self.restart_admission.is_fenced() || self.timer_busy.load(Ordering::Acquire)
            || !window.is_window_active() || window.has_active_dialog(cx) || self.action_sheet.is_some()
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || current_foreground_identity() != Some(native.identity)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
        { return false; }
        if let Some(view) = self.timer_view.clone() {
            let state = view.read(cx);
            if !Arc::ptr_eq(&state.session, &session) || state.rehosting || state.recovery_pending()
                || state.native_close_requested { return false; }
            if state.host_popout {
                let Some(popup) = self.timer_popup.as_ref() else { return false; };
                let Some(target) = popup.native else { return false; };
                let host = popup.window;
                if !state.is_mounted_in(host.window_id(), true) || state.host_native != Some(target)
                    || !native_window_is_valid(target) { return false; }
                let Ok(visible) = native_window_is_visible(target) else { return false; };
                let was_hidden = !visible;
                let shown = set_native_window_visible(target, true).is_ok()
                    && activate_native_window(target).is_ok()
                    && current_foreground_identity() == Some(target.identity);
                let admitted = shown && update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !window.is_window_active() || window.has_active_dialog(cx)
                        || window.window_handle().window_id() != host.window_id()
                        || !view.is_mounted_in(host.window_id(), true)
                        || view.rehosting || view.recovery_pending() || view.busy.load(Ordering::Acquire)
                        || current_foreground_identity() != Some(target.identity)
                    { return false; }
                    let Some(index) = super::timer_search::current_occurrence(&view.session, occurrence) else { return false; };
                    view.select_checked_row(occurrence, index, window, cx);
                    true
                }).unwrap_or(false);
                if !admitted && native_window_is_valid(target)
                    && self.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && matches!(current_foreground_identity(), Some(id) if id == target.identity || id == native.identity)
                {
                    if was_hidden { let _ = set_native_window_visible(target, false); }
                    if current_foreground_identity() == Some(target.identity) { let _ = activate_native_window(native); }
                }
                if admitted { self.ensure_timer_tick(cx); }
                return admitted;
            }
            if state.host.window_id() != window.window_handle().window_id() { return false; }
            if state.open && (!state.mount.is_current() || state.host_native != Some(native)
                || !self.floating_workspace.is_mounted(FLOATING_KEY, state.floating_mount_identity()))
            { return false; }
            let Some(rows) = session.try_rows() else { return false; };
            let was_open = state.open;
            if !with_show_row(&rows, occurrence, |index| {
                // Reattach a closed form without clearing its draft.
                if !was_open {
                    view.update(cx, |view, _| {
                        view.mount = view.owner.attach();
                        view.open = true;
                        view.host_native = Some(native);
                        view.host_visibility_revision = revision;
                    });
                }
                let mount = view.read(cx).floating_mount_identity();
                self.floating_workspace.mount(FLOATING_KEY, mount);
                self.floating_workspace.raise(FLOATING_KEY);
                view.update(cx, |view, cx| view.select_checked_row(occurrence, index, window, cx));
            }) { return false; }
        } else {
            let Some(index) = super::timer_search::current_occurrence(&session, occurrence) else { return false; };
            if !self.open_timer_checked(false, window, cx) { return false; }
            let Some(view) = self.timer_view.clone() else { return false; };
            view.update(cx, |view, cx| view.select_checked_row(occurrence, index, window, cx));
        }
        self.ensure_timer_tick(cx);
        cx.notify();
        true
    }

    fn ensure_timer_tick(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.timer_view.clone() else { return; };
        if !view.update(cx, |view, _| claim_timer_tick(view.open, &mut view.tick_running)) { return; }
        let weak = view.downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep = weak.update(cx, |view, cx| {
                    if !view.open {
                        view.tick_running = false;
                        return false;
                    }
                    if !view.busy.load(Ordering::Acquire) && view.presentation_visible(cx) {
                        cx.notify();
                    }
                    true
                }).unwrap_or(false);
                if !keep { break; }
            }
        }).detach();
    }

    pub(super) fn start_timer_wake(
        &mut self,
        restore: Arc<Mutex<Option<Result<(), String>>>>,
        start_error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = start_error {
            self.restart_status = Some(format!("Could not start Timer: {error}"));
        }
        let Some(session) = self.timer_session.clone() else {
            return;
        };
        let wake = self.timer_wake.clone();
        let busy = self.timer_busy.clone();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                let alarm_error = if busy.load(Ordering::Acquire) {
                    None
                } else {
                    let session = session.clone();
                    cx.background_executor()
                        .spawn(async move { session.settle_wake() })
                        .await
                };
                let result = restore.lock().ok().and_then(|mut value| value.take());
                let retry = root.update(cx, |root, cx| {
                    if !root.timer_session.as_ref().is_some_and(|live| Arc::ptr_eq(live, &session)) {
                        return None;
                    }
                    root.refresh_notification_inbox(cx);
                    if let Some(Err(error)) = result {
                        root.restart_status = Some(format!("Could not restore alarms: {error}"));
                    }
                    if let Some(error) = alarm_error {
                        root.restart_status = Some(error);
                    } else if !busy.load(Ordering::Acquire)
                        && root.restart_status.as_deref() == Some(WAIT)
                    {
                        root.restart_status = None;
                    }
                    // Check and consume in the same UI turn so a Settings
                    // capability change cannot invalidate a worker's decision.
                    let enabled = root.timer_completion_dialog_enabled();
                    root.timer_finished.capability_changed(enabled);
                    let retry = !busy.load(Ordering::Acquire)
                        && root.timer_finished.completion_read().is_some_and(|read| {
                            let messages = session.try_completion_messages(read);
                            root.timer_finished.settle_completion(&session, read, messages)
                        });
                    if let Some(view) = &root.timer_view {
                        view.update(cx, |_, cx| cx.notify());
                    }
                    let search_retry = !busy.load(Ordering::Acquire)
                        && root.refresh_timer_search_after_wake(cx);
                    cx.notify();
                    Some(retry || search_retry)
                });
                match retry {
                    Err(_) | Ok(None) => break,
                    Ok(Some(false)) => {}
                    Ok(Some(true)) => {
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                        wake.notify();
                    }
                }
            }
        })
        .detach();
    }
    pub(super) fn open_timer(&mut self, alarm: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_timer_checked(alarm, window, cx);
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_timer_guided(&mut self,
        receipt: gesture_query::GestureTimerGuidedReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let origin = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus, revision };
        let modal = window.has_active_dialog(cx);
        if !receipt.source_current(self, &origin, window, cx, modal) || self.timer_busy.load(Ordering::Acquire) { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(revision, true)
            && receipt.claim_admitted(&self.root_visibility)) != Some(true) { return; }
        self.open_timer_from(receipt.kind() == GuidedOpen::Alarm, Some(TimerOpenOrigin::Gesture((receipt, origin))), window, cx);
    }

    pub(super) fn open_timer_checked(&mut self, alarm: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_timer_from(alarm, None, window, cx)
    }

    pub(super) fn open_inbox_timer(&mut self, alarm: bool, origin: super::notification_inbox::related::Origin,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_timer_from(alarm, Some(TimerOpenOrigin::Inbox(origin)), window, cx)
    }

    fn open_timer_from(&mut self, alarm: bool,
        owner: Option<TimerOpenOrigin>,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(TimerOpenOrigin::Gesture((receipt, origin))) = owner.as_ref() {
            let modal = window.has_active_dialog(cx);
            if !receipt.source_current(self, origin, window, cx, modal) || self.timer_busy.load(Ordering::Acquire) { return false; }
            if let Some(view) = self.timer_view.as_ref() {
                let view = view.read(cx);
                if view.rehosting || view.recovery_pending() || view.native_close_requested { return false; }
                if !view.host_popout && view.open && (!view.is_mounted_in(window.window_handle().window_id(), false)
                    || view.host_native != self.native_window
                    || !self.floating_workspace.is_mounted(FLOATING_KEY, view.floating_mount_identity())) { return false; }
                if view.host_popout && view.open && self.timer_popup.is_none() { return false; }
                if !view.open && self.floating_workspace.mounted_identity(FLOATING_KEY).is_some() { return false; }
            } else if self.floating_workspace.mounted_identity(FLOATING_KEY).is_some() { return false; }
        }
        let (rehosting, recovering) = self.timer_view.as_ref().map(|view| {
            let view = view.read(cx);
            (view.rehosting, view.recovery_pending())
        }).unwrap_or_default();
        if !timer_open_admitted(self.restart_admission.is_fenced(), self.timer_view.is_some(),
            self.timer_busy.load(Ordering::Acquire), rehosting, recovering) {
            return false;
        }
        let host_visibility_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let root_native = self.native_window;
        let mut initial_size = None;
        if let Some(view) = self.timer_view.clone() {
            let popout = view.read(cx).host_popout;
            let popup = if popout {
                self.timer_popup.as_ref().map(|popup| (popup.window, popup.native))
            } else { None };
            if popout && popup.is_none() && self.timer_retiring.iter().any(|retiring| {
                retiring.window.window_id() == view.read(cx).host.window_id()
            }) {
                return false;
            }
            if let Some((popup_window, popup_native)) = popup {
                if let Some(native) = popup_native
                    && let Some(source_native) = root_native
                    && native_window_is_valid(native)
                    && view.read(cx).host.window_id() == popup_window.window_id()
                    && view.read(cx).host_native == Some(native)
                {
                    return self.request_native_timer_fresh_open(
                        view,
                        popup_window,
                        native,
                        window.window_handle().window_id(),
                        source_native,
                        host_visibility_revision,
                        alarm,
                        owner,
                        cx,
                    );
                }
                // A popup that has not completed its exact close/recovery path
                // cannot be rebound from the launcher window.
                return false;
            }
            if popout {
                view.update(cx, |view, cx| {
                    view.reopen_attached_fresh(alarm, root_native, host_visibility_revision, window, cx);
                });
            } else {
                view.update(cx, |view, cx| {
                    view.host_native = root_native;
                    view.host_visibility_revision = host_visibility_revision;
                    view.reset_fresh_form(alarm, window, cx);
                });
            }
        } else {
            let Some(session) = self.timer_session.clone() else {
                self.restart_status = Some("Timer notifications are unavailable.".into());
                cx.notify();
                return false;
            };
            let preferred_size = UtilityToolKey::parse("timer")
                .ok()
                .map(|key| {
                    let mut store = self
                        .utility_size_store
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    store.track_key(key);
                    match store.preference(key) {
                        multi_launcher::settings::UtilitySizePreference::Preferred(size) => size,
                        _ => FLOATING_DEFAULT_SIZE,
                    }
                })
                .unwrap_or(FLOATING_DEFAULT_SIZE);
            let root = cx.entity().downgrade();
            let busy = self.timer_busy.clone();
            let view = cx.new(|cx| {
                TimerView::new(
                    root,
                    session,
                    busy,
                    alarm,
                    self.root_visibility.clone(),
                    root_native,
                    host_visibility_revision,
                    self.search_jump_mode.fresh(),
                    window,
                    cx,
                )
            });
            view.read(cx).duration.focus_handle(cx).focus(window, cx);
            self.timer_view = Some(view);
            initial_size = Some(preferred_size);
        }
        self.ensure_timer_tick(cx);
        if let Some(view) = &self.timer_view {
            let mount = view.read(cx).floating_mount_identity();
            self.floating_workspace.mount(FLOATING_KEY, mount);
            if let Some(size) = initial_size {
                self.floating_workspace.set_preferred_size(FLOATING_KEY, size);
            }
            self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        }
        cx.notify();
        true
    }
}

fn with_show_row(rows: &[TimerRow], occurrence: super::timer_search::Occurrence, show: impl FnOnce(usize)) -> bool {
    let Some(index) = super::timer_search::occurrence_index(rows, occurrence) else { return false; };
    show(index);
    true
}

fn claim_timer_tick(open: bool, running: &mut bool) -> bool {
    if !open || *running { return false; }
    *running = true;
    true
}

fn timer_open_admitted(fenced: bool, has_view: bool, busy: bool, rehosting: bool, recovering: bool) -> bool {
    !fenced && !(has_view && busy) && !rehosting && !recovering
}

#[derive(IntoElement)]
pub(super) struct AttachedFrame {
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) key: floating_workspace::FloatingWindowKey,
    pub(super) metrics: multi_launcher::gui::theme::ThemeMetrics,
    pub(super) palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| match self.key {
                FLOATING_KEY =>
                    floating::render_current_frame(root, window, cx, self.metrics, self.palette),
                timer_finished::KEY =>
                    timer_finished::render_current_frame(root, window, cx, self.metrics, self.palette),
                _ => None,
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn timer_close_chord_respects_exact_modifiers_and_child_ownership() {
        use super::{Modifiers, timer_close_chord};
        let ctrl = Modifiers { control: true, ..Modifiers::default() };
        assert!(timer_close_chord("w", ctrl, false, false));
        assert!(!timer_close_chord("w", Modifiers::default(), false, false));
        assert!(!timer_close_chord("w", Modifiers { shift: true, ..ctrl }, false, false));
        assert!(!timer_close_chord("w", ctrl, true, false));
        assert!(!timer_close_chord("w", ctrl, false, true));
        assert!(!timer_close_chord("x", ctrl, false, false));
    }

    use super::{current_provider, default_sound, displayed_rows, pause_button_id, timer_open_admitted, TypedTimerLane};
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::timer::TimerPlugin;
    use multi_launcher::plugins::timer_session::{TimerKind, TimerRow};
    use std::collections::{HashMap, HashSet};
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn guided_open_requires_exact_filtered_first_stock_row() {
        use super::{guided_row_current, GuidedOpen, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let enabled = HashSet::from(["timer".to_owned()]);
        for (word, kind) in [("timer", GuidedOpen::Timer), ("alarm", GuidedOpen::Alarm)] {
            let action = TimerPlugin.search(word).remove(0);
            let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("timer".into()),
                display_label: None, hide_description: false };
            let query = format!("{word} kind:timer");
            let mut results = LauncherSearchResults::default();
            results.replace(query.clone(), vec![row.clone()], Default::default(), 10);
            let generation = results.generation;
            assert_eq!(guided_row_current(&results, &query, &row, generation, Some(&enabled), None), Some(kind));
            assert!(guided_row_current(&results, &query, &row, generation + 1, Some(&enabled), None).is_none());
            assert!(guided_row_current(&results, &query, &row, generation, Some(&HashSet::new()), None).is_none());
            let caps = HashMap::from([("timer".to_owned(), vec!["completion_dialog".to_owned()])]);
            assert!(guided_row_current(&results, &query, &row, generation, Some(&enabled), Some(&caps)).is_none());
            let mut forged = row.clone();
            forged.action.label.push('!');
            results.replace(query.clone(), vec![forged.clone()], Default::default(), 10);
            assert!(guided_row_current(&results, &query, &forged, results.generation, Some(&enabled), None).is_none());
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.replace(query.clone(), vec![forged.clone(), row.clone()], Default::default(), 10);
            assert!(guided_row_current(&results, &query, &row, results.generation, Some(&enabled), None).is_none());
            assert!(guided_row_current(&results, &query, &forged, results.generation, Some(&enabled), None).is_none());
            for other in [format!("{word} list"), format!("{word} extra"), format!("{word} !kind:timer")] {
                results.replace(other.clone(), vec![row.clone()], Default::default(), 10);
                assert!(guided_row_current(&results, &other, &row, results.generation, Some(&enabled), None).is_none());
            }
        }
    }

    #[::core::prelude::v1::test]
    fn timer_tick_restarts_after_close_without_duplicate_loops() {
        let mut running = false;
        assert!(!super::claim_timer_tick(false, &mut running));
        assert!(super::claim_timer_tick(true, &mut running));
        assert!(!super::claim_timer_tick(true, &mut running));
        // The tick loop releases its claim when it observes the closed view.
        running = false;
        assert!(super::claim_timer_tick(true, &mut running));
        assert!(!super::claim_timer_tick(true, &mut running));
    }

    #[::core::prelude::v1::test]
    fn rejected_show_preserves_draft_and_workspace() {
        let row = TimerRow { id: 42, generation: 7, label: "Timer".into(),
            remaining: Duration::from_secs(60), start_ts: 1_900_000_000,
            kind: TimerKind::Countdown, paused: false };
        let occurrence = super::super::timer_search::Occurrence::from(&row);
        let mut draft = String::from("unfinished draft");
        let mut workspace = vec!["existing"];
        let mut replacement = row.clone();
        replacement.generation += 1;
        for rows in [vec![], vec![replacement], vec![row.clone(), row.clone()]] {
            assert!(!super::with_show_row(&rows, occurrence, |_| {
                draft.clear();
                workspace.push("timer");
            }));
            assert_eq!(draft, "unfinished draft");
            assert_eq!(workspace, ["existing"]);
        }
        assert!(super::with_show_row(&[row], occurrence, |index| {
            assert_eq!(index, 0);
            workspace.push("timer");
        }));
        assert_eq!(draft, "unfinished draft");
        assert_eq!(workspace, ["existing", "timer"]);
    }

    #[test]
    fn timer_open_declines_busy_rehosting_recovery_and_restart() {
        assert!(timer_open_admitted(false, false, true, false, false));
        assert!(timer_open_admitted(false, true, false, false, false));
        assert!(!timer_open_admitted(false, true, true, false, false));
        assert!(!timer_open_admitted(false, true, false, true, false));
        assert!(!timer_open_admitted(false, true, false, false, true));
        assert!(!timer_open_admitted(true, false, false, false, false));
    }

    #[test]
    fn typed_timer_rows_require_exact_stock_action_and_current_gates() {
        let enabled = HashSet::from(["timer".to_owned()]);
        for query in ["timer add 5m tea", "alarm 1d 12:00 meeting"] {
            let row = TimerPlugin.search(query).remove(0);
            assert!(current_provider(query, &row, Some(&enabled), None));
            assert!(!current_provider("timer", &row, Some(&enabled), None));
            assert!(!current_provider(query, &row, Some(&HashSet::new()), None));
            assert!(!current_provider(query, &row, Some(&enabled), Some(&HashMap::from([
                ("timer".to_owned(), vec!["completion_dialog".to_owned()]),
            ]))));
            let mut forged = row;
            forged.label.push('!');
            assert!(!current_provider(query, &forged, Some(&enabled), None));
        }
        assert!(!super::search_providers::TimerBare.search("timer list").iter().any(|row| row.action.starts_with("timer:show:")));
        assert!(super::search_providers::TimerBare.commands().iter().any(|row| row.action == "query:timer add "));
    }

    #[test]
    fn gesture_timer_creation_accepts_only_exact_stock_start_and_alarm_rows() {
        use super::{gesture_timer_command, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let enabled = HashSet::from(["timer".to_owned()]);
        for query in ["timer add 5m tea", "alarm 1d 12:00 meeting"] {
            let action = TimerPlugin.search(query).remove(0);
            assert!(gesture_timer_command(query, &action, Some(&enabled), None).is_some());
            assert!(gesture_timer_command(query, &action, Some(&HashSet::new()), None).is_none());
            let mut forged = action.clone();
            forged.label.push('!');
            assert!(gesture_timer_command(query, &forged, Some(&enabled), None).is_none());
            let make_row = |action, origin| LauncherSearchResult { action, origin, display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.replace(query.into(), vec![make_row(forged, LauncherResultOrigin::Saved),
                make_row(action.clone(), LauncherResultOrigin::Provider("timer".into()))], Default::default(), 10);
            let generation = results.generation;
            assert_ne!(results.resolve_result(generation, 0, query).unwrap().action, action);
            results.replace(query.into(), vec![make_row(action, LauncherResultOrigin::Provider("timer".into()))], Default::default(), 10);
            assert!(results.resolve_result(generation, 0, query).is_none());
        }
        for query in ["timer", "alarm", "timer pause 42", "timer resume 42", "timer cancel 42"] {
            for action in TimerPlugin.search(query) {
                assert!(gesture_timer_command(query, &action, Some(&enabled), None).is_none());
            }
        }
    }

    #[test]
    fn typed_timer_lane_is_single_flight_and_releases_on_drop() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let busy = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(super::HashWakeSignal::default());
        let lane = TypedTimerLane::acquire(busy.clone(), wake.clone()).unwrap();
        assert!(busy.load(Ordering::Acquire));
        assert!(TypedTimerLane::acquire(busy.clone(), wake.clone()).is_none());
        drop(lane);
        assert!(!busy.load(Ordering::Acquire));
        let lane = TypedTimerLane::acquire(busy.clone(), wake).unwrap();
        lane.release();
        assert!(!busy.load(Ordering::Acquire));
    }

    #[test]
    fn pending_pause_retains_exact_painted_row_and_button_identity() {
        let row = TimerRow { id: 42, generation: 7, label: "Timer".into(),
            remaining: Duration::from_secs(60), start_ts: 1_900_000_000, kind: TimerKind::Countdown, paused: false };
        let mut painted = vec![row.clone()];
        let pending = displayed_rows(true, true, &mut painted, || panic!("busy must not sample the session"));
        assert_eq!(pending, vec![row.clone()]);
        assert_eq!(pause_button_id(pending[0].id), pause_button_id(row.id));
        assert!(displayed_rows(true, false, &mut painted, || None).is_empty());
        assert_eq!(displayed_rows(false, false, &mut painted, || None), pending);
        let mut resumed = row;
        resumed.generation += 1;
        resumed.paused = true;
        assert_eq!(displayed_rows(false, false, &mut painted, || Some(vec![resumed.clone()])), vec![resumed]);
        assert!(displayed_rows(false, false, &mut painted, || Some(Vec::new())).is_empty());
        assert!(painted.is_empty());
    }

    #[test]
    fn bare_timer_route_requires_exact_current_stock_action_and_search_capability() {
        let action = TimerPlugin.search("TiMeR").pop().unwrap();
        let enabled = HashSet::from(["timer".to_owned()]);
        assert!(current_provider("TiMeR", &action, Some(&enabled), None));
        assert!(!current_provider(
            "timer list",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!current_provider(
            "timer",
            &action,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_provider(
            "timer",
            &action,
            Some(&enabled),
            Some(&HashMap::from([(
                "timer".to_owned(),
                vec!["completion_dialog".to_owned()]
            )]))
        ));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_provider("timer", &forged, Some(&enabled), None));
        assert_eq!(multi_launcher::sound::SOUND_NAMES[default_sound()], "None");
        let alarm = TimerPlugin.search("ALARM").pop().unwrap();
        assert!(current_provider("ALARM", &alarm, Some(&enabled), None));
        assert!(!current_provider(
            "alarm 1d 12:00",
            &alarm,
            Some(&enabled),
            None
        ));
    }
}
