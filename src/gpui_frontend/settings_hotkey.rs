//! Retained launcher-hotkey draft backed by the checked Settings worker.
use super::*;
use multi_launcher::settings::{SettingsBooleanSaveToken, ShortcutEditSnapshot, StockShortcut, Settings};
use multi_launcher::{LauncherHotkeySaveEvent as SaveEvent, LauncherHotkeySaveTicket};
type LauncherHotkeySaveEvent = SaveEvent<ShortcutEditSnapshot>;
type ShortcutSaveTicket = LauncherHotkeySaveTicket<ShortcutEditSnapshot>;

pub(super) const WAIT: &str = "Wait for the hotkey save to finish.";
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

mod rows;
use rows::{HotkeyButton, checked_chord, chord_label, row_index, shortcut_of};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HotkeyRestartDraft {
    shortcut: Option<StockShortcut>,
    baseline: Option<String>,
    desired: Option<String>,
}

impl HotkeyRestartDraft {
    fn checked_replacement(&self, baseline: &ShortcutEditSnapshot) -> Result<ShortcutEditSnapshot, String> {
        if shortcut_of(baseline) != self.shortcut || baseline.value() != &self.baseline {
            return Err("The selected shortcut changed. Retry the edit.".into());
        }
        let desired = self.desired.as_deref()
            .map(|text| checked_chord(self.shortcut, text).map(str::to_owned))
            .transpose()?;
        match baseline {
            ShortcutEditSnapshot::Launcher(row) => row.replacement(desired).map(ShortcutEditSnapshot::Launcher),
            ShortcutEditSnapshot::Stock(row) => row.replacement(desired).map(ShortcutEditSnapshot::Stock),
        }.map_err(|error| error.to_string())
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline != self.desired
    }

    fn new(shortcut: Option<StockShortcut>, baseline: Option<String>, enabled: bool, text: String) -> Self {
        // The launcher has no Enable toggle. A missing legacy value starts clean.
        let desired = match shortcut {
            None if baseline.is_none() && text.is_empty() => None,
            None => Some(text),
            Some(_) => enabled.then_some(text),
        };
        Self { shortcut, baseline, desired }
    }
}

struct ToggleIntent {
    observed: ShortcutEditSnapshot,
    enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum HotkeyFocus {
    Enable,
    Chord,
}

impl HotkeyFocus {
    fn enable_target(self, shortcut: Option<StockShortcut>, enabled: bool) -> Option<StockShortcut> {
        shortcut.filter(|_| self == Self::Enable || !enabled)
    }
}

struct FocusRequest {
    target: HotkeyFocus,
    host: WindowId,
    origin: Option<FocusHandle>,
    disclosure: u64,
}

impl ToggleIntent {
    fn apply(&self, current: &ShortcutEditSnapshot) -> Option<bool> {
        (self.observed == *current).then_some(self.enabled)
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
    button_focus: [FocusHandle; HotkeyButton::COUNT],
    last_focus: Option<FocusHandle>,
    saved: Option<[ShortcutEditSnapshot; 4]>,
    enabled: bool,
    _subscription: Subscription,
    baseline: Option<ShortcutEditSnapshot>,
    shortcut: Option<StockShortcut>,
    focus_requested: bool,
    focus_request: Option<FocusRequest>,
    ticket: Option<ShortcutSaveTicket>,
    footer_token: Option<SettingsBooleanSaveToken>,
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
        self.select_row(shortcut, focus, None, cx)
    }

    fn select_row(&mut self, shortcut: Option<StockShortcut>, focus: bool, toggle: Option<ToggleIntent>, cx: &mut Context<Self>) -> bool {
        if self.shortcut == shortcut {
            self.focus_requested |= focus;
            cx.notify();
            return true;
        }
        if self.busy() || self.reconciliation || self.dirty(cx) { return false; }
        self.shortcut = shortcut;
        self.baseline = None;
        self.pending_text_sync = None;
        self.focus_requested = focus;
        self.focus_request = None;
        self.status = None;
        self.input.update(cx, |input, cx| input.set_readonly(true, cx));
        if self.saved.is_some() {
            // Search can select a row inside RootWindow::update. Defer the read
            // until that borrow ends so we can obtain a fresh operation receipt.
            let weak = cx.weak_entity();
            let attempt = self.attempt;
            cx.defer(move |app| {
                let _ = weak.update(app, |view, cx| {
                    if view.mount.is_current() && view.shortcut == shortcut && view.attempt == attempt {
                        view.read(toggle, cx);
                    }
                });
            });
        }
        cx.notify();
        true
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
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Enter a shortcut"));
        let subscription = cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let reconciliation = reconciliation_owner.load(Ordering::Acquire);
        let shortcut = if reconciliation {
            proof.lock().ok().and_then(|proof| proof.as_ref().and_then(|prior| shortcut_of(&prior.baseline)))
        } else { None };
        Self {
            root,
            host_owner,
            owner,
            mount,
            attempt: 0,
            host: window.window_handle(),
            input,
            button_focus: std::array::from_fn(|_| cx.focus_handle()),
            last_focus: None,
            saved: None,
            enabled: true,
            _subscription: subscription,
            baseline: None,
            shortcut,
            focus_requested: false,
            focus_request: None,
            ticket: None,
            footer_token: None,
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
            let mut input = InputState::new(window, cx).placeholder("Enter a shortcut");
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
        self.focus_requested = false;
        self.focus_request = None;
        self._subscription = cx.subscribe(&self.input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
    }

    pub fn busy(&self) -> bool {
        self.reading || self.ticket.is_some() || self.footer_token.is_some()
    }
    pub(super) fn attempt_is_current(&self, attempt: u64) -> bool {
        self.attempt == attempt
    }
    pub fn dirty(&self, cx: &App) -> bool {
        self.restart_draft(cx).is_some_and(|draft| draft.dirty())
    }

    pub(super) fn restart_draft(&self, cx: &App) -> Option<HotkeyRestartDraft> {
        let baseline = self.baseline.as_ref()?;
        let text = self.pending_text_sync.as_ref()
            .filter(|(receipt, _)| receipt.section_attempt_current(&self.mount, self.attempt))
            .map(|(_, text)| text.clone())
            .unwrap_or_else(|| self.input.read(cx).value().to_string());
        Some(HotkeyRestartDraft::new(self.shortcut, baseline.value().clone(), self.enabled, text))
    }
    pub fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.busy() && !self.reconciliation && self.baseline.is_some()
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
            || self.button_focus.iter().any(|focus| focus.is_focused(window))
    }
    fn queue_focus(&mut self, target: HotkeyFocus, window: &Window, cx: &mut Context<Self>) {
        let origin = window.focused(cx);
        let host = window.window_handle().window_id();
        let shortcut = self.shortcut;
        let weak = cx.weak_entity();
        // Navigation may still have RootWindow leased. Capture the initiating
        // focus now, then read the disclosure revision as that event settles.
        cx.defer(move |app| {
            let _ = weak.update(app, |view, cx| {
                if !view.focus_requested || view.shortcut != shortcut || host != view.host.window_id() {
                    return;
                }
                let Some(root) = view.root.upgrade() else { return };
                let editor = &root.read(cx).settings_editor;
                if editor.section_expanded(settings_editor::MainSection::Hotkeys) && !editor.attached_collapsed() {
                    view.focus_request = Some(FocusRequest { target, host, origin, disclosure: editor.disclosure_revision() });
                    cx.notify();
                }
            });
        });
    }

    pub fn focus_control(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus_target(HotkeyFocus::Chord, window, cx)
    }
    pub(super) fn focus_target(&mut self, target: HotkeyFocus, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_focus() {
            if self.focus_requested { self.queue_focus(target, window, cx); }
            return false;
        }
        self.focus_requested = false;
        self.focus_request = None;
        if let Some(shortcut) = target.enable_target(self.shortcut, self.enabled) {
            self.button_focus[HotkeyButton::Enable(shortcut).slot()].focus(window, cx);
        } else {
            self.input.focus_handle(cx).focus(window, cx);
        }
        true
    }
    pub fn retire(&mut self) {
        self.owner.retire();
        self.wake.close();
    }
    pub fn cancel_pending(&self) {
        self.request_cancel();
    }

    fn request_cancel(&self) -> bool {
        self.ticket.as_ref().is_some_and(|ticket| ticket.request_cancel())
            || self.footer_token.as_ref().is_some_and(|token| token.request_cancel())
    }

    fn clear_wait(&self, cx: &mut Context<Self>) {
        let section = cx.entity_id();
        let _ = self.root.update(cx, |root, cx| {
            if !root.settings_hotkey.as_ref().is_some_and(|view| view.entity_id() == section) { return; }
            if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
            if root.settings_editor.status.as_deref() == Some(WAIT) { root.settings_editor.status = None; }
            cx.notify();
        });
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

    fn read(&mut self, toggle: Option<ToggleIntent>, cx: &mut Context<Self>) {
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
            Settings::shortcut_edit_snapshots(path).map_err(|error| error.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let _ = view.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading || view.shortcut != shortcut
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
                view.clear_wait(cx);
                match result {
                    Ok(rows) => {
                        let baseline = rows[row_index(shortcut)].clone();
                        let text = baseline.value().clone().unwrap_or_default();
                        view.enabled = shortcut.is_none() || baseline.value().is_some();
                        if let Some(intent) = toggle {
                            if let Some(enabled) = intent.apply(&baseline) {
                                view.enabled = enabled;
                            } else {
                                view.status = Some("The saved shortcut changed. Review it before toggling again.".into());
                            }
                        }
                        view.input.update(cx, |input, cx| input.set_readonly(view.reconciliation || !view.enabled, cx));
                        view.pending_text_sync = Some((receipt, text));
                        view.saved = Some(rows);
                        view.baseline = Some(baseline);
                    }
                    Err(error) => {
                        view.focus_requested = false;
                        view.focus_request = None;
                        view.status = Some(format!("Could not read hotkeys: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn project_shortcut(root: &mut RootWindow, snapshot: &ShortcutEditSnapshot) {
        let mut lines = root.quick_help_hotkeys.to_vec();
        match snapshot {
            ShortcutEditSnapshot::Launcher(snapshot) => {
                if let Some(line) = lines.first_mut() {
                    line.chord = snapshot.value.clone().unwrap_or_else(|| "F2".into());
                }
            }
            ShortcutEditSnapshot::Stock(snapshot) if snapshot.shortcut == StockShortcut::QuickHelp => {
                lines.retain(|line| line.label != "Help overlay");
                if let Some(chord) = snapshot.value.clone() {
                    lines.insert(1.min(lines.len()), QuickHelpHotkeyLine { label: "Help overlay".into(), chord });
                }
            }
            _ => {}
        }
        root.quick_help_hotkeys = lines.into();
    }

    fn accept_shortcut(&mut self, receipt: settings_editor::SettingsOperationReceipt, snapshot: ShortcutEditSnapshot) {
        let text = snapshot.value().clone().unwrap_or_default();
        self.pending_text_sync = Some((receipt, text));
        if let Some(rows) = &mut self.saved {
            rows[row_index(self.shortcut)] = snapshot.clone();
        }
        self.baseline = Some(snapshot);
        if let Ok(mut proof) = self.proof.lock() { *proof = None; }
        let state = if self.enabled { "active" } else { "disabled" };
        self.status = Some(format!("{} saved and {state}.", chord_label(self.shortcut)));
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::RoutePlan>, String> {
        use multi_launcher::settings::{MainRouteEdit, MainRouteSnapshot, ScopedSettingsError};

        if self.reconciliation {
            return Err(format!("Check saved and active shortcuts. {RECOVERY}"));
        }
        if self.busy() { return Err(WAIT.into()); }
        let Some(draft) = self.restart_draft(cx).filter(HotkeyRestartDraft::dirty) else {
            return Ok(None);
        };
        let stale = "The shortcut editor changed. Retry Save.";
        if !self.current(window, cx) || window.has_active_dialog(cx) {
            return Err(stale.into());
        }
        self.sync_pending_text(window, cx);
        let baseline = self.baseline.clone().ok_or(stale)?;
        let expected = draft.checked_replacement(&baseline)?;
        if expected.value() == baseline.value() {
            self.input.update(cx, |input, cx| {
                input.set_value(baseline.value().clone().unwrap_or_default(), window, cx)
            });
            cx.notify();
            return Ok(None);
        }
        let root = self.root.upgrade().ok_or(stale)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if !state.settings_hotkey.as_ref().is_some_and(|view| view.entity_id() == section) {
            return Err(stale.into());
        }
        let turn = state.invocation.turn().ok_or("Launcher listener is unavailable.")?;
        if !turn.current() || !turn.matches_shortcut(&baseline) {
            return Err(format!("Saved and active shortcuts differ. {RECOVERY}"));
        }
        let generation = turn.generation();
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            section, self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(stale)?;
        let freeze = cx.entity();
        let current = freeze.clone();
        let reconcile = freeze.clone();
        let settle = freeze.clone();
        let operation = receipt.clone();
        let prior = baseline.clone();
        let owner = state.invocation.clone();
        Ok(Some(settings_footer::RoutePlan {
            edit: MainRouteEdit::Shortcut(baseline.clone(), expected.value().clone()),
            freeze: Box::new(move |token, app| {
                freeze.update(app, |view, cx| {
                    view.attempt = attempt;
                    view.footer_token = Some(token.clone());
                    if let Ok(mut proof) = view.proof.lock() {
                        *proof = Some(RecoveryProof { baseline, generation, request_id: token.id() });
                    }
                    view.input.update(cx, |input, cx| input.set_readonly(true, cx));
                    view.status = Some(format!("Saving {}…", chord_label(view.shortcut)));
                    cx.notify();
                });
            }),
            current: Box::new(move |request, app| {
                let view = current.read(app);
                operation.host_current(&view.host_owner, section, &view.mount, view.attempt, view.host.window_id())
                    && view.footer_token.as_ref().is_some_and(|token| token.id() == request)
                    && view.baseline.as_ref() == Some(&prior)
                    && view.restart_draft(app).as_ref() == Some(&draft)
                    && root.read(app).settings_hotkey.as_ref().is_some_and(|active| active.entity_id() == section)
            }),
            verify: Box::new(move |snapshot, applied, _| {
                matches!(snapshot, MainRouteSnapshot::Shortcut(row)
                    if expected.matches_written_shortcut(row) && owner.matches_shortcut_at(applied, row))
            }),
            reconcile: Box::new(move |message, app| {
                reconcile.update(app, |view, cx| {
                    if view.attempt == attempt && view.footer_token.is_some() {
                        view.reconciliation = true;
                        view.reconciliation_owner.store(true, Ordering::Release);
                        view.status = Some(message.to_owned());
                        cx.notify();
                    }
                });
            }),
            settle: Box::new(move |request, result, app| {
                // Release this request even when the initiating window has closed.
                settle.update(app, |view, cx| {
                    if !view.footer_token.as_ref().is_some_and(|token| token.id() == request) {
                        return;
                    }
                    view.footer_token = None;
                    let uncertain = match result {
                        Ok(MainRouteSnapshot::Shortcut(row)) => {
                            let _ = view.root.update(cx, |root, cx| {
                                Self::project_shortcut(root, &row);
                                cx.notify();
                            });
                            view.accept_shortcut(receipt, row);
                            false
                        }
                        Ok(_) => {
                            view.status = Some(format!("Unexpected shortcut receipt. {RECOVERY}"));
                            true
                        }
                        Err(error) => {
                            let uncertain = matches!(error, ScopedSettingsError::CommittedUnverified(_));
                            view.status = Some(if uncertain { format!("{error} {RECOVERY}") } else { error.to_string() });
                            uncertain
                        }
                    };
                    if !uncertain && let Ok(mut proof) = view.proof.lock() {
                        *proof = None;
                    }
                    view.reconciliation = uncertain;
                    view.reconciliation_owner.store(uncertain, Ordering::Release);
                    view.input.update(cx, |input, cx| input.set_readonly(uncertain || !view.enabled, cx));
                    view.clear_wait(cx);
                    cx.notify();
                });
            }),
        }))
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
        let desired = if self.enabled {
            match checked_chord(self.shortcut, self.input.read(cx).value().as_str()) {
                Ok(text) => Some(text.to_owned()),
                Err(message) => {
                    self.status = Some(message.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        if baseline.value() == &desired {
            self.input.update(cx, |input, cx| {
                input.set_value(baseline.value().clone().unwrap_or_default(), window, cx)
            });
            self.status = Some(format!("{} is unchanged.", chord_label(self.shortcut)));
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
                "Saved and active shortcuts differ. {RECOVERY}"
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
        self.status = Some(if self.shortcut.is_none() {
            "Saving launcher hotkey…".into()
        } else {
            format!("Saving {}…", chord_label(self.shortcut))
        });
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
                                        Self::project_shortcut(root, &ack.snapshot);
                                        cx.notify();
                                    }
                                    terminal_hotkey = Some((active, result.clone(), ticket_id));
                                });
                            }
                            if operation_current {
                                view.reconciliation = reconciliation_required;
                                view.reconciliation_owner.store(reconciliation_required, Ordering::Release);
                                view.input.update(cx, |input, cx| input.set_readonly(reconciliation_required || !view.enabled, cx));
                            }
                            match result {
                                Ok(ack) => {
                                    let active = terminal_hotkey.as_ref().is_some_and(|(active, _, _)| *active);
                                    if operation_current {
                                        if active {
                                            view.accept_shortcut(receipt.clone(), ack.snapshot);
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
                    if done && operation_current { view.clear_wait(cx); }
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
                view.clear_wait(cx);
                match result {
                    Ok(()) => {
                        view.reconciliation = false;
                        view.reconciliation_owner.store(false, Ordering::Release);
                        view.input.update(cx, |input, cx| input.set_readonly(!view.enabled, cx));
                        if let Some(rows) = &mut view.saved {
                            rows[row_index(view.shortcut)] = proof.baseline.clone();
                        }
                        view.baseline = Some(proof.baseline);
                        if let Ok(mut saved) = view.proof.lock() {
                            *saved = None;
                        }
                        view.status = Some("The saved and active prior shortcut are confirmed. You can retry the edit.".into());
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
        if self.can_focus() && let Some(request) = self.focus_request.take() {
            self.focus_requested = false;
            if request.host == window.window_handle().window_id() && request.origin == window.focused(cx)
                && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && self.current(window, cx)
                && self.root.upgrade().is_some_and(|root| {
                    let editor = &root.read(cx).settings_editor;
                    editor.disclosure_revision() == request.disclosure && !editor.attached_collapsed()
                        && editor.section_expanded(settings_editor::MainSection::Hotkeys)
                })
            {
                self.focus_target(request.target, window, cx);
            }
        }
        let focus = window.focused(cx);
        let changed = self.last_focus != focus;
        self.last_focus = focus;
        let reveal = self.last_focus.as_ref().filter(|_| changed);
        let busy = self.busy();
        let can_switch = !busy && !self.reconciliation && !self.dirty(cx);
        let editable = !busy && !self.reconciliation && self.baseline.is_some();
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = settings_editor::MainSection::Hotkeys;
        let button = |role: HotkeyButton, enabled: bool, control: Button| {
            let focus = &self.button_focus[role.slot()];
            let control = settings_editor::jump::field(
                jump.as_ref().filter(|_| enabled), section, role.order(), TargetKind::Button,
                focus.clone(), control.track_focus(focus).disabled(!enabled), cx,
            );
            self.reveal_field(div().child(control), focus, reveal, cx)
        };
        let mount = self.mount.clone();
        div()
            .id("settings-launcher-hotkey")
            .flex()
            .flex_col()
            .gap_2()
            .child(self.render_rows(jump.as_ref(), editable, can_switch, reveal, cx))
            .child(
                button(HotkeyButton::Directory, true, Button::new("settings-hotkey-directory")
                    .label("Open Hotkey Directory")
                    .on_click(cx.listener(|view, _, window, cx| {
                        let _ = view.root.update(cx, |root, cx| root.open_hotkey_directory(window, cx));
                    }))),
            )
            .child(Label::new("Search configured shortcuts, see reported status and conflicts, and open the current owning editor.")
                .id("settings-hotkey-directory-help").whitespace_normal())
            .when(!busy && !self.reconciliation && self.baseline.is_none(), |panel| {
                panel.child(button(HotkeyButton::Retry, true, Button::new("settings-hotkey-read-retry")
                    .label("Retry reading hotkeys")
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.current(window, cx) && !view.reconciliation && view.baseline.is_none() {
                            view.status = None;
                            view.read(None, cx);
                        }
                    }))))
            })
            .child(
                button(HotkeyButton::Save, editable, Button::new("settings-launcher-hotkey-save")
                    .label("Save hotkey")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) {
                            view.save(window, cx);
                        }
                    }))),
            )
            .when(self.ticket.is_some() || self.footer_token.is_some(), |panel| {
                panel.child(
                    button(HotkeyButton::Cancel, true, Button::new("settings-launcher-hotkey-cancel-save")
                        .label("Cancel hotkey save")
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.current(window, cx)
                                && (view.ticket.is_some() || view.footer_token.is_some())
                            {
                                view.status = Some(
                                    if view.request_cancel() {
                                        "Cancelling hotkey save…"
                                    } else {
                                        "The hotkey commit is already settling."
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
        view.update(cx, |view, cx| {
            if !view.select_stock(Some(shortcut), true, cx) { return false; }
            view.focus_control(window, cx);
            true
        })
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
        window.defer(cx, move |_, app| view.update(app, |view, cx| view.read(None, cx)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_footer_route_shortcuts_require_exact_row_and_typed_replacement() {
        use super::{HotkeyRestartDraft, Settings, StockShortcut::*, shortcut_of};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"hotkey":"F2","quit_hotkey":"F9","help_hotkey":"F9","recording_stop_hotkey":"F10"}"#).unwrap();
        let rows = Settings::shortcut_edit_snapshots(&path).unwrap();
        let draft = |index: usize, enabled, text: &str| HotkeyRestartDraft::new(
            shortcut_of(&rows[index]), rows[index].value().clone(), enabled, text.to_owned(),
        );
        let launcher = draft(0, true, " Ctrl+F8 ").checked_replacement(&rows[0]).unwrap();
        assert_eq!(launcher.value().as_deref(), Some("Ctrl+F8"));
        assert!(draft(0, true, "").checked_replacement(&rows[0]).is_err());
        assert!(draft(1, false, "F9").checked_replacement(&rows[2]).is_err());
        let disabled = draft(2, false, "F9").checked_replacement(&rows[2]).unwrap();
        assert_eq!(shortcut_of(&disabled), Some(QuickHelp));
        assert!(disabled.value().is_none());
        assert!(draft(3, true, "Ctrl+Escape").checked_replacement(&rows[3]).is_err());
        std::fs::write(&path, r#"{"hotkey":"Ctrl+F8","help_hotkey":null}"#).unwrap();
        let saved = Settings::shortcut_edit_snapshots(&path).unwrap();
        assert_eq!(launcher, saved[0]);
        assert_eq!(disabled, saved[2]);
    }

    #[test]
    fn hotkey_search_enable_is_distinct_from_the_enabled_chord() {
        use super::{HotkeyFocus::*, StockShortcut::*};
        for shortcut in [Quit, QuickHelp, RecordingStop] {
            let row = Some(shortcut);
            assert_eq!(Enable.enable_target(row, true), row);
            assert_eq!(Enable.enable_target(row, false), row);
            assert_eq!(Chord.enable_target(row, false), row);
            assert_eq!(Chord.enable_target(row, true), None);
        }
        assert_eq!(Chord.enable_target(None, false), None);
    }

    #[test]
    fn hotkey_jump_retains_distinct_slots_for_each_enable_and_chord_in_stock_order() {
        use super::{HotkeyButton::*, StockShortcut::*};
        let controls = [
            Chord(None), Enable(Quit), Chord(Some(Quit)), Enable(QuickHelp), Chord(Some(QuickHelp)),
            Enable(RecordingStop), Chord(Some(RecordingStop)), Directory, Save, Cancel, Reconcile, Retry,
        ];
        assert_eq!(controls.map(|role| role.slot()), std::array::from_fn(|index| index));
        assert_eq!(controls.map(|role| role.order()), std::array::from_fn(|index| index as u16 + 1));
    }

    #[test]
    fn disabled_hotkeys_preserve_input_but_enabled_blank_is_dirty_and_invalid() {
        use super::{HotkeyRestartDraft, StockShortcut::*, checked_chord};
        let draft = |enabled, text: &str| HotkeyRestartDraft::new(Some(Quit), None, enabled, text.to_owned());
        assert!(!draft(false, "").dirty());
        assert!(draft(true, "").dirty());
        assert!(checked_chord(Some(Quit), "  ").is_err());
        let text = "Ctrl+F9";
        assert!(!draft(false, text).dirty());
        assert_eq!(draft(true, text).desired.as_deref(), Some(text));
        assert!(HotkeyRestartDraft::new(Some(QuickHelp), Some("F1".into()), false, "F1".into()).dirty());
        assert!(!HotkeyRestartDraft::new(None, None, true, String::new()).dirty());
        assert!(checked_chord(Some(RecordingStop), "Ctrl+Escape").is_err());
        assert_eq!(checked_chord(Some(RecordingStop), " Ctrl+F9 "), Ok("Ctrl+F9"));
    }

    #[test]
    fn inactive_enable_intent_requires_the_exact_observed_row() {
        use super::{Settings, ToggleIntent, row_index, shortcut_of, StockShortcut::*};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"quit_hotkey":null,"help_hotkey":null}"#).unwrap();
        let rows = Settings::shortcut_edit_snapshots(&path).unwrap();
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row_index(shortcut_of(row)), index);
        }
        let old = &rows[row_index(Some(Quit))];
        let intent = ToggleIntent { observed: old.clone(), enabled: true };
        assert_eq!(intent.apply(old), Some(true));
        assert_eq!(intent.apply(&rows[row_index(Some(QuickHelp))]), None);
        std::fs::write(&path, r#"{"quit_hotkey":"F10","help_hotkey":null}"#).unwrap();
        let changed = Settings::shortcut_edit_snapshots(&path).unwrap();
        assert_eq!(intent.apply(&changed[row_index(Some(Quit))]), None);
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
