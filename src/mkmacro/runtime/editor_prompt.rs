//! Saved editor runs combining prompts with local variable housekeeping.
use super::ExplicitRunKind;
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkCondition,
    MkErrorPolicy, MkInvocation, MkMacro, MkMacroDocument, validation::validate_wait_options,
};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn local_condition(condition: &MkCondition) -> bool {
    let mut pending = vec![condition];
    while let Some(node) = pending.pop() {
        match node {
            MkCondition::Variable { .. } => {}
            MkCondition::Not { condition } => pending.push(condition),
            MkCondition::All { conditions } | MkCondition::Any { conditions }
                if !conditions.is_empty() =>
            {
                pending.extend(conditions)
            }
            _ => return false,
        }
    }
    true
}

pub(super) fn check(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(&MkMacro, ExplicitRunKind)> {
    let mut matches = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matches.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matches.next().is_some()
        || !root.signature.outputs.is_empty()
        || !root.steps.iter().any(|step| step.enabled)
    {
        return Err(invalid(
            "Select one unambiguous macro with enabled steps and no unbound outputs.",
        ));
    }

    let mut kind = ExplicitRunKind::NoInput;
    let mut has_prompt = false;
    let mut has_extension = false;
    for step in &root.steps {
        let error = |message: &str| invalid(message).context("step_id", step.id.to_string());
        match &step.action {
            MkAction::PromptInput(prompt) => {
                // Disabled prompts carry no presenter authority. Still validate
                // their policy, as the ordinary explicit profile does.
                if prompt.copy_to_clipboard || !matches!(step.on_error, MkErrorPolicy::Stop) {
                    return Err(error(
                        "Prompt for Input requires Stop on error and Copy to Clipboard off.",
                    ));
                }
                has_prompt = true;
                if step.enabled {
                    kind = ExplicitRunKind::Prompt;
                }
            }
            MkAction::Delay(_) | MkAction::SetVariable { .. } => {}
            MkAction::UnsetVariable { .. } => has_extension = true,
            MkAction::WaitUntil { condition, wait } if local_condition(condition) => {
                validate_wait_options(wait).map_err(error)?;
                has_extension = true;
            }
            _ => {
                return Err(error(
                    "Prompt runs allow only local variable waits, Set Variable, Unset Variable and Delay.",
                ));
            }
        }
    }
    if !has_prompt || !has_extension {
        return Err(invalid(
            "This editor profile requires Prompt for Input and a variable wait or unset.",
        ));
    }
    Ok((root, kind))
}

pub(super) fn compile(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(MkMacro, MkCompiledProgram, ExplicitRunKind)> {
    let (root, kind) = check(document, id)?;
    let program =
        crate::mkmacro::invocation::compile_invocation_program(document, &MkInvocation::new(id))?;
    Ok((root.clone(), program, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{
        Backends, ExecutionOptions, Executor, MkCompareOp, MkMacroStore, MkPromptInputPayload,
        MkStep, MkValue, PromptBackend, PromptRequest, PromptResponse, RunControl,
        editor_mutation::create_macro_in_folder,
        runtime::{InvocationSource, MacroRuntime, PreparedExplicitRun, PreparedRecordingPreview},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn document(enabled_prompt: bool) -> (MkMacroDocument, u64) {
        let mut doc = MkMacroDocument::default();
        let id = create_macro_in_folder(&mut doc, None).unwrap();
        let step = |id, action| MkStep {
            id,
            action,
            enabled: true,
            repeat: 1,
            delay_after_ms: 0,
            breakpoint: false,
            metadata: Default::default(),
            on_error: MkErrorPolicy::Stop,
        };
        let name = "answer".to_owned();
        let expected = MkValue::String("fixture".into());
        doc.macros[0].steps = vec![
            step(
                1,
                MkAction::SetVariable {
                    name: name.clone(),
                    value: if enabled_prompt {
                        MkValue::String("initial".into())
                    } else {
                        expected.clone()
                    },
                },
            ),
            step(
                2,
                MkAction::PromptInput(MkPromptInputPayload {
                    variable: name.clone(),
                    ..Default::default()
                }),
            ),
            step(
                3,
                MkAction::WaitUntil {
                    condition: MkCondition::Variable {
                        name: name.clone(),
                        op: MkCompareOp::Eq,
                        value: expected,
                    },
                    wait: Default::default(),
                },
            ),
            step(4, MkAction::UnsetVariable { name }),
        ];
        doc.macros[0].steps[1].enabled = enabled_prompt;
        (doc, id)
    }

    #[derive(Default)]
    struct Presenter(AtomicUsize);

    impl PromptBackend for Presenter {
        fn prompt(&self, _: PromptRequest, _: &RunControl) -> ExecResult<PromptResponse> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(PromptResponse::Submitted("fixture".into()))
        }
    }

    #[test]
    fn enabled_and_disabled_prompts_run_with_local_wait_and_unset_only() {
        for enabled in [true, false] {
            let (doc, id) = document(enabled);
            let expected = if enabled {
                ExplicitRunKind::Prompt
            } else {
                ExplicitRunKind::NoInput
            };
            assert_eq!(
                PreparedExplicitRun::check_editor_prompt_draft(&doc, id).unwrap(),
                expected
            );
            assert_eq!(
                PreparedExplicitRun::validate_editor_prompt_draft(&doc, id).unwrap(),
                expected
            );
            assert!(PreparedExplicitRun::required_kind(&doc, id).is_err());
            assert!(PreparedExplicitRun::required_debug_kind(&doc, id).is_err());
            assert!(PreparedRecordingPreview::compile(&doc, id).is_err());
            let (_, program, _) = compile(&doc, id).unwrap();
            let presenter = Arc::new(Presenter::default());
            let mut backends = Backends::unsupported();
            backends.prompt = presenter.clone();
            let control = Arc::new(RunControl::default());
            control.reset();
            Executor::new(backends, control)
                .execute_program(
                    &program,
                    &Default::default(),
                    ExecutionOptions::normal(),
                    &|_, _| {},
                )
                .unwrap();
            assert_eq!(presenter.0.load(Ordering::SeqCst), usize::from(enabled));
        }
    }

    #[test]
    fn hidden_or_enabled_prompt_and_condition_effects_are_rejected() {
        for enabled in [true, false] {
            let (mut doc, id) = document(enabled);
            doc.macros[0].steps[1].on_error = MkErrorPolicy::Continue;
            assert!(check(&doc, id).is_err());
            let (mut doc, id) = document(enabled);
            let MkAction::PromptInput(prompt) = &mut doc.macros[0].steps[1].action else {
                unreachable!()
            };
            prompt.copy_to_clipboard = true;
            assert!(check(&doc, id).is_err());
            let (mut doc, id) = document(enabled);
            doc.macros[0].steps[2].action = MkAction::WaitUntil {
                condition: MkCondition::All {
                    conditions: vec![MkCondition::Not {
                        condition: Box::new(MkCondition::WindowExists {
                            matcher: Default::default(),
                        }),
                    }],
                },
                wait: Default::default(),
            };
            assert!(check(&doc, id).is_err());
            doc.macros[0].steps[2].action = MkAction::ReadClipboardText {
                variable: "other".into(),
            };
            assert!(check(&doc, id).is_err());
        }
        let (mut doc, id) = document(false);
        for step in &mut doc.macros[0].steps {
            step.enabled = false;
        }
        assert!(check(&doc, id).is_err());
    }

    #[test]
    fn saved_profile_requires_editor_origin_and_checked_presenter() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let (doc, id) = document(true);
        store.save(doc).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let runtime = Arc::new(MacroRuntime::new(Arc::new(store), Backends::unsupported()));
        let prepare = || {
            PreparedExplicitRun::from_editor_prompt_saved(&baseline, id, Default::default())
                .unwrap()
        };
        for source in [
            InvocationSource::Hotkey,
            InvocationSource::HotFolder,
            InvocationSource::RecordingPreview,
            InvocationSource::LauncherCommand,
            InvocationSource::UnclassifiedApi,
        ] {
            assert!(
                matches!(runtime.start_explicit_with_source(prepare(), None, || true, source),
                Err(error) if error.message.contains("explicit macro editor"))
            );
        }
        assert!(matches!(runtime.start_explicit(prepare(), None, || true),
            Err(error) if error.message.contains("presenter")));
    }
}
