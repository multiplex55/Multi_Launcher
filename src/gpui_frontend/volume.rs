//! Attached master-output Volume controls.
//!
//! This presenter owns only its Level draft and a readout projection. The
//! RootWindow owns endpoint snapshots, request identity, checked write
//! admission, effects, and cleanup.

use super::*;
use multi_launcher::actions::system::session_volume::{SessionAction, SessionScan, SessionSnapshot};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use std::cell::RefCell;
use std::rc::Rc;

const BODY_ID: &str = "volume-body";
const LEVEL_ID: &str = "volume-master-level";
const DECREASE_ID: &str = "volume-level-decrease";
const INCREASE_ID: &str = "volume-level-increase";
const SET_ID: &str = "volume-master-set";
const CANCEL_ID: &str = "volume-cancel";
const CURRENT_ID: &str = "volume-master-current";
const DIAGNOSTIC_ID: &str = "volume-diagnostic";
const PENDING_ID: &str = "volume-pending";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MasterReadout {
    /// Monotonic root-owned publication revision for the exact default
    /// endpoint snapshot. The opaque endpoint identity stays in the service.
    pub(super) endpoint_revision: u64,
    pub(super) current_percent: Option<u8>,
    pub(super) diagnostic: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VolumeDraftState {
    pub(super) level: u8,
}

impl Default for VolumeDraftState {
    fn default() -> Self {
        Self { level: 50 }
    }
}

#[derive(Clone)]
pub(super) struct VolumeActionReceipt {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
    pub(super) revision: u64,
    pub(super) endpoint_revision: Option<u64>,
}

impl VolumeActionReceipt {
    pub(super) fn matches(&self, other: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&other.mount)
            && self.host == other.host
            && self.revision == other.revision
            && self.endpoint_revision == other.endpoint_revision
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MasterReadReason {
    Initial,
    AfterUnknownSet,
}

#[derive(Clone)]
pub(super) enum VolumePanelEvent {
    ReadMaster {
        receipt: VolumeActionReceipt,
        reason: MasterReadReason,
    },
    SetMaster {
        receipt: VolumeActionReceipt,
        percent: u8,
        draft_at_submit: u8,
    },
    Cancel {
        receipt: VolumeActionReceipt,
    },
    ReadSessions {
        receipt: VolumeActionReceipt,
        generation: u64,
    },
    Session {
        receipt: VolumeActionReceipt,
        generation: u64,
        row: SessionSnapshot,
        action: SessionAction,
    },
}

struct SessionControl {
    snapshot: SessionSnapshot,
    draft: u8,
    slider: Option<(Entity<SliderState>, FocusHandle, Subscription)>,
    set_focus: FocusHandle,
    mute_focus: FocusHandle,
}

#[derive(Clone)]
enum PendingRequest {
    Read {
        receipt: VolumeActionReceipt,
        reason: MasterReadReason,
        draft_revision: u64,
    },
    Set {
        receipt: VolumeActionReceipt,
        percent: u8,
        draft_revision: u64,
    },
}

#[derive(Clone)]
struct PendingCancel {
    receipt: VolumeActionReceipt,
    revision_before_cancel: u64,
    request_before_cancel: Option<PendingRequest>,
}

#[derive(Clone)]
struct SliderEdit {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    endpoint_revision: Option<u64>,
}

impl SliderEdit {
    fn accepts(&self, panel: &VolumePanel) -> bool {
        self.mount.is_current()
            && self.mount.matches(&panel.mount)
            && self.host == panel.host
            && self.endpoint_revision
                == panel
                    .readout
                    .as_ref()
                    .map(|readout| readout.endpoint_revision)
    }
}

struct LevelSlider {
    state: Entity<SliderState>,
    edit: Rc<RefCell<Option<SliderEdit>>>,
    _subscription: Subscription,
}

pub(super) struct VolumePanel {
    root: WeakEntity<RootWindow>,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
    pub(super) focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    level_focus: FocusHandle,
    decrease_focus: FocusHandle,
    increase_focus: FocusHandle,
    set_focus: FocusHandle,
    cancel_focus: FocusHandle,
    draft: VolumeDraftState,
    draft_revision: u64,
    readout: Option<MasterReadout>,
    write_capability_valid: bool,
    pending: Option<PendingRequest>,
    cancel_pending: Option<PendingCancel>,
    revision: u64,
    message: Option<String>,
    level_slider: Option<LevelSlider>,
    sessions: Vec<SessionControl>,
    session_generation: u64,
    session_pending: Option<VolumePanelEvent>,
    session_queue: Vec<(SessionSnapshot, SessionAction)>,
    session_message: Option<String>,
    session_refresh_focus: FocusHandle,
}

impl EventEmitter<VolumePanelEvent> for VolumePanel {}

impl VolumePanel {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        mount: utility_mount::MountReceipt,
        draft: VolumeDraftState,
        readout: Option<MasterReadout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = window.window_handle().window_id();
        let draft = VolumeDraftState {
            level: draft.level.min(100),
        };
        let write_capability_valid = readout
            .as_ref()
            .is_some_and(|readout| readout.current_percent.is_some());
        Self {
            root,
            mount,
            host,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            level_focus: cx.focus_handle().tab_stop(true),
            decrease_focus: cx.focus_handle().tab_stop(true),
            increase_focus: cx.focus_handle().tab_stop(true),
            set_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            draft,
            draft_revision: 0,
            readout,
            write_capability_valid,
            pending: None,
            cancel_pending: None,
            revision: 0,
            message: None,
            level_slider: None,
            sessions: Vec::new(),
            session_generation: 0,
            session_pending: None,
            session_queue: Vec::new(),
            session_message: None,
            session_refresh_focus: cx.focus_handle().tab_stop(true),
        }
    }

    pub(super) fn draft(&self) -> VolumeDraftState {
        if self.cancel_pending.is_some() {
            VolumeDraftState::default()
        } else {
            self.draft.clone()
        }
    }

    pub(super) fn ticket(&self) -> VolumeActionReceipt {
        VolumeActionReceipt {
            mount: self.mount.clone(),
            host: self.host,
            revision: self.revision,
            endpoint_revision: self
                .readout
                .as_ref()
                .map(|readout| readout.endpoint_revision),
        }
    }

    pub(super) fn accepts(&self, receipt: &VolumeActionReceipt) -> bool {
        self.ticket().matches(receipt)
    }

    /// Event admission binds an emitted action to this exact mounted body,
    /// including its pending operation and the submitted draft value.
    pub(super) fn accepts_event(&self, event: &VolumePanelEvent) -> bool {
        match event {
            VolumePanelEvent::ReadMaster { receipt, reason } => {
                self.accepts(receipt)
                    && matches!(
                        self.pending.as_ref(),
                        Some(PendingRequest::Read {
                            receipt: pending,
                            reason: pending_reason,
                            ..
                        }) if pending.matches(receipt) && pending_reason == reason
                    )
            }
            VolumePanelEvent::SetMaster {
                receipt,
                percent,
                draft_at_submit,
            } => {
                self.accepts(receipt)
                    && percent == draft_at_submit
                    && self.draft.level == *draft_at_submit
                    && matches!(
                        self.pending.as_ref(),
                        Some(PendingRequest::Set {
                            receipt: pending,
                            percent: pending_percent,
                            draft_revision,
                        }) if pending.matches(receipt)
                            && pending_percent == percent
                            && *draft_revision == self.draft_revision
                    )
            }
            VolumePanelEvent::Cancel { receipt } => {
                self.accepts(receipt)
                    && self
                        .cancel_pending
                        .as_ref()
                        .is_some_and(|pending| pending.receipt.matches(receipt))
            }
            VolumePanelEvent::ReadSessions { receipt, generation } => {
                self.accepts(receipt) && matches!(self.session_pending.as_ref(),
                    Some(VolumePanelEvent::ReadSessions { receipt: pending, generation: g })
                    if pending.matches(receipt) && g == generation)
            }
            VolumePanelEvent::Session { receipt, generation, row, action } => {
                self.accepts(receipt) && *generation == self.session_generation
                    && matches!(self.session_pending.as_ref(),
                    Some(VolumePanelEvent::Session { receipt: pending, generation: g, row: r, action: a })
                    if pending.matches(receipt) && g == generation && r == row && a == action)
            }
        }
    }

    pub(super) fn mount(&self) -> Option<floating_workspace::MountIdentity> {
        self.mount
            .is_current()
            .then(|| floating_workspace::MountIdentity {
                generation: self.mount.generation(),
                session_epoch: self.mount.owner_identity(),
            })
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx)
                || self.resize_focus.is_focused(window)
                || self.level_focus.is_focused(window)
                || self.decrease_focus.is_focused(window)
                || self.increase_focus.is_focused(window)
                || self.set_focus.is_focused(window)
                || self.cancel_focus.is_focused(window)
                || self.session_refresh_focus.is_focused(window)
                || self.sessions.iter().any(|row| row.set_focus.is_focused(window)
                    || row.mute_focus.is_focused(window) || row.slider.as_ref()
                    .is_some_and(|(_, focus, _)| focus.is_focused(window))))
    }

    pub(super) fn focus_start(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            self.level_focus.focus(window, cx);
        }
    }

    /// Called by the host once the exact entity is registered and its event
    /// subscription is installed. The body never reads the endpoint itself.
    pub(super) fn request_initial_read(&mut self, cx: &mut Context<Self>) {
        self.request_read(MasterReadReason::Initial, cx);
    }

    /// Applies the root's current endpoint projection only for the exact read
    /// request. User edits made while the read was pending remain authoritative.
    pub(super) fn apply_readout(
        &mut self,
        receipt: &VolumeActionReceipt,
        mut readout: MasterReadout,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt)
            || self.cancel_pending.is_some()
            || !matches!(self.pending.as_ref(), Some(PendingRequest::Read { receipt: pending, .. }) if pending.matches(receipt))
        {
            return false;
        }
        if readout.current_percent.is_some_and(|percent| percent > 100) {
            readout.current_percent = None;
            readout.diagnostic =
                Some("The output endpoint returned a level outside the supported range.".into());
        }
        let draft_revision = match self.pending.take() {
            Some(PendingRequest::Read { draft_revision, .. }) => draft_revision,
            _ => return false,
        };
        if self.draft_revision == draft_revision {
            self.draft.level = readout.current_percent.unwrap_or(50);
        }
        self.write_capability_valid = readout.current_percent.is_some();
        self.message = readout.diagnostic.clone();
        self.readout = Some(readout);
        self.level_slider = None;
        self.advance_revision();
        cx.notify();
        true
    }

    /// Applies an acknowledgement from the shared checked writer. The root
    /// converts the opaque observed endpoint snapshot to a readout projection.
    pub(super) fn apply_ack(
        &mut self,
        receipt: &VolumeActionReceipt,
        requested_percent: u8,
        observed: MasterReadout,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt) || self.cancel_pending.is_some() {
            return false;
        }
        let Some(PendingRequest::Set {
            receipt: pending_receipt,
            percent,
            draft_revision,
        }) = self.pending.clone()
        else {
            return false;
        };
        if !pending_receipt.matches(receipt) || percent != requested_percent {
            return false;
        }
        self.pending = None;
        let observed = sanitize_readout(observed);
        if self.draft_revision == draft_revision {
            self.draft.level = observed.current_percent.unwrap_or(requested_percent);
        }
        self.write_capability_valid = observed.current_percent.is_some();
        self.message = Some(match observed.current_percent {
            Some(current) => {
                format!("Applied {requested_percent}%; current output reports {current}%.")
            }
            None => observed
                .diagnostic
                .clone()
                .unwrap_or_else(|| "Set completed, but the current level is unavailable.".into()),
        });
        self.readout = Some(observed);
        self.level_slider = None;
        self.advance_revision();
        cx.notify();
        true
    }

    /// Root supplies a diagnostic from the Volume error controller. When the
    /// checked writer reports an uncertain post-write outcome, the last
    /// readback stays visible but Set is disabled until the follow-up read.
    pub(super) fn apply_set_failure(
        &mut self,
        receipt: &VolumeActionReceipt,
        diagnostic: String,
        invalidate_write_capability: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt) || self.cancel_pending.is_some() {
            return false;
        }
        if !matches!(self.pending.as_ref(), Some(PendingRequest::Set { receipt: pending, .. }) if pending.matches(receipt))
        {
            return false;
        }
        self.pending = None;
        self.message = Some(diagnostic);
        self.advance_revision();
        if invalidate_write_capability {
            self.write_capability_valid = false;
            self.request_read(MasterReadReason::AfterUnknownSet, cx);
        } else {
            cx.notify();
        }
        true
    }

    /// Clears a request rejected before the root asks the checked writer to act.
    pub(super) fn reject(
        &mut self,
        receipt: &VolumeActionReceipt,
        diagnostic: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts(receipt) {
            return false;
        }
        if let Some(cancel) = self.cancel_pending.take() {
            self.pending = cancel.request_before_cancel;
            self.revision = cancel.revision_before_cancel;
            self.message = Some(diagnostic);
            cx.notify();
            return true;
        }
        if self.session_pending.take().is_some() {
            self.session_queue.clear();
            self.sessions.clear();
            self.session_message = Some(diagnostic);
            cx.notify();
            return true;
        }
        self.pending = None;
        self.message = Some(diagnostic);
        self.advance_revision();
        cx.notify();
        true
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mount) = self.mount() else {
            return false;
        };
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root
                        .volume
                        .view
                        .as_ref()
                        .is_some_and(|view| view.entity_id() == cx.entity_id())
                    && root
                        .floating_workspace
                        .is_mounted(super::volume_host::KEY, mount)
                    && root.floating_workspace.focused_window() == Some(super::volume_host::KEY)
                    && root.floating_workspace_host_is_current()
                    && !root.restart_admission.is_fenced()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }

    fn busy(&self) -> bool {
        self.pending.is_some() || self.cancel_pending.is_some() || self.session_pending.is_some()
    }

    pub(super) fn request_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.mount.is_current() || self.busy() { return; }
        self.session_generation = self.session_generation.wrapping_add(1).max(1);
        let event = VolumePanelEvent::ReadSessions {
            receipt: self.ticket(), generation: self.session_generation,
        };
        self.session_pending = Some(event.clone());
        self.session_message = Some("Reading application volumes…".into());
        cx.emit(event);
        cx.notify();
    }

    pub(super) fn apply_sessions(&mut self, event: &VolumePanelEvent,
        result: Result<SessionScan, String>, cx: &mut Context<Self>) {
        if !self.accepts_event(event) { return; }
        self.session_pending = None;
        self.session_queue.clear();
        self.sessions.clear();
        match result {
            Ok(scan) => {
                self.session_message = (scan.unavailable != 0).then(||
                    format!("{} audio sessions unavailable.", scan.unavailable));
                self.sessions = scan.rows.into_iter().map(|snapshot| SessionControl {
                    draft: snapshot.value, snapshot, slider: None,
                    set_focus: cx.focus_handle().tab_stop(true),
                    mute_focus: cx.focus_handle().tab_stop(true),
                }).collect();
            }
            Err(error) => self.session_message = Some(error),
        }
        cx.notify();
    }

    fn dispatch_session(&mut self, row: SessionSnapshot, action: SessionAction, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.cancel_pending.is_some() || !self.mount.is_current() { return; }
        if self.session_pending.is_some() {
            // Keep the latest slider value for each exact session while the
            // shared worker drains. Button actions retain their ordering.
            if matches!(action, SessionAction::Level(_)) {
                if let Some((_, queued)) = self.session_queue.iter_mut().find(|(r, a)|
                    r.same_session(&row) && matches!(a, SessionAction::Level(_))) {
                    *queued = action;
                    return;
                }
            }
            self.session_queue.push((row, action));
            return;
        }
        let Some(current) = self.sessions.iter().find(|r| r.snapshot.same_session(&row)) else { return; };
        if current.snapshot.request(action).is_err() { return; }
        let event = VolumePanelEvent::Session {
            receipt: self.ticket(), generation: self.session_generation,
            row: current.snapshot.clone(), action,
        };
        self.session_pending = Some(event.clone());
        cx.emit(event);
        cx.notify();
    }

    pub(super) fn apply_session(&mut self, event: &VolumePanelEvent,
        result: Result<SessionSnapshot, String>, cx: &mut Context<Self>) {
        if !self.accepts_event(event) { return; }
        let VolumePanelEvent::Session { row, action, .. } = event else { return; };
        self.session_pending = None;
        match result {
            Ok(observed) if row.same_session(&observed) => {
                if let Some(control) = self.sessions.iter_mut().find(|r| r.snapshot.same_session(row)) {
                    if matches!(action, SessionAction::Level(value) if control.draft == *value) {
                        control.draft = observed.value;
                    }
                    control.snapshot = observed;
                }
                self.session_message = None;
                if !self.session_queue.is_empty() {
                    let (next, action) = self.session_queue.remove(0);
                    self.dispatch_session(next, action, cx);
                }
            }
            result => {
                self.session_queue.clear();
                self.sessions.clear();
                self.session_message = Some(result.err().unwrap_or_else(|| "Audio session changed. Refresh applications.".into()));
            }
        }
        cx.notify();
    }

    fn edits_locked(&self) -> bool {
        self.cancel_pending.is_some() || matches!(self.pending, Some(PendingRequest::Set { .. }))
    }

    fn can_set(&self) -> bool {
        !self.busy()
            && self.write_capability_valid
            && self
                .readout
                .as_ref()
                .is_some_and(|readout| readout.current_percent.is_some())
    }

    fn advance_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn change_draft(&mut self, percent: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits_locked() || !self.current(window, cx) {
            return;
        }
        let percent = percent.min(100);
        if self.draft.level != percent {
            self.draft.level = percent;
            self.draft_revision = self.draft_revision.wrapping_add(1);
            cx.notify();
        }
    }

    fn increment(
        &mut self,
        receipt: &VolumeActionReceipt,
        draft_revision: u64,
        increase: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt)
            || draft_revision != self.draft_revision
            || self.edits_locked()
            || !self.current(window, cx)
        {
            return;
        }
        let next = if increase {
            self.draft.level.saturating_add(1).min(100)
        } else {
            self.draft.level.saturating_sub(1)
        };
        if next == self.draft.level {
            return;
        }
        self.draft.level = next;
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.level_slider = None;
        cx.notify();
    }

    fn request_read(&mut self, reason: MasterReadReason, cx: &mut Context<Self>) {
        if !self.mount.is_current() || self.busy() {
            return;
        }
        self.advance_revision();
        let receipt = self.ticket();
        self.pending = Some(PendingRequest::Read {
            receipt: receipt.clone(),
            reason,
            draft_revision: self.draft_revision,
        });
        if reason == MasterReadReason::Initial {
            self.message = Some("Reading the current output level…".into());
        }
        cx.emit(VolumePanelEvent::ReadMaster { receipt, reason });
        cx.notify();
    }

    fn request_set(
        &mut self,
        receipt: &VolumeActionReceipt,
        draft_revision: u64,
        draft_at_submit: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt)
            || !self.current(window, cx)
            || !self.can_set()
            || draft_revision != self.draft_revision
            || self.draft.level != draft_at_submit
        {
            return;
        }
        let percent = draft_at_submit.min(100);
        self.advance_revision();
        let receipt = self.ticket();
        self.pending = Some(PendingRequest::Set {
            receipt: receipt.clone(),
            percent,
            draft_revision: self.draft_revision,
        });
        self.message = Some(format!("Setting master output to {percent}%…"));
        cx.emit(VolumePanelEvent::SetMaster {
            receipt,
            percent,
            draft_at_submit: percent,
        });
        cx.notify();
    }

    fn request_cancel(
        &mut self,
        receipt: &VolumeActionReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.accepts(receipt) || !self.current(window, cx) || self.cancel_pending.is_some() {
            return;
        }
        let revision_before_cancel = self.revision;
        self.advance_revision();
        let receipt = self.ticket();
        let rollback = PendingCancel {
            receipt: receipt.clone(),
            revision_before_cancel,
            request_before_cancel: self.pending.clone(),
        };
        self.cancel_pending = Some(rollback);
        // Cancel closes the stock dialog. The root sees the default draft if
        // it retires this exact mount; a refusal restores the current request.
        cx.emit(VolumePanelEvent::Cancel { receipt });
        cx.notify();
    }

    fn level_slider(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut LevelSlider {
        let draft_level = self.draft.level;
        let slider = self.level_slider.get_or_insert_with(|| {
            let edit = Rc::new(RefCell::new(None::<SliderEdit>));
            let edit_for_event = edit.clone();
            let state = cx.new(|_| {
                SliderState::new()
                    .min(0.0)
                    .max(100.0)
                    .step(1.0)
                    .default_value(f32::from(draft_level))
            });
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |panel, state, event: &SliderEvent, window, cx| {
                    let SliderEvent::Change(SliderValue::Single(value)) = event else {
                        return;
                    };
                    let Some(edit) = edit_for_event.borrow().clone() else {
                        return;
                    };
                    if !value.is_finite()
                        || !edit.accepts(panel)
                        || !panel.current(window, cx)
                        || panel.edits_locked()
                        || panel
                            .level_slider
                            .as_ref()
                            .is_none_or(|slider| slider.state != *state)
                    {
                        return;
                    }
                    panel.change_draft(value.round().clamp(0.0, 100.0) as u8, window, cx);
                },
            );
            LevelSlider {
                state,
                edit,
                _subscription: subscription,
            }
        });
        if slider.state.read(cx).value().end() != f32::from(draft_level) {
            slider.state.update(cx, |state, cx| {
                state.set_value(f32::from(draft_level), window, cx);
            });
        }
        *slider.edit.borrow_mut() = Some(SliderEdit {
            mount: self.mount.clone(),
            host: self.host,
            endpoint_revision: self
                .readout
                .as_ref()
                .map(|readout| readout.endpoint_revision),
        });
        slider
    }

    fn session_slider(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>)
        -> (Entity<SliderState>, FocusHandle) {
        if self.sessions[index].slider.is_none() {
            let value = self.sessions[index].draft;
            let generation = self.session_generation;
            let state = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0)
                .default_value(f32::from(value)));
            let focus = cx.focus_handle().tab_stop(true);
            let subscription = cx.subscribe_in(&state, window,
                move |panel, state, event: &SliderEvent, window, cx| {
                    let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
                    if !value.is_finite() || generation != panel.session_generation
                        || !panel.current(window, cx) || panel.pending.is_some()
                        || panel.cancel_pending.is_some()
                        || matches!(panel.session_pending.as_ref(), Some(VolumePanelEvent::ReadSessions { .. })) { return; }
                    let Some(control) = panel.sessions.get_mut(index) else { return; };
                    if control.slider.as_ref().is_none_or(|(s, _, _)| s != state) { return; }
                    let value = value.round().clamp(0.0, 100.0) as u8;
                    if control.draft == value { return; }
                    control.draft = value;
                    let row = control.snapshot.clone();
                    panel.dispatch_session(row, SessionAction::Level(value), cx);
                    cx.notify();
                });
            self.sessions[index].slider = Some((state, focus, subscription));
        }
        let (state, focus, _) = self.sessions[index].slider.as_ref().unwrap();
        if state.read(cx).value().end() != f32::from(self.sessions[index].draft) {
            let value = f32::from(self.sessions[index].draft);
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        (state.clone(), focus.clone())
    }

    fn session_button(&mut self, generation: u64, row: SessionSnapshot, action: SessionAction,
        window: &mut Window, cx: &mut Context<Self>) {
        if generation != self.session_generation || !self.current(window, cx)
            || self.session_pending.is_some() || self.pending.is_some() || self.cancel_pending.is_some()
            || !self.sessions.iter().any(|r| r.snapshot == row) { return; }
        self.dispatch_session(row, action, cx);
    }
}

impl Render for VolumePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }
        let receipt = self.ticket();
        let busy = self.busy();
        let editing_disabled = self.edits_locked();
        let set_enabled = self.can_set();
        let current_text = self
            .readout
            .as_ref()
            .and_then(|readout| readout.current_percent)
            .map(|percent| format!("Current: {percent}%"))
            .unwrap_or_else(|| "Current level unavailable".into());

        let level_focus = self.level_focus.clone();
        let slider = self.level_slider(window, cx);
        let slider = div().id(LEVEL_ID).child(render_master_slider(
            &slider.state,
            &level_focus,
            !editing_disabled,
            "Master output level slider",
            cx,
        ));

        let decrease_receipt = receipt.clone();
        let decrease_draft_revision = self.draft_revision;
        let decrease = Button::new(DECREASE_ID)
            .label("−1")
            .small()
            .compact()
            .tab_stop(true)
            .track_focus(&self.decrease_focus)
            .disabled(editing_disabled)
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.increment(
                    &decrease_receipt,
                    decrease_draft_revision,
                    false,
                    window,
                    cx,
                );
            }));

        let increase_receipt = receipt.clone();
        let increase_draft_revision = self.draft_revision;
        let increase = Button::new(INCREASE_ID)
            .label("+1")
            .small()
            .compact()
            .tab_stop(true)
            .track_focus(&self.increase_focus)
            .disabled(editing_disabled)
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.increment(&increase_receipt, increase_draft_revision, true, window, cx);
            }));

        let set_receipt = receipt.clone();
        let set_draft_revision = self.draft_revision;
        let set_draft_level = self.draft.level;
        let set = Button::new(SET_ID)
            .label("Set")
            .small()
            .compact()
            .primary()
            .tab_stop(true)
            .track_focus(&self.set_focus)
            .disabled(!set_enabled)
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.request_set(
                    &set_receipt,
                    set_draft_revision,
                    set_draft_level,
                    window,
                    cx,
                );
            }));

        let cancel_receipt = receipt;
        let cancel = Button::new(CANCEL_ID)
            .label("Cancel")
            .small()
            .compact()
            .tab_stop(true)
            .track_focus(&self.cancel_focus)
            .disabled(self.cancel_pending.is_some())
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.request_cancel(&cancel_receipt, window, cx);
            }));

        let mut body = div()
            .id(BODY_ID)
            .role(Role::Group)
            .aria_label("Master volume controls")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .p_2()
            .overflow_y_scroll()
            .child(Label::new("System output").text_size(px(16.0)))
            .child(Label::new(current_text).id(CURRENT_ID));

        if let Some(message) = self.message.as_ref() {
            body = body.child(Label::new(message.clone()).id(DIAGNOSTIC_ID));
        }
        if busy {
            body = body.child(Label::new("Volume request pending…").id(PENDING_ID));
        }

        body = body.child(
            div()
                .id("volume-master-controls")
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new("Level"))
                .child(slider)
                .child(Label::new(format!("{}%", self.draft.level)).id("volume-master-draft"))
                .child(decrease)
                .child(increase)
                .child(set)
                .child(cancel),
        );

        if self.readout.is_none() && self.message.is_none() {
            body = body.child(Label::new("Reading the current output level…"));
        } else if !self.write_capability_valid && self.readout.is_some() {
            body = body.child(Label::new(
                "Set is unavailable until the endpoint is verified again.",
            ));
        }
        body = body.child(Label::new("Applications").text_size(px(16.0)));
        if let Some(message) = self.session_message.as_ref() {
            body = body.child(Label::new(message.clone()));
        }
        for index in 0..self.sessions.len() {
            let row = self.sessions[index].snapshot.clone();
            let draft = self.sessions[index].draft;
            let generation = self.session_generation;
            let (state, focus) = self.session_slider(index, window, cx);
            let slider = render_master_slider(&state, &focus,
                self.pending.is_none() && self.cancel_pending.is_none()
                    && !matches!(self.session_pending.as_ref(), Some(VolumePanelEvent::ReadSessions { .. })),
                "Application level slider", cx);
            let set_row = row.clone();
            let mute_row = row.clone();
            let set_focus = self.sessions[index].set_focus.clone();
            let mute_focus = self.sessions[index].mute_focus.clone();
            let button_busy = self.session_pending.is_some() || self.pending.is_some() || self.cancel_pending.is_some();
            let controls = div().id(("volume-session", index)).flex().flex_col().gap_1()
                .child(Label::new(format!("{} (PID {})", row.name, row.pid())))
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .child(slider)
                    .child(Label::new(format!("{draft}%")))
                    .child(Button::new(("volume-session-set", index)).label("Set").small().compact()
                        .track_focus(&set_focus)
                        .disabled(button_busy)
                        .on_click(cx.listener(move |panel, _, window, cx| {
                            panel.session_button(generation, set_row.clone(), SessionAction::Level(draft), window, cx);
                        })))
                    .child(Button::new(("volume-session-mute", index)).label("Mute").small().compact()
                        .track_focus(&mute_focus)
                        .disabled(button_busy || row.muted.is_none())
                        .on_click(cx.listener(move |panel, _, window, cx| {
                            if let Some(muted) = mute_row.muted {
                                panel.session_button(generation, mute_row.clone(), SessionAction::Mute(!muted), window, cx);
                            }
                        }))));
            body = body.child(if row.muted == Some(true) { controls.child(Label::new("Muted")) } else { controls });
        }
        let refresh_receipt = self.ticket();
        body = body.child(Button::new("volume-session-refresh").label("Refresh applications").small().compact()
            .track_focus(&self.session_refresh_focus)
            .disabled(self.busy())
            .on_click(cx.listener(move |panel, _, window, cx| {
                if panel.accepts(&refresh_receipt) && panel.current(window, cx) {
                    panel.request_sessions(cx);
                }
            })));
        body.into_any_element()
    }
}

fn render_master_slider(
    state: &Entity<SliderState>,
    focus: &FocusHandle,
    enabled: bool,
    label: &'static str,
    cx: &mut Context<VolumePanel>,
) -> AnyElement {
    let progress = gpui::relative(state.read(cx).percentage().end);
    let palette = appearance::current(cx).palette;
    let fill = appearance::to_hsla(palette.control_fill);
    let hover_fill = appearance::to_hsla(palette.control_hover_fill);
    let outline = appearance::to_hsla(palette.primary_text);
    Slider::new(state)
        .track_focus(focus)
        .accessibility_label(label)
        .disabled(!enabled)
        .w(px(216.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .child(
            SliderTrack::new(state)
                .disabled(!enabled)
                .w_full()
                .h(px(24.0))
                .flex()
                .items_center()
                .child(
                    SliderIndicator::new(state)
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .bg(fill)
                        .rounded(px(4.0))
                        .child(
                            SliderThumb::new(state)
                                .absolute()
                                .left(progress)
                                .top(px(-7.0))
                                .ml(px(-8.0))
                                .w(px(16.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(outline)
                                .bg(fill)
                                .hover(move |style| style.bg(hover_fill)),
                        ),
                ),
        )
        .into_any_element()
}

fn sanitize_readout(mut readout: MasterReadout) -> MasterReadout {
    if readout.current_percent.is_some_and(|percent| percent > 100) {
        readout.current_percent = None;
        readout.diagnostic =
            Some("The output endpoint returned a level outside the supported range.".into());
    }
    readout
}
