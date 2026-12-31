//! Closed, read-only execution profile for the explicit GPUI macro editor.
//! The ordinary explicit, hotkey, and unattended profiles do not use it.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkCondition,
    MkInvocation, MkInvocationSubset, MkMacro, MkMacroDocument, MkStep,
};
use std::collections::HashSet;

#[cfg(test)]
mod tests;

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn condition_is_read_only(condition: &MkCondition) -> bool {
    let mut pending = vec![condition];
    while let Some(condition) = pending.pop() {
        match condition {
            MkCondition::Variable { .. }
            | MkCondition::ImageSearch { .. }
            | MkCondition::OcrTextSearch { .. }
            | MkCondition::PreviousImageResult { .. }
            | MkCondition::PixelResult { .. }
            | MkCondition::WindowExists { .. }
            | MkCondition::WindowActive { .. } => {}
            MkCondition::All { conditions } | MkCondition::Any { conditions } => {
                pending.extend(conditions);
            }
            MkCondition::Not { condition } => pending.push(condition),
        }
    }
    true
}

fn action_is_read_only(action: &MkAction) -> bool {
    match action {
        MkAction::CallMacro(_)
        | MkAction::Return(_)
        | MkAction::Delay(_)
        | MkAction::SetVariable { .. }
        | MkAction::UnsetVariable { .. }
        | MkAction::Else
        | MkAction::EndIf
        | MkAction::RepeatStart { .. }
        | MkAction::RepeatEnd
        | MkAction::WhileEnd
        | MkAction::Break
        | MkAction::Continue
        | MkAction::ImageFind(_)
        | MkAction::OcrFindText(_)
        | MkAction::OcrReadText(_)
        | MkAction::FindPixel(_)
        | MkAction::WaitForVisualChange(_)
        | MkAction::WindowWait(_)
        | MkAction::PixelCheck { .. } => true,
        MkAction::If(condition)
        | MkAction::WhileStart { condition }
        | MkAction::WaitUntil { condition, .. } => condition_is_read_only(condition),
        _ => false,
    }
}

fn root_steps<'a>(root: &'a MkMacro, subset: &MkInvocationSubset) -> ExecResult<Vec<&'a MkStep>> {
    if *subset != MkInvocationSubset::Whole
        && root.steps.iter().any(|step| step.action.is_structural())
    {
        return Err(invalid(
            "Structural selections require a complete macro run.",
        ));
    }
    match subset {
        MkInvocationSubset::Whole => Ok(root.steps.iter().collect()),
        MkInvocationSubset::From(id) => {
            let start = root
                .steps
                .iter()
                .position(|step| step.id == *id)
                .ok_or_else(|| invalid("The selected step no longer exists."))?;
            Ok(root.steps[start..].iter().collect())
        }
        MkInvocationSubset::Selected(ids) => {
            let wanted: HashSet<_> = ids.iter().copied().collect();
            let steps: Vec<_> = root
                .steps
                .iter()
                .filter(|step| wanted.contains(&step.id))
                .collect();
            if wanted.is_empty() || steps.len() != wanted.len() {
                return Err(invalid(
                    "The selected steps no longer exist or are ambiguous.",
                ));
            }
            Ok(steps)
        }
    }
}

/// Inexpensive capability check for the editor. Compilation repeats the check
/// against the immutable program before any run is admitted.
pub(super) fn check(
    document: &MkMacroDocument,
    id: u64,
    subset: &MkInvocationSubset,
) -> ExecResult {
    let mut pending = vec![id];
    let mut visited = HashSet::new();
    while let Some(macro_id) = pending.pop() {
        if !visited.insert(macro_id) {
            continue;
        }
        let mut matching = document.macros.iter().filter(|item| item.id == macro_id);
        let Some(item) = matching.next().filter(|item| item.enabled) else {
            return Err(invalid("Select an enabled macro."));
        };
        if matching.next().is_some() || (macro_id == id && !item.signature.outputs.is_empty()) {
            return Err(invalid(
                "Visual runs require an unambiguous macro without unbound outputs.",
            ));
        }
        let steps = if macro_id == id {
            root_steps(item, subset)?
        } else {
            item.steps.iter().collect()
        };
        if macro_id == id && !steps.iter().any(|step| step.enabled) {
            return Err(invalid(
                "Run requires an enabled step in the selected subset.",
            ));
        }
        for step in steps {
            if !action_is_read_only(&step.action) {
                return Err(invalid(
                    "This visual run contains an action requiring a separate execution capability.",
                )
                .context("macro_id", macro_id.to_string())
                .context("step_id", step.id.to_string()));
            }
            if step.enabled
                && let MkAction::CallMacro(call) = &step.action
            {
                pending.push(call.macro_id);
            }
        }
    }
    Ok(())
}

pub(super) fn compile(
    document: &MkMacroDocument,
    id: u64,
    subset: &MkInvocationSubset,
) -> ExecResult<(MkMacro, MkCompiledProgram)> {
    check(document, id, subset)?;
    let root = document
        .macros
        .iter()
        .find(|item| item.id == id)
        .ok_or_else(|| invalid("The selected macro is missing."))?;
    let mut invocation = MkInvocation::new(id);
    invocation.subset = subset.clone();
    let program = crate::mkmacro::invocation::compile_invocation_program(document, &invocation)?;
    // Calls are admitted only when every reachable plan has been checked. The
    // compiled program is immutable and is the same program submitted to Run.
    let mut pending = vec![id];
    let mut visited = HashSet::new();
    while let Some(macro_id) = pending.pop() {
        if !visited.insert(macro_id) {
            continue;
        }
        let plan = program
            .plan(macro_id)
            .ok_or_else(|| invalid("A macro dependency is missing."))?;
        for instruction in plan.instructions.iter() {
            if !action_is_read_only(&instruction.step.action) {
                return Err(invalid(
                    "This visual run contains an action requiring a separate execution capability.",
                )
                .context("macro_id", macro_id.to_string())
                .context("step_id", instruction.step.id.to_string()));
            }
            if instruction.step.enabled
                && let MkAction::CallMacro(call) = &instruction.step.action
            {
                pending.push(call.macro_id);
            }
        }
    }
    Ok((root.clone(), program))
}
