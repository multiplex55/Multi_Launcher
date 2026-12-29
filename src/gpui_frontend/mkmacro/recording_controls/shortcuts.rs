//! Recorder edges are sampled by the shared poller. The root event pump wakes
//! the owning Manager, which rechecks the arm before invoking toolbar commands.
use super::*;
use multi_launcher::mkmacro::{
    MkKey, MkMacroSettings,
    recorder_hotkeys::{RecorderControlAction as Action, RecorderHotkeyService},
};
use std::sync::{Mutex, OnceLock, mpsc::Sender};

#[derive(Default)]
pub(in crate::gpui_frontend::mkmacro) struct Shortcuts {
    wake: OnceLock<Sender<()>>,
    service: OnceLock<RecorderHotkeyService>,
    inbox: Arc<Mutex<Inbox>>,
}

#[derive(Default)]
struct Inbox {
    arm: Option<Arc<Arm>>,
    pending: std::collections::VecDeque<Edge>,
    validating: bool,
}

impl Inbox {
    fn begin_validation(&mut self) -> Option<Edge> {
        if self.validating {
            return None;
        }
        let edge = self.pending.pop_front()?;
        self.validating = true;
        Some(edge)
    }

    fn finish_validation(&mut self) -> bool {
        self.validating = false;
        !self.pending.is_empty()
    }
}

#[derive(Clone)]
struct Arm {
    mount: utility_mount::MountReceipt,
    revision: Arc<()>,
    selection: Arc<()>,
    target: Option<RecordingTarget>,
    active: Option<(u64, Option<u64>)>,
    annotation: bool,
}

impl Arm {
    fn matches(&self, other: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&other.mount)
            && self.active == other.active
            && self.annotation == other.annotation
            && (self.active.is_some()
                || (self.target == other.target
                    && Arc::ptr_eq(&self.revision, &other.revision)
                    && Arc::ptr_eq(&self.selection, &other.selection)))
    }
}

struct Edge {
    arm: Arc<Arm>,
    route_revision: u64,
    action: Action,
    document: Arc<MkMacroDocument>,
}

impl Shortcuts {
    pub(in crate::gpui_frontend::mkmacro) fn route_receipt(
        &self,
    ) -> Result<Option<multi_launcher::mkmacro::hotkeys::MacroHotkeyReceipt>, String> {
        use multi_launcher::mkmacro::hotkeys::{MacroHotkeyAction, MacroRouteState};
        let Some(service) = self.service.get() else { return Ok(None); };
        let mut receipt = service.route_receipt()?;
        let inbox = self.inbox.lock().map_err(|_| "Recorder shortcut owner is unavailable".to_owned())?;
        let arm = inbox.arm.as_ref().filter(|arm| arm.mount.is_current());
        let mut routes = receipt.routes.to_vec();
        for route in &mut routes {
            if route.state == MacroRouteState::Active && arm.is_none_or(|arm| {
                (arm.annotation && matches!(route.action, MacroHotkeyAction::Recorder(Action::PauseResume | Action::Marker)))
                    || (route.action == MacroHotkeyAction::Recorder(Action::Toggle) && arm.active.is_none() && arm.target.is_none())
            }) { route.state = MacroRouteState::Unavailable; }
        }
        receipt.routes = routes.into();
        Ok(Some(receipt))
    }

    pub(in crate::gpui_frontend::mkmacro) fn bind(&self, wake: Sender<()>) {
        let _ = self.wake.set(wake);
    }

    fn install(&self, store: &Arc<MkMacroStore>) {
        let Some(wake) = self.wake.get() else { return };
        self.service.get_or_init(|| {
            let inbox = self.inbox.clone();
            let wake = wake.clone();
            RecorderHotkeyService::system_with_edges(
                store.clone(),
                Arc::new(move |action, document| {
                    let Ok(mut inbox) = inbox.lock() else { return };
                    let Some(arm) = inbox.arm.clone() else { return };
                    if !arm.mount.is_current()
                        || (action != Action::Toggle && (arm.annotation || arm.active.is_none()))
                    {
                        return;
                    }
                    let route_revision =
                        multi_launcher::paste_sequence::admission::physical_paste_bridge()
                            .route_revision();
                    inbox.pending.push_back(Edge {
                        arm,
                        action,
                        document: document.clone(),
                        route_revision,
                    });
                    drop(inbox);
                    let _ = wake.send(());
                }),
            )
        });
    }

    pub(in crate::gpui_frontend::mkmacro) fn disarm(&self, mount: &utility_mount::MountReceipt) {
        if let Ok(mut inbox) = self.inbox.lock()
            && inbox
                .arm
                .as_ref()
                .is_some_and(|arm| arm.mount.matches(mount))
        {
            inbox.arm = None;
            inbox.pending.clear();
            drop(inbox);
            multi_launcher::mkmacro::runtime::notify_shared_hotkey_routes_changed();
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn shutdown(&self) -> Result<(), String> {
        if let Ok(mut inbox) = self.inbox.lock() {
            *inbox = Inbox::default();
        }
        self.service
            .get()
            .map_or(Ok(()), RecorderHotkeyService::shutdown_checked)
    }
}

#[cfg(windows)]
pub(in crate::gpui_frontend) fn drain_recorder_shortcuts(
    root: &Entity<RootWindow>,
    cx: &mut AsyncApp,
) {
    root.update(cx, |root, cx| {
        let Some(manager) = root.mkmacro.clone() else {
            return;
        };
        let shortcuts = &root.mkmacro_playback.lifetime.shortcuts;
        let Some(edge) = shortcuts
            .inbox
            .lock()
            .ok()
            .and_then(|mut inbox| inbox.begin_validation())
        else {
            return;
        };
        let inbox = shortcuts.inbox.clone();
        let wake = shortcuts.wake.get().cloned();
        let host = manager.read(cx).host;
        let directory = root.app_data_root.clone();
        let path = root.settings_path.clone();
        cx.spawn(async move |_, cx| {
            let document = edge.document.clone();
            let action = edge.action;
            let allowed = cx
                .background_executor()
                .spawn(async move {
                    invocation_reconfigure::check_recorder_shortcut(
                        &directory, &path, &document, action,
                    )
                })
                .await;
            let _ = update_kit_window_content(host, &manager, cx, |view, window, cx| {
                view.deliver_recorder_shortcut(edge, allowed, window, cx);
            });
            // Wakes received while validation ran may have been consumed by
            // other root work. Only release the next edge after this delivery.
            if inbox
                .lock()
                .is_ok_and(|mut inbox| inbox.finish_validation())
                && let Some(wake) = wake
            {
                let _ = wake.send(());
            }
        })
        .detach();
    });
}

impl Manager {
    pub(in crate::gpui_frontend::mkmacro) fn record_toggle_capture_waiting(&self) -> bool {
        self.recording_controls.capture.as_ref().is_some_and(|capture| {
            capture.phase.waiting_property_toggle()
        })
    }

    pub(in crate::gpui_frontend::mkmacro) fn cancel_property_record_toggle(&mut self) {
        if self.record_toggle_capture_waiting() {
            self.recording_controls.capture = None;
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn reveal_recorder_shortcut(
        &mut self,
        setting: multi_launcher::hotkey::directory::MacroRecorderSetting,
        origin: CaptureOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        use multi_launcher::hotkey::directory::MacroRecorderSetting;
        let action = match setting {
            MacroRecorderSetting::RecordToggle => Action::Toggle,
            MacroRecorderSetting::PauseResume => Action::PauseResume,
            MacroRecorderSetting::Marker => Action::Marker,
        };
        let receipt = self.recording_controls.options.receipt().ok_or("Record Options is unavailable.")?;
        self.edit_recorder_shortcut(&receipt, action, false, origin, window, cx);
        if !self.recording_controls.capture.as_ref().is_some_and(|capture| {
            matches!(capture.phase, CapturePhase::Waiting(current, source) if current == action && source == origin)
        }) {
            return Err("The recorder shortcut cannot be edited while recording or busy.");
        }
        Ok(())
    }

    fn recorder_arm(&self) -> Option<Arm> {
        let state = &self.recording_controls;
        if !self.open
            || self.busy()
            || self.fenced()
            || self.playback_hotkey.is_some()
            || self.baseline.is_none()
            || state.capture.is_some()
            || !self.mount.is_current()
        {
            return None;
        }
        Some(Arm {
            mount: self.mount.clone(),
            revision: self.draft.revision().clone(),
            selection: self.step_selection_epoch.clone(),
            target: current_target(self),
            active: state
                .active
                .as_ref()
                .map(|active| (active.recording_id, active.pause_id)),
            annotation: state.annotation.is_some(),
        })
    }

    pub(in crate::gpui_frontend::mkmacro) fn publish_recorder_shortcuts(&self) {
        let Some(store) = &self.store else { return };
        let shortcuts = &self.playback_lifetime.shortcuts;
        shortcuts.install(store);
        let arm = self.recorder_arm();
        if let Ok(mut inbox) = shortcuts.inbox.lock() {
            if !inbox
                .arm
                .as_ref()
                .zip(arm.as_ref())
                .is_some_and(|(old, next)| old.matches(next))
            {
                inbox.arm = arm.map(Arc::new);
                drop(inbox);
                multi_launcher::mkmacro::runtime::notify_shared_hotkey_routes_changed();
            }
        }
    }

    fn deliver_recorder_shortcut(
        &mut self,
        edge: Edge,
        allowed: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(pair) = self.playback_lifetime.get().cloned() else {
            return;
        };
        let armed = self
            .playback_lifetime
            .shortcuts
            .inbox
            .lock()
            .ok()
            .is_some_and(|inbox| {
                inbox
                    .arm
                    .as_ref()
                    .is_some_and(|arm| Arc::ptr_eq(arm, &edge.arm))
            });
        if !armed
            || !self.live(&edge.arm.mount, window)
            || edge.route_revision
                != multi_launcher::paste_sequence::admission::physical_paste_bridge()
                    .route_revision()
            || !self
                .recorder_arm()
                .is_some_and(|arm| edge.arm.matches(&arm))
            || !Arc::ptr_eq(pair.store(), &store)
            || !Arc::ptr_eq(&store.snapshot(), &edge.document)
            || multi_launcher::mkmacro::runtime::record_stop_pending()
        {
            return;
        }
        let Some(snapshot) = pair.recorder().try_snapshot() else {
            return;
        };
        let Some(command) = command(&edge.arm, edge.action, &snapshot) else {
            return;
        };
        if let Err(error) = allowed {
            self.status = Some(format!("Recorder shortcut unavailable: {error}"));
            cx.notify();
            return;
        }
        let occurrence =
            multi_launcher::mkmacro::runtime::recorder_control_keys(&edge.document, edge.action);
        if occurrence.is_empty() {
            return;
        }
        let mount = edge.arm.mount.clone();
        let host = self.host;
        let field_host = self.field_host;
        match command {
            Command::Start => {
                let Some(target) = edge.arm.target else {
                    self.status = Some("Select a macro before starting recording".into());
                    cx.notify();
                    return;
                };
                self.start_recording(
                    StartReceipt {
                        mount,
                        host,
                        field_host,
                        store,
                        selected: target.macro_id,
                        target,
                        draft_revision: edge.arm.revision.clone(),
                        selection_epoch: edge.arm.selection.clone(),
                    },
                    occurrence,
                    window,
                    cx,
                );
            }
            Command::Stop(id) => self.stop_recording_for_review(
                &pair, id, occurrence, &mount, host, field_host, window, cx,
            ),
            Command::Pause(id) => {
                self.pause_recording(&pair, id, occurrence, &mount, host, field_host, window, cx)
            }
            Command::Resume(id, pause) => self.resume_recording(
                &pair, id, pause, occurrence, &mount, host, field_host, window, cx,
            ),
            Command::Marker(recording_id, pause_id) => self.request_recording_note(
                &annotation::Source {
                    pair,
                    recording_id,
                    pause_id,
                    mount,
                    host,
                    field_host,
                },
                annotation::Action::Marker,
                occurrence,
                window,
                cx,
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Start,
    Stop(u64),
    Pause(u64),
    Resume(u64, u64),
    Marker(u64, Option<u64>),
}

fn command(arm: &Arm, action: Action, snapshot: &RecorderSnapshot) -> Option<Command> {
    use RecorderRuntimeState::*;
    if arm.active != snapshot.recording_id.map(|id| (id, snapshot.pause_id))
        || (arm.annotation && action != Action::Toggle)
    {
        return None;
    }
    match (action, snapshot.state, arm.active) {
        (Action::Toggle, Idle, None) => Some(Command::Start),
        (Action::Toggle, Recording | Paused, Some((id, _))) => Some(Command::Stop(id)),
        (Action::PauseResume, Recording, Some((id, None))) => Some(Command::Pause(id)),
        (Action::PauseResume, Paused, Some((id, Some(pause)))) => Some(Command::Resume(id, pause)),
        (Action::Marker, Recording | Paused, Some((id, pause))) => Some(Command::Marker(id, pause)),
        _ => None,
    }
}

pub(super) struct Capture {
    phase: CapturePhase,
    _keys: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpui_frontend::mkmacro) enum CaptureOrigin {
    Options,
    Properties,
}

enum CapturePhase {
    Waiting(Action, CaptureOrigin),
    Held { primary: String, vk: Option<u16> },
}

impl CapturePhase {
    fn waiting_property_toggle(&self) -> bool {
        matches!(self, Self::Waiting(Action::Toggle, CaptureOrigin::Properties))
    }

    // GPUI may still pass an intercepted press to the raw key handler.
    // Both deliveries and key repeats must belong to this same capture.
    fn cancel_with_escape(&mut self) -> bool {
        match self {
            Self::Waiting(..) => {
                *self = Self::Held {
                    primary: "escape".into(),
                    vk: multi_launcher::mkmacro::virtual_key(&MkKey::Escape),
                };
                true
            }
            Self::Held { primary, .. } => primary == "escape",
        }
    }

    fn released_by(&self, key: &str) -> bool {
        matches!(self, Self::Held { primary, .. } if primary == key)
    }

    fn released_on_activation(&self, down: impl FnOnce(u16) -> Option<bool>) -> bool {
        matches!(self, Self::Held { vk: Some(vk), .. } if down(*vk) == Some(false))
    }
}

impl Capture {
    pub(super) fn held(&self) -> bool {
        matches!(self.phase, CapturePhase::Held { .. })
    }
}

fn binding(settings: &MkMacroSettings, action: Action) -> Option<&MkHotkey> {
    match action {
        Action::Toggle => Some(&settings.record_toggle_hotkey),
        Action::PauseResume => settings.recorder.pause_resume_hotkey.as_ref(),
        Action::Marker => settings.recorder.marker_hotkey.as_ref(),
    }
}

fn edit_binding(draft: &mut diagnostics::Draft, action: Action, value: Option<MkHotkey>) {
    if binding(&draft.settings, action) == value.as_ref() {
        return;
    }
    match action {
        Action::Toggle => {
            if let Some(value) = value {
                draft.settings.record_toggle_hotkey = value;
            }
        }
        Action::PauseResume => draft.settings.recorder.pause_resume_hotkey = value,
        Action::Marker => draft.settings.recorder.marker_hotkey = value,
    }
}

pub(in crate::gpui_frontend::mkmacro) fn captured_key(key: &str, modifiers: Modifiers) -> Option<MkHotkey> {
    let key = match key {
        "enter" => MkKey::Enter,
        "tab" => MkKey::Tab,
        "space" => MkKey::Space,
        "backspace" => MkKey::Backspace,
        "delete" => MkKey::Delete,
        "insert" => MkKey::Insert,
        "up" => MkKey::Up,
        "down" => MkKey::Down,
        "left" => MkKey::Left,
        "right" => MkKey::Right,
        "home" => MkKey::Home,
        "end" => MkKey::End,
        "pageup" => MkKey::PageUp,
        "pagedown" => MkKey::PageDown,
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
            MkKey::Character(key.to_ascii_uppercase())
        }
        _ => MkKey::Function(key.strip_prefix('f')?.parse().ok()?),
    };
    multi_launcher::mkmacro::virtual_key(&key)?;
    let modifiers = [
        (modifiers.control, MkKey::Control),
        (modifiers.alt, MkKey::Alt),
        (modifiers.shift, MkKey::Shift),
        (modifiers.platform, MkKey::Meta),
    ]
    .into_iter()
    .filter_map(|(down, key)| down.then_some(key))
    .collect();
    Some(MkHotkey { key, modifiers })
}

#[cfg(windows)]
pub(in crate::gpui_frontend::mkmacro) fn primary_down(vk: u16) -> Option<bool> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // One query for the exact captured key when its host regains activation.
    Some(unsafe { GetAsyncKeyState(i32::from(vk)) < 0 })
}

#[cfg(not(windows))]
pub(in crate::gpui_frontend::mkmacro) fn primary_down(_: u16) -> Option<bool> {
    None
}

impl Manager {
    pub(super) fn install_shortcut_capture_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .recording_controls
            .capture
            .as_ref()
            .is_some_and(Capture::held)
        {
            self.recording_controls.capture = None;
        }
        let mount = self.mount.clone();
        let host = self.host;
        let field_host = self.field_host;
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if window.is_window_active()
                && interaction_current(view, &mount, host, field_host, window)
                && view.release_inactive_capture()
            {
                cx.notify();
            }
        });
        self.recording_controls.capture_activation = Some(activation);
        // A transfer can finish after the destination already became active.
        if window.is_window_active() && self.live(&self.mount, window) {
            self.release_inactive_capture();
        }
    }

    fn release_inactive_capture(&mut self) -> bool {
        if self
            .recording_controls
            .capture
            .as_ref()
            .is_some_and(|capture| capture.phase.released_on_activation(primary_down))
        {
            self.recording_controls.capture = None;
            return true;
        }
        false
    }

    pub(in crate::gpui_frontend::mkmacro) fn release_recorder_shortcut(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .recording_controls
            .capture
            .as_ref()
            .is_some_and(|capture| capture.phase.released_by(key))
        {
            self.recording_controls.capture = None;
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn cancel_recorder_shortcut(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.host != window.window_handle() || !self.live(&self.mount, window) {
            return false;
        }
        let Some(capture) = &mut self.recording_controls.capture else {
            return false;
        };
        if !capture.phase.cancel_with_escape() {
            return false;
        }
        cx.notify();
        true
    }

    fn handle_recorder_shortcut_capture(
        &mut self,
        key: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.host != window.window_handle() {
            return false;
        }
        if key.key == "escape" {
            // Popover dismissal can restore focus to a Manager descendant.
            // Leave unrelated attached panes alone without discarding capture.
            return self.owns_focus(window, cx) && self.cancel_recorder_shortcut(window, cx);
        }
        // Key-up can be delayed by switching focus. Never rearm a saved
        // binding while its captured primary may still be held.
        if let Some(Capture {
            phase: CapturePhase::Held { primary, .. },
            ..
        }) = &self.recording_controls.capture
        {
            return *primary == key.key;
        }
        if !self.live(&self.mount, window)
            || !self.focus.is_focused(window)
            || self.busy()
            || self.close_prompt
            || self.child_blocks_manager(cx)
        {
            self.recording_controls.capture = None;
            cx.notify();
            return false;
        }
        let Some(capture) = &mut self.recording_controls.capture else {
            return false;
        };
        let CapturePhase::Waiting(action, _) = capture.phase else {
            return false;
        };
        let Some(chord) = captured_key(&key.key, key.modifiers) else {
            return true;
        };
        capture.phase = CapturePhase::Held {
            primary: key.key.clone(),
            vk: multi_launcher::mkmacro::virtual_key(&chord.key),
        };
        edit_binding(&mut self.draft, action, Some(chord));
        cx.notify();
        true
    }

    fn edit_recorder_shortcut(
        &mut self,
        receipt: &OptionsReceipt,
        action: Action,
        clear: bool,
        origin: CaptureOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .recording_controls
            .capture
            .as_ref()
            .is_some_and(Capture::held)
        {
            return;
        }
        let (recording, stopping) = record_options_capture_status(self);
        if !record_options_edit_admitted(
            receipt.current(self, window),
            !self.busy() && !self.fenced(),
            recording,
            stopping,
        ) {
            return;
        }
        self.close_record_options(receipt, window, cx);
        self.playback_lifetime.shortcuts.disarm(&self.mount);
        if clear {
            self.recording_controls.capture = None;
            edit_binding(&mut self.draft, action, None);
        } else {
            // GPUI resolves key bindings before raw key-down handlers. Intercept
            // on this host only so even Ctrl+G and Escape belong to capture.
            let owner = cx.weak_entity();
            let keys = cx.intercept_keystrokes(move |event, window, cx| {
                if owner
                    .update(cx, |view, cx| {
                        view.handle_recorder_shortcut_capture(&event.keystroke, window, cx)
                    })
                    .unwrap_or(false)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
            self.recording_controls.capture = Some(Capture {
                phase: CapturePhase::Waiting(action, origin),
                _keys: keys,
            });
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn recorder_hotkey_rows(
        &self,
        receipt: OptionsReceipt,
        cx: &mut Context<Self>,
    ) -> options::HotkeyRows {
        let settings = self.draft.settings.clone();
        let owner = cx.weak_entity();
        let capture = self
            .recording_controls
            .capture
            .as_ref()
            .and_then(|capture| match capture.phase {
                CapturePhase::Waiting(action, _) => Some(action),
                CapturePhase::Held { .. } => None,
            });
        let conflict = self.recorder_shortcut_conflict().map(str::to_owned);
        Rc::new(move |disabled, _| {
            let row = |id: &'static str, label: &'static str, action| {
                let edit = |clear| {
                    let owner = owner.clone();
                    let receipt = receipt.clone();
                    move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = owner.update(cx, |view, cx| {
                            view.edit_recorder_shortcut(&receipt, action, clear, CaptureOrigin::Options, window, cx);
                        });
                    }
                };
                let hotkey = binding(&settings, action);
                let text = if capture == Some(action) {
                    "Press a key…".to_owned()
                } else {
                    hotkey_label(hotkey)
                };
                div()
                    .id(format!("mkmacro-recorder-hotkey-row-{id}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(28.))
                    .child(Label::new(format!("{label}:")))
                    .child(
                        Button::new(format!("mkmacro-recorder-hotkey-{id}"))
                            .small()
                            .label(text)
                            .tab_stop(true)
                            .disabled(disabled)
                            .on_click(edit(false)),
                    )
                    .when(action != Action::Toggle, |row| {
                        row.child(
                            Button::new(format!("mkmacro-recorder-hotkey-clear-{id}"))
                                .small()
                                .label("Clear")
                                .tab_stop(true)
                                .disabled(disabled || hotkey.is_none())
                                .on_click(edit(true)),
                        )
                    })
                    .into_any_element()
            };
            [
                row("record-toggle", "Record Toggle", Action::Toggle),
                row("pause-resume", "Pause/Resume", Action::PauseResume),
                div()
                    .flex()
                    .flex_col()
                    .child(row("marker", "Marker", Action::Marker))
                    .children(conflict.as_ref().map(|message| {
                        Label::new(format!("Recorder hotkey conflict: {message}")).text_sm()
                    }))
                    .into_any_element(),
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> Arm {
        Arm {
            mount: utility_mount::MountOwner::default().attach(),
            revision: Arc::new(()),
            selection: Arc::new(()),
            target: None,
            active: None,
            annotation: false,
        }
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_property_hide_releases_only_waiting_property_toggle() {
        let mut phase = Some(CapturePhase::Waiting(Action::Toggle, CaptureOrigin::Properties));
        phase.take_if(|current| current.waiting_property_toggle());
        assert!(phase.is_none());
        let recaptured = phase.insert(CapturePhase::Waiting(Action::Toggle, CaptureOrigin::Properties));
        assert!(recaptured.cancel_with_escape());
        assert!(!recaptured.waiting_property_toggle());
        assert!(recaptured.released_by("escape"));
        for action in [Action::Toggle, Action::PauseResume, Action::Marker] {
            assert!(!CapturePhase::Waiting(action, CaptureOrigin::Options).waiting_property_toggle());
        }
        assert!(!CapturePhase::Held { primary: "f9".into(), vk: Some(0x78) }.waiting_property_toggle());
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_release_requires_the_captured_primary_including_escape() {
        let capture = CapturePhase::Held {
            primary: "f9".into(),
            vk: Some(0x78),
        };
        assert!(!capture.released_by("control"));
        assert!(!capture.released_by("k"));
        assert!(capture.released_by("f9"));
        assert!(!CapturePhase::Waiting(Action::Toggle, CaptureOrigin::Options).released_by("f9"));
        assert!(
            CapturePhase::Held {
                primary: "escape".into(),
                vk: Some(0x1B)
            }
            .released_by("escape")
        );
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_escape_cancels_once_and_consumes_repeated_manager_dispatch() {
        let mut capture = CapturePhase::Waiting(Action::PauseResume, CaptureOrigin::Options);
        assert!(capture.cancel_with_escape());
        assert!(capture.cancel_with_escape());
        assert!(!capture.released_by("control"));
        assert!(capture.released_by("escape"));
        let mut other_press = CapturePhase::Held {
            primary: "f8".into(),
            vk: Some(0x77),
        };
        assert!(!other_press.cancel_with_escape());
        assert!(other_press.released_by("f8"));
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_activation_only_rearms_after_the_exact_primary_is_up() {
        let capture = CapturePhase::Held {
            primary: "f9".into(),
            vk: Some(0x78),
        };
        assert!(!capture.released_on_activation(|vk| Some(vk == 0x78)));
        assert!(capture.released_on_activation(|vk| {
            assert_eq!(vk, 0x78);
            Some(false)
        }));
        assert!(!capture.released_on_activation(|_| None));
        let unmapped = CapturePhase::Held {
            primary: "other".into(),
            vk: None,
        };
        assert!(!unmapped.released_on_activation(|_| panic!("no physical key")));
        assert!(!CapturePhase::Waiting(Action::Marker, CaptureOrigin::Options).released_on_activation(|_| Some(false)));
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_validation_is_serial_and_retains_poller_order() {
        let mut inbox = Inbox::default();
        for action in [Action::Marker, Action::Toggle] {
            inbox.pending.push_back(Edge {
                action,
                arm: Arc::new(arm()),
                route_revision: 0,
                document: Arc::new(MkMacroDocument::default()),
            });
        }
        assert_eq!(inbox.begin_validation().unwrap().action, Action::Marker);
        assert!(inbox.begin_validation().is_none());
        assert!(inbox.finish_validation());
        assert_eq!(inbox.begin_validation().unwrap().action, Action::Toggle);
        assert!(!inbox.finish_validation());
        assert!(inbox.begin_validation().is_none());
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_rejects_replaced_selection_document_mount_recording_and_pause() {
        let mut current = arm();
        let mut stale = current.clone();
        stale.selection = Arc::new(());
        assert!(!stale.matches(&current));
        stale = current.clone();
        stale.revision = Arc::new(());
        assert!(!stale.matches(&current));
        assert!(!arm().matches(&current));
        let mut snapshot = RecorderSnapshot::default();
        assert_eq!(
            command(&current, Action::Toggle, &snapshot),
            Some(Command::Start)
        );
        snapshot.state = RecorderRuntimeState::Recording;
        snapshot.recording_id = Some(4);
        assert_eq!(command(&current, Action::Toggle, &snapshot), None);
        current.active = Some((4, None));
        assert_eq!(
            command(&current, Action::PauseResume, &snapshot),
            Some(Command::Pause(4))
        );
        assert_eq!(
            command(&current, Action::Marker, &snapshot),
            Some(Command::Marker(4, None))
        );
        snapshot.state = RecorderRuntimeState::Paused;
        snapshot.pause_id = Some(8);
        current.active = Some((4, Some(7)));
        assert_eq!(command(&current, Action::PauseResume, &snapshot), None);
        current.active = Some((4, Some(8)));
        assert_eq!(
            command(&current, Action::PauseResume, &snapshot),
            Some(Command::Resume(4, 8))
        );
        current.annotation = true;
        assert_eq!(command(&current, Action::PauseResume, &snapshot), None);
        assert_eq!(command(&current, Action::Marker, &snapshot), None);
        assert_eq!(
            command(&current, Action::Toggle, &snapshot),
            Some(Command::Stop(4))
        );
        snapshot.recording_id = Some(9);
        assert_eq!(command(&current, Action::Toggle, &snapshot), None);
    }

    #[::core::prelude::v1::test]
    fn recorder_shortcut_edits_are_draft_only_until_save_and_duplicates_remain_diagnostic() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let mut draft = diagnostics::Draft::default();
        draft.replace(baseline.document().as_ref().clone());
        let original = store.snapshot();
        let f9 = captured_key("f9", Modifiers::default()).unwrap();
        assert!(captured_key("escape", Modifiers::default()).is_none());
        assert!(captured_key("f25", Modifiers::default()).is_none());
        edit_binding(&mut draft, Action::PauseResume, Some(f9.clone()));
        assert!(
            multi_launcher::mkmacro::analyze_document(&draft)
                .diagnostics
                .iter()
                .any(|finding| finding.code == "duplicate_recorder_control_hotkey")
        );
        assert!(Arc::ptr_eq(&original, &store.snapshot()));
        let saved = store.save_authoring(&baseline, draft.clone()).unwrap();
        assert_eq!(
            binding(&store.snapshot().settings, Action::PauseResume),
            Some(&f9)
        );
        edit_binding(&mut draft, Action::PauseResume, None);
        let chord = captured_key(
            "k",
            Modifiers {
                control: true,
                shift: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(chord.modifiers, vec![MkKey::Control, MkKey::Shift]);
        edit_binding(&mut draft, Action::Marker, Some(chord.clone()));
        assert_eq!(binding(&store.snapshot().settings, Action::Marker), None);
        store.save_authoring(&saved, draft.clone()).unwrap();
        assert_eq!(
            binding(&store.snapshot().settings, Action::Marker),
            Some(&chord)
        );
        assert_eq!(
            binding(&store.snapshot().settings, Action::PauseResume),
            None
        );
    }
}
