//! One editing-key tap or Shift navigation chord from an explicit whole-editor Run.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkErrorPolicy,
    MkInvocation, MkMacro, MkMacroDocument,
    hotkeys::{compile_hotkey, primary_virtual_key},
    input::{checked_tap_key, shift_navigation},
};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn shift_binding_conflict(document: &MkMacroDocument, navigation: u32) -> bool {
    // Both pollers accept extra modifiers. The foreground can change before
    // polling, so include enabled window-scoped bindings as well as global ones.
    let settings = &document.settings;
    document
        .macros
        .iter()
        .filter(|item| item.enabled)
        .filter_map(|item| item.hotkey.as_ref())
        .chain(std::iter::once(&settings.record_toggle_hotkey))
        .chain(settings.recorder.pause_resume_hotkey.as_ref())
        .chain(settings.recorder.marker_hotkey.as_ref())
        .filter_map(compile_hotkey)
        .any(|(modifiers, primary)| {
            // Physical VK identity also covers persisted raw-key aliases,
            // including raw bindings triggered by the Shift down itself.
            modifiers.iter().all(|modifier| modifier == "SHIFT")
                && primary_virtual_key(&primary)
                    .is_some_and(|vk| vk == navigation || matches!(vk, 0x10 | 0xa0 | 0xa1))
        })
}

pub(super) fn check(document: &MkMacroDocument, id: u64) -> ExecResult {
    let mut matching = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matching.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matching.next().is_some()
        || !root.signature.parameters.is_empty()
        || !root.signature.outputs.is_empty()
        || root.playback.random_delay_ms != 0
        || root.playback.random_offset_px != 0
    {
        return Err(invalid(
            "Hotkey runs require an unambiguous whole macro without parameters, outputs, or random playback.",
        ));
    }
    let [step] = root.steps.as_slice() else {
        return Err(invalid("Hotkey runs require exactly one step."));
    };
    if !step.enabled
        || step.repeat != 1
        || step.delay_after_ms != 0
        || !matches!(step.on_error, MkErrorPolicy::Stop)
        || !matches!(&step.action, MkAction::Hotkey(keys)
            if matches!(keys.as_slice(), [key] if checked_tap_key(key).is_some())
                || shift_navigation(keys).is_some())
    {
        return Err(invalid(
            "Hotkey runs require one enabled, unrepeated, untimed editing-key tap or Shift plus an arrow, Home or End, with Stop on error.",
        ));
    }
    if let MkAction::Hotkey(keys) = &step.action
        && let Some(key) = shift_navigation(keys)
    {
        let vk = primary_virtual_key(key).ok_or_else(|| invalid("Unknown navigation key."))?;
        if shift_binding_conflict(document, vk) {
            return Err(invalid(
                "Shift navigation conflicts with a configured macro or recorder shortcut.",
            ));
        }
    }
    Ok(())
}

pub(super) fn compile(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(MkMacro, MkCompiledProgram)> {
    check(document, id)?;
    let root = document
        .macros
        .iter()
        .find(|item| item.id == id)
        .ok_or_else(|| invalid("The selected macro is missing."))?;
    let program =
        crate::mkmacro::invocation::compile_invocation_program(document, &MkInvocation::new(id))?;
    let plan = program
        .plan(id)
        .ok_or_else(|| invalid("The selected macro plan is missing."))?;
    let [instruction] = plan.instructions.as_ref() else {
        return Err(invalid(
            "The compiled hotkey plan must contain exactly one step.",
        ));
    };
    if instruction.step.as_ref() != &root.steps[0] {
        return Err(invalid(
            "The compiled hotkey differs from the reviewed step.",
        ));
    }
    Ok((root.clone(), program))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{
        Backends, ExecutionOptions, Executor, MkKey, MkMacroStore, MkStep, RunControl,
        input::{CheckedKeyboardInput, InputSink, KEYEVENTF_KEYUP_, RawInputEvent},
        runtime::{InvocationSource, MacroRuntime, PreparedExplicitRun, PreparedRecordingPreview},
    };
    use std::sync::{Arc, Mutex};

    fn document() -> MkMacroDocument {
        MkMacroDocument {
            macros: vec![MkMacro {
                id: 1,
                name: "Hotkey fixture".into(),
                description: String::new(),
                enabled: true,
                hotkey: None,
                hotkey_scope: Default::default(),
                folder_id: None,
                playback: Default::default(),
                signature: Default::default(),
                steps: vec![MkStep {
                    id: 1,
                    enabled: true,
                    breakpoint: false,
                    repeat: 1,
                    delay_after_ms: 0,
                    on_error: Default::default(),
                    metadata: Default::default(),
                    action: MkAction::Hotkey(vec![MkKey::Character("a".into())]),
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn rejects_other_chords_modifiers_hidden_steps_and_timing() {
        let doc = document();
        assert!(compile(&doc, 1).is_ok());
        assert!(PreparedExplicitRun::required_kind(&doc, 1).is_err());
        assert!(PreparedRecordingPreview::compile(&doc, 1).is_err());
        for keys in [
            vec![],
            vec![MkKey::Control],
            vec![MkKey::Control, MkKey::Character("a".into())],
            vec![MkKey::Shift, MkKey::Character("a".into())],
            vec![MkKey::Shift, MkKey::Control, MkKey::Right],
            vec![MkKey::LeftShift, MkKey::Right],
            vec![MkKey::RightShift, MkKey::Left],
            vec![MkKey::End, MkKey::Shift],
            vec![MkKey::Meta, MkKey::Home],
            vec![MkKey::Alt, MkKey::Up],
            vec![MkKey::Control, MkKey::Down],
            vec![
                MkKey::Shift,
                MkKey::RawVirtualKey {
                    vk: 0x25,
                    scan_code: 0,
                    extended: true,
                },
            ],
        ] {
            let mut doc = document();
            doc.macros[0].steps[0].action = MkAction::Hotkey(keys);
            assert!(compile(&doc, 1).is_err());
        }
        let mut doc = document();
        doc.macros[0].steps[0].enabled = false;
        assert!(check(&doc, 1).is_err());
        let mut doc = document();
        doc.macros[0].steps[0].repeat = 2;
        assert!(check(&doc, 1).is_err());
        let mut doc = document();
        doc.macros[0].steps[0].delay_after_ms = 1;
        assert!(check(&doc, 1).is_err());
        let mut doc = document();
        doc.macros[0].steps[0].on_error = MkErrorPolicy::Continue;
        assert!(check(&doc, 1).is_err());
        let mut doc = document();
        doc.macros[0].playback.random_delay_ms = 1;
        assert!(check(&doc, 1).is_err());
        let mut doc = document();
        let mut hidden = doc.macros[0].steps[0].clone();
        hidden.id = 2;
        hidden.enabled = false;
        doc.macros[0].steps.push(hidden);
        assert!(check(&doc, 1).is_err());
    }

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<Vec<RawInputEvent>>>>);
    impl InputSink for Sink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            self.0.lock().unwrap().push(events.to_vec());
            Ok(events.len())
        }
    }

    #[test]
    fn inclusive_macro_shortcuts_block_navigation_by_vk_and_modifier_aliases() {
        use crate::mkmacro::{MkHotkey, MkHotkeyScope, MkWindowMatcher};
        let mut doc = document();
        doc.macros[0].steps[0].action = MkAction::Hotkey(vec![MkKey::Shift, MkKey::Left]);
        let mut other = doc.macros[0].clone();
        other.id = 2;
        other.hotkey_scope = MkHotkeyScope::ActiveWindow(MkWindowMatcher {
            process: Some("fixture.exe".into()),
            ..Default::default()
        });
        doc.macros.push(other);
        let raw = |vk| MkKey::RawVirtualKey {
            vk,
            scan_code: 0,
            extended: false,
        };
        for (key, modifiers) in [
            (MkKey::Left, vec![]),
            (MkKey::Left, vec![MkKey::Shift]),
            (MkKey::Left, vec![MkKey::LeftShift]),
            (raw(0x25), vec![MkKey::RightShift]),
            (raw(0x10), vec![]),
            (raw(0xa0), vec![]),
            (raw(0xa1), vec![]),
        ] {
            doc.macros[1].hotkey = Some(MkHotkey { key, modifiers });
            assert!(check(&doc, 1).is_err());
            doc.macros[1].enabled = false;
            assert!(check(&doc, 1).is_ok());
            doc.macros[1].enabled = true;
        }
        doc.macros[1].hotkey = Some(MkHotkey {
            key: MkKey::Left,
            modifiers: vec![MkKey::Control],
        });
        assert!(check(&doc, 1).is_ok());
        doc.macros[1].hotkey = Some(MkHotkey {
            key: MkKey::Right,
            modifiers: vec![],
        });
        assert!(check(&doc, 1).is_ok());
    }

    #[test]
    fn recorder_bindings_are_checked_only_for_shift_navigation() {
        use crate::mkmacro::MkHotkey;
        for slot in 0..3 {
            let mut doc = document();
            let binding = MkHotkey {
                key: MkKey::Home,
                modifiers: vec![],
            };
            match slot {
                0 => doc.settings.record_toggle_hotkey = binding,
                1 => doc.settings.recorder.pause_resume_hotkey = Some(binding),
                _ => doc.settings.recorder.marker_hotkey = Some(binding),
            }
            doc.macros[0].steps[0].action = MkAction::Hotkey(vec![MkKey::Shift, MkKey::Home]);
            assert!(matches!(compile(&doc, 1), Err(error) if error.message.contains("shortcut")));
            doc.macros[0].steps[0].action = MkAction::Hotkey(vec![MkKey::Home]);
            assert!(check(&doc, 1).is_ok());
        }
    }

    #[test]
    fn shift_navigation_runs_only_through_the_explicit_editor_profile() {
        for key in [
            MkKey::Left,
            MkKey::Right,
            MkKey::Home,
            MkKey::End,
            MkKey::Up,
            MkKey::Down,
        ] {
            let mut doc = document();
            doc.macros[0].steps[0].action = MkAction::Hotkey(vec![MkKey::Shift, key]);
            assert!(PreparedExplicitRun::required_kind(&doc, 1).is_err());
            assert!(PreparedExplicitRun::required_debug_kind(&doc, 1).is_err());
            assert!(PreparedRecordingPreview::compile(&doc, 1).is_err());
            let (_, program) = compile(&doc, 1).unwrap();
            let sink = Sink::default();
            let control = Arc::new(RunControl::default());
            control.reset();
            let mut backends = Backends::unsupported();
            backends.input = Arc::new(CheckedKeyboardInput::with_test_sink(
                sink.clone(),
                Arc::new(|| true),
                control.clone(),
            ));
            Executor::new(backends, control)
                .execute_program(
                    &program,
                    &Default::default(),
                    ExecutionOptions::normal(),
                    &|_, _| {},
                )
                .unwrap();
            let batches = sink.0.lock().unwrap();
            assert!(matches!(batches.as_slice(), [events] if events.len() == 4));
        }
    }

    #[test]
    fn checked_tap_and_refusal_use_only_the_scoped_sink() {
        let (_, program) = compile(&document(), 1).unwrap();
        for current in [true, false] {
            let sink = Sink::default();
            let control = Arc::new(RunControl::default());
            control.reset();
            let mut backends = Backends::unsupported();
            backends.input = Arc::new(CheckedKeyboardInput::with_test_sink(
                sink.clone(),
                Arc::new(move || current),
                control.clone(),
            ));
            let result = Executor::new(backends, control).execute_program(
                &program,
                &Default::default(),
                ExecutionOptions::normal(),
                &|_, _| {},
            );
            let calls = sink.0.lock().unwrap();
            if current {
                result.unwrap();
                assert!(
                    matches!(calls.as_slice(), [events] if matches!(events.as_slice(), [
                        RawInputEvent::Keyboard { vk: 0x41, flags: 0, .. },
                        RawInputEvent::Keyboard { vk: 0x41, flags: KEYEVENTF_KEYUP_, .. },
                    ]))
                );
            } else {
                assert_eq!(result.unwrap_err().kind, DiagnosticKind::InvalidTarget);
                assert!(calls.is_empty());
            }
        }
    }

    #[test]
    fn editor_hotkey_authority_rejects_other_sources() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        store.save(document()).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let runtime = Arc::new(MacroRuntime::new(Arc::new(store), Backends::unsupported()));
        for source in [
            InvocationSource::Hotkey,
            InvocationSource::HotFolder,
            InvocationSource::RecordingPreview,
            InvocationSource::LauncherCommand,
            InvocationSource::UnclassifiedApi,
        ] {
            let prepared = PreparedExplicitRun::from_editor_hotkey_saved(&baseline, 1).unwrap();
            assert!(
                runtime
                    .start_explicit_with_source(prepared, None, || true, source)
                    .is_err()
            );
        }
    }
}
