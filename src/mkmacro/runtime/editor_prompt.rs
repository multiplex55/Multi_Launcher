//! Saved editor runs combining prompts with local variable housekeeping.
use super::{
    ExecutionEvent, ExecutionMode, ExplicitRunKind, ExplicitRunMode, MkInvocationSubset,
    MkInvocationValues,
};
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
    check_profile(document, id, true)
}

fn check_profile(
    document: &MkMacroDocument,
    id: u64,
    require_extension: bool,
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
    if !has_prompt || (require_extension && !has_extension) {
        return Err(invalid(
            "This editor profile requires Prompt for Input and a variable wait or unset.",
        ));
    }
    Ok((root, kind))
}

fn debug_profile<'a>(
    document: &'a MkMacroDocument,
    id: u64,
    subset: &MkInvocationSubset,
) -> ExecResult<(&'a MkMacro, ExplicitRunKind, MkInvocation)> {
    let (root, _) = check_profile(document, id, false)?;
    let (subset, steps) = super::PreparedExplicitRun::explicit_steps(root, subset)?;
    let kind = if steps
        .iter()
        .any(|step| step.enabled && matches!(step.action, MkAction::PromptInput(_)))
    {
        ExplicitRunKind::Prompt
    } else {
        ExplicitRunKind::NoInput
    };
    let mut invocation = MkInvocation::new(id);
    invocation.mode = ExecutionMode::Debug;
    invocation.subset = subset;
    Ok((root, kind, invocation))
}

impl super::PreparedExplicitRun {
    pub fn check_editor_prompt_debug_draft(
        document: &MkMacroDocument,
        id: u64,
        subset: &MkInvocationSubset,
    ) -> ExecResult<ExplicitRunKind> {
        debug_profile(document, id, subset).map(|(_, kind, _)| kind)
    }

    pub fn validate_editor_prompt_debug_draft(
        document: &MkMacroDocument,
        id: u64,
        subset: &MkInvocationSubset,
    ) -> ExecResult<ExplicitRunKind> {
        let (_, kind, invocation) = debug_profile(document, id, subset)?;
        crate::mkmacro::invocation::compile_invocation_program(document, &invocation)?;
        Ok(kind)
    }

    pub fn from_editor_prompt_debug_saved(
        baseline: &crate::mkmacro::MkMacroAuthoringBaseline,
        id: u64,
        subset: &MkInvocationSubset,
        arguments: MkInvocationValues,
    ) -> ExecResult<Self> {
        let document = baseline.document();
        let (root, kind, mut invocation) = debug_profile(document, id, subset)?;
        let prepared = crate::mkmacro::prepare_parameters(
            &root.signature.parameters,
            &root.signature.outputs,
            &arguments,
        )?;
        prepared
            .clone()
            .into_variables(&root.signature.parameters)?;
        invocation.arguments = prepared.values;
        let program =
            crate::mkmacro::invocation::compile_invocation_program(document, &invocation)?;
        Ok(Self {
            expected: root.clone(),
            program,
            baseline: baseline.clone(),
            process_pins: Default::default(),
            window_backend: None,
            clipboard_backend: None,
            screenshot_files: None,
            editor_input: Some(super::EditorInput::Prompt),
            kind,
            mode: ExplicitRunMode::Debug,
            subset: invocation.subset,
            arguments: invocation.arguments,
        })
    }
}

pub(super) fn private_failure(error: ExecutionDiagnostic) -> ExecutionDiagnostic {
    let message = match error.kind {
        DiagnosticKind::Cancelled => "Macro execution was cancelled",
        DiagnosticKind::Timeout => "Timed out waiting for the condition",
        DiagnosticKind::TypeMismatch => "The variable has an unexpected type",
        DiagnosticKind::RuntimeUnavailable => "The prompt runtime is unavailable",
        _ => "Prompt debug execution failed",
    };
    let mut safe = ExecutionDiagnostic::new(error.kind, message);
    for key in ["macro_id", "step_id"] {
        if let Some(id) = error
            .context
            .get(key)
            .and_then(|value| value.parse::<u64>().ok())
        {
            safe = safe.context(key, id.to_string());
        }
    }
    safe
}

// Remove private values before the worker's observer can publish any snapshot,
// test event, or diagnostic. Keep breakpoint and step identities intact.
pub(super) fn redact_debug_event(event: &mut ExecutionEvent) {
    match event {
        ExecutionEvent::BreakpointHit { variables, .. }
        | ExecutionEvent::DebugVariables { variables, .. } => *variables = Default::default(),
        ExecutionEvent::FrameExited {
            caller_boundary: Some(boundary),
        } => {
            boundary.variables = Default::default();
        }
        ExecutionEvent::StepFailed(_, error) => *error = private_failure(error.clone()),
        _ => {}
    }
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
        fn supports_checked_prompts(&self) -> bool {
            true
        }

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
    fn prompt_debug_subsets_are_checked_and_keep_shared_profiles_unchanged() {
        use MkInvocationSubset::{From, Selected, Whole};
        let (mut doc, id) = document(true);
        for (subset, expected) in [
            (Whole, ExplicitRunKind::Prompt),
            (From(2), ExplicitRunKind::Prompt),
            (From(3), ExplicitRunKind::NoInput),
            (Selected(vec![4, 2]), ExplicitRunKind::Prompt),
            (Selected(vec![1, 4]), ExplicitRunKind::NoInput),
        ] {
            assert_eq!(
                PreparedExplicitRun::validate_editor_prompt_debug_draft(&doc, id, &subset).unwrap(),
                expected
            );
        }
        for subset in [From(99), Selected(vec![]), Selected(vec![2, 99])] {
            assert!(debug_profile(&doc, id, &subset).is_err());
        }
        doc.macros[0].steps[1].enabled = false;
        assert!(debug_profile(&doc, id, &Selected(vec![2])).is_err());
        doc.macros[0].steps[1].on_error = MkErrorPolicy::Continue;
        assert!(debug_profile(&doc, id, &From(3)).is_err());
        let (mut doc, id) = document(true);
        doc.macros[0].steps.retain(|step| step.id == 2);
        assert!(PreparedExplicitRun::validate_editor_prompt_debug_draft(&doc, id, &Whole).is_ok());
        assert!(PreparedExplicitRun::check_editor_prompt_draft(&doc, id).is_err());
        assert!(PreparedExplicitRun::required_debug_kind(&doc, id).is_err());
        let MkAction::PromptInput(prompt) = &mut doc.macros[0].steps[0].action else {
            unreachable!()
        };
        prompt.copy_to_clipboard = true;
        assert!(debug_profile(&doc, id, &Whole).is_err());
    }

    #[test]
    fn saved_prompt_debug_requires_editor_presenter_and_hides_answers() {
        use super::super::RuntimeState;
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let (doc, id) = document(true);
        store.save(doc).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let store = Arc::new(store);
        let prepare = |subset| {
            PreparedExplicitRun::from_editor_prompt_debug_saved(
                &baseline,
                id,
                &subset,
                Default::default(),
            )
            .unwrap()
        };
        let unchecked = Arc::new(MacroRuntime::new(store.clone(), Backends::unsupported()));
        for subset in [MkInvocationSubset::Whole, MkInvocationSubset::From(3)] {
            assert!(
                matches!(unchecked.start_explicit(prepare(subset), None, || true),
                Err(error) if error.message.contains("presenter"))
            );
        }
        drop(unchecked);
        let mut backends = Backends::unsupported();
        let presenter = Arc::new(Presenter::default());
        backends.prompt = presenter.clone();
        let runtime = Arc::new(MacroRuntime::new(store, backends));
        assert!(
            runtime
                .start_explicit_with_source(
                    prepare(MkInvocationSubset::Whole),
                    None,
                    || true,
                    InvocationSource::Hotkey
                )
                .is_err()
        );
        assert_eq!(presenter.0.load(Ordering::SeqCst), 0);
        let prepared = prepare(MkInvocationSubset::Selected(vec![3, 2, 2, 1]));
        assert_eq!(
            prepared.subset(),
            &MkInvocationSubset::Selected(vec![1, 2, 3])
        );
        let run = runtime.start_explicit(prepared, None, || true).unwrap();
        assert_eq!(
            run.0
                .wait_completion(Duration::from_secs(10))
                .unwrap()
                .state,
            RuntimeState::Completed
        );
        let snapshot = runtime.snapshot();
        assert!(snapshot.debug_values_redacted);
        assert!(snapshot.debug_variables.is_empty());
        assert_eq!(presenter.0.load(Ordering::SeqCst), 1);
        assert!(!format!("{snapshot:?}{:?}", runtime.take_test_events()).contains("fixture"));
    }

    #[test]
    fn prompt_breakpoints_and_failures_keep_only_safe_metadata() {
        for (kind, expected) in [
            (DiagnosticKind::Cancelled, "Macro execution was cancelled"),
            (DiagnosticKind::Timeout, "Timed out waiting for the condition"),
        ] {
            let safe = private_failure(ExecutionDiagnostic::new(kind, "private"));
            assert_eq!(safe.message, expected);
            assert!(safe.context.is_empty());
        }
        let mut event = ExecutionEvent::BreakpointHit {
            step_id: 2,
            variables: [("answer".into(), MkValue::String("private".into()))].into(),
        };
        redact_debug_event(&mut event);
        assert!(
            matches!(event, ExecutionEvent::BreakpointHit { step_id: 2, variables } if variables.is_empty())
        );
        let mut event = ExecutionEvent::StepFailed(
            2,
            invalid("private")
                .context("step_id", "2")
                .context("extra", "private"),
        );
        redact_debug_event(&mut event);
        assert!(!format!("{event:?}").contains("private"));
        assert!(
            matches!(event, ExecutionEvent::StepFailed(2, error) if error.context["step_id"] == "2")
        );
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
