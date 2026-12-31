//! One checked editing-key tap from an explicit whole-editor Run.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkErrorPolicy,
    MkInvocation, MkMacro, MkMacroDocument, input::checked_tap_key,
};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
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
        || !matches!(&step.action, MkAction::Hotkey(keys) if matches!(keys.as_slice(), [key] if checked_tap_key(key).is_some()))
    {
        return Err(invalid(
            "Hotkey runs require one enabled, unrepeated, untimed editing-key tap with Stop on error.",
        ));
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
    fn rejects_chords_modifiers_hidden_steps_and_timing() {
        let doc = document();
        assert!(compile(&doc, 1).is_ok());
        assert!(PreparedExplicitRun::required_kind(&doc, 1).is_err());
        assert!(PreparedRecordingPreview::compile(&doc, 1).is_err());
        for keys in [
            vec![],
            vec![MkKey::Control],
            vec![MkKey::Control, MkKey::Character("a".into())],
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
