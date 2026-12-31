//! GPUI ownership of one desktop-wide Screen Draw Start. The retained host
//! owns the controller. Only the controller starts capture and native workers,
//! publishes ExclusiveOwner::ScreenDraw and acknowledges native retirement.

use super::screen_draw_toolbar::{LiveAction, SessionAction};
use super::*;
use multi_launcher::gui::mkmacro_dialog::{
    visual_capture_workflow::ScreenDrawSelector,
    visual_overlay::{OperationId, RectanglePurpose, VisualOverlayEvent},
};
use multi_launcher::{
    hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners},
    launcher_parking::LauncherParkingTransaction,
    screen_draw::{
        ScreenDrawController, ScreenDrawGeneration, ScreenDrawParkingRequest, ScreenDrawState,
        ScreenDrawRecoveryIntent, ScreenDrawRecoveryKind, ToolbarWindowInfo,
    },
};

pub(super) type Mount = (WindowId, NativeWindow);
pub(super) const WAIT: &str = "Wait for Screen Draw to finish closing before continuing.";

fn palette_target_current(action: SessionAction, settings: &multi_launcher::screen_draw::ScreenDrawSettings) -> bool {
    match action {
        SessionAction::Live(_, LiveAction::Palette(index, expected, _)) =>
            settings.palette.get(index) == Some(&expected),
        _ => true,
    }
}

pub(super) struct Session {
    generation: ScreenDrawGeneration,
    pub(super) search_publication: Option<u64>,
    root: Mount,
    toolbar: Mount,
    source: NativeWindow,
    visibility: RootVisibility,
    revision: u64,
    was_visible: bool,
    restore_idle_toolbar: bool,
    replacement_requested: bool,
    parking: Option<LauncherParkingTransaction<ScreenDrawGeneration>>,
    ready: bool,
    closing: bool,
    retired: bool,
    recovery_attempts: usize,
    wake: Arc<HashWakeSignal>,
    _permit: EffectPermit,
    admission: Arc<RestartAdmission>,
    overlay: Option<ScreenDrawSelector>,
    picker: Option<OperationId>,
    toolbar_hidden_for_region: bool,
    editor: Option<image::RgbaImage>,
}

pub(super) enum Progress {
    /// An obsolete task must never consume a replacement's wake or effects.
    Stale,
    Pending {
        repoll_after: Option<Duration>,
        diagnostic: Option<String>,
    },
    /// The native worker has acknowledged cleanup. Keep the permit until
    /// exact geometry recovery succeeds or is superseded.
    RestoreFailed {
        error: String,
        repoll_after: Option<Duration>,
    },
    Finished {
        toolbar: ToolbarDisposition,
        diagnostic: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoveryProgress {
    Stale,
    Deferred,
    Restored,
}

/// A completed retirement may reveal only the same still-current launcher.
pub(super) struct DeferredRecovery {
    root: Mount,
    visibility: RootVisibility,
    revision: u64,
    was_visible: bool,
}

impl DeferredRecovery {
    pub(super) fn is_current(&self, root: Option<Mount>) -> bool {
        root == Some(self.root)
            && native_window_is_valid(self.root.1)
            && self.visibility.is_current(self.revision, self.was_visible)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ToolbarDisposition {
    /// The previous idle toolbar is visible again. Refresh its controls.
    Idle(Mount),
    /// The previous driver has retired. Re-enter the normal Start admission once.
    Replace(Mount),
    /// The host must remove only this exact checked GPUI window.
    Retire(Mount),
    /// A replacement or already retired mount receives no effects.
    Detached,
}

fn screen_draw_owners_current(owners: u32, owns_picker: bool) -> bool {
    owners_match(owners, true)
        || (owns_picker
            && owners
                == (ExclusiveOwner::ScreenDraw as u32 | ExclusiveOwner::VisualSelection as u32))
}

fn owners_match(owners: u32, admitted: bool) -> bool {
    owners
        == if admitted {
            ExclusiveOwner::ScreenDraw as u32
        } else {
            0
        }
}

pub(super) fn toolbar_start(root: WeakEntity<RootWindow>) -> screen_draw_host::StartHandler {
    Rc::new(move |source, app| {
        let root = root.upgrade().ok_or("The launcher has closed.")?;
        let handle = root
            .read(app)
            .root_window
            .ok_or("The launcher is unavailable.")?;
        update_kit_window_content(handle, &root, app, |root, window, cx| {
            root.begin_screen_draw(Some(source), window, cx)
        })
        .map_err(|error| format!("Could not reach the launcher for Screen Draw: {error}"))?
    })
}

struct SearchHost<'a, 'cx> {
    root: &'a mut RootWindow,
    window: &'a mut Window,
    cx: &'a mut Context<'cx, RootWindow>,
}

impl ScreenDrawCommandHost for SearchHost<'_, '_> {
    fn execute_screen_draw_command(&mut self, command: ScreenDrawCommand) -> Result<(), String> {
        match command {
            ScreenDrawCommand::Start => self.root.begin_screen_draw(None, self.window, self.cx),
            ScreenDrawCommand::OpenToolbar => self.root.screen_draw_host.open(self.cx),
            ScreenDrawCommand::Close => self
                .root
                .screen_draw_host
                .close_from_search(self.root.launcher_results.generation),
            _ => Err("This Screen Draw operation is no longer available.".into()),
        }
    }
}

pub(super) fn search_available(action: &Action, busy: bool) -> bool {
    action.args.is_none()
        && matches!(
            (parse_action(action), busy),
            (
                Ok(Command::ScreenDraw(
                    ScreenDrawCommand::OpenToolbar | ScreenDrawCommand::Start
                )),
                false
            ) | (Ok(Command::ScreenDraw(ScreenDrawCommand::Close)), true)
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchOrigin {
    Provider,
    SavedToolbar,
}

impl SearchOrigin {
    fn is_current(
        self,
        query: &str,
        action: &Action,
        saved: &[Action],
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        match self {
            Self::Provider => screen_draw_toolbar::current_provider(query, action, enabled, capabilities),
            Self::SavedToolbar => {
                action.args.is_none()
                    && matches!(parse_action(action), Ok(Command::ScreenDraw(ScreenDrawCommand::OpenToolbar)))
                    && saved.contains(action)
                    && enabled.is_none_or(|plugins| plugins.contains("screen_draw"))
                    && multi_launcher::settings::provider_search_capability_enabled(capabilities, "screen_draw")
            }
        }
    }
}

fn direct_search_invocation(
    command: ScreenDrawCommand,
    action: &Action,
    source: ActivationSource,
    busy: bool,
) -> bool {
    matches!(source, ActivationSource::Click | ActivationSource::Enter)
        && search_available(action, busy)
        && matches!(parse_action(action), Ok(Command::ScreenDraw(parsed)) if parsed == command)
}

fn membership_allows_activation(
    enabled: Option<&std::collections::HashSet<String>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>,
    uncertain: bool,
) -> bool {
    !uncertain
        && pending != Some(multi_launcher::settings::PluginMembershipTarget::ScreenDraw)
        && enabled.is_none_or(|plugins| plugins.contains("screen_draw"))
}

impl RootWindow {
    pub(super) fn screen_draw_membership_blocked(&self) -> bool {
        self.screen_draw_host.blocks_membership_change()
    }

    pub(super) fn dispatch_screen_draw(
        &mut self,
        invocation: CommandInvocation,
        origin: SearchOrigin,
        query: String,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        let Command::ScreenDraw(command) = invocation.command else {
            return Err("The selected Search row is not a Screen Draw command.".into());
        };
        if !matches!(command, ScreenDrawCommand::Close)
            && (!membership_allows_activation(
                self.enabled_plugins.as_ref(),
                self.plugin_membership_pending,
                self.plugin_membership_uncertain,
            ) || self.pending_search_save.pending_for("screen_draw"))
        {
            return Err("Wait for Screen Draw plugin settings to be reconciled.".into());
        }
        if !direct_search_invocation(
            command,
            &invocation.original_action,
            invocation.source,
            self.screen_draw_host.is_busy(),
        ) || !origin.is_current(
            &query,
            &invocation.original_action,
            self.search_catalog.saved_actions(),
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ) {
            return Err(
                "The Screen Draw action is no longer available for this Search query.".into(),
            );
        }
        let outcome = handle_screen_draw(
            &mut SearchHost {
                root: self,
                window,
                cx,
            },
            &command,
        )
        .map_err(|error| error.to_string())?;
        self.launcher_search_error = None;
        if outcome.history == HistoryPolicy::Record {
            let entry = multi_launcher::history::HistoryEntry {
                query_lc: String::new(),
                query,
                action: invocation.original_action,
                source: Some(invocation.source.label().into()),
                timestamp: 0,
            };
            let limit = self.screenshot_history_limit;
            let epoch = self.search_command_epoch;
            let save = cx.background_executor().spawn(async move {
                let _permit = permit;
                multi_launcher::history::append_history(entry, limit)
                    .map_err(|error| error.to_string())
            });
            cx.spawn(async move |root, cx| {
                if let Err(error) = save.await {
                    let _ = root.update(cx, |root, cx| {
                        if root.search_command_epoch == epoch {
                            root.launcher_search_error = Some(format!(
                                "Screen Draw started, but History could not be saved: {error}"
                            ));
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        Ok(())
    }

    pub(super) fn cancel_screen_draw_for_close(&mut self, cx: &mut Context<Self>) {
        self.screen_draw_host.request_close();
        self.restart_status = Some(WAIT.into());
        cx.notify();
    }

    pub(super) fn checked_screen_draw_root(&self, window: &Window) -> Option<Mount> {
        let id = window.window_handle().window_id();
        let native = self.native_window?;
        (self.root_window?.window_id() == id
            && checked_native_window(window).ok().flatten() == Some(native)
            && native_window_is_valid(native))
        .then_some((id, native))
    }

    pub(super) fn begin_screen_draw(
        &mut self,
        source: Option<Mount>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let root = self
            .checked_screen_draw_root(window)
            .ok_or("The launcher window changed before Screen Draw.")?;
        if !membership_allows_activation(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
            self.plugin_membership_uncertain,
        )
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || source.is_none()
                && (!window.is_window_active() || !self.floating_workspace_host_is_current())
        {
            return Err("Activate Screen Draw and finish any open launcher dialog first.".into());
        }
        #[cfg(windows)]
        if self.root_visibility.has_current_visibility_request() {
            return Err(
                "Wait for the launcher visibility change before starting Screen Draw.".into(),
            );
        }
        let permit = self.admit_screen_draw(cx)?;
        let (generation, wake) = self.screen_draw_host.start_capture(
            root,
            source,
            &self.root_visibility,
            self.mkmacro_region_overlay
                .get_or_init(Default::default)
                .screen_draw_client(),
            self.restart_admission.clone(),
            permit,
            cx,
        )?;
        // The first poll is deferred until the invoking toolbar's view and
        // window updates have returned. All later polls are wake/deadline driven.
        cx.spawn_in(window, async move |root, cx| {
            let mut recovery_error = None;
            loop {
                let progress = root.update_in(cx, |root, window, cx| {
                    let mount = root.checked_screen_draw_root(window);
                    let mut editor = None;
                    let progress =
                        root.screen_draw_host
                            .poll_capture(generation, mount, &mut editor, cx);
                    if let Some(image) = editor
                        && let Err(error) = root.open_captured_screenshot_editor(
                            image,
                            multi_launcher::commands::ScreenshotMarkup::Pen,
                            cx,
                        )
                    {
                        root.launcher_search_error = Some(error);
                        cx.notify();
                    }
                    let diagnostic = match &progress {
                        Progress::Finished { toolbar, diagnostic } => {
                            #[cfg(windows)]
                            if root.screen_draw_host.take_deferred_recovery(mount)
                                && let Some((_, native)) = mount
                            {
                                root.reveal_deferred_screen_draw_launcher(native);
                            }
                            if recovery_error.is_some()
                                && root.launcher_search_error == recovery_error
                            {
                                root.launcher_search_error = None;
                            }
                            if root.restart_status.as_deref() == Some(WAIT) {
                                root.restart_status = None;
                            }
                            if let ToolbarDisposition::Replace(source) = toolbar
                                && diagnostic.is_none()
                                && let Err(error) = root.begin_screen_draw_replacement(*source, window, cx)
                            {
                                root.launcher_search_error = Some(error);
                            }
                            cx.notify();
                            diagnostic.as_ref()
                        }
                        Progress::Pending { diagnostic, .. } => diagnostic.as_ref(),
                        Progress::RestoreFailed { error, .. } => {
                            recovery_error = Some(error.clone());
                            Some(error)
                        }
                        Progress::Stale => None,
                    };
                    if let Some(error) = diagnostic {
                        root.launcher_search_error = Some(error.clone());
                        cx.notify();
                    }
                    progress
                });
                let delay = match progress {
                    Ok(Progress::Pending { repoll_after, .. }) => repoll_after,
                    Ok(Progress::RestoreFailed { repoll_after, .. }) => repoll_after,
                    _ => break,
                };
                if !wait(
                    &wake,
                    delay.map(|delay| cx.background_executor().timer(delay)),
                )
                .await
                {
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }

    fn begin_screen_draw_replacement(
        &mut self,
        toolbar: Mount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.screen_draw_host.checked_mount(cx)? != Some(toolbar) {
            return Err("The Screen Draw toolbar changed before replacement.".into());
        }
        // Restoration can return focus to the launcher. In either case use
        // the ordinary foreground, parking and admission checks for that owner.
        let source = if current_foreground_identity() == Some(toolbar.1.identity) {
            Some(toolbar)
        } else {
            None
        };
        self.begin_screen_draw(source, window, cx)
    }

    /// Also check the GPUI operations that can own the desktop before a
    /// native selector publishes its global owner bit.
    pub(super) fn admit_screen_draw(&self, cx: &App) -> Result<EffectPermit, String> {
        self.recording.admit_capture()?;
        if self.color_pick.is_busy()
            || self.ocr_session.is_some()
            || self.screenshot_countdown.is_busy()
            || self.image_crop_screenshot.is_some()
            || self.mkmacro_position_picker_active(cx)
            || self
                .mkmacro_region_overlay
                .get()
                .is_some_and(|owner| owner.has_pending_selector())
            || !owners_match(exclusive_owners(), false)
        {
            return Err(
                "Finish the current screen capture or macro operation before Screen Draw.".into(),
            );
        }
        self.restart_admission
            .admit()
            .ok_or_else(|| "The launcher is restarting.".into())
    }
}

impl Session {
    /// Recover the exact live session without releasing its native ownership.
    /// The parked launcher is restored through the same transaction used at
    /// retirement, so a newer visibility request retains authority.
    pub(super) fn recover(
        &mut self,
        intent: ScreenDrawRecoveryIntent,
        controller: &mut ScreenDrawController,
        root: Option<Mount>,
    ) -> Result<RecoveryProgress, String> {
        if self.closing || self.retired || controller.state().generation() != Some(self.generation) {
            return Ok(RecoveryProgress::Stale);
        }
        match controller.state().clone() {
            ScreenDrawState::AwaitingLauncherParking { .. } | ScreenDrawState::Capturing { .. } => {
                self.restore_idle_toolbar = true;
                self.stop();
                return Ok(RecoveryProgress::Deferred);
            }
            ScreenDrawState::AwaitingNativeTeardown { .. } => {
                self.request_close();
                return Ok(RecoveryProgress::Deferred);
            }
            ScreenDrawState::SelectingRegion { .. } => {
                self.cancel_picker();
                controller.cancel_region_selection(self.generation, None)
                    .map_err(|error| error.to_string())?;
                if intent.kind == ScreenDrawRecoveryKind::Emergency {
                    controller.reconcile_emergency_pause();
                }
            }
            ScreenDrawState::Drawing { .. } => {
                if intent.kind == ScreenDrawRecoveryKind::Emergency {
                    controller.reconcile_emergency_pause();
                } else if let Err(error) = controller.enter_ghost() {
                    self.request_close();
                    return Err(error.to_string());
                }
            }
            ScreenDrawState::Ghost { .. } | ScreenDrawState::Finish { .. }
            | ScreenDrawState::DisplayChanged { .. } => {
                if intent.kind == ScreenDrawRecoveryKind::Emergency {
                    controller.reconcile_emergency_pause();
                }
            }
            ScreenDrawState::NoSession | ScreenDrawState::Failed { .. } => {
                return Ok(RecoveryProgress::Stale);
            }
        }
        self.wake.notify();
        if root != Some(self.root) || !native_window_is_valid(self.root.1)
            || !self.current_intent() || self.parking.is_none()
        {
            return Ok(RecoveryProgress::Stale);
        }
        self.restore(root)?;
        if !self.current_intent() || !native_window_is_valid(self.root.1) {
            if let Some(parking) = self.parking.as_mut() {
                parking.restore_if_still_parked()?;
            }
            return Ok(RecoveryProgress::Stale);
        }
        Ok(RecoveryProgress::Restored)
    }

    pub(super) fn completed_recovery(&self, root: Option<Mount>) -> Option<DeferredRecovery> {
        let receipt = DeferredRecovery {
            root: self.root,
            visibility: self.visibility.clone(),
            revision: self.revision,
            was_visible: self.was_visible,
        };
        receipt.is_current(root).then_some(receipt)
    }

    pub(super) fn start(
        controller: &mut ScreenDrawController,
        root: Mount,
        toolbar: Mount,
        source: NativeWindow,
        visibility: &RootVisibility,
        overlay: ScreenDrawSelector,
        admission: Arc<RestartAdmission>,
        permit: EffectPermit,
    ) -> Result<Self, String> {
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let was_visible = visibility.visible.load(Ordering::Acquire);
        let restore_idle_toolbar = native_window_is_visible(toolbar.1)?;
        if !visibility.is_current(revision, was_visible)
            || !owners_match(exclusive_owners(), false)
            || current_foreground_identity() != Some(source.identity)
            || native_window_is_visible(root.1)? != was_visible
            || root.1 == toolbar.1
        {
            return Err("The Screen Draw launcher or toolbar is no longer current.".into());
        }
        let generation = controller
            .request_start()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            generation,
            search_publication: None,
            root,
            toolbar,
            source,
            visibility: visibility.clone(),
            revision,
            was_visible,
            restore_idle_toolbar,
            replacement_requested: false,
            parking: None,
            ready: false,
            closing: false,
            retired: false,
            recovery_attempts: 0,
            wake: Arc::default(),
            _permit: permit,
            admission,
            overlay: Some(overlay),
            picker: None,
            toolbar_hidden_for_region: false,
            editor: None,
        })
    }

    pub(super) fn take_editor(&mut self, root: Option<Mount>) -> Option<image::RgbaImage> {
        if self.closing
            || root != Some(self.root)
            || !self.current_intent()
            || self.admission.is_fenced()
        {
            return None;
        }
        self.editor.take()
    }

    pub(super) fn apply_action(
        &mut self,
        generation: ScreenDrawGeneration,
        toolbar: Mount,
        action: SessionAction,
        controller: &mut ScreenDrawController,
    ) -> Result<(), String> {
        use multi_launcher::screen_draw::{ExportRequest, ExportScope};
        if self.generation != generation
            || !self.ready
            || self.closing
            || self.retired
            || self.admission.is_fenced()
            || !self.current_intent()
            || !owners_match(exclusive_owners(), true)
            || controller.state().generation() != Some(generation)
            || matches!(action, SessionAction::Live(mode, _) if controller.runtime_state().map(|s| s.mode) != Some(mode))
            || !palette_target_current(action, controller.settings())
            || !action.allowed(controller.state(), controller.export_in_flight())
        {
            return Err("The Screen Draw action is no longer available.".into());
        }
        self.sync_toolbar(controller, Some(toolbar))?;
        match action {
            SessionAction::Discard(_) => {
                self.discard_to_idle();
                return Ok(());
            }
            SessionAction::Live(_, action) => match action {
                LiveAction::Palette(_, _, color) => controller.set_color(color),
                LiveAction::Tool(tool) => controller.set_tool(tool),
                LiveAction::Color(color) => controller.set_color(color),
                LiveAction::Thickness(value) => controller.set_thickness(value),
                LiveAction::Undo => controller.undo(),
                LiveAction::Redo => controller.redo(),
                LiveAction::Ghost => controller.enter_ghost(),
                LiveAction::Clear => controller.request_clear(),
                LiveAction::Visibility(visible) => controller.set_annotations_visible(visible),
                LiveAction::Background(background) => controller.set_background(background),
            },
            SessionAction::Finish => controller.finish(),
            SessionAction::Shortcut(action) => {
                use multi_launcher::screen_draw::hotkeys::LocalShortcutAction;
                let result = match action {
                    LocalShortcutAction::Tool(tool) => controller.set_tool(tool),
                    LocalShortcutAction::Undo => controller.undo(),
                    LocalShortcutAction::Redo => controller.redo(),
                    LocalShortcutAction::Color(color) => controller.set_color(color),
                    LocalShortcutAction::IncreaseThickness | LocalShortcutAction::DecreaseThickness => {
                        let thickness = controller.runtime_state()
                            .ok_or("Screen Draw has no active canvas.")?.thickness;
                        let delta = if action == LocalShortcutAction::IncreaseThickness { 1.0 } else { -1.0 };
                        controller.set_thickness((thickness + delta).clamp(0.5, 64.0))
                    }
                };
                result.map_err(|error| error.to_string())?;
                self.wake.notify();
                return Ok(());
            }
            SessionAction::Resume => {
                self.resume(controller)?;
                Ok(())
            }
            SessionAction::Export {
                destination,
                background,
                region: false,
            } => controller.request_export(ExportRequest {
                scope: ExportScope::FullDesktop,
                background,
                destination,
            }),
            SessionAction::Export {
                destination,
                background,
                region: true,
            } => {
                set_native_window_visible(self.toolbar.1, false)?;
                self.toolbar_hidden_for_region = true;
                if let Err(error) = controller.begin_region_selection(background, destination) {
                    self.wake.notify();
                    set_native_window_visible(self.toolbar.1, true)?;
                    self.toolbar_hidden_for_region = false;
                    return Err(error.to_string());
                }
                Ok(())
            }
        }
        .map_err(|error| error.to_string())?;
        self.wake.notify();
        Ok(())
    }

    fn cancel_picker(&mut self) {
        if let (Some(overlay), Some(id)) = (&self.overlay, self.picker.take()) {
            overlay.cancel(id);
        }
    }

    fn resume(&mut self, controller: &mut ScreenDrawController) -> Result<(), String> {
        if !self.current_intent() || !native_window_is_valid(self.root.1) {
            return Err("The launcher changed before Screen Draw resume.".into());
        }
        let desktop = controller.session_snapshot()
            .ok_or("Screen Draw has no retained desktop for resume.")?
            .virtual_desktop();
        controller.begin_launcher_repark()?;
        let already_parked = match self.parking.as_ref() {
            Some(parking) => parking.verify()?,
            None => false,
        };
        if !already_parked {
            // The restored launcher may have moved since recovery. Capture its
            // current geometry for the next restoration.
            if let Some(parking) = self.parking.as_mut() {
                parking.restore()?;
            }
            self.parking = Some(LauncherParkingTransaction::begin(
                self.generation, self.root.1.identity.hwnd, desktop,
            )?);
        }
        let result = (|| {
            if !self.parking.as_ref().ok_or("Screen Draw lost its parking receipt.")?.verify()? {
                return Err("The launcher did not reach the capture-safe position.".into());
            }
            set_native_window_visible(self.root.1, false)?;
            controller.resume_drawing().map_err(|error| error.to_string())
        })();
        if result.is_err() {
            self.restore(Some(self.root))?;
        } else if let Some(parking) = self.parking.as_mut() {
            parking.commit_hidden();
        }
        result
    }

    fn poll_region(&mut self, controller: &mut ScreenDrawController) -> Result<(), String> {
        if self.closing || !matches!(controller.state(), ScreenDrawState::SelectingRegion { .. }) {
            self.cancel_picker();
            return Ok(());
        }
        let (Some(overlay), Some(id)) = (&self.overlay, self.picker) else {
            return Ok(());
        };
        let Some(event) = overlay.poll(id) else {
            return Ok(());
        };
        self.picker = None;
        let result = match event {
            VisualOverlayEvent::RectangleConfirmed {
                operation_id,
                purpose: RectanglePurpose::ScreenDrawExport,
                rect,
            } if operation_id == id && !self.admission.is_fenced() => controller
                .complete_region_selection(self.generation, rect)
                .map_err(|error| error.to_string()),
            VisualOverlayEvent::Cancelled { operation_id }
            | VisualOverlayEvent::Expired { operation_id }
                if operation_id == id =>
            {
                controller
                    .cancel_region_selection(self.generation, None)
                    .map_err(|error| error.to_string())
            }
            VisualOverlayEvent::Error { error, .. } => Err(error.to_string()),
            _ => Err("Screen Draw region selection is no longer current.".into()),
        };
        if let Err(error) = &result {
            let _ = controller.cancel_region_selection(self.generation, Some(error.clone()));
        }
        result
    }

    pub(super) fn driver(&self) -> (ScreenDrawGeneration, Arc<HashWakeSignal>) {
        (self.generation, self.wake.clone())
    }

    fn discard_to_idle(&mut self) {
        // Keep this driver's generation until SessionClosed and restoration.
        // The replacement must acquire its own parking and admission.
        self.replacement_requested = true;
        self.restore_idle_toolbar = true;
        self.ready = false;
        self.stop();
    }

    pub(super) fn request_close(&mut self) {
        self.replacement_requested = false;
        self.restore_idle_toolbar = false;
        if self.retired {
            // A fresh user request may retry an exhausted cleanup budget.
            self.recovery_attempts = 0;
        }
        self.stop();
    }

    /// The forced quit observer runs immediately before GPUI destroys all
    /// windows. No subsequent wake may present or restore the departing root.
    pub(super) fn shutdown(&mut self) {
        if let Some(mut parking) = self.parking.take() {
            parking.commit_hidden();
        }
        self.request_close();
    }

    pub(super) fn recovery_failed(
        &mut self,
        expected: ScreenDrawGeneration,
        toolbar: Option<Mount>,
        mut error: String,
    ) -> Progress {
        if !self.retired || expected != self.generation {
            return Progress::Stale;
        }
        self.replacement_requested = false;
        // Native restoration can fail transiently during a window transition.
        // Stop scheduling timers after this short sequence. The retained
        // driver still accepts Close, root visibility and quit notifications.
        const RETRY_MS: [u64; 4] = [50, 150, 400, 1000];
        let repoll_after = RETRY_MS
            .get(self.recovery_attempts)
            .copied()
            .map(Duration::from_millis);
        if repoll_after.is_some() {
            self.recovery_attempts += 1;
        } else {
            if toolbar == Some(self.toolbar)
                && let Err(show_error) = set_native_window_visible(self.toolbar.1, true)
            {
                error.push_str(&format!(
                    " Could not show the recovery toolbar: {show_error}."
                ));
            }
            error.push_str(" Retry with Close Screen Draw or the launcher shortcut.");
        }
        Progress::RestoreFailed {
            error,
            repoll_after,
        }
    }

    fn stop(&mut self) {
        self.closing = true;
        self.wake.notify();
    }

    fn current_intent(&self) -> bool {
        self.visibility.is_current(self.revision, self.was_visible)
    }

    fn park(&mut self, request: ScreenDrawParkingRequest) -> Result<(), String> {
        if request.generation != self.generation
            || self.parking.is_some()
            || !self.current_intent()
            || current_foreground_identity() != Some(self.source.identity)
        {
            return Err("Screen Draw received an obsolete launcher parking request.".into());
        }
        set_native_window_visible(self.toolbar.1, false)?;
        if !self.current_intent() || !native_window_is_valid(self.root.1) {
            return Err("The launcher changed before Screen Draw parking.".into());
        }
        self.parking = Some(LauncherParkingTransaction::begin(
            self.generation,
            self.root.1.identity.hwnd,
            request.virtual_desktop,
        )?);
        // As in OCR, leave the user's logical intent intact during temporary
        // native suppression. A newer revision permanently revokes restoration.
        if self.current_intent() {
            set_native_window_visible(self.root.1, false)?;
        }
        Ok(())
    }

    fn restore(&mut self, root: Option<Mount>) -> Result<(), String> {
        let Some(parking) = self.parking.as_mut() else {
            return Ok(());
        };
        if root.is_none() && native_window_is_valid(self.root.1) {
            return Err("Could not verify the parked launcher window.".into());
        }
        if root != Some(self.root) || !native_window_is_valid(self.root.1) {
            parking.commit_hidden();
            return Ok(());
        }
        if !self.visibility.is_current(self.revision, self.was_visible) {
            return parking.restore_if_still_parked();
        }
        parking.restore()?;
        if self.was_visible && self.current_intent() {
            set_native_window_visible(self.root.1, true)?;
        }
        Ok(())
    }

    /// Call on the GUI thread with freshly checked host receipts. Never
    /// resolve toolbar identity from a caption or a foreground window.
    pub(super) fn sync_toolbar(
        &self,
        controller: &ScreenDrawController,
        toolbar: Option<Mount>,
    ) -> Result<(), String> {
        if toolbar != Some(self.toolbar)
            || !native_window_is_valid(self.toolbar.1)
            || controller.state().generation() != Some(self.generation)
            || controller.runtime_state().is_none()
            || self.closing
        {
            return Err("Screen Draw lost its active toolbar.".into());
        }
        let info = ToolbarWindowInfo::inspect_current_thread(self.toolbar.1.identity.hwnd)
            .ok_or("Could not verify Screen Draw toolbar bounds.")?;
        controller
            .set_toolbar_window(Some(info))
            .map_err(|error| error.to_string())
    }

    fn toolbar_disposition(
        &self,
        root: Option<Mount>,
        toolbar: Option<Mount>,
    ) -> ToolbarDisposition {
        if toolbar != Some(self.toolbar) {
            ToolbarDisposition::Detached
        } else if self.restore_idle_toolbar
            && !self.ready
            && !self.admission.is_fenced()
            && root == Some(self.root)
            && self.current_intent()
        {
            ToolbarDisposition::Idle(self.toolbar)
        } else {
            ToolbarDisposition::Retire(self.toolbar)
        }
    }

    fn take_replacement(&mut self, disposition: ToolbarDisposition, success: bool) -> ToolbarDisposition {
        if std::mem::take(&mut self.replacement_requested)
            && success && self.retired && self.closing && !self.admission.is_fenced()
            && self.current_intent() && disposition == ToolbarDisposition::Idle(self.toolbar)
        {
            return ToolbarDisposition::Replace(self.toolbar);
        }
        disposition
    }

    fn retire(
        &mut self,
        controller: &mut ScreenDrawController,
        root: Option<Mount>,
        toolbar: Option<Mount>,
        diagnostic: Option<String>,
    ) -> Progress {
        self.retired = true;
        if let Err(error) = self.restore(root) {
            let error = match diagnostic {
                Some(message) => format!("{message}. Launcher restoration failed: {error}"),
                None => error,
            };
            return self.recovery_failed(self.generation, toolbar, error);
        }
        // A later toolbar persistence failure must not re-show a launcher
        // whose geometry and visibility have already been recovered.
        self.parking = None;
        let disposition = self.toolbar_disposition(root, toolbar);
        if let ToolbarDisposition::Idle(mount) = disposition {
            if let Err(error) = set_native_window_visible(mount.1, true) {
                return Progress::Finished {
                    toolbar: ToolbarDisposition::Retire(mount),
                    diagnostic: Some(match diagnostic {
                        Some(message) => format!("{message}. Toolbar recovery failed: {error}"),
                        None => error,
                    }),
                };
            }
            controller.open_toolbar();
        }
        Progress::Finished {
            toolbar: self.take_replacement(disposition, diagnostic.is_none()
                && matches!(controller.state(), ScreenDrawState::NoSession)),
            diagnostic,
        }
    }

    pub(super) fn poll(
        &mut self,
        expected: ScreenDrawGeneration,
        controller: &mut ScreenDrawController,
        root: Option<Mount>,
        toolbar: Option<Mount>,
    ) -> Progress {
        if expected != self.generation {
            return Progress::Stale;
        }
        if self.retired {
            return self.retire(controller, root, toolbar, None);
        }
        if controller.state().generation() != Some(expected) {
            return Progress::Stale;
        }
        let mut diagnostic = None;
        if !self.closing
            && (root != Some(self.root)
                || toolbar != Some(self.toolbar)
                || !self.current_intent()
                || !native_window_is_valid(self.root.1)
                || !native_window_is_valid(self.toolbar.1)
                || !screen_draw_owners_current(
                    exclusive_owners(),
                    self.picker.is_some()
                        && self
                            .overlay
                            .as_ref()
                            .and_then(|overlay| overlay.operation_id())
                            == self.picker,
                )
                || (self.parking.is_some()
                    && !self.ready
                    && (native_window_is_visible(self.toolbar.1) != Ok(false)
                        || native_window_is_visible(self.root.1) != Ok(false))))
        {
            self.closing = true;
            self.restore_idle_toolbar = false;
            diagnostic = Some("Screen Draw lost capture ownership.".into());
        }
        if self.closing {
            if matches!(controller.state(), ScreenDrawState::SelectingRegion { .. }) {
                self.cancel_picker();
                let _ = controller.cancel_region_selection(expected, None);
            }
            if matches!(
                controller.state(),
                ScreenDrawState::AwaitingLauncherParking { .. } | ScreenDrawState::Capturing { .. }
            ) {
                match controller.cancel_capture_startup(expected) {
                    Ok(poll) if poll.restore_launcher => {
                        return self.retire(controller, root, toolbar, diagnostic);
                    }
                    // Keep polling until the exact readback worker acknowledges
                    // cancellation. Its result may already be in the queue.
                    Ok(_) => {}
                    Err(error) => {
                        return Progress::Pending {
                            repoll_after: None,
                            diagnostic: Some(error.to_string()),
                        };
                    }
                }
            } else if !controller.export_in_flight()
                && let Err(error) = controller.request_close(expected)
            {
                diagnostic = Some(error.to_string());
            }
        }
        let wake = self.wake.clone();
        let poll = controller.poll_capture(
            Some(self.root.1.identity.hwnd),
            Arc::new(move || wake.notify()),
        );
        diagnostic = poll.diagnostic.or(diagnostic);
        if diagnostic.is_some() || root != Some(self.root) || toolbar != Some(self.toolbar)
            || self.admission.is_fenced() || !self.current_intent()
        {
            self.replacement_requested = false;
        }
        if self.closing
            && !controller.export_in_flight()
            && matches!(
                controller.state(),
                ScreenDrawState::Finish { .. } | ScreenDrawState::DisplayChanged { .. }
            )
        {
            // An export failure gives ownership back to Finish. Continue the
            // already requested Close even if no further native event arrives.
            self.wake.notify();
        }
        if let Some(handoff) = poll.editor_handoff
            && handoff.generation == expected
            && !self.closing
        {
            self.editor = Some(handoff.image);
        }
        if poll.session_completed || poll.restore_launcher {
            self.cancel_picker();
            if poll.session_completed
                && !self.closing
                && controller.latest_export_outcome().is_some()
            {
                self.restore_idle_toolbar = true;
                self.ready = false;
            }
            return self.retire(controller, root, toolbar, diagnostic);
        }
        if let Some(ready) = poll.region_picker_ready
            && ready.generation == expected
            && !self.closing
            && self.picker.is_none()
            && matches!(controller.state(), ScreenDrawState::SelectingRegion { .. })
            && let Some(overlay) = &self.overlay
        {
            match overlay.begin(ready.bounds) {
                Ok(id) => self.picker = Some(id),
                Err(error) => {
                    let _ = controller.cancel_region_selection(expected, Some(error.clone()));
                    diagnostic = Some(error);
                }
            }
        }
        if let Err(error) = self.poll_region(controller) {
            diagnostic = Some(error);
        }
        if self.toolbar_hidden_for_region
            && !self.closing
            && !matches!(
                controller.state(),
                ScreenDrawState::SelectingRegion { .. }
                    | ScreenDrawState::AwaitingNativeTeardown { .. }
            )
        {
            self.toolbar_hidden_for_region = false;
            if let Err(error) = set_native_window_visible(self.toolbar.1, true) {
                self.stop();
                diagnostic = Some(error);
            }
        }
        if let Some(request) = poll.park_launcher
            && let Err(error) = self.park(request)
        {
            self.stop();
            diagnostic = Some(error);
        }
        if poll.capture_completed
            && let Some(parking) = &mut self.parking
        {
            parking.commit_hidden();
        }
        // capture_completed means the thread was spawned. Its SessionStarted
        // event is the first point at which the canvas is actually available.
        if !self.ready
            && !self.closing
            && !matches!(
                controller.state(),
                ScreenDrawState::AwaitingNativeTeardown { .. }
            )
            && controller.runtime_state().is_some()
        {
            match self
                .sync_toolbar(controller, toolbar)
                .and_then(|_| set_native_window_visible(self.toolbar.1, true))
            {
                Ok(()) => self.ready = true,
                Err(error) => {
                    self.stop();
                    diagnostic = Some(error);
                }
            }
        }
        Progress::Pending {
            repoll_after: if self.picker.is_some() {
                Some(Duration::from_millis(16))
            } else {
                poll.repoll_after
            },
            diagnostic,
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel_picker();
        if let Some(parking) = &mut self.parking {
            parking.commit_hidden();
        }
        self.wake.close();
    }
}

/// A capture completion or Close must interrupt even a long capture deadline.
pub(super) async fn wait<F: Future>(wake: &Arc<HashWakeSignal>, deadline: Option<F>) -> bool {
    let Some(deadline) = deadline else {
        return wake.wait().await;
    };
    let mut timer = std::pin::pin!(deadline);
    let mut signal = std::pin::pin!(wake.wait());
    std::future::poll_fn(|cx| match signal.as_mut().poll(cx) {
        Poll::Ready(open) => Poll::Ready(open),
        Poll::Pending => timer.as_mut().poll(cx).map(|_| true),
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{
        ActivationSource, ExclusiveOwner, ForegroundIdentity, NativeWindow, Progress,
        RestartAdmission, RootVisibility, ScreenDrawCommand, ScreenDrawController, ScreenDrawState,
        Session, ToolbarDisposition, WindowId, direct_search_invocation, owners_match, wait,
    };
    use std::{
        future::Future,
        sync::{Arc, atomic::Ordering},
        task::{Context as FutureContext, Poll, Waker},
        time::Duration,
    };

    #[test]
    fn screen_draw_palette_admission_checks_the_expected_slot_not_the_active_ink() {
        use super::{LiveAction, SessionAction, palette_target_current};
        use multi_launcher::screen_draw::{RgbaColor, ScreenDrawMode, ScreenDrawSettings};

        let settings = ScreenDrawSettings::default();
        let new = RgbaColor::rgba(17, 93, 201, 127);
        let edit = |index, expected| SessionAction::Live(
            ScreenDrawMode::Drawing, LiveAction::Palette(index, expected, new),
        );
        assert!(palette_target_current(edit(23, settings.palette[23]), &settings));
        assert!(!palette_target_current(edit(23, new), &settings));
        assert!(!palette_target_current(edit(24, settings.palette[23]), &settings));
        let mut changed = settings.clone();
        changed.palette[23] = new;
        assert!(!palette_target_current(edit(23, settings.palette[23]), &changed));
        assert!(palette_target_current(
            SessionAction::Live(ScreenDrawMode::Drawing, LiveAction::Color(new)), &changed,
        ));
    }

    #[test]
    fn screen_draw_activation_requires_reconciled_membership() {
        use multi_launcher::settings::PluginMembershipTarget;
        use std::collections::HashSet;

        let enabled = HashSet::from(["screen_draw".to_owned()]);
        let disabled = HashSet::new();
        assert!(super::membership_allows_activation(None, None, false));
        assert!(super::membership_allows_activation(Some(&enabled), None, false));
        assert!(!super::membership_allows_activation(Some(&disabled), None, false));
        assert!(!super::membership_allows_activation(
            Some(&enabled), Some(PluginMembershipTarget::ScreenDraw), false,
        ));
        assert!(!super::membership_allows_activation(Some(&enabled), None, true));
        assert!(super::membership_allows_activation(
            Some(&enabled), Some(PluginMembershipTarget::Favorites), false,
        ));
    }

    #[test]
    fn screen_draw_saved_toolbar_never_authorizes_session_commands_or_provider_aliases() {
        use super::*;
        let mut action = Action {
            label: "My board".into(),
            desc: String::new(),
            action: "screen_draw:toolbar".into(),
            args: None,
        };
        let current = |origin: SearchOrigin, action: &Action| {
            origin.is_current("app My board", action, std::slice::from_ref(action), None, None)
        };
        assert!(current(SearchOrigin::SavedToolbar, &action));
        assert!(!current(SearchOrigin::Provider, &action));
        assert!(!SearchOrigin::SavedToolbar.is_current("app My board", &action, &[], None, None));
        for raw in ["screen_draw:start", "screen_draw:close", "screen_draw:new_capture"] {
            action.action = raw.into();
            assert!(!current(SearchOrigin::SavedToolbar, &action));
        }
    }

    #[test]
    fn screen_draw_search_requires_explicit_matching_action_and_current_session() {
        use multi_launcher::{plugin::Plugin, plugins::screen_draw::ScreenDrawPlugin};
        let start = ScreenDrawPlugin.search("sd").pop().unwrap();
        let close = ScreenDrawPlugin.search("sa close").pop().unwrap();
        let new = ScreenDrawPlugin.search("sa new").pop().unwrap();
        for source in [ActivationSource::Enter, ActivationSource::Click] {
            assert!(direct_search_invocation(
                ScreenDrawCommand::Start,
                &start,
                source,
                false
            ));
            assert!(!direct_search_invocation(
                ScreenDrawCommand::Start,
                &start,
                source,
                true
            ));
            assert!(!direct_search_invocation(
                ScreenDrawCommand::Close,
                &close,
                source,
                false
            ));
            assert!(direct_search_invocation(
                ScreenDrawCommand::Close,
                &close,
                source,
                true
            ));
            assert!(!direct_search_invocation(
                ScreenDrawCommand::OpenToolbar,
                &start,
                source,
                false
            ));
            assert!(!direct_search_invocation(
                ScreenDrawCommand::NewCapture,
                &new,
                source,
                true
            ));
        }
        for source in [
            ActivationSource::Dashboard,
            ActivationSource::Gesture,
            ActivationSource::Hotkey,
        ] {
            assert!(!direct_search_invocation(
                ScreenDrawCommand::Start,
                &start,
                source,
                false
            ));
        }
    }

    #[test]
    fn desktop_admission_requires_exclusive_ownership_through_retirement() {
        let draw = ExclusiveOwner::ScreenDraw as u32;
        let selecting = draw | ExclusiveOwner::VisualSelection as u32;
        assert!(super::screen_draw_owners_current(selecting, true));
        assert!(!super::screen_draw_owners_current(selecting, false));
        assert!(!super::screen_draw_owners_current(
            selecting | ExclusiveOwner::MacroPlayback as u32,
            true
        ));
        assert!(owners_match(0, false));
        assert!(!owners_match(draw, false));
        assert!(owners_match(draw, true));
        assert!(!owners_match(0, true));
        for owner in [
            ExclusiveOwner::VisualSelection,
            ExclusiveOwner::MacroPlayback,
            ExclusiveOwner::MacroRecorder,
            ExclusiveOwner::CoordinatePick,
        ] {
            assert!(!owners_match(owner as u32, false));
            assert!(!owners_match(draw | owner as u32, true));
        }
    }

    #[test]
    fn terminal_recovery_has_finite_deadlines_and_close_rearms_the_same_owner() {
        let mut controller = ScreenDrawController::default();
        let stale = controller.request_start().unwrap();
        controller.cancel_capture_startup(stale).unwrap();
        let generation = controller.request_start().unwrap();
        controller.cancel_capture_startup(generation).unwrap();
        let admission = Arc::new(RestartAdmission::default());
        let visibility = RootVisibility::new();
        let mount = |id: u64| {
            (
                WindowId::from(id),
                NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: id as usize,
                        process_id: 1,
                        thread_id: 2,
                    },
                },
            )
        };
        let mut session = Session {
            generation,
            search_publication: None,
            root: mount(1),
            toolbar: mount(2),
            source: mount(1).1,
            visibility,
            revision: 0,
            was_visible: true,
            restore_idle_toolbar: false,
            replacement_requested: false,
            parking: None,
            ready: true,
            closing: true,
            retired: true,
            recovery_attempts: 0,
            wake: Arc::default(),
            _permit: admission.admit().unwrap(),
            admission: admission.clone(),
            overlay: None,
            picker: None,
            toolbar_hidden_for_region: false,
            editor: None,
        };
        let (_, wake) = session.driver();
        assert!(session.apply_action(generation, mount(2),
            super::SessionAction::Discard(multi_launcher::screen_draw::ScreenDrawMode::Finish),
            &mut controller).is_err());
        assert!(!session.restore_idle_toolbar);
        assert!(matches!(
            session.recovery_failed(stale, None, "stale".into()),
            Progress::Stale
        ));
        for delay in [50, 150, 400, 1000] {
            assert!(matches!(
                session.recovery_failed(generation, None, "fixture".into()),
                Progress::RestoreFailed { repoll_after: Some(actual), .. }
                    if actual == Duration::from_millis(delay)
            ));
        }
        // A replacement mount is never revealed by a retired owner's error.
        assert!(matches!(
            session.recovery_failed(generation, Some(mount(3)), "fixture".into()),
            Progress::RestoreFailed { repoll_after: None, error }
                if error.contains("Close Screen Draw") && !error.contains("Could not show")
        ));
        assert_eq!(admission.pending_effects(), 1);
        let mut waiting = std::pin::pin!(wait(&wake, None::<std::future::Ready<()>>));
        let mut cx = FutureContext::from_waker(Waker::noop());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        session.request_close();
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(true));
        assert!(matches!(
            session.recovery_failed(generation, None, "fixture".into()),
            Progress::RestoreFailed { repoll_after: Some(delay), .. }
                if delay == Duration::from_millis(50)
        ));
        assert!(matches!(
            session.poll(stale, &mut controller, None, None),
            Progress::Stale
        ));
        assert!(matches!(
            session.poll(generation, &mut controller, None, None),
            Progress::Finished {
                toolbar: ToolbarDisposition::Detached,
                ..
            }
        ));
        assert_eq!(controller.state(), &ScreenDrawState::NoSession);
        drop(session);
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn obsolete_driver_cannot_cancel_replacement_or_reclaim_newer_visibility() {
        // Only stage controller requests. Do not poll a real desktop backend.
        let mut controller = ScreenDrawController::default();
        let first = controller.request_start().unwrap();
        controller.cancel_capture_startup(first).unwrap();
        let generation = controller.request_start().unwrap();
        let admission = Arc::new(RestartAdmission::default());
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let (revision, was_visible) = visibility.set_visible(true);
        let mount = |id: usize| {
            (
                WindowId::from(id as u64),
                NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: id,
                        process_id: 1,
                        thread_id: 2,
                    },
                },
            )
        };
        let mut session = Session {
            generation,
            search_publication: None,
            root: mount(1),
            toolbar: mount(2),
            source: mount(1).1,
            visibility: visibility.clone(),
            revision,
            was_visible,
            restore_idle_toolbar: true,
            replacement_requested: false,
            parking: None,
            ready: false,
            closing: false,
            retired: false,
            recovery_attempts: 0,
            wake: Arc::default(),
            _permit: admission.admit().unwrap(),
            admission: admission.clone(),
            overlay: None,
            picker: None,
            toolbar_hidden_for_region: false,
            editor: None,
        };
        assert!(session.current_intent());
        session.editor = Some(image::RgbaImage::new(2, 3));
        assert!(session.take_editor(Some(mount(3))).is_none());
        assert_eq!(
            session.take_editor(Some(mount(1))).unwrap().dimensions(),
            (2, 3)
        );
        assert!(session.take_editor(Some(mount(1))).is_none());
        let discard = super::SessionAction::Discard(multi_launcher::screen_draw::ScreenDrawMode::Drawing);
        session.ready = true;
        session.restore_idle_toolbar = false;
        assert!(session.apply_action(first, mount(2), discard, &mut controller).is_err());
        assert!(!session.closing);
        session.discard_to_idle();
        assert!(session.closing && !session.ready);
        assert_eq!(session.driver().0, generation);
        assert_eq!(admission.pending_effects(), 1);
        assert!(session.apply_action(generation, mount(2), discard, &mut controller).is_err());
        assert_eq!(
            session.toolbar_disposition(Some(mount(3)), Some(mount(2))),
            ToolbarDisposition::Retire(mount(2))
        );
        assert_eq!(
            session.toolbar_disposition(Some(mount(1)), Some(mount(2))),
            ToolbarDisposition::Idle(mount(2))
        );
        assert_eq!(
            session.toolbar_disposition(Some(mount(1)), Some(mount(3))),
            ToolbarDisposition::Detached
        );
        // Simulate SessionClosed without creating a real native worker.
        session.retired = true;
        let idle = || ToolbarDisposition::Idle(mount(2));
        assert_eq!(session.take_replacement(idle(), true), ToolbarDisposition::Replace(mount(2)));
        assert_eq!(session.take_replacement(idle(), true), idle());
        session.discard_to_idle();
        assert_eq!(session.take_replacement(idle(), false), idle());
        assert_eq!(session.take_replacement(idle(), true), idle());
        session.discard_to_idle();
        assert_eq!(session.take_replacement(ToolbarDisposition::Detached, true), ToolbarDisposition::Detached);
        assert_eq!(session.take_replacement(idle(), true), idle());
        session.discard_to_idle();
        session.request_close();
        assert_eq!(session.take_replacement(idle(), true), idle());
        session.discard_to_idle();
        session.retired = false;
        visibility.set_visible(false);
        visibility.set_visible(true);
        assert!(!session.current_intent());
        assert_eq!(
            session.toolbar_disposition(Some(mount(1)), Some(mount(2))),
            ToolbarDisposition::Retire(mount(2))
        );
        assert!(matches!(
            session.poll(first, &mut controller, None, None),
            Progress::Stale
        ));
        assert_eq!(controller.state().generation(), Some(generation));
        assert!(controller.cancel_capture_startup(first).is_err());
        session.request_close();
        assert!(!session.restore_idle_toolbar);
        assert!(matches!(
            session.poll(generation, &mut controller, None, None),
            Progress::Finished {
                toolbar: ToolbarDisposition::Detached,
                diagnostic: None
            }
        ));
        assert_eq!(controller.state(), &ScreenDrawState::NoSession);
        assert_eq!(admission.pending_effects(), 1);
        drop(session);
        assert_eq!(admission.pending_effects(), 0);
    }
}
