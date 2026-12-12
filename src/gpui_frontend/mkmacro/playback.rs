use super::*;
use multi_launcher::mkmacro::{
    executor::Backends,
    runtime::{ExplicitRun, ExplicitRunKind, MacroRuntime, PreparedExplicitRun, RuntimeSnapshot, RuntimeState},
    MkInvocationSubset,
};

pub(in crate::gpui_frontend) type Lifetime = Arc<std::sync::OnceLock<Arc<MacroRuntime>>>;

#[derive(Clone)]
struct KeyboardRun {
    reveal: MacroKeyboardReveal,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    invocation: Arc<invocation::Owner>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
}

impl KeyboardRun {
    fn current(&self) -> bool {
        #[cfg(windows)]
        if self.visibility.has_current_visibility_request() { return false; }
        self.visibility.is_current(self.reveal.revision, true)
            && !self.admission.is_fenced() && self.mount.is_current()
            && native_window_is_valid(self.native)
            && !self.invocation.turn().is_some_and(|turn| turn.pending() || turn.help_pending())
    }

    fn host_current(&self, view: &Manager, window: &Window) -> bool {
        self.current() && view.live(&self.mount, window)
            && window.window_handle() == self.host && window.is_window_active()
            && view.native == Some(self.native) && checked_native_window(window) == Ok(Some(self.native))
            && current_foreground_identity() == Some(self.native.identity)
            && view.run_focus.is_focused(window)
    }

    fn hand_back(&self) -> bool {
        let (hwnd, process_id, thread_id) = self.reveal.target.window();
        let target = NativeWindow { identity: ForegroundIdentity { hwnd, process_id, thread_id } };
        self.current() && native_window_is_valid(self.native)
            && current_foreground_identity() == Some(self.native.identity)
            && native_window_is_valid(target) && activate_native_window(target).is_ok()
            && self.current() && self.reveal.target.is_current()
    }
}

pub(in crate::gpui_frontend) fn shutdown(lifetime: &Lifetime) -> Result<(), String> {
    lifetime
        .get()
        .map_or(Ok(()), |runtime| runtime.shutdown_checked())
}

pub(in crate::gpui_frontend) struct Owner {
    pub(in crate::gpui_frontend) lifetime: Lifetime,
    active: Option<ExplicitRun>,
    status: Option<String>,
}

#[derive(Clone)]
struct DebugRunMenuReceipt {
    owner: WeakEntity<Manager>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    field_host: WindowId,
    selected: Option<u64>,
    revision: Arc<()>,
    eligible_when_rendered: bool,
    menu_epoch: Rc<Cell<u64>>,
}

impl DebugRunMenuReceipt {
    fn current(
        &self,
        view: &Manager,
        window: &mut Window,
        cx: &mut App,
        opening: Option<u64>,
    ) -> bool {
        self.eligible_when_rendered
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
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && view.authoring_unblocked(cx)
            && view.baseline.is_some()
            && view.rows_valid(cx)
            && view.selected().is_some_and(|item| item.enabled)
            && self.selected.is_some_and(|id| {
                PreparedExplicitRun::required_debug_kind(&view.draft, id).is_ok()
            })
            && view.active_run(cx).is_none()
    }
}

struct DebugRunMenuCommand {
    receipt: DebugRunMenuReceipt,
    menu_focus: FocusHandle,
    opening: u64,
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
                if !self.receipt.current(view, window, cx, Some(self.opening)) {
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
                if self.receipt.current(view, window, cx, Some(self.opening)) {
                    view.start_debug_run(window, cx);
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
    pub(super) position: usize,
    pub(super) revision: Arc<()>,
    pub(super) selection: Arc<()>,
    pub(super) operation: Arc<()>,
    pub(super) diagnostics_operation: Arc<()>,
    pub(super) root_failure: Option<String>,
    pub(super) canonical_document: Option<Arc<MkMacroDocument>>,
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
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && Arc::ptr_eq(&view.step_selection_epoch, &self.selection)
            && view
                .store
                .as_ref()
                .is_some_and(|store| Arc::ptr_eq(store, &self.store))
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
        self.step_id = remap_saved_step_id(document, self.macro_id, self.position)?;
        self.canonical_document = Some(document.clone());
        Ok(())
    }
}

fn remap_saved_step_id(
    document: &MkMacroDocument,
    macro_id: u64,
    position: usize,
) -> Result<u64, String> {
    let macro_item = document
        .macros
        .iter()
        .find(|item| item.id == macro_id)
        .ok_or_else(|| "Selected macro no longer exists after save".to_owned())?;
    macro_item
        .steps
        .get(position)
        .map(|step| step.id)
        .ok_or_else(|| "Selected step no longer exists after save".to_owned())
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

impl Owner {
    pub(in crate::gpui_frontend) fn new(lifetime: Lifetime) -> Self {
        Self {
            lifetime,
            active: None,
            status: None,
        }
    }

    pub(super) fn active_id(&self) -> Option<u64> {
        self.active.as_ref().map(ExplicitRun::id)
    }

    pub(super) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }
    pub(super) fn snapshot(&self) -> Option<Arc<RuntimeSnapshot>> {
        self.lifetime.get().map(|runtime| runtime.snapshot())
    }

    pub(super) fn active_state(&self) -> Option<RuntimeState> {
        let run = self.active.as_ref()?;
        self.snapshot()
            .filter(|snapshot| snapshot.run_id == run.id())
            .map(|snapshot| snapshot.state)
    }

    fn start(&mut self, prepared: PreparedExplicitRun, keyboard: Option<KeyboardRun>) -> anyhow::Result<u64> {
        anyhow::ensure!(self.active.is_none(), "A macro is already running.");
        let runtime = self
            .lifetime
            .get()
            .ok_or_else(|| anyhow::anyhow!("The macro runtime is unavailable."))?;
        let target = keyboard.as_ref().map(|run| run.reveal.target);
        let admitted = runtime.start_explicit(prepared, target, move || keyboard.as_ref().is_none_or(KeyboardRun::current))?;
        let id = admitted.id();
        self.active = Some(admitted);
        self.status = Some("Macro running.".into());
        Ok(id)
    }

    fn stop(&mut self, id: u64) {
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

    fn poll(&mut self, id: u64) -> bool {
        let Some(run) = self.active.as_ref().filter(|run| run.id() == id) else {
            return false;
        };
        self.status = Some(match run.poll() {
            Ok(None) => {
                if let Some(snapshot) = self.snapshot().filter(|snapshot| snapshot.run_id == id) {
                    if let Some(name) = snapshot.root_macro_name.as_deref() {
                        self.status = Some(match snapshot.state {
                            RuntimeState::Running => {
                                let step = snapshot
                                    .completed_steps
                                    .saturating_add(1)
                                    .min(snapshot.total_steps);
                                format!("Running: {name} — step {step}/{}", snapshot.total_steps)
                            }
                            RuntimeState::Paused => format!("Paused: {name}"),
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
        self.active = None;
        false
    }
}

impl Manager {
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
        let Some(store) = self.store.clone() else {
            return;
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
                position,
                revision,
                selection,
                operation,
                diagnostics_operation: Arc::new(()),
                root_failure: None,
                canonical_document: None,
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
        match multi_launcher::mkmacro::runtime::recording_review_pending() {
            Ok(true) => {
                return Some("Close Recording Review before running a saved macro".into());
            }
            Ok(false) => {}
            Err(reason) => return Some(reason),
        }
        if multi_launcher::mkmacro::runtime::recorder_snapshot()
            .is_some_and(|snapshot| snapshot.state != multi_launcher::mkmacro::RecorderRuntimeState::Idle)
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return Some("Recording is active".into());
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
        let host = request.host;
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
                    let subset = check_marker_subset(&document, macro_id, step_id);
                    Ok::<_, anyhow::Error>((document, subset))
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
                    Ok((_document, Err(reason))) => {
                        view.fail_marker_preflight(&request, reason, cx)
                    }
                    Ok((_document, Ok(()))) => view.fail_marker_preflight(
                        &request,
                        "Run From did not produce the expected structured-plan refusal",
                        cx,
                    ),
                }
            });
            if completion.is_err() {
                let operation = request.operation.clone();
                let diagnostics_operation = request.diagnostics_operation.clone();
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
        self.start_run_mode(false, window, cx);
    }

    pub(super) fn start_debug_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_run_mode(true, window, cx);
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
            revision: self.draft.revision().clone(),
            eligible_when_rendered: debug_supported
                && self.authoring_unblocked(cx)
                && self.baseline.is_some()
                && self.rows_valid(cx)
                && self.selected().is_some_and(|item| item.enabled)
                && self.active_run(cx).is_none(),
            menu_epoch: self.debug_menu_epoch.clone(),
        };
        let menu_epoch = self.debug_menu_epoch.clone();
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
                let debug_run_enabled = receipt
                    .owner
                    .upgrade()
                    .is_some_and(|owner| owner.update(app, |view, cx| {
                        receipt.current(view, window, cx, None)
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
                        };
                        window.defer(app, move |window, app| command.deliver(2, window, app));
                    }));
                menu = menu.separator();
                menu = menu.item(PopupMenuItem::new("Debug From Here").disabled(true));
                menu.item(PopupMenuItem::new("Debug Selected").disabled(true))
            })
            .into_any_element()
    }

    fn start_run_mode(&mut self, debug: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.authoring_unblocked(cx)
            || !self.rows_valid(cx)
            || self.selected().is_none_or(|item| !item.enabled)
        {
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
        if !self.settle_playback_values(window, cx) {
            return;
        }
        self.sync_description_draft(cx);
        let kind = match if debug {
            PreparedExplicitRun::required_debug_kind(&self.draft, id)
        } else {
            PreparedExplicitRun::required_kind(&self.draft, id)
        } {
            Ok(kind) => kind,
            Err(error) => { self.status = Some(error.to_string()); cx.notify(); return; }
        };
        let keyboard = if kind == ExplicitRunKind::Keyboard {
            let state = root.read(cx);
            let visibility = state.root_visibility.clone();
            let invocation = state.invocation.clone();
            let Some(native) = self.native.filter(|native| native_window_is_valid(*native)
                && current_foreground_identity() == Some(native.identity)) else {
                self.status = Some("The macro editor is not the current window.".into());
                cx.notify();
                return;
            };
            if !self.live(&self.mount, window) || !window.is_window_active() || window.has_active_dialog(cx)
                || checked_native_window(window) != Ok(Some(native))
            { return; }
            self.run_focus.focus(window, cx);
            let reveal = visibility.mkmacro_keyboard_origin.lock().ok()
                .and_then(|mut origin| origin.take())
                .filter(|origin| visibility.is_current(origin.revision, true));
            let Some(reveal) = reveal else {
                self.status = Some("Open the launcher from a supported external text field before running keyboard actions.".into());
                cx.notify();
                return;
            };
            let receipt = KeyboardRun { reveal, visibility, admission: self.admission.clone(), invocation,
                mount: self.mount.clone(), host: window.window_handle(), native };
            if !receipt.host_current(self, window) {
                self.status = Some("The macro keyboard target changed before Run.".into());
                cx.notify();
                return;
            }
            Some(receipt)
        } else { None };
        let dirty = self.dirty(cx);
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
        cx.spawn(async move |view, cx| {
            let (baseline, saved, prepared) = cx.background_executor().spawn(async move {
                let mut baseline = baseline;
                let mut saved = false;
                let result = (|| -> anyhow::Result<PreparedExplicitRun> {
                    if dirty {
                        let checked_kind = if debug {
                            PreparedExplicitRun::check_debug_draft(&draft, id)?
                        } else {
                            PreparedExplicitRun::check_draft(&draft, id)?
                        };
                        anyhow::ensure!(checked_kind == kind,
                            "The macro action profile changed before Run.");
                        anyhow::ensure!(worker_keyboard.as_ref().is_none_or(|keyboard| keyboard.current()
                            && current_foreground_identity() == Some(keyboard.native.identity)),
                            "The macro keyboard target changed before Save.");
                        baseline = store.save_authoring(&baseline, draft)?;
                        saved = true;
                    } else {
                        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)?, "The saved macro document changed before Run. Review it and try again.");
                    }
                    let prepared = if debug {
                        PreparedExplicitRun::compile_debug(&baseline, id)?
                    } else {
                        PreparedExplicitRun::compile(&baseline, id)?
                    };
                    anyhow::ensure!(prepared.kind() == kind, "The saved macro action profile changed before Run.");
                    lifetime.get_or_init(|| Arc::new(MacroRuntime::new(store.clone(), Backends::unsupported())));
                    Ok(prepared)
                })();
                (baseline, saved, result)
            }).await;
            let ready = view.update(cx, |view, cx| {
                if !view.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &operation)) { return None; }
                view.pending = None;
                if saved {
                    view.draft.replace(baseline.document().as_ref().clone());
                    view.observed = Some(baseline.document().clone());
                }
                view.baseline = Some(baseline);
                let current = view.open && view.mount.matches(&mount) && mount.is_current()
                    && view.authoring_unblocked(cx) && view.selected == Some(id)
                    && view.selected().is_some_and(|item| item.enabled);
                let result = match prepared {
                    Ok(prepared) if current => Some(prepared),
                    Ok(_) => None,
                    Err(error) => { view.status = Some(error.to_string()); None }
                };
                cx.notify();
                result
            }).ok().flatten();
            if let Some(ready) = ready {
                if let Some(keyboard) = &keyboard {
                    let can_hand_back = keyboard.host.update(cx, |_, window, app| {
                        view.upgrade().is_some_and(|view| keyboard.host_current(view.read(app), window)
                            && !window.has_active_dialog(app))
                    }).unwrap_or(false);
                    if !can_hand_back || !keyboard.hand_back() {
                        let _ = view.update(cx, |view, cx| {
                            view.status = Some("The original macro keyboard target changed.".into());
                            cx.notify();
                        });
                        return;
                    }
                }
                let admitted = root.update(cx, |root, cx| {
                    let entity_current = view.upgrade().is_some_and(|view| root.mkmacro.as_ref().is_some_and(|current| current.entity_id() == view.entity_id()));
                    anyhow::ensure!(entity_current && mount.is_current() && !root.restart_admission.is_fenced(), "The macro editor changed before Run.");
                    let run = root.mkmacro_playback.start(ready, keyboard)?;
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
    fn poll_mkmacro_run(&mut self, id: u64, cx: &mut Context<Self>) {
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
            remap_saved_step_id(canonical, macro_id, 1).unwrap(),
            canonical.macros[0].steps[1].id
        );
    }
}
