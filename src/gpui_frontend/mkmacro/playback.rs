use super::*;
use multi_launcher::mkmacro::{
    runtime::{ExplicitRun, ExplicitRunKind, PreparedExplicitRun, PreparedRecordingPreview, RuntimeSnapshot, RuntimeState},
    PlaybackRecorderPair, PlaybackRecorderRestartReservation,
    MkInvocationSubset,
};
mod hotkeys;
mod screenshot_files;
#[cfg(any(windows, test))]
mod checked_launcher;
#[cfg(any(windows, test))]
mod visual_windows;

#[derive(Default)]
pub(in crate::gpui_frontend) struct Services {
    pub(in crate::gpui_frontend) source: super::named::StoreSource,
    pair: std::sync::OnceLock<Arc<PlaybackRecorderPair>>,
    inbox: std::sync::OnceLock<Box<dyn Fn(&PlaybackRecorderPair) + Send + Sync>>,
    activity: std::sync::OnceLock<multi_launcher::activity::ActivityCenter>,
    activity_attached: std::sync::OnceLock<()>,
    launcher: Arc<multi_launcher::mkmacro::LauncherCommandBroker>,
    pub(super) prompts: Arc<multi_launcher::mkmacro::PromptBroker>,
    prompt_wake: Arc<AtomicBool>,
    pub(super) shortcuts: recording_controls::Shortcuts,
    hotkeys: hotkeys::Owner,
}

impl Services {
    pub(in crate::gpui_frontend) fn bind_activity(&self, center: multi_launcher::activity::ActivityCenter) {
        let _ = self.activity.set(center);
        if let Some(pair) = self.pair.get() {
            self.attach_activity(pair);
        }
    }

    fn attach_activity(&self, pair: &PlaybackRecorderPair) {
        if let Some(center) = self.activity.get() {
            self.activity_attached.get_or_init(|| pair.attach_activity_center(center.clone()));
        }
    }

    /// Startup binds the owner before Hot Folder or the editor can create a pair.
    pub(in crate::gpui_frontend) fn bind_inbox(
        &self, register: impl Fn(&PlaybackRecorderPair) + Send + Sync + 'static,
    ) {
        let _ = self.inbox.set(Box::new(register));
    }

    pub(in crate::gpui_frontend) fn get(&self) -> Option<&Arc<PlaybackRecorderPair>> {
        self.pair.get()
    }

    pub(in crate::gpui_frontend) fn bind_wake(&self, wake: std::sync::mpsc::Sender<()>) {
        self.source.bind(wake.clone());
        self.shortcuts.bind(wake.clone());
        self.hotkeys.bind(wake.clone());
        let prompt_wake = self.prompt_wake.clone();
        let prompt_tx = wake.clone();
        self.prompts.set_repaint(Arc::new(move || {
            prompt_wake.store(true, Ordering::Release);
            let _ = prompt_tx.send(());
        }));
        self.launcher.set_repaint(Arc::new(move || { let _ = wake.send(()); }));
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn take_prompt_wake(&self) -> bool {
        self.prompt_wake.swap(false, Ordering::AcqRel)
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn take_launcher_command(&self) -> Option<multi_launcher::mkmacro::PendingLauncherCommand> {
        self.launcher.take_pending()
    }
}

pub(in crate::gpui_frontend) type Lifetime = Arc<Services>;
pub(in crate::gpui_frontend) type RestartReservation =
    (Lifetime, Arc<PlaybackRecorderPair>, PlaybackRecorderRestartReservation);

struct NoScreenshotFiles;

impl multi_launcher::mkmacro::ScreenshotFileSystem for NoScreenshotFiles {
    fn write_transactional(
        &self,
        _: &std::path::Path,
        _: &[u8],
        _: multi_launcher::mkmacro::MkFileCollisionPolicy,
    ) -> multi_launcher::mkmacro::ExecResult<std::path::PathBuf> {
        Err(multi_launcher::mkmacro::ExecutionDiagnostic::new(
            multi_launcher::mkmacro::DiagnosticKind::UnsupportedOperation,
            "Screenshot file output is unavailable for GPUI macro playback.",
        ))
    }
}

fn frontend_backends(lifetime: &Lifetime, store: Arc<MkMacroStore>) -> multi_launcher::mkmacro::Backends {
    let mut backends = multi_launcher::mkmacro::executor::frontend_backends(
        lifetime.launcher.clone(), lifetime.prompts.clone(),
    );
    // The visual profile has no file or clipboard output authority.
    backends.screenshot_files = Arc::new(NoScreenshotFiles);
    #[cfg(windows)]
    {
        use multi_launcher::mkmacro::{Win32WindowBackend, WindowsOcrBackend, WindowsScreenBackend, WindowsScreenCaptureBackend};
        backends.launcher = Arc::new(checked_launcher::CheckedLauncher::new(
            backends.launcher.clone(), lifetime.launcher.clone(),
        ));
        backends.window = Arc::new(visual_windows::ReadOnlyWindows::new(Arc::new(Win32WindowBackend)));
        backends.screen = Arc::new(WindowsScreenBackend::production_bounded(store));
        backends.screenshot_capture = Arc::new(WindowsScreenCaptureBackend::bounded());
        backends.ocr = Arc::new(WindowsOcrBackend::new());
    }
    #[cfg(not(windows))]
    let _ = store;
    backends
}

pub(in crate::gpui_frontend) fn runtime_for_store(
    lifetime: &Lifetime,
    store: Arc<MkMacroStore>,
) -> Arc<PlaybackRecorderPair> {
    // Only the runtime worker can install production CheckedKeyboardInput,
    // scoped to an admitted Run or Review target. Other effects require
    // explicitly installed frontend consumers.
    let pair = lifetime.pair
        .get_or_init(|| {
            let backends = frontend_backends(lifetime, store.clone());
            let pair = PlaybackRecorderPair::new(store, backends);
            if let Some(register) = lifetime.inbox.get() {
                register(&pair);
            }
            lifetime.attach_activity(&pair);
            pair
        })
        .clone();
    // Binding can also occur while the pair is being initialized.
    lifetime.attach_activity(&pair);
    pair
}

pub(in crate::gpui_frontend) fn reserve_for_restart(
    lifetime: &Lifetime,
) -> Result<Option<RestartReservation>, String> {
    let Some(pair) = lifetime.get().cloned() else {
        return Ok(None);
    };
    let reservation = pair.reserve_frontend_restart()?;
    Ok(Some((lifetime.clone(), pair, reservation)))
}

pub(in crate::gpui_frontend) fn shutdown_for_restart(
    reservation: Option<RestartReservation>,
) -> Result<(), String> {
    match reservation {
        Some((lifetime, pair, reservation)) => {
            let playback_poller = lifetime.hotkeys.shutdown();
            let poller = lifetime.shortcuts.shutdown();
            playback_poller.and(poller).and(pair.shutdown_for_frontend_restart(&reservation))
        }
        None => Ok(()),
    }
}

pub(in crate::gpui_frontend) fn recorder_blocks_playback(
    lifetime: &Lifetime,
) -> bool {
    multi_launcher::mkmacro::runtime::record_stop_pending()
        || lifetime.get().is_some_and(|pair| {
            pair.recorder()
                .try_snapshot()
                .is_none_or(|snapshot| snapshot.state != multi_launcher::mkmacro::RecorderRuntimeState::Idle)
        })
}

pub(in crate::gpui_frontend) fn playback_blocks_shutdown(lifetime: &Lifetime) -> bool {
    lifetime.get().is_some_and(|pair| {
        matches!(
            pair.playback().snapshot().state,
            RuntimeState::Running | RuntimeState::Paused | RuntimeState::Stopping
        )
    })
}

pub(in crate::gpui_frontend) fn shutdown_block_reason(
    lifetime: &Lifetime,
) -> Result<Option<String>, String> {
    if recorder_blocks_playback(lifetime) {
        return Ok(Some(
            "the GPUI MkMacro recorder is active or still stopping for review".to_owned(),
        ));
    }
    if playback_blocks_shutdown(lifetime) {
        return Ok(Some("GPUI MkMacro playback is active".to_owned()));
    }
    multi_launcher::mkmacro::runtime::frontend_restart_review_blocker()
}

pub(in crate::gpui_frontend) fn pair_recorder_blocks_playback(
    pair: &PlaybackRecorderPair,
) -> bool {
    multi_launcher::mkmacro::runtime::record_stop_pending()
        || pair
            .recorder()
            .try_snapshot()
            .is_none_or(|snapshot| snapshot.state != multi_launcher::mkmacro::RecorderRuntimeState::Idle)
}

#[derive(Clone)]
pub(super) struct KeyboardRun {
    reveal: MacroKeyboardReveal,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    invocation: Arc<invocation::Owner>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
}

fn radial_keyboard_reveal(
    revision: u64, target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
) -> anyhow::Result<MacroKeyboardReveal> {
    let target = target.ok_or_else(|| anyhow::anyhow!("The radial invocation has no checked external keyboard target."))?;
    Ok(MacroKeyboardReveal { revision, target })
}

fn complete_keyboard_handoff(
    admitted: impl FnOnce() -> bool,
    activate: impl FnOnce() -> bool,
    acknowledge: impl FnOnce() -> bool,
    current: impl FnOnce() -> bool,
    read_target: impl FnOnce() -> bool,
) -> bool {
    admitted() && activate() && acknowledge() && current() && read_target()
}

#[cfg(windows)]
fn acknowledge_keyboard_target(target: NativeWindow) -> bool {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, WM_NULL,
        },
    };
    if !native_window_is_valid(target) {
        return false;
    }
    let mut result = 0;
    // SAFETY: the captured external HWND was revalidated against its process and
    // thread. WM_NULL carries no pointers. The bounded send waits for the target
    // thread to process activation before we read back the exact keyboard target.
    unsafe {
        SendMessageTimeoutW(
            HWND(target.identity.hwnd as *mut _), WM_NULL, WPARAM(0), LPARAM(0),
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 20, Some(&mut result),
        ).0 != 0
    }
}

#[cfg(not(windows))]
fn acknowledge_keyboard_target(_: NativeWindow) -> bool {
    false
}

impl KeyboardRun {
    pub(super) fn capture_radial(
        root: &RootWindow, mount: &utility_mount::MountReceipt, native: Option<NativeWindow>,
        focus: &FocusHandle, window: &Window, target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
    ) -> anyhow::Result<Self> {
        let native = native.filter(|native| native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)
            && checked_native_window(window) == Ok(Some(*native)))
            .ok_or_else(|| anyhow::anyhow!("The macro launcher is not the current window."))?;
        anyhow::ensure!(mount.is_current() && window.is_window_active() && focus.is_focused(window)
            && !root.restart_admission.is_fenced(), "The macro keyboard target changed before Run.");
        let receipt = Self {
            reveal: radial_keyboard_reveal(root.root_visibility.request_revision.load(Ordering::Acquire), target)?,
            visibility: root.root_visibility.clone(), admission: root.restart_admission.clone(),
            invocation: root.invocation.clone(), mount: mount.clone(), host: window.window_handle(), native,
        };
        anyhow::ensure!(receipt.current(), "The macro keyboard target changed before Run.");
        Ok(receipt)
    }

    pub(super) fn capture(
        root: &RootWindow,
        mount: &utility_mount::MountReceipt,
        native: Option<NativeWindow>,
        focus: &FocusHandle,
        window: &Window,
    ) -> anyhow::Result<Self> {
        let native = native.filter(|native| native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)
            && checked_native_window(window) == Ok(Some(*native)))
            .ok_or_else(|| anyhow::anyhow!("The macro editor is not the current window."))?;
        anyhow::ensure!(mount.is_current() && window.is_window_active() && focus.is_focused(window)
            && !root.restart_admission.is_fenced(), "The macro keyboard target changed before Run.");
        let visibility = root.root_visibility.clone();
        let reveal = visibility.mkmacro_keyboard_origin.lock().ok()
            .and_then(|mut origin| origin.take())
            .filter(|origin| visibility.is_current(origin.revision, true))
            .ok_or_else(|| anyhow::anyhow!("Open the launcher from the intended writable external text field and run again."))?;
        let receipt = Self {
            reveal, visibility, admission: root.restart_admission.clone(), invocation: root.invocation.clone(),
            mount: mount.clone(), host: window.window_handle(), native,
        };
        anyhow::ensure!(receipt.current(), "The macro keyboard target changed before Run.");
        Ok(receipt)
    }

    fn origin_current(&self) -> bool {
        #[cfg(windows)]
        if self.visibility.has_current_visibility_request() { return false; }
        self.visibility.is_current(self.reveal.revision, true)
            && !self.admission.is_fenced()
            && !self.invocation.turn().is_some_and(|turn| turn.pending() || turn.help_pending())
    }

    fn current(&self) -> bool {
        self.origin_current() && self.mount.is_current() && native_window_is_valid(self.native)
    }

    fn host_current(&self, view: &Manager, window: &Window) -> bool {
        self.current() && view.live(&self.mount, window)
            && window.window_handle() == self.host && window.is_window_active()
            && view.native == Some(self.native) && checked_native_window(window) == Ok(Some(self.native))
            && current_foreground_identity() == Some(self.native.identity)
            && view.run_focus.is_focused(window)
    }

    pub(super) fn hand_back(&self) -> bool {
        let (hwnd, process_id, thread_id) = self.reveal.target.window();
        let target = NativeWindow { identity: ForegroundIdentity { hwnd, process_id, thread_id } };
        complete_keyboard_handoff(
            || self.current() && native_window_is_valid(self.native)
                && current_foreground_identity() == Some(self.native.identity)
                && native_window_is_valid(target),
            || activate_native_window(target).is_ok(),
            || acknowledge_keyboard_target(target),
            || self.current(),
            || self.reveal.target.is_current(),
        )
    }
}

/// This lease follows one preview through Dock/Pop Out. Its worker must not
/// retain the lease or depend on the original Review host after handback.
pub(super) struct ReviewRun {
    pub(super) ticket: u64,
    _lease: Arc<()>,
}

pub(super) fn start_review(
    pair: &PlaybackRecorderPair,
    document: &MkMacroDocument,
    macro_id: u64,
    acquire_keyboard: impl FnOnce() -> anyhow::Result<KeyboardRun>,
) -> anyhow::Result<ReviewRun> {
    let prepared = PreparedRecordingPreview::compile(document, macro_id)?;
    let keyboard = match prepared.kind() {
        ExplicitRunKind::NoInput => None,
        ExplicitRunKind::LauncherQuery => anyhow::bail!("Launcher Command requires a saved macro."),
        ExplicitRunKind::Prompt => anyhow::bail!("Prompt for Input requires a saved macro."),
        ExplicitRunKind::Keyboard => {
            let receipt = acquire_keyboard()?;
            anyhow::ensure!(receipt.hand_back(), "The original macro keyboard target changed.");
            Some(receipt)
        }
    };
    let target = keyboard.as_ref().map(|run| run.reveal.target);
    let lease = Arc::new(());
    let active = Arc::downgrade(&lease);
    let ticket = pair.playback().start_checked_preview(prepared, target, move || {
        active.upgrade().is_some() && keyboard.as_ref().is_none_or(KeyboardRun::origin_current)
    })?;
    Ok(ReviewRun { ticket, _lease: lease })
}

pub(in crate::gpui_frontend) fn shutdown(lifetime: &Lifetime) -> Result<(), String> {
    let playback_poller = lifetime.hotkeys.shutdown();
    let poller = lifetime.shortcuts.shutdown();
    playback_poller.and(poller).and(lifetime.get().map_or(Ok(()), |pair| pair.shutdown_checked()))
}

pub(in crate::gpui_frontend) struct Owner {
    pub(in crate::gpui_frontend) lifetime: Lifetime,
    active: Option<ExplicitRun>,
    #[cfg(windows)]
    hotkey_prompt: Option<hotkeys::prompt::Host>,
    hotkey_prompt_lease: Option<Arc<multi_launcher::mkmacro::invocation_prompt::CheckedPromptLease>>,
    pub(super) named_run: Option<(u64, String)>,
    pub(super) search_mount: utility_mount::MountOwner,
    pub(super) launcher_mount: Option<utility_mount::MountReceipt>,
    #[cfg(windows)]
    pub(super) launcher_search_echo: Option<super::launcher_command::SearchEcho>,
    #[cfg(windows)]
    pub(super) prompt: Option<super::runtime_prompt::Host>,
    status: Option<String>,
}

#[derive(Clone)]
struct DebugRunMenuReceipt {
    owner: WeakEntity<Manager>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    field_host: WindowId,
    selected: Option<u64>,
    selected_steps: std::collections::BTreeSet<u64>,
    revision: Arc<()>,
    selection: Arc<()>,
    eligible_when_rendered: bool,
    whole_debug_supported: bool,
    menu_epoch: Rc<Cell<u64>>,
}

impl DebugRunMenuReceipt {
    fn current(
        &self,
        view: &Manager,
        window: &mut Window,
        cx: &mut App,
        opening: Option<u64>,
        subset: &MkInvocationSubset,
    ) -> bool {
        self.eligible_when_rendered
            && (*subset != MkInvocationSubset::Whole || self.whole_debug_supported)
            && opening.is_none_or(|opening| self.menu_epoch.get() == opening)
            && view.live(&self.mount, window)
            && view.host == self.host
            && view.field_host == self.field_host
            && window.window_handle() == self.host
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !view.close_prompt
            && view.authoring_confirmation.is_none()
            && view.folder_operation.is_none()
            && view.selected == self.selected
            && view.step_selection.ids == self.selected_steps
            && Arc::ptr_eq(&view.step_selection_epoch, &self.selection)
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && view.authoring_unblocked(cx)
            && view.recording_review_block_reason().is_none()
            && view.baseline.is_some()
            && view.rows_valid(cx)
            && view.selected().is_some_and(|item| item.enabled)
            && self.selected.is_some_and(|id| {
                editor_debug_subset_supported(&view.draft, id, subset, view.dirty(cx))
            })
            && view.active_run(cx).is_none()
    }
}

struct DebugRunMenuCommand {
    receipt: DebugRunMenuReceipt,
    menu_focus: FocusHandle,
    opening: u64,
    subset: MkInvocationSubset,
}

impl DebugRunMenuCommand {
    fn deliver(
        self,
        retries: u8,
        window: &mut Window,
        app: &mut App,
    ) {
        let waiting = self
            .receipt
            .owner
            .update(app, |view, cx| {
                if !self.receipt.current(view, window, cx, Some(self.opening), &self.subset) {
                    return false;
                }
                let contexts = window.context_stack();
                if context_stack_has_primary(&contexts, "PopupMenu") {
                    return self.menu_focus.contains_focused(window, cx);
                }
                if context_stack_has_primary(&contexts, "Dialog")
                    || context_stack_has_primary(&contexts, "AlertDialog")
                    || !view.focus.contains_focused(window, cx)
                {
                    return false;
                }
                if self.receipt.current(view, window, cx, Some(self.opening), &self.subset) {
                    view.start_debug_run_subset(self.subset.clone(), window, cx);
                }
                false
            })
            .unwrap_or(false);
        if waiting && retries > 0 {
            window.on_next_frame(move |window, app| {
                self.deliver(retries - 1, window, app)
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkerRunFrom {
    Run,
    Debug,
}

/// Exact source authority for a marker-menu Run/Debug From preflight. The
/// physical row position is retained across the checked authoring save because
/// that transaction may repair duplicate step IDs.
#[derive(Clone)]
pub(super) struct MarkerPreflight {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) field_host: WindowId,
    pub(super) store: Arc<MkMacroStore>,
    pub(super) macro_id: u64,
    pub(super) step_id: u64,
    pub(super) command: MarkerRunFrom,
    pub(super) subset: MkInvocationSubset,
    arguments: multi_launcher::mkmacro::MkInvocationValues,
    subset_positions: StepSubsetPositions,
    selected_steps: std::collections::BTreeSet<u64>,
    marker_refusal_check: bool,
    pub(super) revision: Arc<()>,
    pub(super) selection: Arc<()>,
    pub(super) operation: Arc<()>,
    pub(super) diagnostics_operation: Arc<()>,
    pub(super) root_failure: Option<String>,
    pub(super) canonical_document: Option<Arc<MkMacroDocument>>,
    debug_permit: Option<Arc<EffectPermit>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StepSubsetPositions {
    Whole,
    From(usize),
    Selected(Vec<usize>),
}

fn capture_step_subset_positions(
    document: &MkMacroDocument,
    macro_id: u64,
    subset: &MkInvocationSubset,
) -> Result<StepSubsetPositions, String> {
    let item = document.macros.iter().find(|item| item.id == macro_id)
        .ok_or_else(|| "Selected macro no longer exists".to_owned())?;
    match subset {
        MkInvocationSubset::Whole => Ok(StepSubsetPositions::Whole),
        MkInvocationSubset::From(step_id) => item.steps.iter().position(|step| step.id == *step_id)
            .map(StepSubsetPositions::From)
            .ok_or_else(|| "Selected step no longer exists".to_owned()),
        MkInvocationSubset::Selected(ids) => {
            if ids.is_empty() { return Err("Select at least one step".to_owned()); }
            let mut wanted: std::collections::HashSet<_> = ids.iter().copied().collect();
            let positions = item.steps.iter().enumerate().filter_map(|(position, step)| {
                wanted.remove(&step.id).then_some(position)
            }).collect::<Vec<_>>();
            if !wanted.is_empty() { return Err("Selected step no longer exists".to_owned()); }
            if positions.is_empty() { return Err("Select at least one step".to_owned()); }
            Ok(StepSubsetPositions::Selected(positions))
        }
    }
}

fn remap_step_subset_positions(
    document: &MkMacroDocument,
    macro_id: u64,
    positions: &StepSubsetPositions,
) -> Result<MkInvocationSubset, String> {
    let item = document.macros.iter().find(|item| item.id == macro_id)
        .ok_or_else(|| "Selected macro no longer exists after save".to_owned())?;
    let step_id = |position: usize| item.steps.get(position).map(|step| step.id)
        .ok_or_else(|| "Selected step no longer exists after save".to_owned());
    match positions {
        StepSubsetPositions::Whole => Ok(MkInvocationSubset::Whole),
        StepSubsetPositions::From(position) => Ok(MkInvocationSubset::From(step_id(*position)?)),
        StepSubsetPositions::Selected(positions) => {
            let ids = positions.iter().map(|position| step_id(*position)).collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() { return Err("Select at least one step".to_owned()); }
            Ok(MkInvocationSubset::Selected(ids))
        }
    }
}

impl MarkerPreflight {
    pub(super) fn source_current(
        &self,
        view: &Manager,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        view.pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &self.operation))
            && view.live(&self.mount, window)
            && view.host == self.host
            && view.field_host == self.field_host
            && window.window_handle() == self.host
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !view.close_prompt
            && view.authoring_confirmation.is_none()
            && view.folder_operation.is_none()
            && !view.child_blocks_manager(cx)
            && view.selected == Some(self.macro_id)
            && view.step_selection.ids == self.selected_steps
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && Arc::ptr_eq(&view.step_selection_epoch, &self.selection)
            && view
                .store
                .as_ref()
                .is_some_and(|store| Arc::ptr_eq(store, &self.store))
            && (self.command != MarkerRunFrom::Debug || self.debug_permit.is_some())
            && self.canonical_document.as_ref().is_none_or(|expected| {
                view.baseline
                    .as_ref()
                    .is_some_and(|baseline| Arc::ptr_eq(baseline.document(), expected))
            })
    }

    pub(super) fn remap_saved_step(
        &mut self,
        document: &Arc<MkMacroDocument>,
    ) -> Result<(), String> {
        self.subset = remap_step_subset_positions(
            document,
            self.macro_id,
            &self.subset_positions,
        )?;
        if let MkInvocationSubset::From(step_id) = &self.subset {
            self.step_id = *step_id;
        }
        self.canonical_document = Some(document.clone());
        Ok(())
    }
}

fn marker_target(
    command: MarkerRunFrom,
    selected_steps: &std::collections::BTreeSet<u64>,
    clicked_step: u64,
    steps: &[MkStep],
) -> Option<(u64, usize)> {
    let step_id = match command {
        MarkerRunFrom::Run => selected_steps.iter().next().copied()?,
        MarkerRunFrom::Debug => clicked_step,
    };
    steps
        .iter()
        .position(|step| step.id == step_id)
        .map(|position| (step_id, position))
}

fn marker_subset_is_flat(steps: &[MkStep]) -> bool {
    !steps.iter().any(|step| step.action.is_structural())
}

fn selected_step_subset(
    item: Option<&MkMacro>,
    selected: &std::collections::BTreeSet<u64>,
) -> Option<MkInvocationSubset> {
    if selected.is_empty() { return None; }
    let item = item?;
    let mut wanted: std::collections::HashSet<_> = selected.iter().copied().collect();
    let ids = item.steps.iter().filter_map(|step| {
        wanted.remove(&step.id).then_some(step.id)
    }).collect::<Vec<_>>();
    (wanted.is_empty() && !ids.is_empty()).then_some(MkInvocationSubset::Selected(ids))
}

fn toolbar_from_subset(selected: &std::collections::BTreeSet<u64>) -> Option<MkInvocationSubset> {
    selected.iter().next().copied().map(MkInvocationSubset::From)
}

struct NormalRunSource {
    host: AnyWindowHandle,
    field_host: WindowId,
    store: Arc<MkMacroStore>,
    document: Arc<MkMacroDocument>,
    selected: std::collections::BTreeSet<u64>,
    anchor: Option<u64>,
    primary: Option<u64>,
    revision: Arc<()>,
    selection: Arc<()>,
}

impl NormalRunSource {
    fn matches_draft(&self, view: &Manager, id: u64) -> bool {
        view.host == self.host && view.field_host == self.field_host
            && view.selected == Some(id)
            && view.step_selection.ids == self.selected
            && view.step_selection.anchor == self.anchor
            && view.step_selection.primary == self.primary
            && Arc::ptr_eq(&view.step_selection_epoch, &self.selection)
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && view.store.as_ref().is_some_and(|store| Arc::ptr_eq(store, &self.store))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct NormalSelectionPositions {
    selected: Vec<usize>,
    anchor: Option<usize>,
    primary: Option<usize>,
}

impl NormalSelectionPositions {
    fn capture(item: &MkMacro, ids: &std::collections::BTreeSet<u64>, anchor: Option<u64>, primary: Option<u64>) -> Option<Self> {
        let mut positions = std::collections::HashMap::with_capacity(item.steps.len());
        for (index, step) in item.steps.iter().enumerate() {
            if positions.insert(step.id, index).is_some() { return None; }
        }
        let position = |id| positions.get(&id).copied();
        let selected = ids.iter().map(|id| position(*id)).collect::<Option<Vec<_>>>()?;
        let anchor = match anchor { Some(id) => Some(position(id)?), None => None };
        let primary = match primary { Some(id) => Some(position(id)?), None => None };
        Some(Self { selected, anchor, primary })
    }

    fn remap(&self, item: &MkMacro) -> Option<(std::collections::BTreeSet<u64>, Option<u64>, Option<u64>)> {
        let id = |position: usize| item.steps.get(position).map(|step| step.id);
        let selected = self.selected.iter().map(|position| id(*position)).collect::<Option<_>>()?;
        let anchor = match self.anchor { Some(position) => Some(id(position)?), None => None };
        let primary = match self.primary { Some(position) => Some(id(position)?), None => None };
        Some((selected, anchor, primary))
    }
}

// A whole-macro request may save a dirty draft before the worker completes.
// Retain the original draft identity separately from the resulting baseline.
struct RunDraftReceipt {
    selected: u64,
    revision: Arc<()>,
    store: Arc<MkMacroStore>,
}

impl RunDraftReceipt {
    fn same_draft(&self, revision: &Arc<()>, store: Option<&Arc<MkMacroStore>>) -> bool {
        Arc::ptr_eq(&self.revision, revision)
            && store.is_some_and(|store| Arc::ptr_eq(store, &self.store))
    }

    fn matches(&self, selected: Option<u64>, revision: &Arc<()>, store: Option<&Arc<MkMacroStore>>) -> bool {
        selected == Some(self.selected) && self.same_draft(revision, store)
    }

    fn current(&self, view: &Manager) -> bool {
        self.matches(view.selected, view.draft.revision(), view.store.as_ref())
    }
}

struct WholeRunSource {
    host: AnyWindowHandle,
    field_host: WindowId,
    draft: RunDraftReceipt,
}

fn run_source_changed_message(saved: bool) -> &'static str {
    if saved {
        "The macro was saved, but the editor changed before Run. Run it again from the current editor."
    } else {
        "The macro editor changed before Run. Run it again from the current editor."
    }
}

#[derive(Default)]
pub(super) struct NormalSubsets {
    pub(super) selected: Option<MkInvocationSubset>,
    pub(super) from: Option<MkInvocationSubset>,
}

#[derive(Clone, Copy)]
enum EditorRunProfile {
    Existing(ExplicitRunKind),
    Visual,
    EditorEffects,
    EditorClipboard,
    EditorScreenshot,
    EditorPointer,
    EditorHotkey,
    EditorPrompt(ExplicitRunKind),
    EditorPromptDebug(ExplicitRunKind),
}

impl EditorRunProfile {
    fn kind(self) -> ExplicitRunKind {
        match self {
            Self::Existing(kind) => kind,
            Self::EditorPrompt(kind) | Self::EditorPromptDebug(kind) => kind,
            Self::Visual | Self::EditorEffects | Self::EditorClipboard | Self::EditorScreenshot => ExplicitRunKind::NoInput,
            Self::EditorPointer | Self::EditorHotkey => ExplicitRunKind::Keyboard,
        }
    }
}

fn editor_run_profile(
    document: &MkMacroDocument,
    id: u64,
    debug: bool,
    subset: &MkInvocationSubset,
    dirty: bool,
) -> multi_launcher::mkmacro::ExecResult<EditorRunProfile> {
    let existing = if debug {
        if dirty {
            PreparedExplicitRun::classify_debug_subset_draft(document, id, subset)
        } else {
            PreparedExplicitRun::required_debug_kind_for_subset(document, id, subset)
        }
    } else {
        PreparedExplicitRun::required_kind(document, id)
    };
    match existing {
        Ok(kind) => Ok(EditorRunProfile::Existing(kind)),
        Err(original) => {
            if debug && let Ok(kind) = PreparedExplicitRun::check_editor_prompt_debug_draft(document, id, subset) {
                return Ok(EditorRunProfile::EditorPromptDebug(kind));
            }
            if PreparedExplicitRun::check_visual_draft(document, id, subset).is_ok() {
                return Ok(EditorRunProfile::Visual);
            }
            if *subset == MkInvocationSubset::Whole {
                if !debug && let Ok(kind) = PreparedExplicitRun::check_editor_prompt_draft(document, id) {
                    return Ok(EditorRunProfile::EditorPrompt(kind));
                }
                if !debug && document.macros.iter().find(|item| item.id == id).is_some_and(|item|
                    item.steps.iter().any(|step| step.enabled && matches!(step.action, MkAction::Hotkey(_))))
                {
                    return PreparedExplicitRun::check_editor_hotkey_draft(document, id)
                        .map(|_| EditorRunProfile::EditorHotkey);
                }
                if !debug && document.macros.iter().find(|item| item.id == id).is_some_and(|item|
                    item.steps.iter().any(|step| step.enabled && matches!(step.action,
                        MkAction::MouseMove(_) | MkAction::MouseClick(_) | MkAction::ClickWithinRegion(_)
                        | MkAction::ImageClick(_) | MkAction::OcrClickText(_)
                        | MkAction::MouseDrag(_) | MkAction::MouseDown(_) | MkAction::MouseUp(_)
                        | MkAction::MouseScroll { .. })))
                {
                    return PreparedExplicitRun::check_editor_pointer_draft(document, id)
                        .map(|_| EditorRunProfile::EditorPointer);
                }
                if document.macros.iter().find(|item| item.id == id).is_some_and(|item|
                    item.steps.iter().any(|step| step.enabled && matches!(step.action, MkAction::CaptureScreenshot(_))))
                {
                    return PreparedExplicitRun::check_editor_screenshot_draft(document, id)
                        .map(|_| EditorRunProfile::EditorScreenshot);
                }
                if document.macros.iter().find(|item| item.id == id).is_some_and(|item|
                    item.steps.iter().any(|step| step.enabled && matches!(step.action,
                        MkAction::ReadClipboardText { .. } | MkAction::WriteClipboardText(_))))
                {
                    return PreparedExplicitRun::check_editor_clipboard_draft(document, id)
                        .map(|_| EditorRunProfile::EditorClipboard);
                }
                return PreparedExplicitRun::check_editor_effects_draft(document, id)
                    .map(|_| EditorRunProfile::EditorEffects)
                    .map_err(|error| {
                        let has_effect = document.macros.iter().find(|item| item.id == id).is_some_and(|item|
                            item.steps.iter().any(|step| matches!(step.action, MkAction::Notify(_) | MkAction::PlaySound(_)
                                | MkAction::OpenFolder(_) | MkAction::OpenUrl(_) | MkAction::Process(_)
                                | MkAction::WindowActivate(_) | MkAction::WindowClose(_)
                                | MkAction::WindowMoveResize(_) | MkAction::WindowState { .. })));
                        if has_effect { error } else { original }
                    });
            }
            Err(original)
        }
    }
}

pub(super) fn editor_debug_subset_supported(
    document: &MkMacroDocument,
    id: u64,
    subset: &MkInvocationSubset,
    dirty: bool,
) -> bool {
    editor_run_profile(document, id, true, subset, dirty).is_ok()
}

pub(super) fn editor_debug_supported(document: &MkMacroDocument, id: u64) -> bool {
    PreparedExplicitRun::required_debug_kind(document, id).is_ok()
        || PreparedExplicitRun::check_visual_draft(document, id, &MkInvocationSubset::Whole).is_ok()
        || PreparedExplicitRun::check_editor_prompt_debug_draft(document, id, &MkInvocationSubset::Whole).is_ok()
        || PreparedExplicitRun::check_editor_effects_draft(document, id).is_ok()
        || PreparedExplicitRun::check_editor_clipboard_draft(document, id).is_ok()
        || PreparedExplicitRun::check_editor_screenshot_draft(document, id).is_ok()
}

fn compile_editor_debug_subset(
    baseline: &MkMacroAuthoringBaseline,
    id: u64,
    subset: &MkInvocationSubset,
    arguments: multi_launcher::mkmacro::MkInvocationValues,
) -> multi_launcher::mkmacro::ExecResult<PreparedExplicitRun> {
    match editor_run_profile(baseline.document(), id, true, subset, false)? {
        EditorRunProfile::Existing(_) => PreparedExplicitRun::compile_with_arguments(
            baseline, id, true, subset, arguments,
        ),
        EditorRunProfile::Visual => PreparedExplicitRun::compile_visual_with_arguments(
            baseline, id, true, subset, arguments,
        ),
        EditorRunProfile::EditorPromptDebug(_) => PreparedExplicitRun::from_editor_prompt_debug_saved(
            baseline, id, subset, arguments,
        ),
        EditorRunProfile::EditorPrompt(_) | EditorRunProfile::EditorEffects | EditorRunProfile::EditorClipboard | EditorRunProfile::EditorScreenshot
        | EditorRunProfile::EditorPointer | EditorRunProfile::EditorHotkey => Err(multi_launcher::mkmacro::ExecutionDiagnostic::new(
            multi_launcher::mkmacro::DiagnosticKind::InvalidSelection,
            "Effectful actions require a whole-macro editor run.",
        )),
    }
}

impl NormalSubsets {
    fn checked(document: &MkMacroDocument, id: u64, ids: &std::collections::BTreeSet<u64>, dirty: bool) -> Self {
        if id == 0 || ids.is_empty() { return Self::default(); }
        let Some(item) = document.macros.iter().find(|item| item.id == id) else { return Self::default() };
        if dirty && !Self::dirty_local(document, id) { return Self::default(); }
        let local_only = item.steps.iter().all(|step| matches!(step.action,
            MkAction::Delay(_) | MkAction::SetVariable { .. }))
            && matches!(PreparedExplicitRun::required_kind(document, id), Ok(ExplicitRunKind::NoInput));
        let visual = !local_only
            && PreparedExplicitRun::check_visual_draft(document, id, &MkInvocationSubset::Whole).is_ok();
        if !item.enabled || !item.signature.parameters.is_empty() || !item.signature.outputs.is_empty()
            || !(local_only || visual) || !step_fields::flat_step_rows(&item.steps)
            || item.steps.iter().any(|step| step.action.is_structural())
        { return Self::default(); }
        let Some(selected) = selected_step_subset(Some(item), ids) else { return Self::default() };
        let Some(&first) = ids.first() else { return Self::default() };
        Self {
            selected: item.steps.iter().any(|step| step.enabled && ids.contains(&step.id)).then_some(selected),
            from: toolbar_from_subset(ids).filter(|_| item.steps.iter()
                .skip_while(|step| step.id != first).any(|step| step.enabled)),
        }
    }

    fn dirty_local(document: &MkMacroDocument, id: u64) -> bool {
        let Some(item) = document.macros.iter().find(|item| item.id == id) else { return false };
        item.enabled && item.signature.parameters.is_empty() && item.signature.outputs.is_empty()
            && step_fields::flat_step_rows(&item.steps)
            && item.steps.iter().all(|step| matches!(step.action,
                MkAction::Delay(_) | MkAction::SetVariable { .. } | MkAction::UnsetVariable { .. }))
            && (matches!(PreparedExplicitRun::required_kind(document, id), Ok(ExplicitRunKind::NoInput))
                || PreparedExplicitRun::check_visual_draft(document, id, &MkInvocationSubset::Whole).is_ok())
    }

    fn contains(&self, subset: &MkInvocationSubset) -> bool {
        self.selected.as_ref() == Some(subset) || self.from.as_ref() == Some(subset)
    }
}

fn progress_banner(snapshot: &RuntimeSnapshot, name: &str) -> String {
    let label = if snapshot.state == RuntimeState::Paused { "Paused" } else { "Running" };
    let step = snapshot.completed_steps.saturating_add(1).min(snapshot.total_steps);
    format!("{label}: {name} — step {step}/{}", snapshot.total_steps)
}

pub(super) fn step_status(snapshot: &RuntimeSnapshot, macro_id: u64, id: u64) -> &'static str {
    use multi_launcher::mkmacro::runtime::{RuntimePauseReason, StepState};
    match snapshot.macro_steps.get(&multi_launcher::mkmacro::MacroStepKey::new(macro_id, id)) {
        Some(StepState::Pending) if snapshot.state == RuntimeState::Paused
            && matches!(snapshot.pause_reason, Some(RuntimePauseReason::Breakpoint { step_id, frame })
                if step_id == id && frame.macro_id == macro_id && snapshot.active_frame() == Some(frame)) => "Paused",
        Some(StepState::Pending) => "Pending",
        // Stop during retry backoff can retire the run without another step event.
        Some(StepState::Running) if snapshot.state == RuntimeState::Stopped => "Stopped",
        Some(StepState::Running) => "Running",
        Some(StepState::Success) => "✓",
        Some(StepState::Skipped) => "–",
        Some(StepState::Failed) if snapshot.state == RuntimeState::Stopped
            && snapshot.macro_failures.get(&multi_launcher::mkmacro::MacroDiagnosticKey {
                run_id: snapshot.run_id,
                step: multi_launcher::mkmacro::MacroStepKey::new(macro_id, id),
            }).is_some_and(|error| error.kind == multi_launcher::mkmacro::DiagnosticKind::Cancelled)
            => "Stopped",
        Some(StepState::Failed) => "Failed",
        _ => "",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepStatusTone {
    Pending,
    Running,
    Stopped,
    Success,
    Skipped,
    Failed,
    Breakpoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StepStatusPresentation {
    pub(super) glyph: &'static str,
    pub(super) label: &'static str,
    pub(super) tooltip: String,
    pub(super) tone: StepStatusTone,
}

pub(super) fn step_status_presentation(
    snapshot: &RuntimeSnapshot, macro_id: u64, step_id: u64,
) -> Option<StepStatusPresentation> {
    use multi_launcher::mkmacro::{DiagnosticKind, MacroDiagnosticKey, MacroStepKey};

    let (glyph, label, tone) = match step_status(snapshot, macro_id, step_id) {
        "Paused" => ("⏸", "Paused at breakpoint", StepStatusTone::Breakpoint),
        "Pending" => ("○", "Pending", StepStatusTone::Pending),
        "Running" => ("▶", "Running", StepStatusTone::Running),
        "Stopped" => ("■", "Stopped", StepStatusTone::Stopped),
        "✓" => ("✓", "Success", StepStatusTone::Success),
        "–" => ("–", "Skipped", StepStatusTone::Skipped),
        "Failed" => ("✕", "Failed", StepStatusTone::Failed),
        _ => return None,
    };
    let key = MacroStepKey::new(macro_id, step_id);
    let tooltip = if tone == StepStatusTone::Stopped
        && snapshot.macro_steps.get(&key) == Some(&multi_launcher::mkmacro::runtime::StepState::Running)
    {
        "Playback stopped before this step finished.".to_owned()
    } else if let Some(failure) = snapshot.macro_failures.get(&MacroDiagnosticKey {
        run_id: snapshot.run_id, step: key,
    }) {
        // The executor sanitizes diagnostics before publishing clipboard-enabled runs.
        let mut lines = vec![failure.message.clone()];
        lines.extend(failure.context.iter().map(|(key, value)| format!("{key}: {value}")));
        if failure.kind == DiagnosticKind::InputRejected
            && failure.context.get("sent").is_some_and(|sent| sent == "0")
        {
            lines.push("Likely integrity/UIPI restriction: SendInput accepted zero events.".into());
        }
        lines.join("\n")
    } else if tone == StepStatusTone::Breakpoint {
        "Paused at breakpoint\nThis step has not executed yet.".into()
    } else {
        snapshot.macro_step_outcomes.get(&key).and_then(|outcome| outcome.detail())
            .unwrap_or(label).to_owned()
    };
    Some(StepStatusPresentation { glyph, label, tooltip, tone })
}

fn check_marker_subset(
    document: &MkMacroDocument,
    macro_id: u64,
    step_id: u64,
) -> Result<(), String> {
    let mut program = multi_launcher::mkmacro::compile_program(document, macro_id).map_err(
        |findings| {
            let mut findings = findings.into_iter();
            findings
                .find(|finding| {
                    finding.severity == multi_launcher::mkmacro::DiagnosticSeverity::Fatal
                })
                .or_else(|| findings.next())
                .map_or_else(
                    || "The selected macro could not be compiled".to_owned(),
                    |finding| finding.message,
                )
        },
    )?;
    multi_launcher::mkmacro::apply_root_subset(
        &mut program,
        &MkInvocationSubset::From(step_id),
    )
    .map_err(|error| error.to_string())
}

enum MarkerSubsetCheck {
    RunFrom(Result<(), String>),
    Debug(PreparedExplicitRun),
}

impl Owner {
    pub(in crate::gpui_frontend) fn new(lifetime: Lifetime) -> Self {
        Self {
            lifetime,
            active: None,
            #[cfg(windows)]
            hotkey_prompt: None,
            hotkey_prompt_lease: None,
            named_run: None,
            search_mount: Default::default(),
            launcher_mount: None,
            #[cfg(windows)]
            launcher_search_echo: None,
            #[cfg(windows)]
            prompt: None,
            status: None,
        }
    }

    pub(super) fn active_id(&self) -> Option<u64> {
        self.active.as_ref().map(ExplicitRun::id)
    }

    pub(super) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub(super) fn editor_status(&self, has_notice: bool) -> Option<&str> {
        // Preflight may refuse a new run before it reaches the playback owner.
        self.status().filter(|_| !has_notice || self.active.is_some())
    }
    pub(super) fn snapshot(&self) -> Option<Arc<RuntimeSnapshot>> {
        self.lifetime.get().map(|pair| pair.playback().snapshot())
    }

    pub(super) fn active_state(&self) -> Option<RuntimeState> {
        let run = self.active.as_ref()?;
        self.snapshot()
            .filter(|snapshot| snapshot.run_id == run.id())
            .map(|snapshot| snapshot.state)
    }

    pub(super) fn start(&mut self, prepared: PreparedExplicitRun, keyboard: Option<KeyboardRun>) -> anyhow::Result<u64> {
        anyhow::ensure!(self.active.is_none(), "A macro is already running.");
        self.status = None;
        let pair = self
            .lifetime
            .get()
            .ok_or_else(|| anyhow::anyhow!("The macro runtime is unavailable."))?;
        let target = keyboard.as_ref().map(|run| run.reveal.target);
        let admitted = match pair.playback().start_explicit(prepared, target, move || keyboard.as_ref().is_none_or(KeyboardRun::current)) {
            Ok(admitted) => admitted,
            Err(error) => {
                self.status = Some(error.to_string());
                return Err(error.into());
            }
        };
        let id = admitted.id();
        tracing::debug!(target: "mkmacro_timing", id, "playback admitted");
        self.active = Some(admitted);
        self.named_run = None;
        self.status = Some("Macro running.".into());
        Ok(id)
    }

    pub(super) fn stop(&mut self, id: u64) {
        if self
            .active
            .as_ref()
            .is_some_and(|run| run.id() == id && run.stop())
        {
            self.status = Some("Stopping macro…".into());
        }
    }

    fn pause(&mut self, id: u64) -> bool {
        self.active
            .as_ref()
            .filter(|run| run.id() == id)
            .is_some_and(ExplicitRun::pause)
    }

    fn resume(&mut self, id: u64) -> bool {
        self.active
            .as_ref()
            .filter(|run| run.id() == id)
            .is_some_and(ExplicitRun::resume)
    }

    pub(super) fn poll(&mut self, id: u64) -> bool {
        let Some(run) = self.active.as_ref().filter(|run| run.id() == id) else {
            return false;
        };
        self.status = Some(match run.poll() {
            Ok(None) => {
                if let Some(snapshot) = self.snapshot().filter(|snapshot| snapshot.run_id == id) {
                    if let Some(name) = snapshot.root_macro_name.as_deref() {
                        self.status = Some(match snapshot.state {
                            RuntimeState::Running | RuntimeState::Paused => progress_banner(&snapshot, name),
                            RuntimeState::Stopping => format!("Stopping: {name}"),
                            _ => "Macro running.".into(),
                        });
                    }
                }
                return true;
            }
            Ok(Some(RuntimeState::Completed)) => "Macro completed.".into(),
            Ok(Some(RuntimeState::Stopped)) => "Macro stopped.".into(),
            Ok(Some(_)) => self
                .snapshot()
                .filter(|snapshot| snapshot.run_id == id)
                .and_then(|snapshot| snapshot.latest_failure.as_ref().map(ToString::to_string))
                .unwrap_or_else(|| "Macro failed.".into()),
            Err(_) => "Macro completion could not be confirmed.".into(),
        });
        // The runtime publishes its own timestamps. Keep the UI poll delay
        // separate and never include macro names, arguments or step contents.
        if tracing::enabled!(target: "mkmacro_timing", tracing::Level::DEBUG)
            && let Some(pair) = self.lifetime.get()
            && let Some((runtime, startup, paused, finished, single_step)) =
                pair.playback().with_run_summaries(|_, history| {
                    let run = history.iter().rev().find(|run| run.run_id == id)?;
                    let single_step = match run.step_aggregates.as_slice() {
                        [step] if !run.detail_truncated => {
                            Some((step.visits_started, step.inclusive_elapsed))
                        }
                        _ => None,
                    };
                    Some((run.elapsed, run.execution_started_after, run.paused, run.finished_at, single_step))
                })
        {
            tracing::debug!(
                target: "mkmacro_timing",
                id,
                ?runtime, ?startup, ?paused, ?single_step,
                poll_delay = ?finished.elapsed().ok(),
                "playback completion observed"
            );
        }
        self.active = None;
        self.hotkey_prompt_lease = None;
        self.launcher_mount = None;
        false
    }
}

impl Manager {
    pub(super) fn recording_review_block_reason(&self) -> Option<String> {
        if self.has_recording_review() {
            return Some("Close Recording Review before running a saved macro".into());
        }
        if recorder_blocks_playback(&self.playback_lifetime) {
            return Some("Stop recording before running a saved macro".into());
        }
        match multi_launcher::mkmacro::runtime::frontend_restart_review_blocker() {
            Ok(None) => None,
            Ok(Some(reason)) => Some(format!("Resolve Recording Review before running a saved macro: {reason}")),
            Err(reason) => Some(format!("Could not check Recording Review before running a saved macro: {reason}")),
        }
    }

    pub(super) fn active_run(&self, cx: &App) -> Option<u64> {
        self.root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.active_id())
    }

    pub(super) fn active_run_state(&self, cx: &App) -> Option<RuntimeState> {
        self.root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.active_state())
    }

    pub(super) fn begin_marker_preflight(
        &mut self,
        command: MarkerRunFrom,
        clicked_step_id: u64,
        revision: Arc<()>,
        selection: Arc<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authoring_unblocked(cx)
            || !self.live(&self.mount, window)
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !Arc::ptr_eq(&revision, self.draft.revision())
            || !Arc::ptr_eq(&selection, &self.step_selection_epoch)
        {
            return;
        }
        let Some(macro_id) = self.selected else {
            return;
        };
        let Some(item) = self.selected() else {
            return;
        };
        let Some((step_id, position)) = marker_target(
            command,
            &self.step_selection.ids,
            clicked_step_id,
            &item.steps,
        ) else {
            self.status = Some("Command failed: Selected step no longer exists".into());
            cx.notify();
            return;
        };
        if command == MarkerRunFrom::Debug && marker_subset_is_flat(&item.steps) {
            self.begin_debug_subset_preflight(MkInvocationSubset::From(step_id), None, window, cx);
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        // A structured marker cannot enter a partial plan. Preserve the
        // original save and refusal path without asking for unused inputs.
        let debug_permit = if command == MarkerRunFrom::Debug {
            let Some(permit) = self.admission.admit() else {
                self.status = Some("The macro editor is closing".into());
                cx.notify();
                return;
            };
            Some(Arc::new(permit))
        } else {
            None
        };
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        self.status = None;
        self.launch_marker_preflight(
            MarkerPreflight {
                mount: self.mount.clone(),
                host: window.window_handle(),
                field_host: self.field_host,
                store,
                macro_id,
                step_id,
                command,
                subset: MkInvocationSubset::From(step_id),
                arguments: Default::default(),
                subset_positions: StepSubsetPositions::From(position),
                selected_steps: self.step_selection.ids.clone(),
                marker_refusal_check: true,
                revision,
                selection,
                operation,
                diagnostics_operation: Arc::new(()),
                root_failure: None,
                canonical_document: None,
                debug_permit,
            },
            cx,
        );
    }

    pub(super) fn begin_debug_subset_preflight(
        &mut self,
        subset: MkInvocationSubset,
        arguments: Option<multi_launcher::mkmacro::MkInvocationValues>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authoring_unblocked(cx)
            || !self.rows_valid(cx)
            || !self.live(&self.mount, window)
            || self.host != window.window_handle()
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.close_prompt
            || self.authoring_confirmation.is_some()
            || self.folder_operation.is_some()
            || self.child_blocks_manager(cx)
        {
            return;
        }
        if !self.settle_playback_values(window, cx) {
            return;
        }
        self.sync_description_draft(cx);
        let (Some(macro_id), Some(store), Some(item)) =
            (self.selected, self.store.clone(), self.selected())
        else {
            return;
        };
        if !item.enabled {
            self.status = Some("The selected macro is disabled".into());
            cx.notify();
            return;
        }
        let prepared = match multi_launcher::mkmacro::prepare_parameters(
            &item.signature.parameters, &item.signature.outputs, &arguments.unwrap_or_default(),
        ) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.status = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        if !prepared.missing.is_empty() {
            self.open_invocation_parameters(true, subset, window, cx);
            return;
        }
        let subset_positions = match capture_step_subset_positions(&self.draft, macro_id, &subset) {
            Ok(StepSubsetPositions::Whole) => return,
            Ok(positions) => positions,
            Err(reason) => {
                self.status = Some(reason);
                cx.notify();
                return;
            }
        };
        let Some(permit) = self.admission.admit() else {
            self.status = Some("The macro editor is closing".into());
            cx.notify();
            return;
        };
        let step_id = match &subset {
            MkInvocationSubset::From(step_id) => *step_id,
            MkInvocationSubset::Selected(ids) => ids.first().copied().unwrap_or_default(),
            MkInvocationSubset::Whole => 0,
        };
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        self.status = None;
        self.launch_marker_preflight(
            MarkerPreflight {
                mount: self.mount.clone(),
                host: window.window_handle(),
                field_host: self.field_host,
                store,
                macro_id,
                step_id,
                command: MarkerRunFrom::Debug,
                subset,
                arguments: prepared.values,
                subset_positions,
                selected_steps: self.step_selection.ids.clone(),
                marker_refusal_check: false,
                revision: self.draft.revision().clone(),
                selection: self.step_selection_epoch.clone(),
                operation,
                diagnostics_operation: Arc::new(()),
                root_failure: None,
                canonical_document: None,
                debug_permit: Some(Arc::new(permit)),
            },
            cx,
        );
    }

    pub(super) fn continue_marker_preflight(
        &mut self,
        mut request: MarkerPreflight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.source_current(self, window, cx) {
            self.abandon_marker_preflight(
                &request.operation,
                &request.diagnostics_operation,
                cx,
            );
            return;
        }
        if let Some(reason) = self.marker_playback_block_reason(request.root_failure.as_deref(), cx)
        {
            self.fail_marker_preflight(&request, reason, cx);
            return;
        }
        if self.dirty(cx) {
            self.save(false, Some(request), window, cx);
            return;
        }
        let Some(baseline) = self.baseline.clone() else {
            self.fail_marker_preflight(&request, "The saved macro document is unavailable", cx);
            return;
        };
        request.canonical_document = Some(baseline.document().clone());
        self.start_marker_subset_check(request, baseline, true, cx);
    }

    pub(super) fn continue_marker_save(
        &mut self,
        mut request: MarkerPreflight,
        canonical: &Arc<MkMacroDocument>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(reason) = request.remap_saved_step(canonical) {
            self.fail_marker_preflight(&request, reason, cx);
            return false;
        }
        request.revision = self.draft.revision().clone();
        if !request.source_current(self, window, cx) {
            self.abandon_marker_preflight(
                &request.operation,
                &request.diagnostics_operation,
                cx,
            );
            return false;
        }
        if let Some(reason) = self.marker_playback_block_reason(request.root_failure.as_deref(), cx)
        {
            self.fail_marker_preflight(&request, reason, cx);
            return false;
        }
        let Some(baseline) = self.baseline.clone() else {
            self.fail_marker_preflight(&request, "The saved macro document is unavailable", cx);
            return false;
        };
        self.start_marker_subset_check(request, baseline, false, cx);
        true
    }

    fn marker_playback_block_reason(&self, root_failure: Option<&str>, cx: &App) -> Option<String> {
        let Some(item) = self.selected() else {
            return Some("Select a macro".into());
        };
        if !item.enabled {
            return Some("The selected macro is disabled".into());
        }
        if let Some(reason) = self.recording_review_block_reason() {
            return Some(reason);
        }
        if self.active_run(cx).is_some() {
            return Some("Another playback operation is active".into());
        }
        root_failure.map(str::to_owned)
    }

    pub(super) fn fail_marker_preflight(
        &mut self,
        request: &MarkerPreflight,
        reason: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &request.operation))
        {
            self.pending = None;
        }
        self.status = Some(format!("Command failed: {}", reason.into()));
        cx.notify();
    }

    fn start_marker_subset_check(
        &mut self,
        request: MarkerPreflight,
        baseline: MkMacroAuthoringBaseline,
        check_canonical: bool,
        cx: &mut Context<Self>,
    ) {
        let store = request.store.clone();
        let macro_id = request.macro_id;
        let step_id = request.step_id;
        let command = request.command;
        let subset = request.subset.clone();
        let arguments = request.arguments.clone();
        let marker_refusal_check = request.marker_refusal_check;
        let host = request.host;
        let operation = request.operation.clone();
        let diagnostics_operation = request.diagnostics_operation.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if check_canonical
                        && !store.authoring_baseline_is_current(&baseline)?
                    {
                        anyhow::bail!("The saved macro document changed before Run. Review it and try again.");
                    }
                    let document = baseline.document().clone();
                    let check = match command {
                        MarkerRunFrom::Run => MarkerSubsetCheck::RunFrom(
                            check_marker_subset(&document, macro_id, step_id),
                        ),
                        MarkerRunFrom::Debug => {
                            if marker_refusal_check
                                && let MkInvocationSubset::From(step_id) = &subset
                            {
                                check_marker_subset(&document, macro_id, *step_id)
                                    .map_err(anyhow::Error::msg)?;
                            }
                            MarkerSubsetCheck::Debug(compile_editor_debug_subset(
                                &baseline,
                                macro_id,
                                &subset,
                                arguments,
                            )
                            .map_err(|error| anyhow::Error::msg(error.to_string()))?)
                        }
                    };
                    Ok::<_, anyhow::Error>((document, check))
                })
                .await;
            let Some(entity) = view.upgrade() else {
                return;
            };
            let completion = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if !request.source_current(view, window, cx) {
                    view.abandon_marker_preflight(
                        &request.operation,
                        &request.diagnostics_operation,
                        cx,
                    );
                    return;
                }
                if let Some(reason) =
                    view.marker_playback_block_reason(request.root_failure.as_deref(), cx)
                {
                    view.fail_marker_preflight(&request, reason, cx);
                    return;
                }
                match result {
                    Err(error) => view.fail_marker_preflight(&request, error.to_string(), cx),
                    Ok((_document, MarkerSubsetCheck::RunFrom(Err(reason)))) => {
                        view.fail_marker_preflight(&request, reason, cx)
                    }
                    Ok((_document, MarkerSubsetCheck::RunFrom(Ok(())))) => view.fail_marker_preflight(
                        &request,
                        "Run From did not produce the expected structured-plan refusal",
                        cx,
                    ),
                    Ok((_document, MarkerSubsetCheck::Debug(prepared))) => {
                        view.start_prepared_marker_debug(request, prepared, window, cx)
                    }
                }
            });
            if completion.is_err() {
                let _ = entity.update(cx, |view, cx| {
                    view.abandon_marker_preflight(
                        &operation,
                        &diagnostics_operation,
                        cx,
                    );
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn start_prepared_marker_debug(
        &mut self,
        request: MarkerPreflight,
        prepared: PreparedExplicitRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.source_current(self, window, cx)
            || self.marker_playback_block_reason(request.root_failure.as_deref(), cx).is_some()
            || request.debug_permit.is_none()
        {
            self.fail_marker_preflight(&request, "The macro editor changed before Debug", cx);
            return;
        }
        let Some(root) = self.root.upgrade() else {
            self.fail_marker_preflight(&request, "The macro runtime is unavailable", cx);
            return;
        };
        let store = request.store.clone();
        let outcome = root.update(cx, move |root, cx| {
            let lifetime = root.mkmacro_playback.lifetime.clone();
            runtime_for_store(&lifetime, store);
            let run = root.mkmacro_playback.start(prepared, None)?;
            root.poll_mkmacro_run(run, cx);
            Ok::<_, anyhow::Error>(())
        });
        match outcome {
            Ok(()) => {
                self.pending = None;
                self.status = None;
                cx.notify();
            }
            Err(error) => self.fail_marker_preflight(&request, error.to_string(), cx),
        }
    }

    pub(super) fn stop_button(&self, active: Option<u64>, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let enabled = active.is_some() && !self.busy() && !self.fenced();
        Button::new("mkmacro-stop")
            .label("Stop")
            .track_focus(&self.stop_focus)
            .tab_stop(enabled)
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if let Some(id) = active
                    && view.live(&mount, window)
                    && !view.busy()
                    && view.active_run(cx) == Some(id)
                {
                    view.stop_run(id, cx);
                }
            }))
    }

    pub(super) fn pause_button(
        &self,
        active: Option<u64>,
        active_state: Option<RuntimeState>,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        Button::new("mkmacro-pause")
            .label("Pause")
            .tab_stop(active.is_some() && active_state == Some(RuntimeState::Running))
            .disabled(active.is_none() || active_state != Some(RuntimeState::Running))
            .on_click(cx.listener(move |view, _, window, cx| {
                if let Some(id) = active
                    && view.live(&mount, window)
                    && view.active_run(cx) == Some(id)
                    && view.active_run_state(cx) == Some(RuntimeState::Running)
                {
                    view.pause_run(id, cx);
                }
            }))
    }

    pub(super) fn resume_button(
        &self,
        active: Option<u64>,
        active_state: Option<RuntimeState>,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        Button::new("mkmacro-resume")
            .label("Resume")
            .tab_stop(active.is_some() && active_state == Some(RuntimeState::Paused))
            .disabled(active.is_none() || active_state != Some(RuntimeState::Paused))
            .on_click(cx.listener(move |view, _, window, cx| {
                if let Some(id) = active
                    && view.live(&mount, window)
                    && view.active_run(cx) == Some(id)
                    && view.active_run_state(cx) == Some(RuntimeState::Paused)
                {
                    view.resume_run(id, cx);
                }
            }))
    }

    pub(super) fn stop_run(&mut self, id: u64, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            root.mkmacro_playback.stop(id);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn pause_run(&mut self, id: u64, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.mkmacro_playback.pause(id) {
                cx.notify();
            }
        });
        cx.notify();
    }

    pub(super) fn resume_run(&mut self, id: u64, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.mkmacro_playback.resume(id) {
                cx.notify();
            }
        });
        cx.notify();
    }

    pub(super) fn start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run_mode(false, MkInvocationSubset::Whole, window, cx);
    }

    pub(super) fn start_debug_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run_mode(true, MkInvocationSubset::Whole, window, cx);
    }

    pub(super) fn start_debug_run_subset(&mut self, subset: MkInvocationSubset, window: &mut Window, cx: &mut Context<Self>) {
        if subset == MkInvocationSubset::Whole {
            self.start_debug_run(window, cx);
        } else {
            self.begin_debug_subset_preflight(subset, None, window, cx);
        }
    }

    pub(super) fn debug_menu_button(
        &self,
        trigger_disabled: bool,
        debug_supported: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = DebugRunMenuReceipt {
            owner: cx.weak_entity(),
            mount: self.mount.clone(),
            host: self.host,
            field_host: self.field_host,
            selected: self.selected,
            selected_steps: self.step_selection.ids.clone(),
            revision: self.draft.revision().clone(),
            selection: self.step_selection_epoch.clone(),
            eligible_when_rendered: self.authoring_unblocked(cx)
                && self.recording_review_block_reason().is_none()
                && self.baseline.is_some()
                && self.rows_valid(cx)
                && self.selected().is_some_and(|item| item.enabled)
                && self.active_run(cx).is_none(),
            whole_debug_supported: debug_supported,
            menu_epoch: self.debug_menu_epoch.clone(),
        };
        let menu_epoch = self.debug_menu_epoch.clone();
        let from_subset = toolbar_from_subset(&receipt.selected_steps);
        let selected_subset = selected_step_subset(self.selected(), &receipt.selected_steps);
        let disabled = trigger_disabled
            || self.busy()
            || self.fenced()
            || self.authoring_confirmation.is_some()
            || self.folder_operation.is_some();
        Button::new("mkmacro-debug")
            .label("Debug")
            .tab_stop(true)
            .disabled(disabled)
            .dropdown_menu(move |mut menu, window, app| {
                let opening = menu_epoch.get().wrapping_add(1);
                menu_epoch.set(opening);
                let menu_focus = menu.focus_handle(app);
                let whole_subset = MkInvocationSubset::Whole;
                let debug_run_enabled = receipt
                    .owner
                    .upgrade()
                    .is_some_and(|owner| owner.update(app, |view, cx| {
                        receipt.current(view, window, cx, None, &whole_subset)
                    }));
                let debug_receipt = receipt.clone();
                let debug_menu_focus = menu_focus.clone();
                menu = menu.item(PopupMenuItem::new("Debug Run")
                    .disabled(!debug_run_enabled)
                    .on_click(move |_, window, app| {
                        let command = DebugRunMenuCommand {
                            receipt: debug_receipt.clone(),
                            menu_focus: debug_menu_focus.clone(),
                            opening,
                            subset: MkInvocationSubset::Whole,
                        };
                        window.defer(app, move |window, app| command.deliver(2, window, app));
                    }));
                menu = menu.separator();
                let from_subset = from_subset.clone();
                let from_enabled = from_subset.as_ref().is_some_and(|subset| receipt
                    .owner
                    .upgrade()
                    .is_some_and(|owner| owner.update(app, |view, cx| {
                        receipt.current(view, window, cx, None, subset)
                    })));
                let from_receipt = receipt.clone();
                let from_focus = menu_focus.clone();
                menu = menu.item(PopupMenuItem::new("Debug From Here")
                    .disabled(!from_enabled)
                    .on_click(move |_, window, app| {
                        if let Some(subset) = from_subset.clone() {
                            let command = DebugRunMenuCommand {
                                receipt: from_receipt.clone(),
                                menu_focus: from_focus.clone(),
                                opening,
                                subset,
                            };
                            window.defer(app, move |window, app| command.deliver(2, window, app));
                        }
                    }));
                let selected_subset = selected_subset.clone();
                let selected_enabled = selected_subset.as_ref().is_some_and(|subset| receipt
                    .owner
                    .upgrade()
                    .is_some_and(|owner| owner.update(app, |view, cx| {
                        receipt.current(view, window, cx, None, subset)
                    })));
                let selected_receipt = receipt.clone();
                let selected_focus = menu_focus.clone();
                menu.item(PopupMenuItem::new("Debug Selected")
                    .disabled(!selected_enabled)
                    .on_click(move |_, window, app| {
                        if let Some(subset) = selected_subset.clone() {
                            let command = DebugRunMenuCommand {
                                receipt: selected_receipt.clone(),
                                menu_focus: selected_focus.clone(),
                                opening,
                                subset,
                            };
                            window.defer(app, move |window, app| command.deliver(2, window, app));
                        }
                    }))
            })
            .into_any_element()
    }

    pub(super) fn normal_subsets(&self, cx: &App) -> NormalSubsets {
        let Some(id) = self.selected else { return NormalSubsets::default() };
        if self.step_selection.ids.is_empty() || self.baseline.is_none() || !self.authoring_unblocked(cx)
            || !self.rows_valid(cx) || self.preserves_numeric_text(cx) || self.active_run(cx).is_some()
            || self.recording_review_block_reason().is_some()
        { return NormalSubsets::default(); }
        NormalSubsets::checked(&self.draft, id, &self.step_selection.ids, self.dirty(cx))
    }

    pub(super) fn normal_subset_button(&self, from: bool, subset: Option<MkInvocationSubset>, cx: &mut Context<Self>) -> Button {
        let (id, label) = if from { ("mkmacro-run-from", "Run From Here") } else { ("mkmacro-run-selected", "Run Selected") };
        let subset = subset.filter(|_| !from || self.step_selection.ids.len() == 1);
        let revision = self.draft.revision().clone();
        let selection = self.step_selection_epoch.clone();
        let ids = self.step_selection.ids.clone();
        self.button(id, label, subset.is_none(), cx, move |view, window, cx| {
            if let Some(subset) = &subset
                && Arc::ptr_eq(&revision, view.draft.revision())
                && Arc::ptr_eq(&selection, &view.step_selection_epoch)
                && ids == view.step_selection.ids
            {
                view.start_normal_subset(subset.clone(), window, cx);
            }
        })
    }

    pub(super) fn start_normal_subset(&mut self, subset: MkInvocationSubset, window: &mut Window, cx: &mut Context<Self>) {
        if subset != MkInvocationSubset::Whole {
            self.start_run_mode(false, subset, window, cx);
        }
    }

    fn start_run_mode(&mut self, debug: bool, subset: MkInvocationSubset, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run_mode_with_arguments(debug, subset, None, window, cx);
    }

    pub(super) fn start_run_mode_with_arguments(&mut self, debug: bool, subset: MkInvocationSubset,
        arguments: Option<multi_launcher::mkmacro::MkInvocationValues>, window: &mut Window, cx: &mut Context<Self>) {
        let normal_subset = !debug && subset != MkInvocationSubset::Whole;
        let whole = subset == MkInvocationSubset::Whole;
        let debug_run = debug;
        tracing::debug!(target: "mkmacro_timing", debug_run, whole, "playback requested");
        if whole && (!self.live(&self.mount, window)
            || self.host != window.window_handle() || self.field_host != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
            || cx.has_active_drag())
        { return; }
        if normal_subset && (arguments.is_some() || !self.live(&self.mount, window)
            || self.host != window.window_handle() || self.field_host != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
            || cx.has_active_drag() || !self.normal_subsets(cx).contains(&subset))
        { return; }
        if !self.authoring_unblocked(cx)
            || !self.rows_valid(cx)
            || self.selected().is_none_or(|item| !item.enabled)
        {
            return;
        }
        if let Some(reason) = self.recording_review_block_reason() {
            self.status = Some(reason);
            cx.notify();
            return;
        }
        let (Some(id), Some(store), Some(root)) =
            (self.selected, self.store.clone(), self.root.upgrade())
        else {
            return;
        };
        if root.read(cx).mkmacro_playback.active_id().is_some() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let issuing_selection = normal_subset.then(|| (
            self.step_selection.ids.clone(), self.step_selection.anchor, self.step_selection.primary,
            self.step_selection_epoch.clone(), self.host, self.field_host,
        ));
        if !self.settle_playback_values(window, cx) {
            return;
        }
        self.sync_description_draft(cx);
        if let Some((ids, anchor, primary, epoch, host, field_host)) = &issuing_selection {
            if self.selected != Some(id) || self.step_selection.ids != *ids
                || self.step_selection.anchor != *anchor || self.step_selection.primary != *primary
                || !Arc::ptr_eq(&self.step_selection_epoch, epoch)
                || self.host != *host || self.field_host != *field_host
                || !self.live(&self.mount, window) || !window.is_window_active()
                || window.has_active_prompt() || window.has_active_dialog(cx) || cx.has_active_drag()
            { return; }
        }
        if normal_subset && !self.normal_subsets(cx).contains(&subset) { return; }
        let normal_source = if normal_subset {
            let Some(baseline) = &self.baseline else { return };
            Some(NormalRunSource {
                host: self.host,
                field_host: self.field_host,
                store: store.clone(),
                document: baseline.document().clone(),
                selected: self.step_selection.ids.clone(),
                anchor: self.step_selection.anchor,
                primary: self.step_selection.primary,
                revision: self.draft.revision().clone(),
                selection: self.step_selection_epoch.clone(),
            })
        } else { None };
        let selection_positions = if normal_subset {
            let Some(item) = self.selected() else { return };
            let Some(positions) = NormalSelectionPositions::capture(item, &self.step_selection.ids,
                self.step_selection.anchor, self.step_selection.primary) else { return };
            Some(positions)
        } else { None };
        let subset_positions = match capture_step_subset_positions(&self.draft, id, &subset) {
            Ok(positions) => positions,
            Err(reason) => { self.status = Some(reason); cx.notify(); return; }
        };
        let dirty = self.dirty(cx);
        if normal_subset && dirty && !NormalSubsets::dirty_local(&self.draft, id) { return; }
        let profile = match editor_run_profile(&self.draft, id, debug, &subset, dirty) {
            Ok(profile) => profile,
            Err(error) => { self.status = Some(error.to_string()); cx.notify(); return; }
        };
        let kind = profile.kind();
        if normal_subset && kind != ExplicitRunKind::NoInput { return; }
        let Some(selected) = self.selected().filter(|item| item.id == id) else {
            self.status = Some("The selected macro changed before Run.".into());
            cx.notify();
            return;
        };
        let parameters = &selected.signature.parameters;
        let outputs = &selected.signature.outputs;
        let prepared_values = match multi_launcher::mkmacro::prepare_parameters(
            parameters, outputs, &arguments.clone().unwrap_or_default(),
        ) {
            Ok(values) => values,
            Err(error) => { self.status = Some(error.to_string()); cx.notify(); return; }
        };
        if !prepared_values.missing.is_empty() {
            self.open_invocation_parameters(debug, subset, window, cx);
            return;
        }
        let arguments = prepared_values.values;
        let whole_source = whole.then(|| WholeRunSource {
            host: self.host,
            field_host: self.field_host,
            draft: RunDraftReceipt { selected: id, revision: self.draft.revision().clone(), store: store.clone() },
        });
        let keyboard = if kind == ExplicitRunKind::Keyboard {
            if !self.live(&self.mount, window) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
            self.run_focus.focus(window, cx);
            let receipt = match KeyboardRun::capture(
                root.read(cx), &self.mount, self.native, &self.run_focus, window,
            ) {
                Ok(receipt) => receipt,
                Err(error) => {
                    self.status = Some(error.to_string());
                    cx.notify();
                    return;
                }
            };
            if !receipt.host_current(self, window) {
                self.status = Some(if matches!(profile, EditorRunProfile::EditorPointer) {
                    "The pointer target changed. Open the launcher from the intended external field and run again.".into()
                } else { "The macro keyboard target changed before Run.".into() });
                cx.notify();
                return;
            }
            Some(receipt)
        } else { None };
        let Some(baseline) = self.baseline.take() else {
            return;
        };
        let draft = self.draft.clone();
        let lifetime = root.read(cx).mkmacro_playback.lifetime.clone();
        let root = root.downgrade();
        let mount = self.mount.clone();
        let operation = Arc::new(());
        self.refresh_epoch = Arc::new(());
        self.status = None;
        self.pending = Some(operation.clone());
        let worker_keyboard = keyboard.clone();
        let worker_subset = subset.clone();
        let worker_positions = subset_positions.clone();
        let worker_mount = mount.clone();
        cx.spawn(async move |view, cx| {
            let mut normal_source = normal_source;
            let mut subset = subset;
            let (baseline, saved, prepared) = cx.background_executor().spawn(async move {
                let mut baseline = baseline;
                let mut saved = false;
                let result = (|| -> anyhow::Result<PreparedExplicitRun> {
                    if normal_subset {
                        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)?,
                            "The saved macro document changed before Run. Review it and try again.");
                        if dirty {
                            anyhow::ensure!(NormalSubsets::dirty_local(&draft, id),
                                "Only flat local variable and delay actions can be saved for a partial Run.");
                        }
                    }
                    if matches!(profile, EditorRunProfile::EditorPointer | EditorRunProfile::EditorHotkey) {
                        anyhow::ensure!(!debug && worker_subset == MkInvocationSubset::Whole,
                            "These input actions require a whole-macro Run from the editor.");
                    }
                    if dirty {
                        let checked_kind = match profile {
                            EditorRunProfile::Visual => PreparedExplicitRun::validate_visual_draft(&draft, id, &worker_subset)?,
                            EditorRunProfile::EditorEffects => PreparedExplicitRun::validate_editor_effects_draft(&draft, id)?,
                            EditorRunProfile::EditorClipboard => PreparedExplicitRun::validate_editor_clipboard_draft(&draft, id)?,
                            EditorRunProfile::EditorScreenshot => PreparedExplicitRun::validate_editor_screenshot_draft(&draft, id)?,
                            EditorRunProfile::EditorPointer => PreparedExplicitRun::validate_editor_pointer_draft(&draft, id)?,
                            EditorRunProfile::EditorHotkey => PreparedExplicitRun::validate_editor_hotkey_draft(&draft, id)?,
                            EditorRunProfile::EditorPrompt(_) => PreparedExplicitRun::validate_editor_prompt_draft(&draft, id)?,
                            EditorRunProfile::EditorPromptDebug(_) => PreparedExplicitRun::validate_editor_prompt_debug_draft(&draft, id, &worker_subset)?,
                            EditorRunProfile::Existing(_) if debug => PreparedExplicitRun::classify_debug_subset_draft(&draft, id, &worker_subset)?,
                            EditorRunProfile::Existing(_) => PreparedExplicitRun::check_draft(&draft, id)?,
                        };
                        anyhow::ensure!(checked_kind == kind,
                            "The macro action profile changed before Run.");
                    } else {
                        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)?, "The saved macro document changed before Run. Review it and try again.");
                    }
                    let prepared_screenshot_files = if matches!(profile, EditorRunProfile::EditorScreenshot) {
                        anyhow::ensure!(worker_subset == MkInvocationSubset::Whole,
                            "Screenshot file actions require a whole-macro editor run.");
                        let source = if dirty { &draft } else { baseline.document().as_ref() };
                        Some(screenshot_files::prepare(source, id)?)
                    } else { None };
                    if dirty {
                        if normal_subset {
                            anyhow::ensure!(store.authoring_baseline_is_current(&baseline)? && worker_mount.is_current(),
                                "The macro editor or saved document changed before Save.");
                        }
                        anyhow::ensure!(worker_keyboard.as_ref().is_none_or(|keyboard| keyboard.current()
                            && current_foreground_identity() == Some(keyboard.native.identity)),
                            "The macro input target changed before Save.");
                        baseline = store.save_authoring(&baseline, draft)?;
                        saved = true;
                    }
                    if normal_subset {
                        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)?,
                            "{}", run_source_changed_message(saved));
                        if dirty {
                            anyhow::ensure!(NormalSubsets::dirty_local(baseline.document(), id),
                                "The saved macro no longer has an eligible local action profile.");
                        }
                    }
                    let canonical_subset = remap_step_subset_positions(
                        baseline.document(), id, &worker_positions,
                    ).map_err(anyhow::Error::msg)?;
                    let prepared = match profile {
                        EditorRunProfile::EditorPrompt(_) => {
                            anyhow::ensure!(!debug && canonical_subset == MkInvocationSubset::Whole,
                                "Interactive prompts require a whole-macro Run from the editor.");
                            PreparedExplicitRun::from_editor_prompt_saved(&baseline, id, arguments)
                        }
                        EditorRunProfile::EditorPromptDebug(_) => {
                            anyhow::ensure!(debug, "Prompt Debug requires a Debug invocation.");
                            PreparedExplicitRun::from_editor_prompt_debug_saved(
                                &baseline, id, &canonical_subset, arguments,
                            )
                        }
                        EditorRunProfile::Existing(_) => PreparedExplicitRun::compile_with_arguments(
                            &baseline, id, debug, &canonical_subset, arguments,
                        ),
                        EditorRunProfile::Visual => PreparedExplicitRun::compile_visual_with_arguments(
                            &baseline, id, debug, &canonical_subset, arguments,
                        ),
                        EditorRunProfile::EditorClipboard => {
                            anyhow::ensure!(canonical_subset == MkInvocationSubset::Whole,
                                "Clipboard actions require a whole-macro editor run.");
                            PreparedExplicitRun::compile_editor_clipboard_with_backend(
                                &baseline, id, debug, arguments,
                                multi_launcher::mkmacro::production_text_clipboard_backend(),
                            )
                        }
                        EditorRunProfile::EditorScreenshot => {
                            anyhow::ensure!(canonical_subset == MkInvocationSubset::Whole,
                                "Screenshot file actions require a whole-macro editor run.");
                            let files = prepared_screenshot_files.ok_or_else(|| anyhow::anyhow!(
                                "The screenshot file destination could not be prepared."
                            ))?;
                            PreparedExplicitRun::compile_editor_screenshot_with_backend(
                                &baseline, id, debug, arguments, files,
                            )
                        }
                        EditorRunProfile::EditorHotkey => {
                            anyhow::ensure!(!debug && canonical_subset == MkInvocationSubset::Whole,
                                "Hotkey actions require a whole-macro Run from the editor.");
                            PreparedExplicitRun::from_editor_hotkey_saved(&baseline, id)
                        }
                        EditorRunProfile::EditorPointer => {
                            anyhow::ensure!(!debug && canonical_subset == MkInvocationSubset::Whole,
                                "Pointer actions require a whole-macro Run from the editor.");
                            PreparedExplicitRun::from_editor_pointer_saved(&baseline, id)
                        }
                        EditorRunProfile::EditorEffects => {
                            anyhow::ensure!(canonical_subset == MkInvocationSubset::Whole,
                                "Effectful actions require a whole-macro editor run.");
                            #[cfg(windows)]
                            let prepared = PreparedExplicitRun::compile_editor_effects_with_windows(
                                &baseline, id, debug, arguments,
                                Arc::new(visual_windows::EditorWindows::new(Arc::new(
                                    multi_launcher::mkmacro::EditorWindowBackend,
                                ))),
                            );
                            #[cfg(not(windows))]
                            let prepared = PreparedExplicitRun::compile_editor_effects_with_arguments(
                                &baseline, id, debug, arguments,
                            );
                            prepared
                        }
                    }?;
                    anyhow::ensure!(prepared.kind() == kind, "The saved macro action profile changed before Run.");
                    runtime_for_store(&lifetime, store.clone());
                    Ok(prepared)
                })();
                (baseline, saved, result)
            }).await;
            let prepared_document = baseline.document().clone();
            let ready = view.update(cx, |view, cx| {
                if !view.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &operation)) { return None; }
                view.pending = None;
                let draft_current = whole_source.as_ref().is_none_or(|source| source.draft.current(view));
                let same_store = whole_source.as_ref().is_none_or(|source| {
                    view.store.as_ref().is_some_and(|store| Arc::ptr_eq(store, &source.draft.store))
                }) && normal_source.as_ref().is_none_or(|source| {
                    view.store.as_ref().is_some_and(|store| Arc::ptr_eq(store, &source.store))
                });
                if saved && same_store {
                    // Publish the canonical saved draft only if the issuing draft
                    // is still present. Preserve any newer edits on a stale request.
                    if let Some(source) = normal_source.as_mut() {
                        if source.matches_draft(view, id) {
                            let canonical = baseline.document();
                            let remapped = canonical.macros.iter().find(|item| item.id == id)
                                .and_then(|item| selection_positions.as_ref()?.remap(item))
                                .zip(remap_step_subset_positions(canonical, id, &subset_positions).ok());
                            if let Some(((selected, anchor, primary), remapped_subset)) = remapped {
                                view.draft.replace_preserving_step_instances(canonical.as_ref().clone());
                                view.step_selection.ids = selected.clone();
                                view.step_selection.anchor = anchor;
                                view.step_selection.primary = primary;
                                view.step_selection_epoch = Arc::new(());
                                source.selected = selected;
                                source.anchor = anchor;
                                source.primary = primary;
                                source.selection = view.step_selection_epoch.clone();
                                source.revision = view.draft.revision().clone();
                                source.document = canonical.clone();
                                subset = remapped_subset;
                            }
                        }
                    } else if whole_source.as_ref().is_none_or(|source| source.draft.same_draft(view.draft.revision(), view.store.as_ref())) {
                        view.draft.replace(baseline.document().as_ref().clone());
                    }
                    view.observed = Some(baseline.document().clone());
                }
                if same_store { view.baseline = Some(baseline); }
                let review_block_reason = view.recording_review_block_reason();
                let current = view.open && view.mount.matches(&mount) && mount.is_current()
                    && view.authoring_unblocked(cx) && view.selected == Some(id)
                    && view.selected().is_some_and(|item| item.enabled)
                    && review_block_reason.is_none() && draft_current;
                let review_blocked = review_block_reason.is_some();
                if let Some(reason) = review_block_reason {
                    view.status = Some(reason);
                }
                let result = match prepared {
                    Ok(prepared) if current => Some((prepared, view.draft.revision().clone())),
                    Ok(_) => {
                        if whole_source.is_some() && !review_blocked {
                            view.status = Some(run_source_changed_message(saved).into());
                        }
                        None
                    }
                    Err(error) => { view.status = Some(error.to_string()); None }
                };
                cx.notify();
                result
            }).ok().flatten();
            if let Some((ready, restored_revision)) = ready {
                if let Some(source) = &whole_source {
                    // A dirty run may have replaced the draft with its saved
                    // baseline. Validate that exact resulting revision at the
                    // issuing host before the runtime can accept the invocation.
                    let current = source.host.update(cx, |_, window, app| {
                        if !window.is_window_active() || window.has_active_dialog(app)
                            || window.has_active_prompt() || app.has_active_drag()
                        { return false; }
                        let Some(manager) = view.upgrade() else { return false; };
                        let manager = manager.read(app);
                        manager.live(&mount, window)
                            && manager.host == source.host && window.window_handle() == source.host
                            && manager.field_host == source.field_host
                            && manager.selected == Some(source.draft.selected)
                            && manager.selected().is_some_and(|item| item.enabled)
                            && Arc::ptr_eq(manager.draft.revision(), &restored_revision)
                            && manager.store.as_ref().is_some_and(|store| Arc::ptr_eq(store, &source.draft.store))
                            && manager.baseline.as_ref().is_some_and(|baseline| Arc::ptr_eq(baseline.document(), &prepared_document))
                            && manager.authoring_unblocked(app) && manager.rows_valid(app) && !manager.dirty(app)
                            && manager.recording_review_block_reason().is_none()
                    }).unwrap_or(false);
                    if !current {
                        let _ = view.update(cx, |view, cx| {
                            view.status = Some(run_source_changed_message(saved).into());
                            cx.notify();
                        });
                        return;
                    }
                }
                if let Some(source) = &normal_source {
                    // The worker checked the saved document. Recheck the issuing
                    // window and selection after restoring that baseline, before
                    // handing the prepared invocation to the root runtime.
                    let current = source.host.update(cx, |_, window, app| {
                        if window.has_active_dialog(app) || window.has_active_prompt() || app.has_active_drag() {
                            return false;
                        }
                        let Some(manager) = view.upgrade() else { return false };
                        let manager = manager.read(app);
                        manager.live(&mount, window)
                            && manager.host == source.host && window.window_handle() == source.host
                            && manager.field_host == source.field_host
                            && window.is_window_active()
                            && manager.selected == Some(id)
                            && source.matches_draft(manager, id)
                            && manager.baseline.as_ref().is_some_and(|baseline| Arc::ptr_eq(baseline.document(), &source.document))
                            && !manager.dirty(app) && manager.normal_subsets(app).contains(&subset)
                    }).unwrap_or(false);
                    if !current {
                        let _ = view.update(cx, |view, cx| {
                            view.status = Some(run_source_changed_message(saved).into());
                            cx.notify();
                        });
                        return;
                    }
                }
                if let Some(keyboard) = &keyboard {
                    let can_hand_back = keyboard.host.update(cx, |_, window, app| {
                        view.upgrade().is_some_and(|view| keyboard.host_current(view.read(app), window)
                            && !window.has_active_dialog(app))
                    }).unwrap_or(false);
                    if !can_hand_back || !keyboard.hand_back() {
                        let _ = view.update(cx, |view, cx| {
                            view.status = Some(if matches!(profile, EditorRunProfile::EditorPointer) {
                                "The pointer target changed. Open the launcher from the intended external field and run again.".into()
                            } else { "The original macro keyboard target changed.".into() });
                            cx.notify();
                        });
                        return;
                    }
                }
                let admitted = root.update(cx, |root, cx| {
                    let manager = view.upgrade();
                    let entity_current = manager.as_ref().is_some_and(|manager| root.mkmacro.as_ref().is_some_and(|current| current.entity_id() == manager.entity_id()));
                    anyhow::ensure!(entity_current && mount.is_current() && !root.restart_admission.is_fenced(), "The macro editor changed before Run.");
                    let manager = manager.ok_or_else(|| anyhow::anyhow!("The macro editor is unavailable."))?;
                    if let Some(reason) = manager.read(cx).recording_review_block_reason() {
                        anyhow::bail!(reason);
                    }
                    let launcher = ready.kind() == ExplicitRunKind::LauncherQuery;
                    let run = root.mkmacro_playback.start(ready, keyboard)?;
                    root.mkmacro_playback.launcher_mount = launcher.then(|| mount.clone());
                    if !debug
                        && let Some(manager) = view.upgrade()
                    {
                        let _ = manager.update(cx, |manager, cx| {
                            manager.runtime_inspector_open = false;
                            cx.notify();
                        });
                    }
                    root.poll_mkmacro_run(run, cx);
                    Ok::<_, anyhow::Error>(())
                });
                if let Ok(Err(error)) = admitted {
                    let _ = view.update(cx, |view, cx| { view.status = Some(error.to_string()); cx.notify(); });
                } else { let _ = view.update(cx, |_, cx| cx.notify()); }
            }
            drop(permit);
        }).detach();
        cx.notify();
    }
}

impl RootWindow {
    pub(super) fn poll_mkmacro_run(&mut self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |root, cx| {
            let mut observed_revision = None;
            let mut pending_breakpoint = None;
            let mut last_opened_breakpoint = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let alive = root
                    .update(cx, |root, cx| {
                        let current = root.mkmacro_playback.active_id() == Some(id);
                        let prior = root.mkmacro_playback.status.clone();
                        let alive = root.mkmacro_playback.poll(id);
                        let snapshot = root
                            .mkmacro_playback
                            .snapshot()
                            .filter(|snapshot| snapshot.run_id == id);
                        let snapshot_changed = snapshot.as_ref().is_some_and(|snapshot| {
                            let changed = observed_revision != Some(snapshot.revision);
                            observed_revision = Some(snapshot.revision);
                            changed
                        });
                        let breakpoint = snapshot.as_ref().and_then(|snapshot| {
                            (snapshot.run_mode == multi_launcher::mkmacro::RuntimeRunMode::Debug)
                                .then(|| snapshot.breakpoint_occurrence())
                                .flatten()
                        });
                        pending_breakpoint = match breakpoint {
                            Some(occurrence) if Some(occurrence) != last_opened_breakpoint => {
                                Some(occurrence)
                            }
                            _ => None,
                        };
                        let view_changed = current
                            && (!alive
                                || root.mkmacro_playback.status != prior
                                || snapshot_changed);
                        if let Some(view) = &root.mkmacro
                        {
                            let manager = view.clone();
                            let host = manager.read(cx).host;
                            let opened = if let (Some(occurrence), Some(snapshot)) =
                                (pending_breakpoint, snapshot.as_ref())
                                && snapshot.run_id == occurrence.run_id
                                && snapshot.breakpoint_occurrence() == Some(occurrence)
                            {
                                update_kit_window_content(host, &manager, cx, |view, window, cx| {
                                    if view.open
                                        && view.live(&view.mount, window)
                                        && view.host == host
                                        && view.field_host == window.window_handle().window_id()
                                        && snapshot.run_id == occurrence.run_id
                                        && snapshot.breakpoint_occurrence() == Some(occurrence)
                                    {
                                        view.runtime_inspector_open = true;
                                        cx.notify();
                                        true
                                    } else {
                                        false
                                    }
                                })
                                .unwrap_or(false)
                            } else {
                                false
                            };
                            if opened {
                                last_opened_breakpoint = pending_breakpoint.take();
                            } else if view_changed {
                                let _ = manager.update(cx, |_, cx| cx.notify());
                            }
                        }
                        if view_changed {
                            cx.notify();
                        }
                        alive
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod marker_preflight_tests {
    use super::*;
    use multi_launcher::mkmacro::{MkCondition, MkStep};

    #[::core::prelude::v1::test]
    fn mkmacro_step_status_uses_exact_run_and_macro_outcomes() {
        use multi_launcher::mkmacro::{
            DiagnosticKind, ExecutionDiagnostic, MacroDiagnosticKey, MacroStepKey, StepOutcome, StepState,
        };

        let key = MacroStepKey::new(7, 19);
        let mut snapshot = RuntimeSnapshot {
            run_id: 42,
            macro_steps: Arc::new([(key, StepState::Failed), (MacroStepKey::new(8, 19), StepState::Success)].into()),
            macro_step_outcomes: Arc::new([(
                MacroStepKey::new(8, 19),
                StepOutcome { last_image_found: Some(false), last_ocr_found: None },
            )].into()),
            macro_failures: Arc::new([(
                MacroDiagnosticKey { run_id: 42, step: key },
                ExecutionDiagnostic::new(DiagnosticKind::InputRejected, "Input blocked").context("sent", "0"),
            )].into()),
            ..Default::default()
        };
        let failed = step_status_presentation(&snapshot, 7, 19).unwrap();
        assert_eq!(failed.tone, StepStatusTone::Failed);
        assert!(failed.tooltip.contains("sent: 0"));
        assert!(failed.tooltip.contains("UIPI"));
        let success = step_status_presentation(&snapshot, 8, 19).unwrap();
        assert_eq!(success.tone, StepStatusTone::Success);
        assert_eq!(success.tooltip, "Success — image not found; continued.");
        assert!(step_status_presentation(&snapshot, 7, 20).is_none());

        let failure = Arc::make_mut(&mut snapshot.macro_failures)
            .get_mut(&MacroDiagnosticKey { run_id: 42, step: key }).unwrap();
        failure.context.insert("sent".into(), "1".into());
        assert!(!step_status_presentation(&snapshot, 7, 19).unwrap().tooltip.contains("UIPI"));
        snapshot.run_id = 43;
        assert_eq!(step_status_presentation(&snapshot, 7, 19).unwrap().tooltip, "Failed");
    }

    #[::core::prelude::v1::test]
    fn mkmacro_step_status_keeps_breakpoint_and_stop_distinct_and_ignores_variables() {
        use multi_launcher::mkmacro::{
            DiagnosticKind, ExecutionDiagnostic, ExecutionFrameContext, ExecutionFrameSnapshot,
            MacroDiagnosticKey, MacroStepKey, MkValue, RuntimePauseReason, StepState,
        };

        let frame = ExecutionFrameContext::root(7);
        let key = MacroStepKey::new(7, 19);
        let mut snapshot = RuntimeSnapshot {
            state: RuntimeState::Paused,
            run_id: 42,
            call_stack: Arc::new(vec![ExecutionFrameSnapshot {
                context: frame, macro_name: "Demo".into(), active_step_id: Some(19),
            }]),
            pause_reason: Some(RuntimePauseReason::Breakpoint { step_id: 19, frame }),
            macro_steps: Arc::new([(key, StepState::Pending)].into()),
            debug_values_redacted: true,
            debug_variables: Arc::new([("clipboard".into(), MkValue::String("private sentinel".into()))].into()),
            ..Default::default()
        };
        let paused = step_status_presentation(&snapshot, 7, 19).unwrap();
        assert_eq!(paused.tone, StepStatusTone::Breakpoint);
        assert!(paused.tooltip.contains("This step has not executed yet"));
        assert!(!paused.tooltip.contains("private sentinel"));
        snapshot.state = RuntimeState::Stopped;
        assert_eq!(step_status_presentation(&snapshot, 7, 19).unwrap().tone, StepStatusTone::Pending);
        Arc::make_mut(&mut snapshot.macro_steps).insert(key, StepState::Running);
        let interrupted = step_status_presentation(&snapshot, 7, 19).unwrap();
        assert_eq!(interrupted.tone, StepStatusTone::Stopped);
        assert_eq!(interrupted.label, "Stopped");
        assert!(!interrupted.tooltip.contains("private sentinel"));
        snapshot.state = RuntimeState::Running;
        assert_eq!(step_status_presentation(&snapshot, 7, 19).unwrap().tone, StepStatusTone::Running);
        snapshot.state = RuntimeState::Stopped;
        Arc::make_mut(&mut snapshot.macro_steps).insert(key, StepState::Failed);
        Arc::make_mut(&mut snapshot.macro_failures).insert(
            MacroDiagnosticKey { run_id: 42, step: key },
            ExecutionDiagnostic::new(DiagnosticKind::Cancelled, "Macro execution was cancelled")
                .context("step_id", "19"),
        );
        let stopped = step_status_presentation(&snapshot, 7, 19).unwrap();
        assert_eq!(stopped.tone, StepStatusTone::Stopped);
        assert_eq!(stopped.tooltip, "Macro execution was cancelled\nstep_id: 19");
        assert!(!stopped.tooltip.contains("private sentinel"));
        Arc::make_mut(&mut snapshot.macro_failures).insert(
            MacroDiagnosticKey { run_id: 42, step: key },
            ExecutionDiagnostic::new(DiagnosticKind::Timeout, "Timed out"),
        );
        assert_eq!(step_status_presentation(&snapshot, 7, 19).unwrap().tone, StepStatusTone::Failed);
    }

    #[::core::prelude::v1::test]
    fn whole_run_receipt_preserves_only_the_issuing_draft_and_store() {
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let (first, _) = MkMacroStore::open(first_dir.path()).unwrap();
        let (second, _) = MkMacroStore::open(second_dir.path()).unwrap();
        let first = Arc::new(first);
        let second = Arc::new(second);
        let revision = Arc::new(());
        let receipt = RunDraftReceipt { selected: 9, revision: revision.clone(), store: first.clone() };

        assert!(receipt.matches(Some(9), &revision, Some(&first)));
        assert!(!receipt.matches(Some(10), &revision, Some(&first)));
        assert!(!receipt.matches(None, &revision, Some(&first)));
        assert!(!receipt.matches(Some(9), &Arc::new(()), Some(&first)));
        assert!(!receipt.matches(Some(9), &revision, Some(&second)));
        assert!(!receipt.matches(Some(9), &revision, None));
        // A selection change does not prevent publishing an already-saved
        // canonical draft. A changed draft or store must never be overwritten.
        assert!(receipt.same_draft(&revision, Some(&first)));
        assert!(!receipt.same_draft(&Arc::new(()), Some(&first)));
        assert!(!receipt.same_draft(&revision, Some(&second)));
        assert!(run_source_changed_message(true).contains("saved"));
        assert!(!run_source_changed_message(false).contains("saved"));
    }

    #[::core::prelude::v1::test]
    fn radial_keyboard_run_requires_its_own_origin() {
        assert!(radial_keyboard_reveal(7, None).is_err());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_keyboard_handoff_stops_at_each_failed_boundary() {
        for failure in (0..5).map(Some).chain([None]) {
            let visited = std::cell::RefCell::new(Vec::new());
            let stage = |index| {
                visited.borrow_mut().push(index);
                failure != Some(index)
            };
            let handed_back = complete_keyboard_handoff(
                || stage(0), || stage(1), || stage(2), || stage(3), || stage(4),
            );
            assert_eq!(handed_back, failure.is_none());
            assert_eq!(*visited.borrow(), (0..=failure.unwrap_or(4)).collect::<Vec<_>>());
        }
    }

    fn step(id: u64, action: MkAction) -> MkStep {
        MkStep {
            id,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            metadata: Default::default(),
            on_error: Default::default(),
            action,
        }
    }

    #[::core::prelude::v1::test]
    fn prompt_debug_supports_exact_subsets_without_clipboard_access() {
        use multi_launcher::mkmacro::MkPromptInputPayload;
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = vec![
            step(7, MkAction::PromptInput(MkPromptInputPayload {
                variable: "answer".into(), copy_to_clipboard: false, ..Default::default()
            })),
            step(8, MkAction::UnsetVariable { name: "answer".into() }),
        ];
        for dirty in [false, true] {
            let profile = editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, dirty).unwrap();
            assert!(matches!(profile, EditorRunProfile::EditorPrompt(_)));
            assert_eq!(profile.kind(), ExplicitRunKind::Prompt);
            for subset in [MkInvocationSubset::Whole, MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7, 8])] {
                let profile = editor_run_profile(&document, id, true, &subset, dirty).unwrap();
                assert!(matches!(profile, EditorRunProfile::EditorPromptDebug(_)));
                assert_eq!(profile.kind(), ExplicitRunKind::Prompt);
                assert!(editor_debug_subset_supported(&document, id, &subset, dirty));
            }
            for subset in [MkInvocationSubset::From(8), MkInvocationSubset::Selected(vec![8])] {
                let profile = editor_run_profile(&document, id, true, &subset, dirty).unwrap();
                assert_eq!(profile.kind(), ExplicitRunKind::NoInput);
            }
            for subset in [MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7, 8])] {
                assert!(editor_run_profile(&document, id, false, &subset, dirty).is_err());
            }
        }
        let MkAction::PromptInput(prompt) = &mut document.macros[0].steps[0].action else { unreachable!() };
        prompt.copy_to_clipboard = true;
        assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
        for subset in [MkInvocationSubset::Whole, MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7])] {
            assert!(editor_run_profile(&document, id, true, &subset, false).is_err());
        }
        let MkAction::PromptInput(prompt) = &mut document.macros[0].steps[0].action else { unreachable!() };
        prompt.copy_to_clipboard = false;
        document.macros[0].steps[0].on_error = multi_launcher::mkmacro::MkErrorPolicy::Continue;
        assert!(editor_run_profile(&document, id, true, &MkInvocationSubset::Whole, false).is_err());
        document.macros[0].steps[0].on_error = Default::default();
        document.macros[0].steps[0].enabled = false;
        let profile = editor_run_profile(&document, id, true, &MkInvocationSubset::Whole, false).unwrap();
        assert_eq!(profile.kind(), ExplicitRunKind::NoInput);
        document.macros[0].steps.push(step(9, MkAction::KeyPress(multi_launcher::mkmacro::MkKey::Enter)));
        assert!(editor_run_profile(&document, id, true, &MkInvocationSubset::Whole, false).is_err());
    }

    #[::core::prelude::v1::test]
    fn clipboard_actions_require_whole_editor_runs() {
        use multi_launcher::mkmacro::{MkValue, MkValueSource, MkWriteClipboardTextPayload};
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        for action in [
            MkAction::ReadClipboardText { variable: "sample".into() },
            MkAction::WriteClipboardText(MkWriteClipboardTextPayload {
                source: MkValueSource::Literal(MkValue::String("sample".into())),
            }),
        ] {
            document.macros[0].steps = vec![step(7, action)];
            assert!(editor_debug_supported(&document, id));
            for debug in [false, true] {
                for dirty in [false, true] {
                    assert!(matches!(
                        editor_run_profile(&document, id, debug, &MkInvocationSubset::Whole, dirty),
                        Ok(EditorRunProfile::EditorClipboard)
                    ));
                    for subset in [MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7])] {
                        assert!(editor_run_profile(&document, id, debug, &subset, dirty).is_err());
                    }
                }
            }
        }
    }

    #[::core::prelude::v1::test]
    fn screenshot_files_require_whole_editor_runs_and_checked_file_authority() {
        use multi_launcher::mkmacro::{
            MkFileCollisionPolicy, MkScreenshotDestination, MkScreenshotFormat, MkScreenshotPayload,
            ScreenRect, SearchRegion,
        };
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let screenshot = |destination| MkAction::CaptureScreenshot(MkScreenshotPayload {
            region: SearchRegion::Rectangle { rect: ScreenRect::new(0, 0, 20, 20) },
            destination,
            path: Some(r"C:\Screenshots\capture.png".into()),
            format: MkScreenshotFormat::Png,
            collision: MkFileCollisionPolicy::Error,
            path_output: None,
        });
        document.macros[0].steps = vec![step(7, screenshot(MkScreenshotDestination::File))];
        assert!(editor_debug_supported(&document, id));
        for debug in [false, true] {
            for dirty in [false, true] {
                assert!(matches!(
                    editor_run_profile(&document, id, debug, &MkInvocationSubset::Whole, dirty),
                    Ok(EditorRunProfile::EditorScreenshot)
                ));
                for subset in [MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7])] {
                    assert!(editor_run_profile(&document, id, debug, &subset, dirty).is_err());
                }
            }
        }
        let subsets = NormalSubsets::checked(&document, id, &[7].into(), false);
        assert!(subsets.selected.is_none() && subsets.from.is_none());
        for action in [
            screenshot(MkScreenshotDestination::Clipboard),
            screenshot(MkScreenshotDestination::Both),
            MkAction::ReadClipboardText { variable: "sample".into() },
        ] {
            document.macros[0].steps.push(step(8, action));
            assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
            document.macros[0].steps.pop();
        }
        document.macros[0].steps[0].enabled = false;
        assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
    }

    #[::core::prelude::v1::test]
    fn pointer_actions_require_one_checked_whole_editor_run() {
        use multi_launcher::mkmacro::{
            MkClickWithinRegionPayload, MkCoordinateTarget, MkMouseButton, MkMouseMovePayload,
            MkMousePayload, MkPoint, ScreenRect,
        };
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let screen = || MkCoordinateTarget::Screen { point: MkPoint { x: 10, y: 20 } };
        for action in [
            MkAction::MouseMove(MkMouseMovePayload { target: screen(), duration_ms: 0 }),
            MkAction::MouseClick(MkMousePayload { target: screen(), button: MkMouseButton::Left, clicks: 1 }),
            MkAction::ClickWithinRegion(MkClickWithinRegionPayload {
                rect: ScreenRect::new(10, 20, 20, 20), button: MkMouseButton::Left,
                clicks: 1, edge_padding_px: 0,
            }),
        ] {
            document.macros[0].steps = vec![step(7, action)];
            for dirty in [false, true] {
                let profile = editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, dirty).unwrap();
                assert!(matches!(profile, EditorRunProfile::EditorPointer));
                assert_eq!(profile.kind(), ExplicitRunKind::Keyboard);
                assert!(editor_run_profile(&document, id, true, &MkInvocationSubset::Whole, dirty).is_err());
                for subset in [MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7])] {
                    assert!(editor_run_profile(&document, id, false, &subset, dirty).is_err());
                }
            }
            let subsets = NormalSubsets::checked(&document, id, &[7].into(), false);
            assert!(subsets.selected.is_none() && subsets.from.is_none());
            assert!(!editor_debug_supported(&document, id));
        }
        for action in [
            MkAction::MouseMove(MkMouseMovePayload { target: screen(), duration_ms: 1 }),
            MkAction::MouseMove(MkMouseMovePayload { target: MkCoordinateTarget::CurrentPosition, duration_ms: 0 }),
            MkAction::MouseClick(MkMousePayload { target: screen(), button: MkMouseButton::Right, clicks: 1 }),
            MkAction::MouseClick(MkMousePayload { target: screen(), button: MkMouseButton::Left, clicks: 2 }),
        ] {
            document.macros[0].steps = vec![step(7, action)];
            assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
        }
        document.macros[0].steps = vec![
            step(7, MkAction::MouseMove(MkMouseMovePayload { target: screen(), duration_ms: 0 })),
            step(8, MkAction::Delay(Default::default())),
        ];
        assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, true).is_err());
        document.macros[0].steps.pop();
        document.macros[0].steps[0].enabled = false;
        assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
    }

    #[::core::prelude::v1::test]
    fn checked_input_sequences_never_offer_partial_or_debug_playback() {
        use multi_launcher::mkmacro::{
            MkCoordinateTarget, MkKey, MkMouseButton, MkMouseDragPayload, MkMouseMovePayload,
            MkMouseScrollAxis, MkPoint,
        };
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let screen = |x| MkCoordinateTarget::Screen { point: MkPoint { x, y: 20 } };
        let movement = step(1, MkAction::MouseMove(MkMouseMovePayload { target: screen(10), duration_ms: 0 }));
        let down = step(2, MkAction::MouseDown(MkMouseButton::Left));
        let up = step(3, MkAction::MouseUp(MkMouseButton::Left));
        let wheel = step(4, MkAction::MouseScroll { axis: MkMouseScrollAxis::Vertical, i32_delta: -120 });
        let drag = step(5, MkAction::MouseDrag(MkMouseDragPayload {
            from: screen(10), to: screen(40), duration_ms: 0, button: MkMouseButton::Left,
        }));
        let tap = step(6, MkAction::Hotkey(vec![MkKey::Left]));
        for steps in [
            vec![movement.clone(), down.clone(), up.clone()],
            vec![movement.clone(), wheel.clone()],
            vec![drag],
            vec![tap],
        ] {
            let selected = steps.iter().map(|step| step.id).collect();
            document.macros[0].steps = steps;
            for dirty in [false, true] {
                let profile = editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, dirty).unwrap();
                assert_eq!(profile.kind(), ExplicitRunKind::Keyboard);
                assert!(!editor_debug_supported(&document, id));
                let subsets = NormalSubsets::checked(&document, id, &selected, dirty);
                assert!(subsets.selected.is_none() && subsets.from.is_none());
            }
        }
        for steps in [
            vec![down.clone(), up], vec![movement, down], vec![wheel],
            vec![step(7, MkAction::Hotkey(vec![MkKey::Control, MkKey::Left]))],
        ] {
            document.macros[0].steps = steps;
            assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn visual_clicks_use_the_checked_editor_handoff_only() {
        use multi_launcher::mkmacro::{
            MkImageNotFoundPolicy, MkImagePayload, MkImageRef, MkOcrClickPayload, MkWaitOptions,
            ScreenRect, SearchRegion,
        };
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let region = SearchRegion::Rectangle { rect: ScreenRect::new(90, 420, 128, 16) };
        let wait = MkWaitOptions { timeout_ms: 250, poll_interval_ms: 100 };
        let mut ocr = MkOcrClickPayload::default();
        ocr.search.region = region.clone();
        ocr.search.text = "sample".into();
        ocr.wait = wait.clone();
        let image = MkImagePayload {
            image: MkImageRef::from_filename("sample.png"),
            region, wait, tolerance: 0, alpha: Default::default(), return_point: Default::default(),
            not_found_policy: MkImageNotFoundPolicy::Fail, outputs: Default::default(),
        };
        for action in [MkAction::ImageClick(image), MkAction::OcrClickText(ocr)] {
            document.macros[0].steps = vec![step(7, action)];
            assert!(matches!(
                editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false),
                Ok(EditorRunProfile::EditorPointer)
            ));
            assert!(!editor_debug_supported(&document, id));
            let subsets = NormalSubsets::checked(&document, id, &[7].into(), false);
            assert!(subsets.selected.is_none() && subsets.from.is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn window_changes_require_whole_editor_runs_and_specific_targets() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let matcher = multi_launcher::mkmacro::MkWindowMatcher {
            process: Some("fixture.exe".into()),
            title: Some("Window fixture".into()),
            ..Default::default()
        };
        document.macros[0].steps = vec![step(7, MkAction::WindowClose(matcher))];
        for debug in [false, true] {
            for dirty in [false, true] {
                assert!(matches!(
                    editor_run_profile(&document, id, debug, &MkInvocationSubset::Whole, dirty),
                    Ok(EditorRunProfile::EditorEffects)
                ));
                for subset in [MkInvocationSubset::From(7), MkInvocationSubset::Selected(vec![7])] {
                    assert!(editor_run_profile(&document, id, debug, &subset, dirty).is_err());
                }
            }
        }
        document.macros[0].steps[0].action = MkAction::WindowClose(Default::default());
        assert!(editor_run_profile(&document, id, false, &MkInvocationSubset::Whole, false).is_err());
    }

    #[::core::prelude::v1::test]
    fn failed_run_admission_replaces_previous_completion() {
        let directory = tempfile::tempdir().unwrap();
        let mut document = MkMacroDocument::default();
        let id = add_macro(&mut document).unwrap();
        document.macros[0].steps.push(step(1, MkAction::Delay(Default::default())));
        std::fs::write(directory.path().join(multi_launcher::mkmacro::MKMACROS_FILE),
            serde_json::to_vec(&document).unwrap()).unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let prepared = PreparedExplicitRun::compile(&store.authoring_baseline().unwrap(), id).unwrap();
        let mut owner = Owner::new(Lifetime::default());
        owner.status = Some("Macro completed.".into());
        assert_eq!(owner.editor_status(false), Some("Macro completed."));
        assert_eq!(owner.editor_status(true), None);
        assert!(owner.start(prepared, None).is_err());
        assert_ne!(owner.status(), Some("Macro completed."));
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn frontend_backend_admits_only_bound_checked_query_consumer() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let store = Arc::new(store);
        let lifetime = Lifetime::default();
        assert!(!frontend_backends(&lifetime, store.clone()).launcher.supports_checked_queries());
        let (wake, _receiver) = std::sync::mpsc::channel();
        lifetime.bind_wake(wake);
        assert!(frontend_backends(&lifetime, store).launcher.supports_checked_queries());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_inbox_registration_runs_once_for_the_private_lazy_pair() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let store = Arc::new(store);
        let lifetime = Lifetime::default();
        let registrations = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = registrations.clone();
        lifetime.bind_inbox(move |_| { observed.fetch_add(1, Ordering::SeqCst); });
        assert!(lifetime.get().is_none());
        let pair = runtime_for_store(&lifetime, store.clone());
        assert!(Arc::ptr_eq(&pair, &runtime_for_store(&lifetime, store)));
        assert_eq!(registrations.load(Ordering::SeqCst), 1);
        pair.shutdown_checked().unwrap();
    }

    #[::core::prelude::v1::test]
    fn activity_binding_is_independent_of_inbox_and_lazy_pair_order() {
        for bind_first in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let (store, _) = MkMacroStore::open(directory.path()).unwrap();
            let store = Arc::new(store);
            let lifetime = Lifetime::default();
            let center = multi_launcher::activity::ActivityCenter::new();
            if bind_first {
                super::super::super::inbox_publishers::attach(None, &center, &lifetime);
                assert!(lifetime.get().is_none());
            }
            let pair = runtime_for_store(&lifetime, store.clone());
            if !bind_first {
                assert!(lifetime.activity_attached.get().is_none());
                super::super::super::inbox_publishers::attach(None, &center, &lifetime);
            }
            assert!(lifetime.activity_attached.get().is_some());
            assert!(lifetime.inbox.get().is_none());
            assert!(Arc::ptr_eq(&pair, &runtime_for_store(&lifetime, store)));
            assert!(center.snapshot().rows.is_empty());
            pair.shutdown_checked().unwrap();
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_checked_review_preflights_the_effective_range_before_taking_focus() {
        use multi_launcher::mkmacro::{
            MkKey, MkMouseButton, PlannedStep, RecordingProvenance, RecordingResult,
            RecordingReviewSession, RecordingSourceSpan, ReviewStepId,
        };

        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let lifetime = Lifetime::default();
        let pair = runtime_for_store(&lifetime, Arc::new(store));
        let mut document = MkMacroDocument::default();
        let macro_id = add_macro(&mut document).unwrap();
        let mut draft = diagnostics::Draft::default();
        draft.replace(document.clone());
        let target = draft.recording_target(macro_id, None).unwrap();
        let row = |action| PlannedStep {
            review_id: ReviewStepId(0),
            source: RecordingSourceSpan { first: 0, last: 0 },
            association_source: 0,
            provenance: RecordingProvenance::Literal,
            action,
            enabled: true,
            breakpoint: false,
            delay_after_ms: 0,
            repeat: 1,
            on_error: Default::default(),
            metadata: Default::default(),
        };
        let mut review = RecordingReviewSession::new(RecordingResult {
            target,
            literal_steps: Vec::new(),
            plan: RecordingPlan { steps: vec![
                row(MkAction::KeyPress(MkKey::Character("a".into()))),
                row(MkAction::MouseDown(MkMouseButton::Left)),
                row(MkAction::Delay(Default::default())),
                row(MkAction::KeyDown(MkKey::Character("a".into()))),
                row(MkAction::KeyUp(MkKey::Character("A".into()))),
            ] },
            suggestions: Vec::new(),
            clipboard_observations: Vec::new(),
            click_inspections: Vec::new(),
            window_observations: Vec::new(),
            notes: Vec::new(),
            dropped_event_count: 0,
            capture_duration: Duration::ZERO,
            raw_event_count: 0,
        });
        let acquisitions = std::cell::Cell::new(0);
        let attempt = |review: &RecordingReviewSession, selected| {
            let plan = review.preview_plan(selected).unwrap();
            let preview = draft.recording_preview_document(target, &plan).unwrap();
            start_review(&pair, &preview, macro_id, || {
                acquisitions.set(acquisitions.get() + 1);
                anyhow::bail!("no keyboard origin")
            })
                .err().unwrap().to_string()
        };
        assert!(attempt(&review, false).contains("Run supports"));
        review.select(ReviewStepId(1), false, false);
        assert_eq!(attempt(&review, true), "no keyboard origin");
        review.select(ReviewStepId(3), true, false);
        assert!(attempt(&review, true).contains("Run supports"));
        assert_eq!(acquisitions.get(), 1);
        // Project each half independently. Neither may consume the one-use
        // origin, even though the complete adjacent pair is a checked tap.
        for id in [4, 5] {
            review.select(ReviewStepId(id), false, false);
            assert!(attempt(&review, true).contains("Key Down and Key Up"));
            assert_eq!(acquisitions.get(), 1);
        }
        review.select(ReviewStepId(4), true, false);
        assert_eq!(attempt(&review, true), "no keyboard origin");
        assert_eq!(acquisitions.get(), 2);
        assert_eq!(pair.playback().snapshot().state, RuntimeState::Idle);
        assert_eq!(*draft, document);
        shutdown(&lifetime).unwrap();
    }

    #[::core::prelude::v1::test]
    fn mkmacro_marker_run_from_uses_first_selected_id_and_debug_uses_clicked_id() {
        let steps = vec![
            step(100, MkAction::Delay(Default::default())),
            step(50, MkAction::Delay(Default::default())),
            step(200, MkAction::Delay(Default::default())),
        ];
        let selected = std::collections::BTreeSet::from([50, 100]);
        assert_eq!(
            marker_target(MarkerRunFrom::Run, &selected, 200, &steps),
            Some((50, 1))
        );
        assert_eq!(
            marker_target(MarkerRunFrom::Debug, &selected, 200, &steps),
            Some((200, 2))
        );
        assert_eq!(
            marker_target(MarkerRunFrom::Debug, &selected, 999, &steps),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_marker_run_from_refuses_structured_root_without_runtime() {
        let mut document = MkMacroDocument::default();
        let macro_id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document,
            None,
        )
        .unwrap();
        document.macros[0].steps = vec![
            step(
                10,
                MkAction::If(MkCondition::All {
                    conditions: Vec::new(),
                }),
            ),
            step(11, MkAction::EndIf),
        ];

        assert!(!marker_subset_is_flat(&document.macros[0].steps));
        assert!(marker_subset_is_flat(&[step(12, MkAction::Delay(Default::default()))]));

        assert_eq!(
            check_marker_subset(&document, macro_id, 11).unwrap_err(),
            "run-from cannot enter a structured control-flow plan"
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_marker_save_remaps_step_by_physical_position() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let macro_id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document,
            None,
        )
        .unwrap();
        document.macros[0].steps = vec![
            step(7, MkAction::Delay(Default::default())),
            step(7, MkAction::Delay(Default::default())),
        ];
        let baseline = store.authoring_baseline().unwrap();
        let saved = store.save_authoring(&baseline, document).unwrap();
        let canonical = saved.document();
        assert_ne!(canonical.macros[0].steps[0].id, canonical.macros[0].steps[1].id);
        assert_eq!(
            remap_step_subset_positions(canonical, macro_id, &StepSubsetPositions::From(1))
                .unwrap(),
            MkInvocationSubset::From(canonical.macros[0].steps[1].id)
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_normal_subsets_preserve_document_order_and_lowest_selected_from() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = [100, 50, 200].map(|id| step(id, MkAction::Delay(Default::default()))).to_vec();
        let ids = [50, 100].into();
        let result = NormalSubsets::checked(&document, id, &ids, false);
        assert_eq!(result.selected, Some(MkInvocationSubset::Selected(vec![100, 50])));
        assert_eq!(result.from, Some(MkInvocationSubset::From(50)));
        assert!(!result.contains(&MkInvocationSubset::Whole));
        assert!(!result.contains(&MkInvocationSubset::Selected(vec![50])));
        assert!(!result.contains(&MkInvocationSubset::From(100)));
        for rejected in [
            NormalSubsets::checked(&document, id, &[999, 50].into(), false),
            NormalSubsets::checked(&document, id, &Default::default(), false),
        ] {
            assert!(rejected.selected.is_none() && rejected.from.is_none());
        }
        let dirty = NormalSubsets::checked(&document, id, &ids, true);
        assert_eq!(dirty.selected, result.selected);
        assert_eq!(dirty.from, result.from);
        document.macros[0].steps[2].enabled = false;
        let disabled = NormalSubsets::checked(&document, id, &[200].into(), false);
        assert!(disabled.selected.is_none() && disabled.from.is_none());
        document.macros[0].steps[2].action = MkAction::Text(multi_launcher::mkmacro::MkTextPayload {
            text: "excluded".into(), mode: multi_launcher::mkmacro::MkTextMode::Type,
        });
        let mixed = NormalSubsets::checked(&document, id, &ids, false);
        assert!(mixed.selected.is_none() && mixed.from.is_none());
        document.macros[0].steps[2] = step(50, MkAction::Delay(Default::default()));
        let ambiguous = NormalSubsets::checked(&document, id, &ids, false);
        assert!(ambiguous.selected.is_none() && ambiguous.from.is_none());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_normal_subsets_allow_dirty_local_steps_only_on_flat_macros() {
        use multi_launcher::mkmacro::{MkMacroOutput, MkSignatureId, MkValue, MkValueType};
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let variable = || MkAction::SetVariable { name: "score".into(), value: MkValue::Number(42.) };
        document.macros[0].steps = vec![
            step(41, variable()), step(8, MkAction::Delay(Default::default())),
            step(30, variable()), step(2, variable()),
        ];
        document.macros[0].steps[2].enabled = false;
        let ids = [41, 8].into();
        let accepted = NormalSubsets::checked(&document, id, &ids, false);
        assert_eq!(accepted.selected, Some(MkInvocationSubset::Selected(vec![41, 8])));
        assert_eq!(accepted.from, Some(MkInvocationSubset::From(8)));
        let refused = |result: NormalSubsets| assert!(result.selected.is_none() && result.from.is_none());
        let dirty = NormalSubsets::checked(&document, id, &ids, true);
        assert_eq!(dirty.selected, accepted.selected);
        assert_eq!(dirty.from, accepted.from);
        let disabled = NormalSubsets::checked(&document, id, &[30].into(), false);
        assert!(disabled.selected.is_none());
        assert_eq!(disabled.from, Some(MkInvocationSubset::From(30)));
        document.macros[0].steps[3].action = MkAction::UnsetVariable { name: "score".into() };
        let unset = NormalSubsets::checked(&document, id, &[41, 2].into(), false);
        assert_eq!(unset.selected, Some(MkInvocationSubset::Selected(vec![41, 2])));
        assert_eq!(unset.from, Some(MkInvocationSubset::From(2)));
        let dirty = NormalSubsets::checked(&document, id, &[41, 2].into(), true);
        assert_eq!(dirty.selected, unset.selected);
        assert_eq!(dirty.from, unset.from);
        document.macros[0].steps[3].enabled = false;
        refused(NormalSubsets::checked(&document, id, &[2].into(), false));
        document.macros[0].steps[3].enabled = true;
        document.macros[0].signature.outputs.push(MkMacroOutput {
            id: MkSignatureId(1), name: "answer".into(), value_type: MkValueType::Number,
            description: String::new(),
        });
        refused(NormalSubsets::checked(&document, id, &ids, false));
        document.macros[0].signature.outputs.clear();
        for action in [
            MkAction::EndIf,
            MkAction::Break,
            MkAction::Text(multi_launcher::mkmacro::MkTextPayload {
                text: "excluded".into(), mode: multi_launcher::mkmacro::MkTextMode::Type,
            }),
        ] {
            document.macros[0].steps[2].action = action;
            refused(NormalSubsets::checked(&document, id, &ids, false));
            refused(NormalSubsets::checked(&document, id, &ids, true));
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_dirty_partial_run_rejects_otherwise_supported_nonlocal_actions() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = vec![step(1, MkAction::Delay(Default::default()))];
        assert!(NormalSubsets::checked(&document, id, &[1].into(), true).selected.is_some());
        // A disabled nonlocal row is still outside the dirty partial-run profile.
        document.macros[0].steps.push(step(2, MkAction::Text(multi_launcher::mkmacro::MkTextPayload {
            text: "external".into(), mode: multi_launcher::mkmacro::MkTextMode::Type,
        })));
        document.macros[0].steps[1].enabled = false;
        let refused = NormalSubsets::checked(&document, id, &[1].into(), true);
        assert!(refused.selected.is_none() && refused.from.is_none());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_partial_save_remaps_all_selection_roles_and_request_by_position() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = [41, 8, 30].map(|id| step(id, MkAction::Delay(Default::default()))).to_vec();
        let positions = NormalSelectionPositions::capture(&document.macros[0], &[41, 30].into(), Some(8), Some(30)).unwrap();
        let request = capture_step_subset_positions(&document, id, &MkInvocationSubset::Selected(vec![41, 30])).unwrap();
        assert!(NormalSelectionPositions::capture(&document.macros[0], &[41].into(), Some(999), None).is_none());
        for (step, new_id) in document.macros[0].steps.iter_mut().zip([101, 102, 103]) {
            step.id = new_id;
        }
        assert_eq!(positions.remap(&document.macros[0]), Some(([101, 103].into(), Some(102), Some(103))));
        assert_eq!(remap_step_subset_positions(&document, id, &request).unwrap(),
            MkInvocationSubset::Selected(vec![101, 103]));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_normal_unset_subsets_compile_through_checked_visual_profile() {
        use multi_launcher::mkmacro::MkValue;
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = vec![
            step(1, MkAction::SetVariable { name: "score".into(), value: MkValue::Number(42.) }),
            step(2, MkAction::UnsetVariable { name: "score".into() }),
            step(3, MkAction::Delay(Default::default())),
        ];
        let baseline = store.save_authoring(&store.authoring_baseline().unwrap(), document).unwrap();
        let item = baseline.document().macros.iter().find(|item| item.id == id).unwrap();
        let first = item.steps[0].id;
        let unset = item.steps[1].id;
        let subsets = NormalSubsets::checked(baseline.document(), id, &[first, unset].into(), false);
        for subset in [subsets.selected.unwrap(), subsets.from.unwrap()] {
            assert!(matches!(
                editor_run_profile(baseline.document(), id, false, &subset, false),
                Ok(EditorRunProfile::Visual)
            ));
            let prepared = PreparedExplicitRun::compile_visual_with_arguments(
                &baseline, id, false, &subset, Default::default(),
            ).unwrap();
            assert_eq!(prepared.kind(), ExplicitRunKind::NoInput);
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_paused_feedback_requires_exact_pending_breakpoint_frame() {
        use multi_launcher::mkmacro::{ExecutionFrameContext, ExecutionFrameSnapshot, MacroStepKey,
            runtime::{RuntimePauseReason, StepState}};
        let frame = ExecutionFrameContext::root(7);
        let child = ExecutionFrameContext { frame_id: 2, macro_id: 8, caller_step_id: Some(19), depth: 2 };
        let mut snapshot = RuntimeSnapshot {
            state: RuntimeState::Paused, completed_steps: 1, total_steps: 3,
            macro_id: Some(7),
            pause_reason: Some(RuntimePauseReason::Breakpoint { step_id: 19, frame }),
            steps: Arc::new([(19, StepState::Pending), (20, StepState::Pending), (21, StepState::Skipped)].into()),
            macro_steps: Arc::new([
                (MacroStepKey::new(7, 19), StepState::Pending),
                (MacroStepKey::new(7, 20), StepState::Pending),
                (MacroStepKey::new(7, 21), StepState::Skipped),
                (MacroStepKey::new(8, 19), StepState::Success),
                (MacroStepKey::new(8, 20), StepState::Pending),
            ].into()),
            ..Default::default()
        };
        assert_eq!(progress_banner(&snapshot, "Demo"), "Paused: Demo — step 2/3");
        assert_eq!(step_status(&snapshot, 7, 19), "Pending");
        snapshot.call_stack = Arc::new(vec![ExecutionFrameSnapshot {
            context: frame, macro_name: "Demo".into(), active_step_id: Some(19),
        }]);
        assert_eq!(step_status(&snapshot, 7, 19), "Paused");
        assert_eq!(step_status(&snapshot, 7, 20), "Pending");
        assert_eq!(step_status(&snapshot, 7, 21), "–");
        assert_eq!(step_status(&snapshot, 8, 19), "✓");
        assert_eq!(step_status(&snapshot, 8, 21), "");
        snapshot.call_stack = Arc::new(vec![
            ExecutionFrameSnapshot { context: frame, macro_name: "Demo".into(), active_step_id: Some(19) },
            ExecutionFrameSnapshot { context: child, macro_name: "Child".into(), active_step_id: Some(20) },
        ]);
        snapshot.pause_reason = Some(RuntimePauseReason::Breakpoint { step_id: 20, frame: child });
        assert_eq!(step_status(&snapshot, 8, 20), "Paused");
        assert_eq!(step_status(&snapshot, 7, 20), "Pending");
        snapshot.pause_reason = Some(RuntimePauseReason::User);
        assert_eq!(step_status(&snapshot, 8, 20), "Pending");
        snapshot.state = RuntimeState::Running;
        assert_eq!(progress_banner(&snapshot, "Demo"), "Running: Demo — step 2/3");
    }

    #[::core::prelude::v1::test]
    fn mkmacro_debug_toolbar_uses_lowest_from_id_and_document_order_selection() {
        let mut document = MkMacroDocument::default();
        let macro_id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document,
            None,
        )
        .unwrap();
        document.macros[0].steps = vec![
            step(100, MkAction::Delay(Default::default())),
            step(50, MkAction::Delay(Default::default())),
            step(200, MkAction::Delay(Default::default())),
        ];
        let selection = std::collections::BTreeSet::from([50, 100]);
        assert_eq!(toolbar_from_subset(&selection), Some(MkInvocationSubset::From(50)));
        assert_eq!(
            selected_step_subset(document.macros.iter().find(|item| item.id == macro_id), &selection),
            Some(MkInvocationSubset::Selected(vec![100, 50])),
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_debug_subset_remaps_selected_rows_by_position_after_id_repair() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let macro_id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document,
            None,
        )
        .unwrap();
        document.macros[0].steps = vec![
            step(7, MkAction::Delay(Default::default())),
            step(7, MkAction::Delay(Default::default())),
            step(8, MkAction::Delay(Default::default())),
        ];
        let before_save = capture_step_subset_positions(
            &document,
            macro_id,
            &MkInvocationSubset::Selected(vec![8, 7]),
        ).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let saved = store.save_authoring(&baseline, document).unwrap();
        let canonical = saved.document();
        assert_ne!(canonical.macros[0].steps[0].id, canonical.macros[0].steps[1].id);
        assert_eq!(before_save, StepSubsetPositions::Selected(vec![0, 2]));
        assert_eq!(
            remap_step_subset_positions(canonical, macro_id, &before_save).unwrap(),
            MkInvocationSubset::Selected(vec![
                canonical.macros[0].steps[0].id,
                canonical.macros[0].steps[2].id,
            ]),
        );
        assert_eq!(
            remap_step_subset_positions(canonical, macro_id, &StepSubsetPositions::From(2)).unwrap(),
            MkInvocationSubset::From(canonical.macros[0].steps[2].id),
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_debug_subsets_compile_with_checked_invocation_values_after_save() {
        use multi_launcher::mkmacro::{
            MkMacroParameter, MkParameterInputKind, MkPromptInputPayload, MkSignatureId,
            MkValue, MkValueType,
        };
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].signature.parameters.push(MkMacroParameter {
            id: MkSignatureId(1), name: "answer".into(), value_type: MkValueType::String,
            input_kind: MkParameterInputKind::Text, description: String::new(), default_value: None,
        });
        document.macros[0].steps = vec![
            step(6, MkAction::Delay(Default::default())),
            step(6, MkAction::Delay(Default::default())),
            step(7, MkAction::PromptInput(MkPromptInputPayload {
                variable: "reply".into(), copy_to_clipboard: false, ..Default::default()
            })),
            step(8, MkAction::UnsetVariable { name: "reply".into() }),
        ];
        let positions = capture_step_subset_positions(&document, id, &MkInvocationSubset::Selected(vec![8, 7])).unwrap();
        let saved = store.save_authoring(&store.authoring_baseline().unwrap(), document).unwrap();
        assert_ne!(saved.document().macros[0].steps[0].id, saved.document().macros[0].steps[1].id);
        let subset = remap_step_subset_positions(saved.document(), id, &positions).unwrap();
        assert_eq!(subset, MkInvocationSubset::Selected(vec![7, 8]));
        assert!(compile_editor_debug_subset(&saved, id, &subset, Default::default()).is_err());
        let wrong = [(MkSignatureId(1), MkValue::Number(4.))].into();
        assert!(compile_editor_debug_subset(&saved, id, &subset, wrong).is_err());
        let values = [(MkSignatureId(1), MkValue::String("fixture".into()))].into();
        let prepared = compile_editor_debug_subset(&saved, id, &subset, values).unwrap();
        assert_eq!(prepared.kind(), ExplicitRunKind::Prompt);
        assert_eq!(prepared.subset(), &subset);
    }
}
