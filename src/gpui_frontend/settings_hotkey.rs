//! Retained launcher-hotkey draft backed by the checked Settings worker.
use super::*;
use multi_launcher::settings::{ShortcutEditSnapshot, StockShortcut, Settings};
use multi_launcher::{LauncherHotkeySaveEvent as SaveEvent, LauncherHotkeySaveTicket};
type LauncherHotkeySaveEvent = SaveEvent<ShortcutEditSnapshot>;
type ShortcutSaveTicket = LauncherHotkeySaveTicket<ShortcutEditSnapshot>;

pub(super) const WAIT: &str = "Wait for the launcher hotkey save to finish.";
const RECOVERY: &str = "Cancel Settings to discard the draft, then close Multi Launcher and manually relaunch the desired frontend.";

fn drain_events(
    mut next: impl FnMut() -> Result<LauncherHotkeySaveEvent, std::sync::mpsc::TryRecvError>,
) -> (Vec<LauncherHotkeySaveEvent>, bool) {
    let mut events = Vec::new();
    loop {
        match next() {
            Ok(event) => {
                let terminal = matches!(event, LauncherHotkeySaveEvent::Completed { .. });
                events.push(event);
                if terminal {
                    return (events, false);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return (events, false),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return (events, true),
        }
    }
}

fn reconciliation_visible(
    visibility: &RootVisibility,
    revision: u64,
    native: NativeWindow,
    popout: bool,
) -> bool {
    json_utility::native_host_current(visibility, revision, Some(native), popout)
        && current_foreground_identity() == Some(native.identity)
}

#[derive(Clone)]
pub(super) struct RecoveryProof {
    baseline: ShortcutEditSnapshot,
    generation: u64,
    request_id: u64,
}

// Stable slots for the fixed shortcut strip and conditionally rendered actions.
#[derive(Clone, Copy)]
enum HotkeyButton {
    Directory,
    Shortcut(Option<StockShortcut>),
    Save,
    Cancel,
    Reconcile,
}

impl HotkeyButton {
    fn slot(self) -> usize {
        match self {
            Self::Directory => 0,
            Self::Shortcut(None) => 1,
            Self::Shortcut(Some(StockShortcut::Quit)) => 2,
            Self::Shortcut(Some(StockShortcut::QuickHelp)) => 3,
            Self::Shortcut(Some(StockShortcut::RecordingStop)) => 4,
            Self::Save => 5,
            Self::Cancel => 6,
            Self::Reconcile => 7,
        }
    }

    fn order(self) -> u16 {
        let slot = self.slot() as u16;
        // Leave order 6 for the editor between the strip and Save.
        slot + if slot < 5 { 1 } else { 2 }
    }
}

pub(super) struct SettingsHotkey {
    root: WeakEntity<RootWindow>,
    host_owner: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    host: AnyWindowHandle,
    input: Entity<InputState>,
    button_focus: [FocusHandle; 8],
    _subscription: Subscription,
    baseline: Option<ShortcutEditSnapshot>,
    shortcut: Option<StockShortcut>,
    focus_requested: bool,
    ticket: Option<ShortcutSaveTicket>,
    wake: Arc<HashWakeSignal>,
    reading: bool,
    reconciliation: bool,
    reconciliation_owner: Arc<AtomicBool>,
    proof: Arc<Mutex<Option<RecoveryProof>>>,
    status: Option<String>,
    pending_text_sync: Option<(settings_editor::SettingsOperationReceipt, String)>,
}

impl SettingsHotkey {
    pub(super) fn select_stock(&mut self, shortcut: Option<StockShortcut>, focus: bool, cx: &mut Context<Self>) -> bool {
        if self.shortcut == shortcut {
            self.focus_requested |= focus;
            cx.notify();
            return true;
        }
        if self.busy() || self.reconciliation || self.dirty(cx) { return false; }
        let initialized = self.baseline.is_some();
        self.shortcut = shortcut;
        self.baseline = None;
        self.focus_requested = focus;
        self.status = None;
        self.input.update(cx, |input, cx| input.set_readonly(true, cx));
        if initialized { self.read(cx); }
        cx.notify();
        true
    }

    fn shortcut_label(&self) -> &'static str {
        match self.shortcut {
            None => "Launcher hotkey",
            Some(StockShortcut::Quit) => "Quit launcher hotkey",
            Some(StockShortcut::QuickHelp) => "Quick Help hotkey",
            Some(StockShortcut::RecordingStop) => "Recording Stop hotkey",
        }
    }
    fn new(
        root: WeakEntity<RootWindow>,
        host_owner: settings_editor::SettingsHostOwner,
        reconciliation_owner: Arc<AtomicBool>,
        proof: Arc<Mutex<Option<RecoveryProof>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("F2"));
        let subscription = cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let reconciliation = reconciliation_owner.load(Ordering::Acquire);
        Self {
            root,
            host_owner,
            owner,
            mount,
            attempt: 0,
            host: window.window_handle(),
            input,
            button_focus: std::array::from_fn(|_| cx.focus_handle()),
            _subscription: subscription,
            baseline: None,
            shortcut: None,
            focus_requested: false,
            ticket: None,
            wake: Arc::new(HashWakeSignal::default()),
            reading: false,
            reconciliation,
            reconciliation_owner,
            proof,
            status: reconciliation.then(|| format!("The previous hotkey save requires reconciliation. Check the saved and active routes, or {RECOVERY}")),
            pending_text_sync: None,
        }
    }

    pub(super) fn native_transfer_control(&self, cx: &App) -> settings_host::InputControl {
        settings_host::InputControl {
            slot: settings_host::InputSlot::LauncherHotkey,
            input: self.input.clone(),
            readonly: self.reconciliation
                || self.baseline.is_none()
                || self.input.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn stage_native_transfer_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> settings_host::InputControl {
        let value = self.input.read(cx).value().to_string();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("F2");
            input.set_value(value, window, cx);
            input.set_readonly(true, cx);
            input
        });
        settings_host::InputControl {
            slot: settings_host::InputSlot::LauncherHotkey,
            input,
            readonly: self.reconciliation
                || self.baseline.is_none()
                || self.input.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn install_native_transfer_control(
        &mut self,
        input: Entity<InputState>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.input = input;
        self.host = window;
        self._subscription = cx.subscribe(&self.input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
    }

    pub fn busy(&self) -> bool {
        self.reading || self.ticket.is_some()
    }
    pub(super) fn attempt_is_current(&self, attempt: u64) -> bool {
        self.attempt == attempt
    }
    pub fn dirty(&self, cx: &App) -> bool {
        self.baseline.as_ref().is_some_and(|baseline| {
            let baseline = baseline.value().as_deref().unwrap_or("");
            if let Some((_, text)) = self.pending_text_sync.as_ref().filter(|(receipt, _)| {
                receipt.section_attempt_current(&self.mount, self.attempt)
            }) {
                text != baseline
            } else {
                self.input.read(cx).value().as_str() != baseline
            }
        })
    }
    pub fn restart_draft(&self, cx: &App) -> Option<(Option<String>, String)> {
        self.baseline.as_ref().map(|baseline| {
            (
                baseline.value().clone(),
                self.pending_text_sync
                    .as_ref()
                    .filter(|(receipt, _)| receipt.section_attempt_current(&self.mount, self.attempt))
                    .map(|(_, text)| text.clone())
                    .unwrap_or_else(|| self.input.read(cx).value().to_string()),
            )
        })
    }
    pub fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.busy() && self.baseline.is_some()
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
            || self.button_focus.iter().any(|focus| focus.is_focused(window))
    }
    pub fn focus_control(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_focus() {
            return false;
        }
        self.input.focus_handle(cx).focus(window, cx);
        true
    }
    pub fn retire(&mut self) {
        self.owner.retire();
        self.wake.close();
    }
    pub fn cancel_pending(&self) {
        if let Some(ticket) = &self.ticket {
            ticket.request_cancel();
        }
    }

    fn current(&self, window: &Window, cx: &App) -> bool {
        let window_id = window.window_handle().window_id();
        self.mount.is_current()
            && self.host.window_id() == window_id
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                let Some(shell) = self.host_owner.receipt() else {
                    return false;
                };
                let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                root.settings_shell_host_current(&shell, window_id, cx)
                    && !root.restart_admission.is_fenced()
                    && root.action_sheet.is_none()
                    && root.settings_hotkey.is_some()
                    && json_utility::native_host_current(
                        &root.root_visibility,
                        revision,
                        Some(shell.native()),
                        shell.presentation == settings_editor::SettingsPresentation::Popout,
                    )
            })
    }

    fn sync_pending_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((receipt, text)) = self.pending_text_sync.take() else {
            return;
        };
        if !receipt.section_attempt_current(&self.mount, self.attempt) {
            return;
        }
        let current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.settings_shell_session_current(receipt.shell_receipt())
                && root
                    .settings_editor
                    .shell_receipt()
                    .is_some_and(|shell| {
                        root.settings_shell_host_current(
                            &shell,
                            window.window_handle().window_id(),
                            cx,
                        )
                    })
        });
        if !current {
            self.pending_text_sync = Some((receipt, text));
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(shell) = self.host_owner.receipt() else {
            return;
        };
        if !root.settings_shell_host_current(&shell, self.host.window_id(), cx)
            || !root
                .settings_hotkey
                .as_ref()
                .is_some_and(|current| current.entity_id() == cx.entity_id())
        {
            return;
        }
        // Reading establishes the model baseline. It is safe while the shell is
        // mounted even if the launcher loses foreground before the worker returns.
        let Some(receipt) = self.host_owner.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            root.root_visibility.request_revision.load(Ordering::Acquire),
            self.host.window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        let path = root.settings_path.clone();
        self.reading = true;
        self.input
            .update(cx, |input, cx| input.set_readonly(true, cx));
        let shortcut = self.shortcut;
        let task = cx.background_executor().spawn(async move {
            match shortcut {
                Some(shortcut) => Settings::stock_shortcut_snapshot(path, shortcut).map(ShortcutEditSnapshot::Stock),
                None => Settings::launcher_hotkey_snapshot(path).map(ShortcutEditSnapshot::Launcher),
            }.map_err(|error| error.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let _ = view.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading
                {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    ) && root
                        .settings_hotkey
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                view.input
                    .update(cx, |input, cx| input.set_readonly(view.reconciliation, cx));
                match result {
                    Ok(baseline) => {
                        let text = baseline.value().clone().unwrap_or_default();
                        view.pending_text_sync = Some((receipt, text));
                        view.baseline = Some(baseline);
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read launcher hotkey: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.reconciliation
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(baseline) = self.baseline.clone() else {
            return;
        };
        let text = self.input.read(cx).value().trim().to_owned();
        let desired = if text.is_empty() && self.shortcut.is_some() {
            None
        } else {
            let Some(parsed) = parse_hotkey(&text) else {
                self.status = Some("Enter a valid shortcut.".into());
                cx.notify();
                return;
            };
            if legacy_virtual_key(parsed.key).is_none() {
                self.status = Some("That key is not supported by the shortcut listener.".into());
                cx.notify();
                return;
            }
            Some(text.clone())
        };
        if baseline.value() == &desired {
            self.input.update(cx, |input, cx| {
                input.set_value(baseline.value().clone().unwrap_or_default(), window, cx)
            });
            self.status = Some("Launcher hotkey is unchanged.".into());
            let _ = self.root.update(cx, |root, cx| {
                let others_clean = root
                    .settings_search
                    .as_ref()
                    .is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                    && root
                        .settings_actions
                        .as_ref()
                        .is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                    && root.command_help.pending.is_none();
                clear_stale_settings_restart_status(&mut root.restart_status, others_clean);
            });
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(turn) = root.invocation.turn() else {
            self.status = Some("Launcher listener is unavailable.".into());
            cx.notify();
            return;
        };
        if !turn.matches_shortcut(&baseline) {
            self.status = Some(format!(
                "Saved and active launcher hotkeys differ. {RECOVERY}"
            ));
            cx.notify();
            return;
        }
        let prior_generation = turn.generation();
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = root.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else {
            return;
        };
        self.attempt = attempt;
        let wake = self.wake.clone();
        let ticket = match root.settings_save_workers.begin_shortcut_edit_save(
            root.settings_path.clone(),
            baseline.clone(),
            desired,
            Arc::new(move || wake.notify()),
        ) {
            Ok(ticket) => ticket,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let ticket_id = ticket.id();
        if let Ok(mut proof) = self.proof.lock() {
            *proof = Some(RecoveryProof {
                baseline,
                generation: prior_generation,
                request_id: ticket.id(),
            });
        }
        self.ticket = Some(ticket);
        let workers = root.settings_save_workers.clone();
        self.input
            .update(cx, |input, cx| input.set_readonly(true, cx));
        self.status = Some("Saving launcher hotkey…".into());
        let signal = self.wake.clone();
        let mount = self.mount.clone();
        let section = cx.entity_id();
        let root_owner = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            while signal.wait().await {
                let Some(view) = weak.upgrade() else { break; };
                let mut terminal_hotkey = None;
                let mut done = false;
                let _ = view.update(cx, |view, cx| {
                    let operation_current = receipt.session_current(
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    );
                    let Some(ticket) = view.ticket.as_ref().filter(|ticket| ticket.id() == ticket_id) else {
                        done = true;
                        return;
                    };
                    let (events, disconnected) = drain_events(|| ticket.try_recv());
                    for event in events { match event {
                        LauncherHotkeySaveEvent::ReconciliationRequired(message) => {
                            if operation_current {
                                view.reconciliation = true;
                                view.reconciliation_owner.store(true, Ordering::Release);
                                view.input.update(cx, |input, cx| input.set_readonly(true, cx));
                                view.status = Some(message);
                                cx.notify();
                            }
                        }
                        LauncherHotkeySaveEvent::Completed { result, reconciliation_required } => {
                            let id = view
                                .ticket
                                .as_ref()
                                .filter(|ticket| ticket.id() == ticket_id)
                                .map(|ticket| ticket.id());
                            if id.is_some() {
                                view.ticket.take();
                                if result.is_ok() || !reconciliation_required {
                                    workers.acknowledge_boolean_preference_save(ticket_id);
                                }
                                let _ = root_owner.update(cx, |root, cx| {
                                    let active = root.invocation.turn().is_some_and(|turn| {
                                        turn.current() && result.as_ref().is_ok_and(|ack| {
                                            turn.generation() == ack.applied.generation.0
                                        })
                                    });
                                    if active && let Ok(ack) = &result {
                                        let mut lines = root.quick_help_hotkeys.to_vec();
                                        match &ack.snapshot {
                                            ShortcutEditSnapshot::Launcher(snapshot) => {
                                                if let Some(line) = lines.first_mut() {
                                                    line.chord = snapshot.value.clone().unwrap_or_else(|| "F2".into());
                                                }
                                            }
                                            ShortcutEditSnapshot::Stock(snapshot) if snapshot.shortcut == StockShortcut::QuickHelp => {
                                                lines.retain(|line| line.label != "Help overlay");
                                                if let Some(chord) = snapshot.value.clone() {
                                                    lines.insert(1, QuickHelpHotkeyLine { label: "Help overlay".into(), chord });
                                                }
                                            }
                                            _ => {}
                                        }
                                        root.quick_help_hotkeys = lines.into();
                                        cx.notify();
                                    }
                                    terminal_hotkey = Some((active, result.clone(), ticket_id));
                                });
                            }
                            if operation_current {
                                view.reconciliation = reconciliation_required;
                                view.reconciliation_owner.store(reconciliation_required, Ordering::Release);
                                view.input.update(cx, |input, cx| input.set_readonly(reconciliation_required, cx));
                            }
                            match result {
                                Ok(ack) => {
                                    let active = terminal_hotkey.as_ref().is_some_and(|(active, _, _)| *active);
                                    if operation_current {
                                        if active {
                                            let text = ack.snapshot.value().clone().unwrap_or_default();
                                            view.pending_text_sync = Some((receipt.clone(), text));
                                            view.baseline = Some(ack.snapshot);
                                            if let Ok(mut proof) = view.proof.lock() { *proof = None; }
                                            view.status = Some("Launcher hotkey saved and active.".into());
                                        } else {
                                            view.reconciliation = true;
                                            view.reconciliation_owner.store(true, Ordering::Release);
                                            view.input.update(cx, |input, cx| input.set_readonly(true, cx));
                                            view.status = Some(format!("The saved hotkey could not be confirmed active. {RECOVERY}"));
                                        }
                                    }
                                }
                                Err(error) => {
                                    if operation_current {
                                        if !view.reconciliation { if let Ok(mut proof) = view.proof.lock() { *proof = None; } }
                                        view.status = Some(if view.reconciliation { format!("{error} {RECOVERY}") } else { error });
                                    }
                                }
                            }
                            done = true;
                            cx.notify();
                        }
                    } }
                    if disconnected && !done {
                        if operation_current {
                            if view.ticket.as_ref().is_some_and(|ticket| ticket.id() == ticket_id) {
                                view.ticket.take();
                            }
                            view.reconciliation = true;
                            view.reconciliation_owner.store(true, Ordering::Release);
                            view.input.update(cx, |input, cx| input.set_readonly(true, cx));
                            view.status = Some(format!("Hotkey save ended without a terminal receipt. Check the saved and active routes, or {RECOVERY}"));
                        }
                        done = true;
                        cx.notify();
                    }
                });
                if done {
                    let _ = root_owner.update(cx, |root, cx| {
                        if root.settings_operation_session_current(
                            &receipt,
                            section,
                            &mount,
                            attempt,
                        ) && root.settings_hotkey.as_ref().is_some_and(|current| {
                            current.entity_id() == section
                                && current.read(cx).attempt_is_current(attempt)
                        }) {
                            let others_clean = root.settings_search.as_ref().is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                                && root.settings_actions.as_ref().is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                                && root.command_help.pending.is_none();
                            clear_stale_settings_restart_status(&mut root.restart_status, others_clean);
                            cx.notify();
                        }
                    });
                }
                if done { break; }
            }
        }).detach();
        cx.notify();
    }

    fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.reconciliation
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(operation) = root.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else {
            return;
        };
        self.attempt = attempt;
        let path = root.settings_path.clone();
        let owner = root.invocation.clone();
        let Some(proof) = self.proof.lock().ok().and_then(|proof| proof.clone()) else {
            self.status = Some(format!(
                "The prior route cannot be independently proven. {RECOVERY}"
            ));
            cx.notify();
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = operation.visibility_revision();
        let native = operation.shell_receipt().native();
        let popout = operation.shell_receipt().presentation == settings_editor::SettingsPresentation::Popout;
        let workers = root.settings_save_workers.clone();
        let mount = self.mount.clone();
        let section = cx.entity_id();
        let root_owner = self.root.clone();
        let host_owner = self.host_owner.clone();
        let effect_operation = operation.clone();
        let effect_mount = mount.clone();
        self.reading = true;
        self.input
            .update(cx, |input, cx| input.set_readonly(true, cx));
        let effect_proof = proof.clone();
        let task = cx.background_executor().spawn(async move {
            let claim = || -> anyhow::Result<()> {
                anyhow::ensure!(
                    effect_operation.session_current(section, &effect_mount, attempt)
                        && host_owner.matches(effect_operation.shell_receipt())
                        && reconciliation_visible(&visibility, revision, native, popout)
                        && native_window_is_valid(native)
                        && owner.matches_shortcut_at(effect_proof.generation, &effect_proof.baseline),
                    "The active shortcut generation or foreground changed."
                );
                workers.acknowledge_boolean_preference_save(effect_proof.request_id);
                Ok(())
            };
            match &effect_proof.baseline {
                ShortcutEditSnapshot::Launcher(snapshot) =>
                    Settings::with_exact_launcher_hotkey_snapshot(&path, snapshot, || claim().map_err(|error| error.to_string()))
                        .map_err(anyhow::Error::msg),
                ShortcutEditSnapshot::Stock(snapshot) => Settings::with_exact_stock_shortcut(&path, snapshot, claim),
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let succeeded = result.is_ok();
            let Some(view) = weak.upgrade() else { return; };
            let _ = view.update(cx, |view, cx| {
                if !operation.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading
                {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &operation,
                        section,
                        &view.mount,
                        view.attempt,
                    ) && root
                        .settings_hotkey
                        .as_ref()
                        .is_some_and(|current| current.entity_id() == section)
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(()) => {
                        view.reconciliation = false;
                        view.reconciliation_owner.store(false, Ordering::Release);
                        view.input.update(cx, |input, cx| input.set_readonly(false, cx));
                        view.baseline = Some(proof.baseline);
                        if let Ok(mut saved) = view.proof.lock() {
                            *saved = None;
                        }
                        view.status = Some("The saved and active prior launcher hotkey are confirmed. You can retry the edit.".into());
                    }
                    Err(error) => {
                        view.status = Some(format!("Hotkey state remains unresolved ({error}). {RECOVERY}"));
                    }
                }
                cx.notify();
            });
            let _ = root_owner.update(cx, |root, cx| {
                if operation.session_current(section, &mount, attempt)
                    && root.settings_operation_session_current(
                        &operation,
                        section,
                        &mount,
                        attempt,
                    )
                    && root.settings_hotkey.as_ref().is_some_and(|current| {
                        current.entity_id() == section
                            && current.read(cx).attempt_is_current(attempt)
                    })
                    && succeeded
                {
                    let others_clean = root.settings_search.as_ref().is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                        && root.settings_actions.as_ref().is_none_or(|view| !view.read(cx).restart_draft(cx).dirty())
                        && root.command_help.pending.is_none();
                    clear_stale_settings_restart_status(&mut root.restart_status, others_clean);
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }
}

impl Render for SettingsHotkey {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_pending_text(window, cx);
        if self.focus_requested && self.focus_control(window, cx) { self.focus_requested = false; }
        let busy = self.busy();
        let can_switch = !busy && !self.reconciliation && !self.dirty(cx);
        let editable = !busy && !self.reconciliation && self.baseline.is_some();
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = settings_editor::MainSection::Hotkeys;
        let button = |role: HotkeyButton, enabled: bool, control: Button| {
            let focus = &self.button_focus[role.slot()];
            settings_editor::jump::field(
                jump.as_ref().filter(|_| enabled), section, role.order(), TargetKind::Button,
                focus.clone(), control.track_focus(focus).disabled(!enabled), cx,
            )
        };
        let mount = self.mount.clone();
        div()
            .id("settings-launcher-hotkey")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                button(HotkeyButton::Directory, true, Button::new("settings-hotkey-directory")
                    .label("Open Hotkey Directory")
                    .on_click(cx.listener(|view, _, window, cx| {
                        let _ = view.root.update(cx, |root, cx| root.open_hotkey_directory(window, cx));
                    }))),
            )
            .child(
                div().flex().flex_wrap().gap_2().children([
                    (None, "Launcher"),
                    (Some(StockShortcut::Quit), "Quit"),
                    (Some(StockShortcut::QuickHelp), "Quick Help"),
                    (Some(StockShortcut::RecordingStop), "Recording Stop"),
                ].into_iter().enumerate().map(|(index, (shortcut, label))| {
                    button(HotkeyButton::Shortcut(shortcut), can_switch && self.shortcut != shortcut,
                        Button::new(("settings-stock-shortcut", index)).label(label)
                            .on_click(cx.listener(move |view, _, _, cx| { view.select_stock(shortcut, true, cx); })))
                }))
            )
            .child(Label::new(self.shortcut_label()))
            .when(self.shortcut.is_some(), |panel| panel.child(Label::new("Leave empty to disable this shortcut.")))
            .child(
                settings_editor::jump::field(
                    jump.as_ref().filter(|_| editable), section, 6, TargetKind::TextEntry,
                    self.input.focus_handle(cx),
                    Input::new(&self.input).readonly(!editable).aria_label(self.shortcut_label()), cx,
                ),
            )
            .child(
                button(HotkeyButton::Save, editable, Button::new("settings-launcher-hotkey-save")
                    .label("Save hotkey")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) {
                            view.save(window, cx);
                        }
                    }))),
            )
            .when(self.ticket.is_some(), |panel| {
                panel.child(
                    button(HotkeyButton::Cancel, true, Button::new("settings-launcher-hotkey-cancel-save")
                        .label("Cancel hotkey save")
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.current(window, cx)
                                && let Some(ticket) = &view.ticket
                            {
                                view.status = Some(
                                    if ticket.request_cancel() {
                                        "Cancelling launcher hotkey save…"
                                    } else {
                                        "The launcher hotkey commit is already settling."
                                    }
                                    .into(),
                                );
                                cx.notify();
                            }
                        }))),
                )
            })
            .when(self.reconciliation, |panel| {
                panel.child(
                    button(HotkeyButton::Reconcile, !busy, Button::new("settings-launcher-hotkey-reconcile")
                        .label("Check saved and active hotkey")
                        .on_click(cx.listener(|view, _, window, cx| view.reconcile(window, cx)))),
                )
            })
            .children(
                self.status
                    .clone()
                    .map(|status| Label::new(status).id("settings-launcher-hotkey-status")),
            )
    }
}

impl RootWindow {
    pub(super) fn open_settings_stock_shortcut(&mut self, shortcut: StockShortcut, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_settings_hotkey(window, cx);
        let Some(view) = self.settings_hotkey.clone() else { return false; };
        view.update(cx, |view, cx| view.select_stock(Some(shortcut), true, cx))
    }
    pub(super) fn open_settings_hotkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_hotkey.is_some() {
            return;
        }
        let root = cx.entity().downgrade();
        let host_owner = self.settings_editor.host_owner();
        let reconciliation = self.hotkey_reconciliation.clone();
        let proof = self.hotkey_reconciliation_proof.clone();
        let view = cx.new(|cx| {
            SettingsHotkey::new(root, host_owner, reconciliation, proof, window, cx)
        });
        self.settings_hotkey = Some(view.clone());
        window.defer(cx, move |_, app| view.update(app, |view, cx| view.read(cx)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hotkey_jump_retains_distinct_button_slots_around_the_editor() {
        use super::{HotkeyButton::*, StockShortcut};
        let buttons = [
            Directory, Shortcut(None), Shortcut(Some(StockShortcut::Quit)),
            Shortcut(Some(StockShortcut::QuickHelp)), Shortcut(Some(StockShortcut::RecordingStop)),
            Save, Cancel, Reconcile,
        ];
        assert_eq!(buttons.map(|button| button.slot()), [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(buttons.map(|button| button.order()), [1, 2, 3, 4, 5, 7, 8, 9]);
    }

    use super::drain_events;
    use super::LauncherHotkeySaveEvent;

    #[test]
    fn coalesced_wake_drains_pending_and_terminal_events() {
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(LauncherHotkeySaveEvent::ReconciliationRequired(
                "waiting".into(),
            ))
            .unwrap();
        sender
            .send(LauncherHotkeySaveEvent::Completed {
                result: Err("finished".into()),
                reconciliation_required: false,
            })
            .unwrap();
        let (events, disconnected) = drain_events(|| receiver.try_recv());
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            LauncherHotkeySaveEvent::ReconciliationRequired(_)
        ));
        assert!(matches!(
            &events[1],
            LauncherHotkeySaveEvent::Completed { .. }
        ));
        assert!(!disconnected);
        drop(sender);
        assert!(drain_events(|| receiver.try_recv()).1);
    }
}
