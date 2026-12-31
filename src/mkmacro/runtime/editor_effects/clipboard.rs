//! Text clipboard authority for a whole, explicitly started editor run.
//! Clipboard values may remain in local variables but cannot reach other backends.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkCondition,
    MkErrorPolicy, MkInvocation, MkMacro, MkMacroDocument, MkStep,
};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn local_condition(condition: &MkCondition) -> bool {
    let mut pending = vec![condition];
    while let Some(condition) = pending.pop() {
        match condition {
            MkCondition::Variable { .. } => {}
            MkCondition::All { conditions } | MkCondition::Any { conditions } => {
                pending.extend(conditions);
            }
            MkCondition::Not { condition } => pending.push(condition),
            _ => return false,
        }
    }
    true
}

fn check_step(step: &MkStep) -> ExecResult {
    match &step.action {
        MkAction::ReadClipboardText { .. } | MkAction::WriteClipboardText(_) => {
            if !step.enabled || !matches!(step.on_error, MkErrorPolicy::Stop) {
                return Err(invalid("Clipboard actions must be enabled and require Stop on error."));
            }
        }
        MkAction::Delay(_)
        | MkAction::SetVariable { .. }
        | MkAction::UnsetVariable { .. }
        | MkAction::Else
        | MkAction::EndIf
        | MkAction::RepeatStart { .. }
        | MkAction::RepeatEnd
        | MkAction::WhileEnd
        | MkAction::Break
        | MkAction::Continue => {}
        MkAction::If(condition)
        | MkAction::WhileStart { condition }
        | MkAction::WaitUntil { condition, .. } if local_condition(condition) => {}
        _ => {
            return Err(invalid(
                "Clipboard runs allow only local variables, local control flow, delay, and text clipboard actions.",
            ));
        }
    }
    Ok(())
}

/// Check the complete source, including disabled rows, before authoring save.
pub(in crate::mkmacro::runtime) fn check_clipboard(document: &MkMacroDocument, id: u64) -> ExecResult {
    let mut matching = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matching.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matching.next().is_some() || !root.signature.outputs.is_empty() {
        return Err(invalid("Clipboard runs require an unambiguous macro without unbound outputs."));
    }
    let mut has_clipboard = false;
    for step in &root.steps {
        check_step(step).map_err(|error| error.context("step_id", step.id.to_string()))?;
        has_clipboard |= matches!(step.action, MkAction::ReadClipboardText { .. } | MkAction::WriteClipboardText(_));
    }
    if !has_clipboard {
        return Err(invalid("The macro has no text clipboard actions."));
    }
    Ok(())
}

/// Canonical compilation validates structural flow and preserves the source payload.
pub(in crate::mkmacro::runtime) fn compile_clipboard(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(MkMacro, MkCompiledProgram)> {
    check_clipboard(document, id)?;
    let root = document.macros.iter().find(|item| item.id == id)
        .ok_or_else(|| invalid("The selected macro is missing."))?;
    let program = crate::mkmacro::invocation::compile_invocation_program(document, &MkInvocation::new(id))?;
    let plan = program.plan(id).ok_or_else(|| invalid("The selected macro plan is missing."))?;
    for instruction in plan.instructions.iter() {
        check_step(&instruction.step)
            .map_err(|error| error.context("step_id", instruction.step.id.to_string()))?;
    }
    Ok((root.clone(), program))
}
