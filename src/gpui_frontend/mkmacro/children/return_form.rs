use super::*;
use action_draft::Payload;
use multi_launcher::mkmacro::{
    DiagnosticSeverity, MkMacroOutput, MkReturnValueBinding, MkValueSource, MkValueType,
    analyze_document, authoring_analysis::{VariableCatalog, VariableValueType}, prepare_parameters,
};

const STALE: &str = "The macro changed. Cancel and reopen the Return editor.";

pub(in crate::gpui_frontend::mkmacro) struct ReturnContext {
    revision: Arc<()>,
    owner: u64,
    outputs: Vec<MkMacroOutput>,
    variables: VariableCatalog,
}

impl ReturnContext {
    pub(in crate::gpui_frontend::mkmacro) fn capture(
        manager: &Manager,
        owner: &MkMacro,
        step: Option<u64>,
    ) -> Self {
        let index = owner.steps.iter().position(|s| Some(s.id) == step)
            .unwrap_or(owner.steps.len());
        Self {
            revision: manager.draft.revision().clone(),
            owner: owner.id,
            outputs: owner.signature.outputs.clone(),
            variables: VariableCatalog::before_macro(&manager.draft, owner.id, index),
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn check(
        &self,
        manager: &Manager,
        step: Option<u64>,
        replacement: MkStep,
    ) -> Result<(), String> {
        if manager.selected != Some(self.owner)
            || !Arc::ptr_eq(&self.revision, manager.draft.revision())
        {
            return Err(STALE.into());
        }
        check_candidate(&manager.draft, self.owner, step, replacement)
    }
}

fn check_candidate(
    document: &MkMacroDocument,
    owner_id: u64,
    step: Option<u64>,
    mut replacement: MkStep,
) -> Result<(), String> {
    let mut candidate = document.clone();
    let owner = candidate.macros.iter().position(|m| m.id == owner_id).ok_or(STALE)?;
    // Document analysis skips Return bindings for invalid signatures. Empty
    // preparation checks the signature without requiring caller arguments.
    let signature = &candidate.macros[owner].signature;
    prepare_parameters(&signature.parameters, &signature.outputs, &Default::default())
        .map_err(|error| error.message)?;
    let steps = &mut candidate.macros[owner].steps;
    let id = if let Some(id) = step {
        let current = steps.iter_mut().find(|s| s.id == id).ok_or(STALE)?;
        if !action_edit_matches(&current.action, &replacement.action) {
            return Err(STALE.into());
        }
        replacement.id = id;
        replacement.enabled = current.enabled;
        replacement.breakpoint = current.breakpoint;
        *current = replacement;
        id
    } else {
        let index = steps.len();
        replacement.id = 0;
        steps.push(replacement);
        repair_ids(&mut candidate);
        candidate.macros[owner].steps[index].id
    };
    if let Some(error) = analyze_document(&candidate).diagnostics.into_iter().find(|d| {
        d.severity == DiagnosticSeverity::Fatal && d.macro_id == owner_id && d.step_id == Some(id)
    }) {
        return Err(error.message);
    }
    Ok(())
}

fn literal(kind: MkValueType) -> MkValueSource {
    MkValueSource::Literal(match kind {
        MkValueType::String => MkValue::String(String::new()),
        MkValueType::Number => MkValue::Number(0.),
        MkValueType::Boolean => MkValue::Boolean(false),
        MkValueType::Point => MkValue::Point(Default::default()),
    })
}

fn literal_for_output(definition: Option<&MkMacroOutput>) -> MkValueSource {
    definition.map_or(MkValueSource::Literal(MkValue::Null), |o| literal(o.value_type))
}

enum Change {
    Provide(usize),
    Remove(usize),
    Source(usize, MkValueSource),
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro) fn return_context(&self) -> Option<&ReturnContext> {
        self.editor.as_ref()?.return_context.as_ref()
    }

    pub(super) fn return_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element() };
        let (Payload::Return(payload), Some(context)) = (&editor.payload, &editor.return_context)
        else { return Label::new("Return requires a macro signature.").into_any_element() };
        let enabled = self.interactive(cx);
        let button = |id: &'static str, index: usize, label: String, selected: bool, change: Change| {
            let mount = self.mount.clone();
            let draft = editor.comment.entity_id();
            let row = match &change {
                Change::Provide(_) => None,
                Change::Remove(i) | Change::Source(i, _) => {
                    editor.fields.get(*i * 2).map(|f| f.entity_id())
                }
            };
            Button::new((id, index as u64)).small().label(label)
                .selected(selected).disabled(!enabled).tab_stop(enabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if selected || !mount.is_current() || !mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx)
                        || !window.is_window_active() || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                    {
                        return;
                    }
                    let Some(editor) = pane.editor.as_mut() else { return };
                    if editor.comment.entity_id() != draft { return; }
                    let (Payload::Return(payload), Some(context)) =
                        (&mut editor.payload, &editor.return_context) else { return };
                    let inputs = |source: &MkValueSource, window: &mut Window, cx: &mut Context<Self>| {
                        action_draft::source_fields(source).map(|value| {
                            cx.new(|cx| InputState::new(window, cx).default_value(value))
                        })
                    };
                    match &change {
                        Change::Provide(index) => {
                            let Some(output) = context.outputs.get(*index) else { return };
                            if payload.outputs.iter().any(|b| b.output_id == output.id) { return; }
                            let source = literal(output.value_type);
                            let end = editor.payload_field_count;
                            editor.fields.splice(end..end, inputs(&source, window, cx));
                            payload.outputs.push(MkReturnValueBinding { output_id: output.id, source });
                        }
                        Change::Remove(index) | Change::Source(index, _) => {
                            let start = *index * 2;
                            if editor.fields.get(start).map(|f| f.entity_id()) != row
                                || *index >= payload.outputs.len()
                            {
                                return;
                            }
                            if let Change::Source(_, source) = &change {
                                payload.outputs[*index].source = source.clone();
                                editor.fields.splice(start..start + 2, inputs(source, window, cx));
                            } else {
                                payload.outputs.remove(*index);
                                editor.fields.drain(start..start + 2);
                            }
                        }
                    }
                    editor.payload_field_count = payload.outputs.len() * 2;
                    editor.error = None;
                    cx.notify();
                }))
        };
        let mut form = div().id("mkmacro-return").flex().flex_col().gap_2()
            .child(Label::new("Return").text_size(px(18.)));
        if context.outputs.is_empty() {
            form = form.child(Label::new(
                "This macro declares no outputs. Return ends the current macro immediately.",
            ).whitespace_normal());
        }
        let mut seen = std::collections::HashSet::new();
        for (i, binding) in payload.outputs.iter().enumerate() {
            let definition = context.outputs.iter().find(|o| o.id == binding.output_id);
            let title = definition.map_or_else(
                || format!("Obsolete output #{}", binding.output_id.0),
                |o| format!("{} · #{} · {}", o.name, o.id.0, o.value_type.label()),
            );
            let mut row = div().id(("return-output", i as u64)).flex().flex_col().gap_1()
                .child(div().flex().items_center().gap_1()
                    .child(Label::new(title).whitespace_normal())
                    .child(button("remove", i, "Remove".into(), false, Change::Remove(i))));
            if !seen.insert(binding.output_id) {
                row = row.child(Label::new("Duplicate binding")
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error)));
            }
            let variable = matches!(binding.source, MkValueSource::Variable { .. });
            let incompatible = definition.filter(|output| matches!(&binding.source,
                MkValueSource::Literal(v) if !output.value_type.accepts(v)));
            let label = incompatible.map_or_else(|| "Literal".into(),
                |output| format!("Replace with {} value", output.value_type.label()));
            let modes = div().flex().gap_1().child(button(
                "literal", i, label, !variable && incompatible.is_none(),
                Change::Source(i, literal_for_output(definition)),
            ));
            row = row.child(modes.child(button("variable", i, "Variable".into(), variable,
                Change::Source(i, MkValueSource::Variable { name: String::new() }))));
            let input = |offset: usize, label: &'static str| {
                Input::new(&editor.fields[i * 2 + offset]).aria_label(label).disabled(!enabled)
            };
            match &binding.source {
                MkValueSource::Variable { .. } => {
                    row = row.child(input(0, "Variable name"));
                    let mut choices = div().flex().flex_wrap().gap_1();
                    for (j, var) in context.variables.effective_variables().iter().enumerate() {
                        if definition.is_some_and(|o| var.value_type != VariableValueType::Known(o.value_type)) {
                            continue;
                        }
                        let caption = format!("{}{}", var.name, var.warning_marker().unwrap_or(""));
                        choices = choices.child(button("choose-variable", j, caption, false,
                            Change::Source(i, MkValueSource::Variable { name: var.name.clone() })));
                    }
                    row = row.child(choices);
                }
                MkValueSource::Literal(MkValue::Boolean(value)) => {
                    row = row.child(div().flex().gap_1().children([false, true].map(|v| {
                        button(if v { "true" } else { "false" }, i, v.to_string(), *value == v,
                            Change::Source(i, MkValueSource::Literal(MkValue::Boolean(v))))
                    })));
                }
                MkValueSource::Literal(MkValue::Point(_)) => {
                    row = row.child(div().flex().gap_1().child(Label::new("X")).child(input(0, "X"))
                        .child(Label::new("Y")).child(input(1, "Y")));
                }
                MkValueSource::Literal(MkValue::Null) => row = row.child(Label::new("Null")),
                MkValueSource::Literal(_) => row = row.child(input(0, "Literal value")),
            }
            form = form.child(row);
        }
        for (i, output) in context.outputs.iter().enumerate() {
            if !seen.contains(&output.id) {
                form = form.child(button("provide", i,
                    format!("Provide {} ({})", output.name, output.value_type.label()),
                    false, Change::Provide(i)));
            }
        }
        form.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use action_draft::Kind;
    use multi_launcher::mkmacro::{MkPoint, MkReturnPayload, MkSignatureId};

    fn binding(id: u64, source: MkValueSource) -> MkReturnValueBinding {
        MkReturnValueBinding { output_id: MkSignatureId(id), source }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_catalog_and_typed_sources_round_trip_without_rebinding() {
        let kind = Kind::Return;
        assert_eq!(kind.category(), "Logic");
        assert!(kind.matches_query("return from the current macro"));
        assert_eq!(kind.default_action(), MkAction::Return(Default::default()));
        assert!(Kind::ALL.contains(&kind));
        let original = MkAction::Return(MkReturnPayload {
            outputs: vec![
                binding(9, literal(MkValueType::Number)),
                binding(2, literal(MkValueType::Point)),
                binding(7, literal(MkValueType::String)),
                binding(3, literal(MkValueType::Boolean)),
                binding(4, MkValueSource::Variable { name: "previous".into() }),
            ],
        });
        assert_eq!(Kind::of(&original), Some(kind));
        let draft = Payload::from_action(original.clone()).unwrap();
        let fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).unwrap(), original);
        let mut edit = ["1.25", "", "-2", "8", " text ", "", "", "", "next", ""];
        let applied = draft.compose(edit).unwrap();
        assert!(action_edit_matches(&original, &applied));
        assert_eq!(applied, MkAction::Return(MkReturnPayload {
            outputs: vec![
                binding(9, MkValueSource::Literal(MkValue::Number(1.25))),
                binding(2, MkValueSource::Literal(MkValue::Point(MkPoint { x: -2, y: 8 }))),
                binding(7, MkValueSource::Literal(MkValue::String(" text ".into()))),
                binding(3, MkValueSource::Literal(MkValue::Boolean(false))),
                binding(4, MkValueSource::Variable { name: "next".into() }),
            ],
        }));
        edit[0] = "NaN";
        assert!(draft.compose(edit).is_err());
        edit[0] = "0";
        edit[2] = "1.5";
        assert!(draft.compose(edit).is_err());
        assert!(draft.compose(&edit[..9]).is_err());
        assert_eq!(draft.values(), fields);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_rejects_invalid_owner_signature_but_not_unrelated_owner_errors() {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 1, "name": "Owner"}]
        })).unwrap();
        let mut step = repeat_authoring::authored_step(
            Kind::Return.default_action(),
            step_fields::Common { repeat: 1, delay: 0 },
            action_draft::StepSettings::default(),
        );
        step.id = 10;
        document.macros[0].steps.push(step.clone());
        document.macros[0].playback.speed_percent = 0;
        assert!(analyze_document(&document).diagnostics.iter().any(|d|
            d.macro_id == 1 && d.step_id.is_none() && d.code == "invalid_speed"
                && d.severity == DiagnosticSeverity::Fatal));
        assert!(check_candidate(&document, 1, Some(10), step.clone()).is_ok());

        let output = MkMacroOutput {
            id: MkSignatureId(8), name: "answer".into(), value_type: MkValueType::Number,
            description: String::new(),
        };
        document.macros[0].signature.outputs = vec![output.clone(), output];
        let before = document.clone();
        assert!(check_candidate(&document, 1, Some(10), step.clone()).is_err());
        assert!(check_candidate(&document, 1, None, step).is_err());
        assert_eq!(document, before);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_obsolete_variable_switches_to_null_without_rebinding() {
        let mut draft = Payload::Return(MkReturnPayload {
            outputs: vec![binding(99, MkValueSource::Variable { name: "old".into() })],
        });
        let Payload::Return(payload) = &mut draft else { unreachable!() };
        payload.outputs[0].source = literal_for_output(None);
        assert_eq!(draft.compose(["", ""]).unwrap(), MkAction::Return(MkReturnPayload {
            outputs: vec![binding(99, MkValueSource::Literal(MkValue::Null))],
        }));
        let Payload::Return(payload) = &mut draft else { unreachable!() };
        payload.outputs.remove(0);
        assert_eq!(draft.compose([]).unwrap(), Kind::Return.default_action());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_checks_candidate_by_owner_and_step_before_commit() {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 1, "name": "Owner"}]
        })).unwrap();
        let mut step = repeat_authoring::authored_step(
            Kind::Return.default_action(),
            step_fields::Common { repeat: 1, delay: 0 },
            action_draft::StepSettings::default(),
        );
        assert!(check_candidate(&document, 1, None, step.clone()).is_ok());
        assert!(document.macros[0].steps.is_empty());
        step.id = 10;
        document.macros[0].steps.push(step.clone());
        document.macros[0].signature.outputs.push(MkMacroOutput {
            id: MkSignatureId(8), name: "answer".into(), value_type: MkValueType::Number,
            description: String::new(),
        });
        let before = document.clone();
        let check = |outputs| {
            let mut candidate = step.clone();
            candidate.action = MkAction::Return(MkReturnPayload { outputs });
            check_candidate(&document, 1, Some(10), candidate)
        };
        assert!(check(vec![]).is_err());
        let valid = binding(8, literal(MkValueType::Number));
        assert!(check(vec![valid.clone()]).is_ok());
        assert!(check(vec![valid.clone(), valid]).is_err());
        assert!(check(vec![binding(8, literal(MkValueType::String))]).is_err());
        assert!(check(vec![binding(99, literal(MkValueType::Number))]).is_err());
        assert!(check_candidate(&document, 1, Some(99), step.clone()).is_err());
        assert!(check_candidate(&document, 2, Some(10), step).is_err());
        assert_eq!(document, before);
    }
}
