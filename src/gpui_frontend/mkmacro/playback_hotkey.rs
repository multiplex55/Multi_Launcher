//! A local editor for the selected macro's playback shortcut and window scope.
use super::*;
use multi_launcher::mkmacro::{MkHotkey, MkHotkeyScope, MkWindowMatcher};
use multi_launcher::mkmacro::hotkeys::{HotkeyDiagnosticSeverity, validate_hotkeys};

pub(super) struct Editor {
    id: u64,
    mount: utility_mount::MountReceipt,
    selection: Arc<()>,
    original_key: Option<MkHotkey>,
    original_scope: MkHotkeyScope,
    key: Option<MkHotkey>,
    scoped: bool,
    matcher: [Entity<InputState>; 4],
    capture: Option<Capture>,
    focus: FocusHandle,
    error: Option<String>,
    windows: Option<Vec<multi_launcher::mkmacro::windows::WindowCandidate>>,
    window_request: Option<Arc<()>>,
}

struct Capture {
    phase: CapturePhase,
    _keys: Subscription,
    _activation: Subscription,
}

enum CapturePhase {
    Waiting,
    Held { primary: String, vk: Option<u16> },
}

impl CapturePhase {
    fn held(&self) -> bool { matches!(self, Self::Held { .. }) }

    fn released_by(&self, key: &str) -> bool {
        matches!(self, Self::Held { primary, .. } if primary == key)
    }

    fn released_on_activation(&self, down: impl FnOnce(u16) -> Option<bool>) -> bool {
        matches!(self, Self::Held { vk: Some(vk), .. } if down(*vk) == Some(false))
    }
}

enum Press {
    Pass,
    Consume,
    Cancel,
    Chord(MkHotkey),
}

fn capture_press(phase: &mut CapturePhase, key: &str, modifiers: Modifiers) -> Press {
    if let CapturePhase::Held { primary, .. } = phase {
        return if primary == key { Press::Consume } else { Press::Pass };
    }
    if key == "escape" {
        *phase = CapturePhase::Held {
            primary: key.into(),
            vk: multi_launcher::mkmacro::virtual_key(&multi_launcher::mkmacro::MkKey::Escape),
        };
        return Press::Cancel;
    }
    let Some(chord) = recording_controls::captured_key(key, modifiers) else { return Press::Consume; };
    *phase = CapturePhase::Held { primary: key.into(), vk: multi_launcher::mkmacro::virtual_key(&chord.key) };
    Press::Chord(chord)
}

fn apply_hotkey(
    document: &mut MkMacroDocument,
    id: u64,
    original_key: &Option<MkHotkey>,
    original_scope: &MkHotkeyScope,
    key: Option<MkHotkey>,
    scope: MkHotkeyScope,
) -> Result<(), &'static str> {
    if key.as_ref().is_some_and(|key| {
        use multi_launcher::mkmacro::{is_modifier, key_validation_error, virtual_key};
        is_modifier(&key.key) || key_validation_error(&key.key).is_some()
            || virtual_key(&key.key).is_none_or(|vk| vk == 0)
            || key.modifiers.iter().any(|modifier| !is_modifier(modifier))
    }) {
        return Err("Choose a supported primary key and modifiers.");
    }
    if let MkHotkeyScope::ActiveWindow(matcher) = &scope {
        multi_launcher::mkmacro::validation::validate_window_matcher(matcher)
            .map_err(|_| "Enter at least one valid window criterion.")?;
    }
    if document.macros.iter().filter(|item| item.id == id).count() != 1 {
        return Err("The macro was removed or its ID is ambiguous.");
    }
    let item = document.macros.iter_mut().find(|item| item.id == id).ok_or("The macro was removed.")?;
    if &item.hotkey != original_key || &item.hotkey_scope != original_scope {
        return Err("The macro hotkey changed. Cancel and reopen the editor.");
    }
    item.hotkey = key;
    item.hotkey_scope = scope;
    Ok(())
}

impl Manager {
    pub(super) fn open_playback_hotkey(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.authoring_unblocked(cx) || self.playback_hotkey.is_some()
            || !self.live(&self.mount, window) || self.selected != Some(id)
        { return; }
        let Some(item) = self.selected() else { return; };
        let key = item.hotkey.clone();
        let scope = item.hotkey_scope.clone();
        let matcher = match &scope {
            MkHotkeyScope::ActiveWindow(matcher) => matcher.clone(),
            MkHotkeyScope::AnyWindow => MkWindowMatcher::default(),
        };
        let values = [matcher.title, matcher.title_regex, matcher.process, matcher.class];
        let inputs = values.map(|value| cx.new(|cx| {
            InputState::new(window, cx).default_value(value.unwrap_or_default())
        }));
        for (index, input) in inputs.iter().enumerate() {
            cx.subscribe_in(input, window, move |view, input, event: &gpui_kit::component::input::InputEvent, window, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    if index < 2 && !input.read(cx).value().is_empty()
                        && let Some(editor) = view.playback_hotkey.as_ref()
                        && &editor.matcher[index] == input
                    {
                        let other = editor.matcher[1 - index].clone();
                        if !other.read(cx).value().is_empty() {
                            other.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                    }
                    cx.notify();
                }
            }).detach();
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.playback_hotkey = Some(Editor {
            id, mount: self.mount.clone(), selection: self.step_selection_epoch.clone(),
            original_key: key.clone(), original_scope: scope.clone(), key,
            scoped: matches!(scope, MkHotkeyScope::ActiveWindow(_)),
            matcher: inputs, capture: None, focus, error: None, windows: None, window_request: None,
        });
        self.playback_lifetime.shortcuts.disarm(&self.mount);
        cx.notify();
    }

    pub(super) fn cancel_playback_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.playback_hotkey.as_ref().and_then(|editor| editor.capture.as_ref())
            .is_some_and(|capture| capture.phase.held()) { return; }
        self.playback_hotkey = None;
        cx.notify();
    }

    fn start_playback_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.playback_hotkey.as_ref() else { return; };
        if !self.live(&editor.mount, window) || self.host != window.window_handle()
            || !window.is_window_active() || editor.capture.as_ref().is_some_and(|c| c.phase.held())
        { return; }
        let focus = editor.focus.clone();
        focus.focus(window, cx);
        self.playback_lifetime.shortcuts.disarm(&self.mount);
        let owner = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if owner.update(cx, |view, cx| view.handle_playback_capture(&event.keystroke, window, cx)).unwrap_or(false) {
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() && view.host == window.window_handle()
                && view.playback_hotkey.as_ref().is_some_and(|editor| view.live(&editor.mount, window)
                    && editor.capture.as_ref().is_some_and(|capture| capture.phase.released_on_activation(recording_controls::primary_down)))
            {
                if let Some(editor) = view.playback_hotkey.as_mut() { editor.capture = None; }
                cx.notify();
            }
        });
        if let Some(editor) = self.playback_hotkey.as_mut() {
            editor.window_request = None;
            editor.windows = None;
            editor.capture = Some(Capture { phase: CapturePhase::Waiting, _keys: keys, _activation: activation });
        }
        cx.notify();
    }

    fn handle_playback_capture(&mut self, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.playback_hotkey.as_ref() else { return false; };
        if self.host != window.window_handle() || !self.live(&editor.mount, window) || !window.is_window_active() {
            return false;
        }
        let Some(capture) = editor.capture.as_ref() else { return false; };
        if !capture.phase.held() && !editor.focus.is_focused(window) {
            if let Some(editor) = self.playback_hotkey.as_mut() { editor.capture = None; }
            cx.notify();
            return false;
        }
        let Some(editor) = self.playback_hotkey.as_mut() else { return false; };
        let Some(capture) = editor.capture.as_mut() else { return false; };
        let consumed = match capture_press(&mut capture.phase, &key.key, key.modifiers) {
            Press::Pass => false,
            Press::Consume | Press::Cancel => true,
            Press::Chord(chord) => { editor.key = Some(chord); editor.error = None; true }
        };
        if consumed { cx.notify(); }
        consumed
    }

    fn release_playback_capture(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) {
        if self.host != window.window_handle() { return; }
        if self.playback_hotkey.as_ref().is_some_and(|editor| self.live(&editor.mount, window)
            && editor.capture.as_ref().is_some_and(|capture| capture.phase.released_by(key)))
        {
            if let Some(editor) = self.playback_hotkey.as_mut() { editor.capture = None; }
            cx.notify();
        }
    }

    fn choose_playback_window(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.playback_hotkey.as_mut() else { return; };
        if editor.capture.as_ref().is_some_and(|c| c.phase.held()) { return; }
        let request = Arc::new(());
        editor.window_request = Some(request.clone());
        editor.windows = None;
        editor.capture = None;
        editor.error = None;
        cx.spawn(async move |view, cx| {
            let result = cx.background_executor().spawn(async {
                multi_launcher::multi_manager::win::enumerate_top_level_windows()
                    .map(|windows| windows.into_iter().map(Into::into).collect::<Vec<_>>())
                    .map_err(|error| error.to_string())
            }).await;
            let _ = view.update(cx, |view, cx| {
                if !view.mount.is_current() || view.rehosting || !view.open { return; }
                let Some(editor) = view.playback_hotkey.as_mut() else { return; };
                if !editor.mount.matches(&view.mount) { return; }
                if !editor.window_request.as_ref().is_some_and(|current| Arc::ptr_eq(current, &request)) { return; }
                editor.window_request = None;
                match result {
                    Ok(windows) => editor.windows = Some(windows),
                    Err(error) => editor.error = Some(error),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn finish_playback_hotkey(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self.playback_hotkey.as_ref() else { return; };
        if editor.capture.as_ref().is_some_and(|capture| capture.phase.held()) { return; }
        if self.host != window.window_handle() || !window.is_window_active() || !self.live(&editor.mount, window)
            || !self.authoring_unblocked(cx) || !editor.mount.matches(&self.mount)
            || !Arc::ptr_eq(&editor.selection, &self.step_selection_epoch)
            || self.selected != Some(editor.id)
        { return; }
        if editor.matcher.iter().any(|input| input.read(cx).has_active_composition()) { return; }
        let values = editor.matcher.each_ref().map(|input| {
            let value = input.read(cx).value().to_string();
            (!value.trim().is_empty()).then_some(value)
        });
        let [title, title_regex, process, class] = values;
        let scope = if editor.scoped {
            MkHotkeyScope::ActiveWindow(MkWindowMatcher { title, title_regex, process, class })
        } else { MkHotkeyScope::AnyWindow };
        match apply_hotkey(&mut self.draft, editor.id, &editor.original_key, &editor.original_scope, editor.key.clone(), scope) {
            Ok(()) => self.cancel_playback_hotkey(cx),
            Err(error) => {
                if let Some(editor) = self.playback_hotkey.as_mut() { editor.error = Some(error.into()); }
                cx.notify();
            }
        }
    }

    pub(super) fn playback_hotkey_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(editor) = self.playback_hotkey.as_ref() else { return div().into_any_element(); };
        let held = editor.capture.as_ref().is_some_and(|c| c.phase.held());
        let waiting = editor.capture.as_ref().is_some_and(|c| matches!(c.phase, CapturePhase::Waiting));
        let mut panel = div().id("mkmacro-playback-hotkey-editor").size_full().overflow_y_scroll().flex().flex_col().gap_2().p_3()
            .track_focus(&editor.focus)
            .capture_key_up(cx.listener(|view, event: &KeyUpEvent, window, cx| {
                view.release_playback_capture(&event.keystroke.key, window, cx);
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if view.host == window.window_handle() && window.is_window_active()
                    && view.playback_hotkey.as_ref().is_some_and(|editor| view.live(&editor.mount, window) && editor.capture.is_none())
                    && event.keystroke.key == "escape" && !event.is_held
                    && event.keystroke.modifiers == Modifiers::default()
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    view.cancel_playback_hotkey(cx);
                }
            }))
            .child(Label::new("Macro playback hotkey"))
            .child(Button::new("capture-playback-hotkey").label(if waiting || held { "Press a key…" .into() } else {
                editor.key.as_ref().map(multi_launcher::mkmacro::hotkeys::canonical_hotkey).unwrap_or_else(|| "None".into())
            }).disabled(held).on_click(cx.listener(move |view, _, window, cx| {
                view.start_playback_capture(window, cx);
            })))
            .child(Button::new("clear-playback-hotkey").label("Clear")
                .disabled(held)
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(editor) = view.playback_hotkey.as_mut() {
                        if editor.capture.as_ref().is_some_and(|c| c.phase.held()) { return; }
                        editor.key = None; editor.capture = None; cx.notify();
                    }
                })))
            .child(Button::new("playback-hotkey-scope")
                .disabled(held)
                .label(if editor.scoped { "✓ Only activate when this window is active" } else { "Only activate when this window is active" })
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(editor) = view.playback_hotkey.as_mut() {
                        if editor.capture.as_ref().is_some_and(|c| c.phase.held()) { return; }
                        editor.scoped = !editor.scoped;
                        editor.capture = None;
                        editor.window_request = None;
                        editor.windows = None;
                        cx.notify();
                    }
                })));
        if editor.scoped {
            panel = panel.child(Button::new("choose-playback-window").label("Choose window…")
                .disabled(held)
                .on_click(cx.listener(|view, _, _, cx| view.choose_playback_window(cx))));
            for (label, input) in ["Window title", "Title regular expression", "Process", "Window class"].into_iter().zip(&editor.matcher) {
                panel = panel.child(Label::new(label)).child(Input::new(input).aria_label(label));
            }
            if editor.window_request.is_some() { panel = panel.child(Label::new("Loading windows…")); }
            if let Some(windows) = &editor.windows {
                if windows.is_empty() { panel = panel.child(Label::new("No windows found.")); }
                for (index, row) in windows.iter().enumerate() {
                    let row = row.clone();
                    let label = format!("{} · {}", row.title, row.executable);
                    panel = panel.child(Button::new(("playback-window", index)).label(label)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !window.is_window_active() || view.host != window.window_handle()
                                || !view.playback_hotkey.as_ref().is_some_and(|editor| view.live(&editor.mount, window))
                            { return; }
                            let Some(editor) = view.playback_hotkey.as_mut() else { return; };
                            let process = if row.executable.trim().is_empty() {
                                row.process_path.rsplit(['/', '\\']).next().unwrap_or_default().to_owned()
                            } else { row.executable.clone() };
                            let values = [row.title.clone(), String::new(), process, String::new()];
                            for (input, value) in editor.matcher.iter().zip(values) {
                                input.update(cx, |input, cx| input.set_value(value, window, cx));
                            }
                            editor.windows = None;
                            cx.notify();
                        })));
                }
            }
        }
        let mut candidate = (*self.draft).clone();
        let scope = if editor.scoped {
            let [title, title_regex, process, class] = editor.matcher.each_ref().map(|input| {
                let value = input.read(cx).value().to_string();
                (!value.trim().is_empty()).then_some(value)
            });
            MkHotkeyScope::ActiveWindow(MkWindowMatcher { title, title_regex, process, class })
        } else { MkHotkeyScope::AnyWindow };
        if apply_hotkey(&mut candidate, editor.id, &editor.original_key, &editor.original_scope, editor.key.clone(), scope).is_ok() {
            for diagnostic in validate_hotkeys(&candidate, &[]).into_iter().filter(|d| d.macro_id == editor.id) {
                let prefix = if diagnostic.severity == HotkeyDiagnosticSeverity::Error { "Error" } else { "Warning" };
                panel = panel.child(Label::new(format!("{prefix}: {}", diagnostic.message)));
            }
        }
        if let Some(error) = &editor.error { panel = panel.child(Label::new(error.clone())); }
        panel.child(Button::new("apply-playback-hotkey").label("Update draft").disabled(held || waiting)
            .on_click(cx.listener(|view, _, window, cx| view.finish_playback_hotkey(window, cx))))
            .child(Button::new("cancel-playback-hotkey").label("Cancel").disabled(held)
                .on_click(cx.listener(|view, _, _, cx| view.cancel_playback_hotkey(cx))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::MkKey;

    fn key(key: MkKey) -> Option<MkHotkey> {
        Some(MkHotkey { key, modifiers: vec![MkKey::Control] })
    }

    #[::core::prelude::v1::test]
    fn playback_capture_consumes_ctrl_g_and_escape_until_the_primary_is_released() {
        let mut phase = CapturePhase::Waiting;
        let Press::Chord(chord) = capture_press(&mut phase, "g", Modifiers { control: true, ..Default::default() }) else {
            panic!("Ctrl+G must be captured before the find key binding");
        };
        assert_eq!(chord.key, MkKey::Character("G".into()));
        assert_eq!(chord.modifiers, vec![MkKey::Control]);
        assert!(matches!(capture_press(&mut phase, "g", Modifiers::default()), Press::Consume));
        assert!(!phase.released_by("control"));
        assert!(phase.released_by("g"));
        assert!(!phase.released_on_activation(|_| Some(true)));
        assert!(phase.released_on_activation(|_| Some(false)));
        assert!(!phase.released_on_activation(|_| None));
        let mut phase = CapturePhase::Waiting;
        assert!(matches!(capture_press(&mut phase, "escape", Modifiers::default()), Press::Cancel));
        assert!(matches!(capture_press(&mut phase, "escape", Modifiers::default()), Press::Consume));
        assert!(phase.released_by("escape"));
    }

    #[::core::prelude::v1::test]
    fn playback_capture_mount_expires_on_rehost() {
        let owner = utility_mount::MountOwner::default();
        let source = owner.attach();
        let destination = owner.attach();
        assert!(!source.is_current());
        assert!(!source.matches(&destination));
        assert!(destination.is_current());
    }

    #[::core::prelude::v1::test]
    fn playback_hotkey_edits_preserve_disabled_macro_and_other_fields() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].enabled = false;
        document.macros[0].description = "Keep this".into();
        let before = document.clone();
        apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Function(8)), MkHotkeyScope::AnyWindow).unwrap();
        assert!(!document.macros[0].enabled);
        assert_eq!(document.macros[0].description, "Keep this");
        assert_eq!(document.macros[0].id, id);
        assert_eq!(document.macros[0].steps, before.macros[0].steps);
        assert!(apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Function(9)), MkHotkeyScope::AnyWindow).is_err());
    }

    #[::core::prelude::v1::test]
    fn playback_hotkey_rejects_invalid_and_deleted_targets_without_changes() {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let before = document.clone();
        assert!(apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Control), MkHotkeyScope::AnyWindow).is_err());
        assert!(apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Function(8)), MkHotkeyScope::ActiveWindow(MkWindowMatcher::default())).is_err());
        assert_eq!(document, before);
        document.macros.clear();
        assert!(apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Function(8)), MkHotkeyScope::AnyWindow).is_err());
    }

    #[::core::prelude::v1::test]
    fn duplicate_playback_hotkeys_use_shared_conflict_diagnostics() {
        let mut document = MkMacroDocument::default();
        let first = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        let second = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        for id in [first, second] {
            apply_hotkey(&mut document, id, &None, &MkHotkeyScope::AnyWindow,
                key(MkKey::Function(8)), MkHotkeyScope::AnyWindow).unwrap();
        }
        let diagnostics = validate_hotkeys(&document, &[]);
        assert!(diagnostics.iter().any(|d| d.macro_id == first && d.severity == HotkeyDiagnosticSeverity::Error));
        assert!(diagnostics.iter().any(|d| d.macro_id == second && d.severity == HotkeyDiagnosticSeverity::Error));
    }

    #[::core::prelude::v1::test]
    fn playback_hotkey_draft_waits_for_checked_save_and_rejects_concurrent_save() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = multi_launcher::mkmacro::MkMacroStore::open(dir.path()).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let mut initial = baseline.document().as_ref().clone();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut initial, None).unwrap();
        let baseline = store.save_authoring(&baseline, initial).unwrap();
        let mut draft = baseline.document().as_ref().clone();
        apply_hotkey(&mut draft, id, &None, &MkHotkeyScope::AnyWindow,
            key(MkKey::Function(8)), MkHotkeyScope::AnyWindow).unwrap();
        assert!(store.snapshot().macros[0].hotkey.is_none());
        let saved = store.save_authoring(&baseline, draft.clone()).unwrap();
        assert_eq!(saved.document().macros[0].hotkey, key(MkKey::Function(8)));
        assert!(store.save_authoring(&baseline, draft).is_err());
        assert_eq!(store.snapshot().macros[0].hotkey, key(MkKey::Function(8)));
    }
}
