//! Attached master-output Volume controls.
//!
//! This presenter owns only its Level draft and a readout projection. The
//! RootWindow owns endpoint snapshots, request identity, checked write
//! admission, effects, and cleanup.

use super::*;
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
                || self.cancel_focus.is_focused(window))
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
        self.pending.is_some() || self.cancel_pending.is_some()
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
        body.into_any_element()
    }
}

fn render_master_slider(
    state: &Entity<SliderState>,
    focus: &FocusHandle,
    enabled: bool,
    cx: &mut Context<VolumePanel>,
) -> AnyElement {
    let progress = gpui::relative(state.read(cx).percentage().end);
    let palette = appearance::current(cx).palette;
    let fill = appearance::to_hsla(palette.control_fill);
    let hover_fill = appearance::to_hsla(palette.control_hover_fill);
    let outline = appearance::to_hsla(palette.primary_text);
    Slider::new(state)
        .track_focus(focus)
        .accessibility_label("Master output level slider")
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
