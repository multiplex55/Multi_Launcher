use super::*;
use multi_launcher::mkmacro::{
    RecordingInsertError, RecordingNote, RecordingReviewMode, RecordingReviewSession,
    RecordingReviewView, RecordingTarget,
};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const KEY: &str = "mkmacro-recording-review";
pub(in crate::gpui_frontend) const FLOATING_KEY: FloatingWindowKey = FloatingWindowKey::MkMacroRecordingReview;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 780.,
    height: 620.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};

static NEXT_REVIEW_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(super) fn next_epoch() -> u64 {
    NEXT_REVIEW_EPOCH.fetch_add(1, Ordering::Relaxed).max(1)
}

fn recording_preview_block_reason(
    pair: Option<&multi_launcher::mkmacro::PlaybackRecorderPair>,
) -> Option<&'static str> {
    if pair.is_some_and(playback::pair_recorder_blocks_playback) {
        return Some("Stop recording before previewing.");
    }
    pair
        .map(|pair| pair.playback().snapshot())
        .filter(|snapshot| {
            matches!(
                snapshot.state,
                multi_launcher::mkmacro::RuntimeState::Running
                    | multi_launcher::mkmacro::RuntimeState::Paused
                    | multi_launcher::mkmacro::RuntimeState::Stopping
            )
        })
        .map(|_| "Another playback operation is active.")
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct HostState {
    pub(in crate::gpui_frontend) view: Option<Entity<Pane>>,
    pub(in crate::gpui_frontend) popup: Option<utility_mount::UtilityPopup>,
    pub(in crate::gpui_frontend) retiring: Vec<RetiringHashWindow>,
}

pub(in crate::gpui_frontend) struct Pane {
    pub(in crate::gpui_frontend) manager: WeakEntity<Manager>,
    pub(in crate::gpui_frontend) root: WeakEntity<RootWindow>,
    pub(in crate::gpui_frontend) session: Option<RecordingReviewSession>,
    pub(in crate::gpui_frontend) admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    pub(in crate::gpui_frontend) mount: utility_mount::MountReceipt,
    pub(in crate::gpui_frontend) host: AnyWindowHandle,
    native: Option<NativeWindow>,
    pub(in crate::gpui_frontend) popout: bool,
    rehosting: bool,
    field_host: WindowId,
    focus: FocusHandle,
    resize: FocusHandle,
    body_scroll: ScrollHandle,
    presentation_error: Option<String>,
    geometry_error: Option<String>,
    reconfigure_confirmation: bool,
    notes_expanded: bool,
    details_expanded: bool,
    preview_owner: Option<PreviewOwner>,
    pub(super) editor: Option<children::review::Host>,
    pub(super) edit_focus: FocusHandle,
    next_editor: u64,
    _manager_subscription: Option<Subscription>,
}

struct PreviewOwner {
    pane_id: EntityId,
    mount: utility_mount::MountReceipt,
    epoch: u64,
    run: playback::ReviewRun,
    pair: Arc<multi_launcher::mkmacro::PlaybackRecorderPair>,
}

impl PreviewOwner {
    fn matches(
        &self,
        pane_id: EntityId,
        mount: &utility_mount::MountReceipt,
        epoch: u64,
    ) -> bool {
        self.pane_id == pane_id
            && self.epoch == epoch
            && self.mount.matches(mount)
            && self.mount.is_current()
    }
}

impl Pane {
    pub(super) fn new(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        session: RecordingReviewSession,
        admission: Arc<RestartAdmission>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        cx.on_release(|pane, app| {
            if let Some(editor) = pane.editor.take() { editor.retire(app); }
        }).detach();
        let manager_subscription = manager
            .upgrade()
            .map(|manager| cx.observe(&manager, |_, _, cx| cx.notify()));
        Self {
            manager,
            root,
            session: Some(session),
            admission,
            mount: owner.attach(),
            owner,
            host: window.window_handle(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            field_host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
            body_scroll: ScrollHandle::new(),
            presentation_error: None,
            geometry_error: None,
            reconfigure_confirmation: false,
            notes_expanded: false,
            details_expanded: false,
            preview_owner: None,
            editor: None,
            edit_focus: cx.focus_handle(),
            next_editor: 0,
            _manager_subscription: manager_subscription,
        }
    }

    pub(in crate::gpui_frontend) fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }

    pub(in crate::gpui_frontend) fn open(&self) -> bool {
        self.mount.is_current() && !self.admission.is_fenced()
    }

    pub(in crate::gpui_frontend) fn rehosting(&self) -> bool {
        self.rehosting
    }

    pub(in crate::gpui_frontend) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open() && self.popout == popout && self.host.window_id() == id
    }

    pub(in crate::gpui_frontend) fn native_close_current(
        &self,
        id: WindowId,
        native: Option<NativeWindow>,
        window: &Window,
    ) -> bool {
        let Some(native) = native else { return false; };
        self.mounted(id, true)
            && self.editor.is_none()
            && !self.rehosting
            && self.native == Some(native)
            && checked_native_window(window) == Ok(Some(native))
            && native_window_is_valid(native)
    }

    pub(super) fn in_host(&self, window: &Window) -> bool {
        self.mount.is_current() && self.host.window_id() == window.window_handle().window_id()
    }

    pub(in crate::gpui_frontend) fn session_epoch(&self) -> Option<u64> {
        self.session.as_ref().map(RecordingReviewSession::epoch)
    }

    pub(in crate::gpui_frontend) fn window_title(&self) -> SharedString {
        self.session
            .as_ref()
            .map(|session| format!("Recording Review — {}", session.epoch()).into())
            .unwrap_or_else(|| "Recording Review".into())
    }

    pub(in crate::gpui_frontend) fn can_interact(&self, expected_mount: &utility_mount::MountReceipt, epoch: u64, window: &Window) -> bool {
        self.editor.is_none() && self.host_current(expected_mount, epoch, window)
    }

    fn host_current(&self, expected_mount: &utility_mount::MountReceipt, epoch: u64, window: &Window) -> bool {
        self.open()
            && !self.rehosting
            && expected_mount.is_current()
            && self.mount.matches(expected_mount)
            && self.in_host(window)
            && self.session_epoch() == Some(epoch)
    }

    pub(super) fn set_session(&mut self, session: Option<RecordingReviewSession>, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() { editor.retire(cx); }
        if self.session_epoch() != session.as_ref().map(RecordingReviewSession::epoch) {
            self.stop_current_preview();
            self.notes_expanded = false;
            self.details_expanded = false;
        }
        self.session = session;
        self.reconfigure_confirmation = false;
        self.presentation_error = None;
        self.body_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }

    pub(in crate::gpui_frontend) fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }

    pub(in crate::gpui_frontend) fn set_geometry_error(&mut self, value: Option<String>) {
        self.geometry_error = value;
    }

    pub(in crate::gpui_frontend) fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>) {
        self.host = host;
        self.native = native;
        self.field_host = host.window_id();
        self.mount = self.owner.attach();
        let session_epoch = self.session_epoch();
        let session_ticket = self.session.as_ref().and_then(RecordingReviewSession::preview_ticket);
        if let Some(preview) = self.preview_owner.as_mut()
            && session_epoch == Some(preview.epoch)
            && session_ticket == Some(preview.run.ticket)
        {
            preview.mount = self.mount.clone();
        }
    }

    pub(in crate::gpui_frontend) fn retire(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() { editor.retire(cx); }
        self.stop_current_preview();
        self.owner.retire();
        self.rehosting = false;
    }

    fn stop_current_preview(&mut self) {
        let Some(owner) = self.preview_owner.take() else {
            return;
        };
        owner.pair.playback().stop_recording_preview(owner.run.ticket);
    }

    fn current_preview_ticket(
        &self,
        pane_id: EntityId,
        epoch: u64,
    ) -> Option<u64> {
        let session = self.session.as_ref()?;
        let ticket = session.preview_ticket()?;
        self.preview_owner
            .as_ref()
            .filter(|owner| owner.matches(pane_id, &self.mount, epoch) && owner.run.ticket == ticket)
            .map(|_| ticket)
    }

    fn current_preview_pair(
        &self,
        pane_id: EntityId,
        epoch: u64,
    ) -> Option<Arc<multi_launcher::mkmacro::PlaybackRecorderPair>> {
        self.current_preview_ticket(pane_id, epoch)?;
        self.preview_owner
            .as_ref()
            .filter(|owner| owner.matches(pane_id, &self.mount, epoch))
            .map(|owner| owner.pair.clone())
    }

    fn observe_preview_status(
        &mut self,
        pane_id: EntityId,
        epoch: u64,
        ticket: u64,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if !self.open()
            || self.session_epoch() != Some(epoch)
            || self.current_preview_ticket(pane_id, epoch) != Some(ticket)
        {
            return None;
        }
        let prior_state = self.session.as_ref().map(|session| {
            (
                session.preview_state(),
                session
                    .preview_diagnostic()
                    .map(|diagnostic| diagnostic.message.clone()),
            )
        });
        let pair = self.current_preview_pair(pane_id, epoch)?;
        let (active, snapshot) = pair.playback().recording_preview_status(ticket);
        if let Some(snapshot) = snapshot.filter(|snapshot| {
            snapshot.origin
                == (multi_launcher::mkmacro::RuntimeOrigin::RecordingPreview { ticket })
        }) {
            if let Some(session) = self.session.as_mut() {
                session.observe_preview(&snapshot);
            }
        } else if !active
            && let Some(session) = self.session.as_mut()
        {
            session.preview_state = Some(multi_launcher::mkmacro::RuntimeState::Stopped);
        }
        let current_state = self.session.as_ref().map(|session| {
            (
                session.preview_state(),
                session
                    .preview_diagnostic()
                    .map(|diagnostic| diagnostic.message.clone()),
            )
        });
        if prior_state != current_state {
            cx.notify();
        }
        Some(active)
    }

    fn start_preview_observer(
        &self,
        pane_id: EntityId,
        epoch: u64,
        ticket: u64,
        cx: &mut Context<Self>,
    ) {
        let pane = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let active = pane
                    .update(cx, |pane, cx| {
                        pane.observe_preview_status(pane_id, epoch, ticket, cx)
                    })
                    .ok()
                    .flatten();
                if active != Some(true) {
                    return;
                }
            }
        })
        .detach();
    }

    fn can_preview(
        &self,
        pane_id: EntityId,
        epoch: u64,
        cx: &App,
    ) -> bool {
        if !self.open() || self.rehosting || self.editor.is_some() || self.admission.is_fenced() {
            return false;
        }
        let Some(target) = self
            .session
            .as_ref()
            .filter(|session| session.epoch() == epoch)
            .map(RecordingReviewSession::effective_target)
        else {
            return false;
        };
        let Some(manager) = self.manager.upgrade() else {
            return false;
        };
        let manager = manager.read(cx);
        if !manager.recording_preview_available(pane_id, epoch, &self.mount, target, cx) {
            return false;
        }
        let pair = manager.recording_preview_runtime(pane_id, epoch, &self.mount);
        recording_preview_block_reason(pair.as_deref()).is_none()
    }

    fn play_preview(
        &mut self,
        expected_mount: &utility_mount::MountReceipt,
        epoch: u64,
        selected_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_interact(expected_mount, epoch, window) {
            return;
        }
        let Some(_admission) = self.admission.admit() else {
            return;
        };
        let pane_id = cx.entity().entity_id();
        if self.session.as_ref().is_none_or(|session| session.epoch() != epoch) {
            return;
        }
        if self.current_preview_ticket(pane_id, epoch).is_some_and(|ticket| {
            self.current_preview_pair(pane_id, epoch)
                .is_some_and(|pair| pair.playback().recording_preview_status(ticket).0)
        }) {
            return;
        }
        let manager_pair = self.manager.upgrade().and_then(|manager| {
            manager
                .read(cx)
                .recording_preview_runtime(pane_id, epoch, &self.mount)
        });
        if let Some(reason) = recording_preview_block_reason(manager_pair.as_deref()) {
            self.presentation_error = Some(reason.to_owned());
            cx.notify();
            return;
        }
        let Some(session) = self.session.as_ref().filter(|session| session.epoch() == epoch) else {
            return;
        };
        let target = session.effective_target();
        let plan = match session.preview_plan(selected_range) {
            Ok(plan) => plan,
            Err(error) => {
                self.presentation_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        if plan.steps.is_empty() {
            self.presentation_error = Some("There are no reviewed actions to preview.".into());
            cx.notify();
            return;
        }

        let pane_mount = self.mount.clone();
        let Some(manager) = self.manager.upgrade() else {
            self.presentation_error = Some("The MkMacro Manager is unavailable.".into());
            cx.notify();
            return;
        };
        let source = manager.read(cx).recording_preview_source(
            pane_id,
            epoch,
            &pane_mount,
            target,
            &plan,
            cx,
        );
        let Some(source) = source else {
            self.presentation_error = Some(
                "The MkMacro draft or Recording Review changed before trial playback.".into(),
            );
            cx.notify();
            return;
        };
        let source = match source {
            Ok(source) => source,
            Err(error) => {
                self.presentation_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let still_current = manager.read(cx).recording_preview_source_current(
            pane_id,
            epoch,
            &pane_mount,
            &source,
            cx,
        );
        if !still_current
            || !self.can_interact(expected_mount, epoch, window)
            || self.session.as_ref().is_none_or(|session| {
                session.epoch() != epoch || session.effective_target() != target
            })
        {
            self.presentation_error = Some(
                "The MkMacro draft or Recording Review changed before trial playback.".into(),
            );
            cx.notify();
            return;
        }
        if let Some(reason) = recording_preview_block_reason(Some(&source.pair)) {
            self.presentation_error = Some(reason.to_owned());
            cx.notify();
            return;
        }

        let run = match playback::start_review(
            &source.pair,
            &source.document,
            target.macro_id,
            || {
                anyhow::ensure!(self.can_interact(expected_mount, epoch, window)
                    && self.host == window.window_handle() && window.is_window_active()
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && !self.reconfigure_confirmation,
                    "Recording Review is not the current window.");
                let root = self.root.upgrade()
                    .ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
                self.focus.focus(window, cx);
                let root = root.read(cx);
                anyhow::ensure!(root.mkmacro_recording_review.view.as_ref()
                    .is_some_and(|view| view.entity_id() == pane_id)
                    && root.mkmacro.as_ref().is_some_and(|view| view.entity_id() == manager.entity_id())
                    && root.mkmacro_playback.lifetime.get().is_some_and(|pair| Arc::ptr_eq(pair, &source.pair)),
                    "The MkMacro Manager or Recording Review changed before trial playback.");
                playback::KeyboardRun::capture(root, &pane_mount, self.native, &self.focus, window)
            },
        ) {
            Ok(run) => run,
            Err(error) => {
                self.presentation_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let ticket = run.ticket;
        self.preview_owner = Some(PreviewOwner {
            pane_id,
            mount: pane_mount,
            epoch,
            run,
            pair: source.pair,
        });
        if let Some(session) = self.session.as_mut() {
            session.preview_ticket = Some(ticket);
            session.preview_state = Some(multi_launcher::mkmacro::RuntimeState::Running);
            session.preview_diagnostic = None;
            session.message = None;
        }
        self.presentation_error = None;
        self.start_preview_observer(pane_id, epoch, ticket, cx);
        cx.notify();
    }

    fn stop_preview(
        &mut self,
        expected_mount: &utility_mount::MountReceipt,
        epoch: u64,
        ticket: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.host_current(expected_mount, epoch, window) {
            return;
        }
        let pane_id = cx.entity().entity_id();
        if self.current_preview_ticket(pane_id, epoch) != Some(ticket) {
            return;
        }
        let Some(pair) = self.current_preview_pair(pane_id, epoch) else {
            return;
        };
        if pair.playback().stop_recording_preview(ticket) {
            if let Some(session) = self.session.as_mut()
                && session.epoch() == epoch
                && session.preview_ticket() == Some(ticket)
            {
                session.preview_state = Some(multi_launcher::mkmacro::RuntimeState::Stopping);
            }
            cx.notify();
        } else {
            self.observe_preview_status(pane_id, epoch, ticket, cx);
        }
    }

    pub(in crate::gpui_frontend) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    pub(in crate::gpui_frontend) fn focus_dock_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool {
        self.resize.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn focus_pointer(
        &mut self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus_host(window, cx),
            PointerKind::Resize => self.resize.focus(window, cx),
        }
    }

    pub(super) fn request_rehost(&mut self, expected_mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !expected_mount.is_current() || !self.mount.matches(expected_mount)
            || !self.in_host(window) || self.rehosting || !self.open() || self.editor.is_some()
        {
            return;
        }
        let Some(native) = checked_native_window(window).ok().flatten()
            .filter(|native| native_window_is_valid(*native))
        else {
            self.presentation_error = Some("The Recording Review host could not be checked.".into());
            cx.notify();
            return;
        };
        if current_foreground_identity() != Some(native.identity) {
            self.presentation_error = Some("Activate Recording Review before changing its window mode.".into());
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        self.rehosting = true;
        self.presentation_error = None;
        let target = !self.popout;
        let mount = self.mount.clone();
        let pane = cx.entity();
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized: true,
            visibility_revision: revision,
        };
        let root = self.root.clone();
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                root.start_mkmacro_recording_review_rehost(pane, target, mount, gesture, cx)
            });
        });
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn cancel_current(&mut self, expected_mount: &utility_mount::MountReceipt, epoch: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_interact(expected_mount, epoch, window) {
            return false;
        }
        let pane_id = cx.entity().entity_id();
        let result = self.manager.update(cx, |manager, _| {
            manager.cancel_recording_review(pane_id, epoch)
        }).ok().flatten();
        match result {
            Some(Some(next)) => {
                if let Some(session) = self.session.as_mut() { session.clear_sensitive(); }
                self.reconfigure_confirmation = false;
                self.presentation_error = None;
                let title = format!("Recording Review — {}", next.epoch());
                self.set_session(Some(next), cx);
                if self.popout {
                    window.set_window_title(&title);
                }
                false
            }
            Some(None) => {
                if let Some(session) = self.session.as_mut() { session.clear_sensitive(); }
                self.reconfigure_confirmation = false;
                self.presentation_error = None;
                self.set_session(None, cx);
                true
            }
            None => false,
        }
    }

    fn recording_target_state(
        &self,
        pane: EntityId,
        epoch: u64,
        target: RecordingTarget,
        cx: &Context<Self>,
    ) -> (Option<Result<(), RecordingInsertError>>, Vec<(u64, u64, String)>) {
        let Some(manager) = self.manager.upgrade() else {
            return (None, Vec::new());
        };
        let status = manager
            .read(cx)
            .recording_target_status(pane, epoch, target);
        let choices = if status.as_ref().is_some_and(|result| {
            matches!(
                result,
                Err(RecordingInsertError::MissingTargetMacro
                    | RecordingInsertError::AmbiguousTargetMacro)
            )
        }) {
            manager
                .read(cx)
                .recording_target_choices(pane, epoch)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        (status, choices)
    }

    fn current_target_status(
        &self,
        pane: EntityId,
        epoch: u64,
        cx: &App,
    ) -> Option<Result<(), RecordingInsertError>> {
        if self.session.is_none() {
            return None;
        }
        let target = self.session.as_ref()?.effective_target();
        let manager = self.manager.upgrade()?;
        manager
            .read(cx)
            .recording_target_status(pane, epoch, target)
    }

    fn current_target_choices(
        &self,
        pane: EntityId,
        epoch: u64,
        cx: &App,
    ) -> Option<Vec<(u64, u64, String)>> {
        let manager = self.manager.upgrade()?;
        manager
            .read(cx)
            .recording_target_choices(pane, epoch)
    }

    fn target_recovery_controls(
        &self,
        expected_mount: utility_mount::MountReceipt,
        epoch: u64,
        window: &Window,
        status: Option<&Result<(), RecordingInsertError>>,
        choices: Vec<(u64, u64, String)>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_interact = self.can_interact(&expected_mount, epoch, window);
        let warning = match status {
            Some(Ok(())) => return None,
            Some(Err(error)) => error.to_string(),
            None => "The MkMacro Manager is unavailable or this review has expired.".to_owned(),
        };
        let mut controls = div()
            .id("mkmacro-review-recording-target")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new(warning).text_color(cx.theme().warning));

        match status {
            Some(Err(
                RecordingInsertError::MissingOrReusedAnchor | RecordingInsertError::AmbiguousAnchor,
            )) => {
                let append_mount = expected_mount;
                controls = controls.child(
                    Button::new("mkmacro-review-append-recovery")
                        .label("Append to end")
                        .self_start()
                        .tab_stop(true)
                        .disabled(!can_interact)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if !pane.can_interact(&append_mount, epoch, window) {
                                return;
                            }
                            if !matches!(
                                pane.current_target_status(cx.entity().entity_id(), epoch, cx),
                                Some(Err(
                                    RecordingInsertError::MissingOrReusedAnchor
                                        | RecordingInsertError::AmbiguousAnchor
                                ))
                            ) {
                                pane.presentation_error = Some(
                                    "The insertion point changed. Review the current target status before recovering."
                                        .to_owned(),
                                );
                                cx.notify();
                                return;
                            }
                            if let Some(session) = pane.session.as_mut() {
                                session.recover_append_to_original_macro();
                                pane.presentation_error = None;
                                cx.notify();
                            }
                        })),
                );
            }
            Some(Err(
                RecordingInsertError::MissingTargetMacro | RecordingInsertError::AmbiguousTargetMacro,
            )) => {
                let mut options = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Label::new("Retarget and append:"));
                for (macro_id, macro_generation, name) in choices {
                    let retarget_mount = expected_mount.clone();
                    options = options.child(
                        Button::new(SharedString::from(format!(
                            "mkmacro-review-retarget-{macro_id}"
                        )))
                        .label(format!("{} (#{macro_id})", name))
                        .tab_stop(true)
                        .disabled(!can_interact)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if !pane.can_interact(&retarget_mount, epoch, window) {
                                return;
                            }
                            if !matches!(
                                pane.current_target_status(cx.entity().entity_id(), epoch, cx),
                                Some(Err(
                                    RecordingInsertError::MissingTargetMacro
                                        | RecordingInsertError::AmbiguousTargetMacro
                                ))
                            ) || !pane
                                .current_target_choices(cx.entity().entity_id(), epoch, cx)
                                .is_some_and(|choices| {
                                    choices.iter().any(
                                        |(offered_id, offered_generation, _)| {
                                            *offered_id == macro_id
                                                && *offered_generation == macro_generation
                                        },
                                    )
                                })
                            {
                                pane.presentation_error = Some(
                                    "The macro target changed. Choose from the current retarget options."
                                        .to_owned(),
                                );
                                cx.notify();
                                return;
                            }
                            if let Some(session) = pane.session.as_mut() {
                                session.retarget_append(macro_id, macro_generation);
                                pane.presentation_error = None;
                                cx.notify();
                            }
                        })),
                    );
                }
                controls = controls.child(options);
            }
            Some(Ok(())) => return None,
            Some(Err(_)) | None => {}
        }
        Some(controls.into_any_element())
    }

    fn apply_current(
        &mut self,
        expected_mount: &utility_mount::MountReceipt,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_interact(expected_mount, epoch, window) {
            return;
        }
        let Some(session) = self.session.as_ref() else { return; };
        if session.proposed_steps().is_empty() {
            return;
        }
        let target = session.effective_target();
        let plan = session.proposal_plan();
        let pane_id = cx.entity().entity_id();
        let result = self.manager.upgrade().and_then(|manager| {
            manager.update(cx, |manager, cx| {
                manager.apply_recording_review(pane_id, epoch, target, plan, cx)
            })
        });
        match result {
            Some(Ok(next)) => {
                if let Some(session) = self.session.as_mut() {
                    session.clear_sensitive();
                }
                self.reconfigure_confirmation = false;
                self.presentation_error = None;
                let title = next
                    .as_ref()
                    .map(|session| format!("Recording Review — {}", session.epoch()));
                self.set_session(next, cx);
                if self.popout {
                    window.set_window_title(title.as_deref().unwrap_or("Recording Review"));
                }
                if self.session.is_none() {
                    self.retire_empty_review(expected_mount, window, cx);
                }
            }
            Some(Err(error)) => {
                self.presentation_error = Some(error.to_string());
                cx.notify();
            }
            None => {
                self.presentation_error = Some(
                    "The MkMacro Manager could not apply this recording. Finish pending macro edits and check the target before retrying."
                        .to_owned(),
                );
                cx.notify();
            }
        }
    }

    fn retire_empty_review(
        &mut self,
        expected_mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open()
            || self.rehosting
            || !self.mount.matches(expected_mount)
            || !expected_mount.is_current()
            || !self.in_host(window)
            || self.session.is_some()
        {
            return false;
        }

        let pane_id = cx.entity().entity_id();
        let native_shell = self.popout;
        if native_shell {
            let id = window.window_handle().window_id();
            let native = checked_native_window(window).ok().flatten();
            let popup_is_current = self.native_close_current(id, native, window)
                && native.is_some_and(|native| self.root.upgrade().is_some_and(|root| {
                    root.read(cx).mkmacro_recording_review.popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == id && popup.native == Some(native)
                    })
                }));
            if !popup_is_current {
                self.presentation_error = Some("The checked Recording Review window is no longer current.".into());
                cx.notify();
                return false;
            }
        }

        let retired = self.manager.update(cx, |manager, _| {
            manager.dismiss_empty_recording_review(pane_id)
        }).unwrap_or(false);
        if !retired {
            return false;
        }

        if native_shell {
            // Keep the popup registration until its checked close observer retires the shell.
            window.remove_window();
        } else {
            self.retire(cx);
            self.root.update(cx, |root, cx| {
                root.retire_mkmacro_recording_review(pane_id, cx)
            }).ok();
        }
        true
    }

    fn view_tabs(&self, expected_mount: utility_mount::MountReceipt, epoch: u64, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else { return Empty.into_any_element(); };
        let current = session.view();
        let mut tabs = div().flex().flex_wrap().items_center().gap_1();
        for (view, label) in [
            (RecordingReviewView::Literal, "Literal"),
            (RecordingReviewView::Cleaned, "Cleaned"),
            (RecordingReviewView::Actions, "Actions"),
        ] {
            let selected = current == view;
            let expected_mount = expected_mount.clone();
            tabs = tabs.child(
                Button::new(SharedString::from(format!("mkmacro-review-view-{label}")))
                    .label(label)
                    .small()
                    .when(selected, |button| button.primary())
                    .when(!selected, |button| button.ghost())
                    .disabled(!self.open() || self.rehosting || self.editor.is_some())
                    .tab_stop(true)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if pane.can_interact(&expected_mount, epoch, window)
                            && let Some(session) = pane.session.as_mut()
                        {
                            session.set_view(view);
                            cx.notify();
                        }
                    })),
            );
        }
        tabs.into_any_element()
    }

    fn suggestion_rows(&self, expected_mount: utility_mount::MountReceipt, epoch: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(session) = self.session.as_ref() else { return Vec::new(); };
        session.suggestions().iter().map(|suggestion| {
            let id = suggestion.id;
            let enabled = session.enabled_suggestions().contains(&id);
            let description = suggestion.description.clone();
            let rationale = suggestion.rationale.clone();
            let confidence = format!("{:?}", suggestion.confidence);
            let owner = cx.weak_entity();
            let expected_mount = expected_mount.clone();
            let mode_generated = session.mode() == RecordingReviewMode::Generated;
            let unavailable = !self.open() || self.rehosting || self.editor.is_some();
            div()
                .id(("mkmacro-review-suggestion", id.0))
                .flex()
                .items_start()
                .gap_2()
                .child(
                    Checkbox::new(SharedString::from(format!("mkmacro-review-suggestion-check-{}", id.0)))
                        .checked(enabled)
                        .disabled(!mode_generated || unavailable)
                        .accessibility_label(format!("Apply suggestion: {description}"))
                        .on_change(move |state, _, window, app| {
                            let next = state == gpui_kit::base::CheckboxState::Checked;
                            let _ = owner.update(app, |pane, cx| {
                                if !pane.can_interact(&expected_mount, epoch, window) { return; }
                                let Some(session) = pane.session.as_mut() else { return; };
                                pane.presentation_error = session.toggle_suggestion(id, next).err().map(|error| error.to_string());
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                )
                .flex_1()
                .child(
                    div().flex().flex_col().gap(px(2.))
                        .child(Label::new(format!("{description} · {confidence} confidence")))
                        .child(Label::new(rationale).text_color(cx.theme().muted_foreground)),
                )
                .into_any_element()
        }).collect()
    }

    fn selected_details(&self) -> Option<AnyElement> {
        let session = self.session.as_ref()?;
        let primary = session.primary()?;
        let step = session.proposed_steps().iter().find(|step| step.review_id == primary)?;
        let mut details = div()
            .id("mkmacro-review-selected-details")
            .flex()
            .flex_col()
            .gap(px(2.))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(gpui::transparent_black());
        details = details
            .child(Label::new(format!("Provenance: {:?}", step.provenance)))
            .child(Label::new(format!("Delay: {} ms · Repeat: {}", step.delay_after_ms, step.repeat)));
        if step.metadata.bookmarked {
            details = details.child(Label::new("Marker: bookmarked"));
        }
        if !step.metadata.comment.is_empty() {
            details = details.child(Label::new(format!("Annotation: {}", step.metadata.comment)));
        }
        Some(details.into_any_element())
    }

    fn review_body(
        &self,
        expected_mount: utility_mount::MountReceipt,
        epoch: u64,
        window: &Window,
        target_status: Option<Result<(), RecordingInsertError>>,
        target_choices: Vec<(u64, u64, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(session) = self.session.as_ref() else {
            return div()
                .id("mkmacro-review-empty")
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(Label::new("No completed recording is awaiting review."))
                .into_any_element();
        };
        let stats = session.statistics();
        let header = div()
            .id("mkmacro-review-statistics")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(Label::new(format!(
                "{} raw · {} literal → {} cleaned → {} proposed",
                stats.raw_event_count,
                stats.literal_action_count,
                stats.cleaned_action_count,
                stats.generated_action_count
            )).text_size(px(14.)))
            .child(Label::new(format!(
                "{:.1}% reduction · {:.2}s",
                stats.reduction_percent,
                stats.duration.as_secs_f32()
            )).text_size(px(14.)));
        let status = if session.dropped_event_count() > 0 {
            Some(Label::new(format!("{} input events were dropped", session.dropped_event_count()))
                .text_color(cx.theme().warning))
        } else {
            None
        };
        let mode = Label::new(match session.mode() {
            RecordingReviewMode::Generated => "Generated mode",
            RecordingReviewMode::Editable => "Editable mode",
        });
        let preview_state = session.preview_state().map(|state| {
            Label::new(match state {
                multi_launcher::mkmacro::RuntimeState::Running => "Previewing",
                multi_launcher::mkmacro::RuntimeState::Paused => "Preview Paused",
                multi_launcher::mkmacro::RuntimeState::Stopping => "Preview Stopping",
                multi_launcher::mkmacro::RuntimeState::Completed => "Preview Completed",
                multi_launcher::mkmacro::RuntimeState::Stopped => "Preview Stopped",
                multi_launcher::mkmacro::RuntimeState::Failed => "Preview Failed",
                multi_launcher::mkmacro::RuntimeState::Idle => "Preview Idle",
            })
            .text_color(cx.theme().muted_foreground)
        });
        let preview_diagnostic = session.preview_diagnostic().map(|diagnostic| {
            let mut details = div()
                .id("mkmacro-review-preview-diagnostic")
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Label::new(format!("Preview failed: {}", diagnostic.message))
                        .text_color(cx.theme().danger),
                );
            for (key, value) in &diagnostic.context {
                details = details.child(
                    Label::new(format!("{key}: {value}"))
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground),
                );
            }
            details.into_any_element()
        });
        let suggestions = self.suggestion_rows(expected_mount.clone(), epoch, cx);
        let selected_details = self.selected_details();
        let notes = session.notes().iter().map(|note| match note {
            RecordingNote::Marker { timestamp_us } => format!("Marker at {:.3}s", *timestamp_us as f64 / 1_000_000.0),
            RecordingNote::Annotation { timestamp_us, text } => format!("Annotation at {:.3}s: {text}", *timestamp_us as f64 / 1_000_000.0),
        }).collect::<Vec<_>>();
        let view = session.view();
        let palette = appearance::current(cx).palette;
        let rows = match view {
            RecordingReviewView::Literal => session.literal_steps().iter().enumerate().map(|(index, step)| {
                div().id(("mkmacro-review-literal", index as u64)).flex().items_center().gap_2().min_h(px(24.))
                    .child(Label::new(format!("{}. {:?} · +{} ms", index + 1, step.action, step.delay_after_ms)).text_size(px(14.)))
                    .into_any_element()
            }).collect::<Vec<_>>(),
            RecordingReviewView::Cleaned => session.cleaned_plan().steps.iter().enumerate().map(|(index, step)| {
                div().id(("mkmacro-review-cleaned", index as u64)).flex().items_center().gap_2().min_h(px(24.))
                    .child(Label::new(format!("{}. {} — {:?}", index + 1, multi_launcher::gui::mkmacro_dialog::action_catalog::action_name(&step.action), step.provenance)).text_size(px(14.)))
                    .into_any_element()
            }).collect::<Vec<_>>(),
            RecordingReviewView::Actions => session.proposed_steps().iter().enumerate().map(|(index, step)| {
                let id = step.review_id;
                let mouse_mount = expected_mount.clone();
                let key_mount = expected_mount.clone();
                let selected = session.selection().contains(&id);
                let action = multi_launcher::gui::mkmacro_dialog::action_catalog::action_name(&step.action);
                let details = multi_launcher::gui::mkmacro_dialog::action_catalog::action_details(&step.action);
                div()
                    .id(("mkmacro-review-action", id.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(px(24.))
                    .px_1()
                    .rounded_sm()
                    .when(selected, |row| {
                        row.bg(appearance::to_hsla(palette.selection_fill))
                            .border_1()
                            .border_color(appearance::to_hsla(palette.selection_border))
                    })
                    .role(Role::Button)
                    .aria_label(format!("Action {}: {action} — {details}", index + 1))
                    .tab_index(0)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |pane, event: &MouseDownEvent, window, cx| {
                        if !pane.can_interact(&mouse_mount, epoch, window) { return; }
                        let Some(session) = pane.session.as_mut() else { return; };
                        session.select(id, event.modifiers.control || event.modifiers.platform, event.modifiers.shift);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |pane, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" && pane.can_interact(&key_mount, epoch, window)
                            && let Some(session) = pane.session.as_mut()
                        {
                            session.select(id, false, false);
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }))
                    .child(Label::new(format!("{}. {action} — {details}", index + 1)).text_size(px(14.)))
                    .into_any_element()
            }).collect::<Vec<_>>(),
        };
        let mut body = div()
            .id("mkmacro-review-content")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w(px(0.))
            .px_2()
            .pt(px(4.))
            .pb_2()
            .child(header)
            .children(status)
            .child(self.view_tabs(expected_mount.clone(), epoch, cx))
            .child(mode);
        if !suggestions.is_empty() {
            body = body
                .child(Label::new("Smart transformations").text_color(cx.theme().muted_foreground))
                .children(suggestions);
        }
        if selected_details.is_some() {
            let details_mount = expected_mount.clone();
            let disclosure = Button::new("mkmacro-review-selected-details-disclosure")
                .label(if self.details_expanded {
                    "▾ Selected action details"
                } else {
                    "▸ Selected action details"
                })
                .small()
                .ghost()
                .tab_stop(true)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if pane.can_interact(&details_mount, epoch, window) {
                        pane.details_expanded = !pane.details_expanded;
                        cx.notify();
                    }
                }));
            body = body.child(div().flex().w_full().justify_start().child(disclosure));
            if self.details_expanded {
                body = body.children(selected_details);
            }
        }
        if !notes.is_empty() {
            let disclosure_mount = expected_mount.clone();
            let disclosure = Button::new("mkmacro-review-notes-disclosure")
                .label(if self.notes_expanded {
                    "▾ Markers and annotations"
                } else {
                    "▸ Markers and annotations"
                })
                .small()
                .ghost()
                .tab_stop(true)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if pane.can_interact(&disclosure_mount, epoch, window) {
                        pane.notes_expanded = !pane.notes_expanded;
                        cx.notify();
                    }
                }));
            body = body.child(
                div()
                    .flex()
                    .w_full()
                    .justify_start()
                    .child(disclosure),
            );
            if self.notes_expanded {
                body = body.child(
                    div()
                        .id("mkmacro-review-notes")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .ml_2()
                        .pl_2()
                        .border_l_1()
                        .border_color(cx.theme().border)
                        .children(notes.into_iter().enumerate().map(|(index, note)| {
                            Label::new(note)
                                .id(("mkmacro-review-note", index as u64))
                                .text_size(px(14.))
                                .into_any_element()
                        })),
                );
            }
        }
        if !session.clipboard_observations().is_empty() {
            body = body.child(Label::new(format!("{} clipboard observations retained for this review", session.clipboard_observations().len()))
                .text_color(cx.theme().muted_foreground));
        }
        body = body.child(div().h(px(1.)).w_full().bg(cx.theme().border));
        if !rows.is_empty() {
            body = body.children(rows);
            body = body.child(div().h(px(1.)).w_full().bg(cx.theme().border));
        }
        body = body.child(self.editing_controls(expected_mount.clone(), epoch, cx));
        if let Some(controls) = self.target_recovery_controls(
            expected_mount.clone(),
            epoch,
            window,
            target_status.as_ref(),
            target_choices,
            cx,
        ) {
            body = body.child(controls);
        }
        if self.reconfigure_confirmation {
            let confirm_mount = expected_mount.clone();
            let keep_mount = expected_mount.clone();
            body = body.child(
                div().id("mkmacro-review-reconfigure-confirmation").flex().items_center().gap_2().p_2()
                    .child(Label::new("Regenerate from cleanup? This discards local review edits."))
                    .child(Button::new("mkmacro-review-reconfigure-confirm").label("Discard edits and regenerate").tab_stop(true)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if pane.can_interact(&confirm_mount, epoch, window) && let Some(session) = pane.session.as_mut() {
                                pane.presentation_error = session.reconfigure(true).err().map(|error| error.to_string());
                                pane.reconfigure_confirmation = false;
                                cx.notify();
                            }
                        })))
                    .child(Button::new("mkmacro-review-reconfigure-cancel").label("Keep edits").tab_stop(true)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if pane.can_interact(&keep_mount, epoch, window) { pane.reconfigure_confirmation = false; cx.notify(); }
                        })))
                    .into_any_element(),
            );
        }
        if let Some(message) = session.message() {
            body = body.child(Label::new(message.to_owned()).text_color(cx.theme().danger));
        }
        body = body.children(preview_diagnostic).children(preview_state);
        body.into_any_element()
    }

    fn editing_controls(&self, expected_mount: utility_mount::MountReceipt, epoch: u64, cx: &mut Context<Self>) -> AnyElement {
        let can_interact = self.open() && !self.rehosting && self.editor.is_none();
        let offer = self.session.as_ref().and_then(|session| {
            children::review::Offer::capture(session, expected_mount.clone())
        });
        let can_open = can_interact && !self.reconfigure_confirmation && offer.is_some();
        let open_editor = cx.listener(move |pane, _, window, cx| {
            let Some(offer) = offer.clone() else { return; };
            if pane.editor.is_some() || pane.reconfigure_confirmation { return; }
            let Some(_permit) = pane.admission.admit() else { return; };
            let serial = pane.next_editor.saturating_add(1);
            match children::review::Host::open(pane, offer, serial, window, cx) {
                Ok(host) => {
                    pane.editor = Some(host);
                    pane.next_editor = serial;
                    pane.presentation_error = None;
                }
                Err(error) => pane.presentation_error = Some(error),
            }
            cx.notify();
        });
        let can_edit = can_interact
            && self.session.as_ref().is_some_and(|session| {
                session.view() == RecordingReviewView::Actions && !session.selection().is_empty()
            });
        let can_undo = can_interact && self.session.as_ref().is_some_and(RecordingReviewSession::can_undo);
        let can_redo = can_interact && self.session.as_ref().is_some_and(RecordingReviewSession::can_redo);
        let can_reset = can_interact && self.session.is_some();

        let delete_mount = expected_mount.clone();
        let delete = cx.listener(move |pane, _, window, cx| {
            pane.edit(&delete_mount, epoch, window, cx, |session| session.delete_selected());
        });
        let trim_before_mount = expected_mount.clone();
        let trim_before = cx.listener(move |pane, _, window, cx| {
            pane.edit(&trim_before_mount, epoch, window, cx, |session| session.trim_before_selection());
        });
        let trim_after_mount = expected_mount.clone();
        let trim_after = cx.listener(move |pane, _, window, cx| {
            pane.edit(&trim_after_mount, epoch, window, cx, |session| session.trim_after_selection());
        });
        let undo_mount = expected_mount.clone();
        let undo = cx.listener(move |pane, _, window, cx| {
            pane.edit(&undo_mount, epoch, window, cx, |session| {
                if session.undo() { Ok(()) } else { Err(multi_launcher::mkmacro::RecordingReviewError::NoSelection) }
            });
        });
        let redo_mount = expected_mount.clone();
        let redo = cx.listener(move |pane, _, window, cx| {
            pane.edit(&redo_mount, epoch, window, cx, |session| {
                if session.redo() { Ok(()) } else { Err(multi_launcher::mkmacro::RecordingReviewError::NoSelection) }
            });
        });
        let reconfigure_mount = expected_mount;
        let reconfigure = cx.listener(move |pane, _, window, cx| {
            if !pane.can_interact(&reconfigure_mount, epoch, window) { return; }
            if let Some(session) = pane.session.as_mut() {
                if session.mode() == RecordingReviewMode::Editable {
                    pane.reconfigure_confirmation = true;
                } else if let Err(error) = session.reconfigure(false) {
                    pane.presentation_error = Some(error.to_string());
                }
                cx.notify();
            }
        });

        div()
            .id("mkmacro-review-editing-controls")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(Button::new("mkmacro-review-delete").label("Delete selected").tab_stop(true).disabled(!can_edit).on_click(delete))
                .child(Button::new("mkmacro-review-trim-before").label("Trim before").tab_stop(true).disabled(!can_edit).on_click(trim_before))
                .child(Button::new("mkmacro-review-trim-after").label("Trim after").tab_stop(true).disabled(!can_edit).on_click(trim_after))
                .child(Button::new("mkmacro-review-edit-action").label("Edit action")
                    .track_focus(&self.edit_focus).tab_stop(can_open).disabled(!can_open)
                    .tooltip("Select one Delay, Key Press, Key Down, Key Up or Text action")
                    .on_click(open_editor))
                .child(Button::new("mkmacro-review-undo").label("Undo review edit").tab_stop(true).disabled(!can_undo).on_click(undo))
                .child(Button::new("mkmacro-review-redo").label("Redo review edit").tab_stop(true).disabled(!can_redo).on_click(redo)))
            .child(div().flex().items_center().gap_1()
                .child(Button::new("mkmacro-review-reconfigure").label("Reconfigure cleanup").tab_stop(true).disabled(!can_reset).on_click(reconfigure)))
            .into_any_element()
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.session.is_some() && !self.rehosting && !self.admission.is_fenced();
        let expected_mount = self.mount.clone();
        div()
            .id("mkmacro-review-toolbar")
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .p_2()
            .child(
                Button::new("mkmacro-review-rehost")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .small()
                    .tab_stop(true)
                    .disabled(!self.open() || self.rehosting || self.editor.is_some())
                    .on_click(cx.listener(move |pane, _, window, cx| pane.request_rehost(&expected_mount, window, cx))),
            )
            .when(self.editor.is_some(), |bar| bar.child(Label::new(
                "Finish or cancel the Action Editor before changing this review."
            )))
            .children(self.presentation_error.as_deref().map(|error| Label::new(error.to_owned()).text_color(cx.theme().danger)))
            .children(self.geometry_error.as_deref().map(|error| Label::new(error.to_owned()).text_color(cx.theme().danger)))
            .when(!enabled, |toolbar| toolbar.opacity(0.9))
            .into_any_element()
    }

    fn footer(
        &self,
        expected_mount: utility_mount::MountReceipt,
        epoch: Option<u64>,
        can_apply: bool,
        active_preview_ticket: Option<u64>,
        can_preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let can_interact = self.open() && !self.rehosting;
        let mut footer = div()
            .id("mkmacro-review-footer")
            .flex()
            .items_center()
            .flex_wrap()
            .justify_between()
            .gap_1()
            .px_2()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border);
        if let Some(epoch) = epoch {
            let cancel_mount = expected_mount.clone();
            let cancel = cx.listener(move |pane, _, window, cx| {
                if pane.cancel_current(&cancel_mount, epoch, window, cx) {
                    pane.retire_empty_review(&cancel_mount, window, cx);
                }
            });
            let apply_mount = expected_mount.clone();
            let apply = cx.listener(move |pane, _, window, cx| {
                pane.apply_current(&apply_mount, epoch, window, cx);
            });
            let preview_actions = if let Some(ticket) = active_preview_ticket {
                let stop_mount = expected_mount.clone();
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("mkmacro-review-stop-preview")
                            .label("Stop Preview")
                            .small()
                            .tab_stop(true)
                            .disabled(!can_interact)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.stop_preview(&stop_mount, epoch, ticket, window, cx);
                            })),
                    )
            } else {
                let all_mount = expected_mount.clone();
                let range_mount = expected_mount.clone();
                let has_steps = self
                    .session
                    .as_ref()
                    .is_some_and(|session| !session.proposed_steps().is_empty());
                let has_selection = self
                    .session
                    .as_ref()
                    .is_some_and(|session| !session.selection().is_empty());
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("mkmacro-review-play-all")
                            .label("Play All")
                            .small()
                            .tab_stop(true)
                            .disabled(!can_preview || !has_steps)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.play_preview(&all_mount, epoch, false, window, cx);
                            })),
                    )
                    .child(
                        Button::new("mkmacro-review-play-selected")
                            .label("Play Selected Range")
                            .small()
                            .tab_stop(true)
                            .disabled(!can_preview || !has_selection)
                            .tooltip("Plays from the first through the last selected action, including intervening rows")
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.play_preview(&range_mount, epoch, true, window, cx);
                            })),
                    )
            };
            footer = footer.child(preview_actions
                .child(Button::new("mkmacro-review-apply").label("Apply").small().tab_stop(true).disabled(!can_apply).on_click(apply))
                .child(Button::new("mkmacro-review-cancel").label("Cancel").small().tab_stop(true).disabled(!can_interact || self.editor.is_some()).on_click(cancel))
                .into_any_element());
        } else {
            let close_mount = expected_mount.clone();
            footer = footer.child(Button::new("mkmacro-review-close-empty").label("Close").small().tab_stop(true)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.retire_empty_review(&close_mount, window, cx);
                })));
        }
        footer.into_any_element()
    }

    fn edit(
        &mut self,
        expected_mount: &utility_mount::MountReceipt,
        epoch: u64,
        window: &Window,
        cx: &mut Context<Self>,
        operation: impl FnOnce(&mut RecordingReviewSession) -> Result<(), multi_launcher::mkmacro::RecordingReviewError>,
    ) {
        if !self.can_interact(expected_mount, epoch, window) { return; }
        let Some(session) = self.session.as_mut() else { return; };
        if let Err(error) = operation(session) {
            self.presentation_error = Some(error.to_string());
        } else {
            self.presentation_error = None;
        }
        cx.notify();
    }

}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.in_host(window) {
            return Empty.into_any_element();
        }
        if self.field_host != window.window_handle().window_id() {
            return div().id("mkmacro-review-transfer").role(Role::Group).aria_label("Recording Review")
                .track_focus(&self.focus).size_full().into_any_element();
        }
        let epoch = self.session_epoch();
        let pane_id = cx.entity().entity_id();
        let preview_ticket = epoch.and_then(|epoch| self.current_preview_ticket(pane_id, epoch));
        let preview_active = match (epoch, preview_ticket) {
            (Some(epoch), Some(ticket)) => self
                .observe_preview_status(pane_id, epoch, ticket, cx)
                .unwrap_or(false),
            _ => false,
        };
        let active_preview_ticket = preview_active.then_some(preview_ticket).flatten();
        let can_preview = epoch.is_some_and(|epoch| {
            self.can_preview(pane_id, epoch, cx) && !preview_active
        });
        let expected_mount = self.mount.clone();
        let (target_status, target_choices) = match (epoch, self.session.as_ref()) {
            (Some(epoch), Some(session)) => self.recording_target_state(
                cx.entity().entity_id(),
                epoch,
                session.effective_target(),
                cx,
            ),
            _ => (None, Vec::new()),
        };
        let can_apply = epoch.is_some()
            && self.editor.is_none()
            && self.open()
            && !self.rehosting
            && target_status.as_ref().is_some_and(Result::is_ok)
            && self
                .session
                .as_ref()
                .is_some_and(|session| !session.proposed_steps().is_empty());
        div()
            .id("mkmacro-recording-review")
            .role(Role::Group)
            .aria_label("Recording Review")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(self.toolbar(cx))
            .child(div().id("mkmacro-review-scroll-region").flex().flex_1().min_h(px(0.)).min_w(px(0.))
                .overflow_y_scroll().track_scroll(&self.body_scroll)
                .child(self.review_body(
                    expected_mount.clone(),
                    epoch.unwrap_or_default(),
                    window,
                    target_status,
                    target_choices,
                    cx,
                )))
            .child(self.footer(
                expected_mount,
                epoch,
                can_apply,
                active_preview_ticket,
                can_preview,
                cx,
            ))
            .into_any_element()
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.stop_current_preview();
    }
}

impl RootWindow {
    pub(super) fn open_mkmacro_recording_review(
        &mut self,
        pane: &Entity<Pane>,
        epoch: u64,
        manager_mount: &utility_mount::MountReceipt,
        pane_mount: &utility_mount::MountReceipt,
        manager_host: WindowId,
        manager_popout: bool,
        automatic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane_id = pane.entity_id();
        let (pane_open, pane_epoch, pane_rehosting, pane_popout, pane_host) = {
            let state = pane.read(cx);
            (state.open(), state.session_epoch(), state.rehosting(), state.popout, state.host.window_id())
        };
        let conflicting_owner_current = self.mkmacro_recording_review.view.as_ref().is_some_and(|current| {
            if current.entity_id() == pane_id { return false; }
            let state = current.read(cx);
            state.session_epoch().is_some_and(|current_epoch| {
                state.manager.upgrade().is_some_and(|manager| {
                    manager.read(cx).recording_review_owner_current(current.entity_id(), current_epoch)
                })
            })
        });
        if !pane_open
            || pane_epoch != Some(epoch)
            || pane_rehosting
            || window.window_handle().window_id() != manager_host
            || !manager_mount.is_current()
            || !pane_mount.is_current()
            || conflicting_owner_current
        {
            return;
        }
        let native = checked_native_window(window).ok().flatten()
            .filter(|native| native_window_is_valid(*native));
        let manager_current = pane.read(cx).manager.upgrade().is_some_and(|manager| {
            manager.read(cx).recording_review_presentation_current(
                pane,
                epoch,
                manager_mount,
                pane_mount,
                manager_host,
                manager_popout,
                native,
                cx,
            )
        });
        if !manager_current { return; }

        // Register the exact current review before native presentation checks.
        // If a Pop Out is not eligible yet, the Manager's explicit Open action
        // can still retry this same Pane and epoch.
        self.mkmacro_recording_review.view = Some(pane.clone());
        cx.notify();
        if pane_popout {
            // A popup for this exact Pane already exists; updating the session
            // above is sufficient and never creates a second utility window.
            if !automatic {
                self.present_mkmacro_recording_review(pane, None, window, cx);
                cx.notify();
            }
            return;
        }
        if self.root_window.is_some_and(|root| root.window_id() == pane_host) {
            self.present_mkmacro_recording_review(pane, None, window, cx);
            cx.notify();
            return;
        }
        if !manager_popout || pane_host != manager_host {
            return;
        }
        if automatic {
            let Some(native) = native.filter(|native| checked_hash_popup_visible(*native)) else {
                return;
            };
            self.present_mkmacro_recording_review(pane, Some(native), window, cx);
        } else {
            self.present_mkmacro_recording_review(pane, None, window, cx);
        }
        cx.notify();
    }

    fn present_mkmacro_recording_review(
        &mut self,
        pane: &Entity<Pane>,
        automatic_manager_source: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (popout, host_id, source, rehosting) = {
            let state = pane.read(cx);
            (state.popout, state.host.window_id(), state.receipt(), state.rehosting)
        };
        if popout {
            self.reveal_mkmacro_recording_review_popup(window, cx);
            return;
        }

        if self.root_window.is_some_and(|root| root.window_id() == host_id) {
            if let Some(mount) = self.sync_mkmacro_recording_review_mount(cx) {
                self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
            }
            return;
        }

        if rehosting || window.window_handle().window_id() != host_id {
            return;
        }
        let Some(native) = checked_native_window(window).ok().flatten()
            .filter(|native| native_window_is_valid(*native))
        else {
            pane.update(cx, |pane, cx| {
                pane.set_error(Some("The MkMacro Manager window could not be checked before opening Recording Review.".into()));
                cx.notify();
            });
            return;
        };
        let foreground_authorized = if let Some(source) = automatic_manager_source {
            if source != native { return; }
            let root = self.native_window
                .filter(|root| native_window_is_valid(*root))
                .map(|root| root.identity);
            let Some(authorized) = super::recording_review_auto_open_authority(
                native.identity,
                root,
                current_foreground_identity(),
            ) else {
                // Another application owns the foreground. Keep this exact Pane
                // in the Manager so its explicit Open action can retry later.
                return;
            };
            authorized
        } else if current_foreground_identity() == Some(native.identity) {
            true
        } else {
            pane.update(cx, |pane, cx| {
                pane.set_error(Some("Activate the MkMacro Manager before opening Recording Review.".into()));
                cx.notify();
            });
            return;
        };

        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        pane.update(cx, |pane, cx| pane.set_rehosting(true, cx));
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized,
            visibility_revision: revision,
        };
        self.start_mkmacro_recording_review_host_rehost(true, source, gesture, cx);
    }

    pub(in crate::gpui_frontend) fn sync_mkmacro_recording_review_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let key = FLOATING_KEY;
        let current = self.mkmacro_recording_review.view.as_ref().and_then(|view| {
            let pane = view.read(cx);
            (self.root_window?.window_id() == pane.host.window_id() && !pane.popout)
                .then(|| MountIdentity { generation: pane.mount.generation(), session_epoch: pane.mount.owner_identity() })
        });
        let Some(mount) = current else {
            self.floating_workspace.unmount(key);
            return None;
        };
        self.floating_workspace.mount_preserving_focus(key, mount);
        Some(mount)
    }

    pub(super) fn start_mkmacro_recording_review_rehost(
        &mut self,
        pane: Entity<Pane>,
        popout: bool,
        source: utility_mount::MountReceipt,
        gesture: hash_dock::Gesture,
        cx: &mut Context<Self>,
    ) {
        if !source.is_current()
            || !self.mkmacro_recording_review.view.as_ref().is_some_and(|current| current.entity_id() == pane.entity_id())
        {
            return;
        }
        let (current_source, rehosting, already_target) = {
            let state = pane.read(cx);
            (source.matches(&state.mount), state.rehosting, state.popout == popout)
        };
        if !current_source { return; }
        if !rehosting || already_target {
            pane.update(cx, |pane, cx| pane.set_rehosting(false, cx));
            return;
        }
        self.start_mkmacro_recording_review_host_rehost(popout, source, gesture, cx);
    }

    pub(in crate::gpui_frontend) fn save_mkmacro_recording_review_size(&mut self, size: PreferredWindowSize, cx: &mut Context<Self>) {
        let Ok(key) = UtilityToolKey::parse(KEY) else { return; };
        let result = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(key, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => if let Some(view) = self.mkmacro_recording_review.view.as_ref() {
                view.update(cx, |view, cx| { view.set_geometry_error(Some(error.to_string())); cx.notify(); });
            },
        }
    }

    pub(in crate::gpui_frontend) fn retire_mkmacro_recording_review(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        if !self.mkmacro_recording_review.view.as_ref().is_some_and(|current| current.entity_id() == pane) {
            return;
        }
        self.mkmacro_recording_review.view = None;
        self.mkmacro_recording_review.popup = None;
        self.floating_workspace.unmount(FLOATING_KEY);
        if let Some(manager) = self.mkmacro.as_ref().cloned() {
            let _ = manager.update(cx, |manager, _| manager.retire_recording_review_pane(pane));
        }
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn focus_mkmacro_recording_review_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.mkmacro_recording_review.view.as_ref().cloned() else { return false; };
        if !self.utility_destination_current(utility_mount::UtilityKind::MkMacroRecordingReview, receipt, window.window_handle().window_id(), cx)
            || self.sync_mkmacro_recording_review_mount(cx).is_none()
            || !self.floating_workspace.raise(FLOATING_KEY)
        {
            return false;
        }
        let focused = view.update(cx, |view, cx| view.focus_dock_frame(window, cx));
        cx.notify();
        focused
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.mkmacro_recording_review.view.clone()?;
    let mount = root.sync_mkmacro_recording_review_mount(cx)?;
    let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let fitted = root.floating_workspace.fitted_rect(FLOATING_KEY, DEFAULT_SIZE, available)?;
    let movement = root.floating_workspace.reserve_capture(FLOATING_KEY, mount, PointerKind::Move)?;
    let resize = root.floating_workspace.reserve_capture(FLOATING_KEY, mount, PointerKind::Resize)?;
    Some(ReviewFrame { root: cx.weak_entity(), view, mount, fitted, movement, resize, metrics, palette }.into_any_element())
}

#[derive(IntoElement)]
struct ReviewFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<Pane>,
    mount: MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for ReviewFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone().update(app, |root, cx| {
            root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx).then(|| self.frame(cx))
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl ReviewFrame {
    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let view = self.view.clone();
        let mount = self.mount;
        let movement = self.movement;
        let fitted = self.fitted;
        let metrics = self.metrics;
        let palette = self.palette;
        let title = div().id("mkmacro-review-title-drag").flex().flex_1().h_full().items_center().justify_center()
            .child(Label::new(view.read(cx).window_title()).id("mkmacro-review-title").text_size(px(metrics.heading_text_size)));
        let title = floating_workspace::pointer_region(title, movement, fitted, cx);
        let close_view = view.clone();
        let displayed_mount = view.read(cx).receipt();
        let displayed_epoch = view.read(cx).session_epoch();
        let title = div().flex().items_center().h(px(36.)).px_2().child(title).child(
            Button::new("mkmacro-review-title-close").label("×").small().ghost().tab_stop(true)
                .disabled(view.read(cx).editor.is_some())
                .accessibility_label("Cancel current recording review")
                .on_click(cx.listener(move |root, _, window, cx| {
                    if let Some(pane) = root.mkmacro_recording_review.view.as_ref()
                        .filter(|pane| pane.entity_id() == close_view.entity_id())
                        .cloned()
                    {
                        let pane_id = pane.entity_id();
                        let exhausted = pane.update(cx, |pane, cx| {
                            if pane.mount.generation() == mount.generation
                                && pane.mount.owner_identity() == mount.session_epoch
                                && let Some(epoch) = displayed_epoch
                                && pane.can_interact(&displayed_mount, epoch, window)
                            {
                                pane.cancel_current(&displayed_mount, epoch, window, cx)
                            } else {
                                false
                            }
                        });
                        if exhausted {
                            pane.update(cx, |pane, cx| pane.retire(cx));
                            root.retire_mkmacro_recording_review(pane_id, cx);
                        }
                    }
                })),
        );
        let resize = div().id("mkmacro-review-resize").absolute().bottom_0().right_0().size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight).role(Role::Button).aria_label("Resize Recording Review")
            .track_focus(&self.view.read(cx).resize).tab_index(0).child(Label::new("↘"))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(FLOATING_KEY, mount, event.keystroke.key.as_str(), window, cx)
                { cx.stop_propagation(); }
            }));
        let view = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.))
            .child(self.view.clone()).child(floating_workspace::pointer_region(resize, self.resize, fitted, cx));
        floating_workspace::floating_frame(
            "mkmacro-recording-review-frame".into(),
            "Recording Review",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            view,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
        }))
        .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            root.update_floating_workspace_pointer_drag(FLOATING_KEY, &event.drag(cx).clone(), event.event.position, cx);
        }))
        .into_any_element()
    }
}
