use super::*;
use action_draft::Payload;
use multi_launcher::mkmacro::{
    DiagnosticSeverity, MkCallArgumentBinding, MkCallMacroPayload, MkCallOutputBinding, MkMacroOutput,
    MkMacroSignature, MkReturnValueBinding, MkValueSource, MkValueType, analyze_document,
    authoring_analysis::{VariableCatalog, VariableDescriptor, VariableValueType, variable_type_label},
    prepare_parameters,
};

const STALE: &str = "The macro changed. Cancel and reopen the action editor.";
const VARIABLE_SCOPE: &str = "Runtime outputs are available when the producing and consuming steps execute in the same macro run.";

fn suggestion_text(descriptor: &VariableDescriptor) -> (String, String) {
    let warning = descriptor.warning_marker().map_or(String::new(), |marker| format!("{marker} "));
    let label = format!("{warning}{} · {} · {}", descriptor.name,
        variable_type_label(descriptor.value_type), descriptor.source.caption());
    let mut detail = vec![format!("Produced by {}.", descriptor.source.caption())];
    detail.extend(descriptor.uncertainty_reasons.iter().map(|reason| reason.help_text().to_owned()));
    if let Some(help) = descriptor.help_text && !detail.iter().any(|line| line == help) {
        detail.push(help.to_owned());
    }
    detail.push(VARIABLE_SCOPE.to_owned());
    (label, detail.join("\n"))
}

fn suggestions(catalog: &VariableCatalog, expected: Option<MkValueType>) -> Vec<(String, String, String)> {
    catalog.effective_variables().iter()
        .filter(|descriptor| expected.is_none_or(|kind| descriptor.value_type == VariableValueType::Known(kind)))
        .map(|descriptor| {
            let (label, detail) = suggestion_text(descriptor);
            (descriptor.name.clone(), label, detail)
        }).collect()
}

// PopupMenu owns arrow, Enter and Escape navigation. A selection writes only
// to the exact live input that opened it, including after binding reordering.
pub(super) fn suggestions_button(
    pane: &Pane, id: (&'static str, u64), catalog: &VariableCatalog, expected: Option<MkValueType>,
    index: usize, valid: impl Fn(&Editor) -> bool + 'static, enabled: bool, cx: &Context<Pane>,
) -> AnyElement {
    let Some(editor) = &pane.editor else { return Empty.into_any_element() };
    let Some(input) = editor.fields.get(index).cloned() else { return Empty.into_any_element() };
    let Some(context) = &editor.binding_context else { return Empty.into_any_element() };
    let controls = context.controls.clone();
    let draft = editor.comment.entity_id();
    let mount = pane.mount.clone();
    let receipt = pane.receipt;
    let owner = cx.weak_entity();
    let choices = suggestions(catalog, expected);
    let valid = std::rc::Rc::new(valid);
    Button::new(id).small().label("Suggestions ▾").disabled(!enabled).tab_stop(enabled)
        .dropdown_menu(move |mut menu, _, _| {
            if choices.is_empty() {
                return menu.item(PopupMenuItem::new("No compatible variables are available before this step.").disabled(true));
            }
            for (choice_index, (name, label, detail)) in choices.iter().enumerate() {
                let detail = detail.clone();
                let label = label.clone();
                let name = name.clone();
                let owner = owner.clone();
                let mount = mount.clone();
                let controls = controls.clone();
                let input = input.clone();
                let valid = valid.clone();
                menu = menu.item(PopupMenuItem::element(move |_, _| {
                    let detail = detail.clone();
                    div().id(("binding-suggestion-detail", choice_index as u64))
                        .tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(detail.clone())).into()
                        })
                        .child(Label::new(label.clone()).id(("binding-suggestion-label", choice_index as u64)))
                }).on_click(move |_, window, app| {
                    let _ = owner.update(app, |pane, cx| {
                        if pane.receipt != receipt || !mount.is_current() || !mount.matches(&pane.mount)
                            || !pane.in_host(window) || !pane.interactive(cx) || !window.is_window_active()
                            || window.has_active_dialog(cx) || window.has_active_prompt()
                            || pane.native_host.is_some_and(|host| current_foreground_identity() != Some(host.identity))
                        { return; }
                        let Some(editor) = &pane.editor else { return };
                        if editor.comment.entity_id() != draft || !valid(editor)
                            || !editor.binding_context.as_ref().is_some_and(|context| Arc::ptr_eq(&controls, &context.controls))
                            || editor.fields.get(index) != Some(&input)
                            || input.read(cx).has_active_composition()
                        { return; }
                        input.update(cx, |field, cx| field.set_value(name.clone(), window, cx));
                        cx.notify();
                    });
                }));
            }
            menu
        }).into_any_element()
}

struct Target {
    id: u64,
    caption: String,
    description: String,
    searchable: String,
    signature: MkMacroSignature,
}

fn targets(document: &MkMacroDocument) -> Vec<Target> {
    document
        .macros
        .iter()
        .map(|item| {
            let folder = item
                .folder_id
                .and_then(|id| document.folders.iter().find(|f| f.id == id))
                .map(|f| f.name.as_str())
                .unwrap_or("Unfiled");
            let suffix = if item.enabled { "" } else { " · disabled" };
            Target {
                id: item.id,
                caption: format!("{} · #{} · {}{}", item.name, item.id, folder, suffix),
                description: item.description.clone(),
                searchable: format!("{} {} {}", item.name, folder, item.description).to_lowercase(),
                signature: item.signature.clone(),
            }
        })
        .collect()
}

pub(in crate::gpui_frontend::mkmacro) struct BindingContext {
    revision: Arc<()>,
    controls: Arc<()>,
    owner: u64,
    insertion: Option<usize>,
    outputs: Vec<MkMacroOutput>,
    variables: VariableCatalog,
    targets: Vec<Target>,
    pending: Option<u64>,
}

pub(super) struct OpenTarget {
    pub(super) id: u64,
    controls: Arc<()>,
}

impl OpenTarget {
    pub(super) fn current(&self, context: &BindingContext, draft: &Payload, action: &MkAction) -> bool {
        Arc::ptr_eq(&self.controls, &context.controls)
            && context.pending.is_none()
            && self.id != context.owner
            && self.id != 0
            && context.targets.iter().filter(|t| t.id == self.id).count() == 1
            && matches!(draft, Payload::CallMacro(call) if call.macro_id == self.id)
            && matches!(action, MkAction::CallMacro(call) if call.macro_id == self.id)
    }
}

impl BindingContext {
    pub(super) fn retire_controls(&mut self) {
        self.controls = Arc::new(());
    }

    pub(super) fn variables(&self) -> &VariableCatalog {
        &self.variables
    }

    pub(in crate::gpui_frontend::mkmacro) fn capture(
        manager: &Manager,
        owner: &MkMacro,
        step: Option<u64>,
        payload: &Payload,
    ) -> Self {
        let insertion = if step.is_none() {
            manager.ordinary_insert.as_ref().and_then(|intent| intent.position(&owner.steps).ok())
        } else { None };
        let index = step.and_then(|id| owner.steps.iter().position(|s| s.id == id))
            .or(insertion).unwrap_or(owner.steps.len());
        Self {
            revision: manager.draft.revision().clone(),
            controls: Arc::new(()),
            owner: owner.id,
            insertion,
            outputs: owner.signature.outputs.clone(),
            variables: VariableCatalog::before_macro(&manager.draft, owner.id, index),
            targets: if matches!(payload, Payload::CallMacro(_)) {
                targets(&manager.draft)
            } else {
                Vec::new()
            },
            pending: None,
        }
    }

    pub(in crate::gpui_frontend::mkmacro) fn check(
        &self,
        manager: &Manager,
        step: Option<u64>,
        replacement: MkStep,
    ) -> Result<(), String> {
        if manager.selected != Some(self.owner) || !Arc::ptr_eq(&self.revision, manager.draft.revision()) {
            return Err(STALE.into());
        }
        if self.pending.is_some() {
            return Err("Confirm or cancel the target change before applying.".into());
        }
        check_candidate_at(&manager.draft, self.owner, step, self.insertion, replacement)
    }

    // Keep existing input entities for untouched bindings, including incomplete
    // numeric text. The common step controls always follow the binding slots.
    fn edit_call<T>(
        &mut self,
        call: &mut MkCallMacroPayload,
        change: &Change,
        fields: &mut Vec<T>,
        mut input: impl FnMut(String) -> T,
    ) -> bool {
        let end = call.arguments.len() * 2;
        let target = self.targets.iter().find(|t| t.id == call.macro_id);
        match *change {
            Change::Select(id) => {
                if id == call.macro_id || id == self.owner || !self.targets.iter().any(|t| t.id == id) {
                    return false;
                }
                self.pending = Some(id);
            }
            Change::Confirm(id) => {
                if id == call.macro_id || self.pending != Some(id) {
                    return false;
                }
                fields.drain(..end + call.outputs.len());
                *call = MkCallMacroPayload { macro_id: id, ..Default::default() };
                self.pending = None;
            }
            Change::Cancel => self.pending = None,
            Change::Provide(i) => {
                let Some(p) = target.and_then(|t| t.signature.parameters.get(i)) else { return false };
                if call.arguments.iter().any(|b| b.parameter_id == p.id) {
                    return false;
                }
                let source = literal(p.value_type);
                fields.splice(end..end, action_draft::source_fields(&source).map(input));
                call.arguments.push(MkCallArgumentBinding { parameter_id: p.id, source });
            }
            Change::Remove(i) if i < call.arguments.len() => {
                call.arguments.remove(i);
                fields.drain(i * 2..i * 2 + 2);
            }
            Change::Source(i, ref source) if i < call.arguments.len() => {
                call.arguments[i].source = source.clone();
                fields.splice(i * 2..i * 2 + 2, action_draft::source_fields(source).map(input));
            }
            Change::Map(i) => {
                let Some(o) = target.and_then(|t| t.signature.outputs.get(i)) else { return false };
                if call.outputs.iter().any(|b| b.output_id == o.id) {
                    return false;
                }
                fields.insert(end + call.outputs.len(), input(o.name.clone()));
                call.outputs.push(MkCallOutputBinding { output_id: o.id, caller_variable: o.name.clone() });
            }
            Change::Unmap(i) if i < call.outputs.len() => {
                call.outputs.remove(i);
                fields.remove(end + i);
            }
            _ => return false,
        }
        true
    }
}

fn check_candidate_at(
    document: &MkMacroDocument,
    owner_id: u64,
    step: Option<u64>,
    insertion: Option<usize>,
    mut replacement: MkStep,
) -> Result<(), String> {
    let mut candidate = document.clone();
    let owner = candidate.macros.iter().position(|m| m.id == owner_id).ok_or(STALE)?;
    // Document analysis skips Return bindings for invalid signatures. Empty
    // preparation checks the signature without requiring caller arguments.
    if matches!(replacement.action, MkAction::Return(_)) {
        let signature = &candidate.macros[owner].signature;
        prepare_parameters(&signature.parameters, &signature.outputs, &Default::default())
            .map_err(|error| error.message)?;
    }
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
        let index = insertion.filter(|&index| index <= steps.len()).ok_or(STALE)?;
        replacement.id = 0;
        steps.push(replacement);
        repair_ids(&mut candidate);
        let steps = &mut candidate.macros[owner].steps;
        let id = steps.last().filter(|step| step.id != 0).ok_or(STALE)?.id;
        steps[index..].rotate_right(1);
        id
    };
    if let Some(error) = analyze_document(&candidate)
        .diagnostics
        .into_iter()
        .find(|d| d.severity == DiagnosticSeverity::Fatal && d.macro_id == owner_id && d.step_id == Some(id))
    {
        return Err(error.message);
    }
    Ok(())
}

#[cfg(test)]
fn check_candidate(document: &MkMacroDocument, owner_id: u64, step: Option<u64>, replacement: MkStep) -> Result<(), String> {
    let end = document.macros.iter().find(|m| m.id == owner_id).map(|m| m.steps.len());
    check_candidate_at(document, owner_id, step, end, replacement)
}

fn literal(kind: MkValueType) -> MkValueSource {
    MkValueSource::Literal(match kind {
        MkValueType::String => MkValue::String(String::new()),
        MkValueType::Number => MkValue::Number(0.),
        MkValueType::Boolean => MkValue::Boolean(false),
        MkValueType::Point => MkValue::Point(Default::default()),
    })
}

fn literal_for_definition(kind: Option<MkValueType>) -> MkValueSource {
    kind.map_or(MkValueSource::Literal(MkValue::Null), literal)
}

enum Change {
    OpenTarget(u64),
    Provide(usize),
    Remove(usize),
    Source(usize, MkValueSource),
    Select(u64),
    Confirm(u64),
    Cancel,
    Map(usize),
    Unmap(usize),
}

impl Pane {
    pub(in crate::gpui_frontend::mkmacro) fn binding_context(&self) -> Option<&BindingContext> {
        self.editor.as_ref()?.binding_context.as_ref()
    }

    pub(super) fn binding_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element() };
        let Some(context) = &editor.binding_context else {
            return Label::new("This action requires a macro signature.").id("binding-no-signature").into_any_element();
        };
        let enabled = self.interactive(cx);
        let button = |id: &'static str, index: usize, label: String, selected: bool, change: Change| {
            let mount = self.mount.clone();
            let draft = editor.comment.entity_id();
            let controls = context.controls.clone();
            let disabled = !enabled || matches!(change, Change::Select(id) if id == context.owner)
                || matches!(change, Change::OpenTarget(id) if context.pending.is_some() || id == context.owner);
            Button::new((id, index as u64))
                .small()
                .label(label)
                .selected(selected)
                .disabled(disabled)
                .tab_stop(!disabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if disabled
                        || selected
                        || !mount.is_current()
                        || !mount.matches(&pane.mount)
                        || !pane.in_host(window)
                        || !pane.interactive(cx)
                        || !window.is_window_active()
                        || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                    {
                        return;
                    }
                    let Some(editor) = pane.editor.as_mut() else { return };
                    if editor.comment.entity_id() != draft {
                        return;
                    }
                    let Some(context) = editor.binding_context.as_mut() else { return };
                    if !Arc::ptr_eq(&controls, &context.controls) {
                        return;
                    }
                    if let Change::OpenTarget(id) = change {
                        pane.apply(Some(OpenTarget { id, controls: controls.clone() }), window, cx);
                        return;
                    }
                    let inputs = |source: &MkValueSource, window: &mut Window, cx: &mut Context<Self>| {
                        action_draft::source_fields(source)
                            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
                    };
                    match &mut editor.payload {
                        Payload::CallMacro(call) => {
                            if !context.edit_call(call, &change, &mut editor.fields, |value| {
                                cx.new(|cx| InputState::new(window, cx).default_value(value))
                            }) {
                                return;
                            }
                            editor.payload_field_count = call.arguments.len() * 2 + call.outputs.len();
                        }
                        Payload::Return(payload) => {
                            match &change {
                                Change::Provide(index) => {
                                    let Some(output) = context.outputs.get(*index) else { return };
                                    if payload.outputs.iter().any(|b| b.output_id == output.id) {
                                        return;
                                    }
                                    let source = literal(output.value_type);
                                    let end = editor.payload_field_count;
                                    editor.fields.splice(end..end, inputs(&source, window, cx));
                                    payload
                                        .outputs
                                        .push(MkReturnValueBinding { output_id: output.id, source });
                                }
                                Change::Remove(index) | Change::Source(index, _) => {
                                    let start = *index * 2;
                                    if *index >= payload.outputs.len() {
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
                                _ => return,
                            }
                            editor.payload_field_count = payload.outputs.len() * 2;
                        }
                        _ => return,
                    }
                    context.controls = Arc::new(());
                    editor.error = None;
                    cx.notify();
                }))
        };
        let mut form = div().id("mkmacro-bindings").flex().flex_col().gap_2();
        let mut sources = Vec::new();
        let mut available = Vec::new();
        match &editor.payload {
            Payload::Return(payload) => {
                form = form.child(Label::new("Return").id("binding-return-heading").text_size(px(18.)));
                if context.outputs.is_empty() {
                    form = form.child(
                        Label::new(
                            "This macro declares no outputs. Return ends the current macro immediately.",
                        )
                        .id("binding-return-no-outputs")
                        .whitespace_normal(),
                    );
                }
                for binding in &payload.outputs {
                    let definition = context.outputs.iter().find(|o| o.id == binding.output_id);
                    sources.push((
                        binding.output_id,
                        &binding.source,
                        "output",
                        definition.map(|o| (&o.name, o.value_type)),
                    ));
                }
                for output in &context.outputs {
                    available.push((
                        output.id,
                        format!("Provide {} ({})", output.name, output.value_type.label()),
                    ));
                }
            }
            Payload::CallMacro(call) => {
                let Some(filter) = &self.filter else { return Empty.into_any_element() };
                let target = context.targets.iter().find(|t| t.id == call.macro_id);
                let caption = target.map(|t| t.caption.clone()).unwrap_or_else(|| {
                    if call.macro_id == 0 {
                        "Choose a macro…".into()
                    } else {
                        format!("Missing macro #{}", call.macro_id)
                    }
                });
                let query = filter.read(cx).value().trim().to_lowercase();
                let mut list =
                    div().id("call-targets").flex().flex_col().max_h(px(150.)).overflow_y_scroll().gap_1();
                for (i, t) in context.targets.iter().enumerate() {
                    if !t.searchable.contains(&query) {
                        continue;
                    }
                    list = list.child(
                        button(
                            "target",
                            i,
                            t.caption.clone(),
                            context.pending.unwrap_or(call.macro_id) == t.id,
                            Change::Select(t.id),
                        )
                        .flex_shrink_0()
                        .tooltip(t.description.clone()),
                    );
                }
                form = form
                    .child(Label::new("Call Macro").id("binding-call-heading").text_size(px(18.)))
                    .child(Label::new(caption).id("binding-call-caption").whitespace_normal())
                    .child(Label::new("Find target").id("binding-find-target"))
                    .child(Input::new(filter).aria_label("Find target").disabled(!enabled))
                    .child(list);
                if let Some(id) = context.pending {
                    if let Some(target) = context.targets.iter().find(|t| t.id == id) {
                        form = form.child(Label::new(target.caption.clone()).id("binding-pending-target").whitespace_normal());
                    }
                    form = form.child(Label::new("Changing target clears all argument and output bindings so equal numeric IDs cannot be reinterpreted.").id("binding-target-warning").whitespace_normal())
                    .child(div().flex().flex_wrap().gap_1()
                        .child(button("replace", 0, "Replace Target & Clear Bindings".into(), false, Change::Confirm(id)))
                        .child(button("cancel-target", 0, "Cancel Target Change".into(), false, Change::Cancel)));
                }
                if let Some(target) = target && self.review.is_none() {
                    form = form.child(button(
                        "mkmacro-call-open-target", 0, "Apply and Open Target".into(), false,
                        Change::OpenTarget(target.id),
                    ));
                }
                form = form.child(Label::new("Arguments").id("binding-arguments-heading").text_size(px(18.)));
                let parameters = target.map(|t| t.signature.parameters.as_slice()).unwrap_or_default();
                for binding in &call.arguments {
                    let definition = parameters.iter().find(|p| p.id == binding.parameter_id);
                    sources.push((
                        binding.parameter_id,
                        &binding.source,
                        "parameter",
                        definition.map(|p| (&p.name, p.value_type)),
                    ));
                }
                for p in parameters {
                    let note =
                        if p.default_value.is_some() { "uses default when omitted" } else { "required" };
                    available.push((p.id, format!("Bind {} · {} · {note}", p.name, p.value_type.label())));
                }
            }
            _ => return Empty.into_any_element(),
        }
        let mut seen = std::collections::HashSet::new();
        for (i, (id, source, noun, definition)) in sources.into_iter().enumerate() {
            let title = definition.map_or_else(
                || format!("Obsolete {noun} #{}", id.0),
                |(name, kind)| format!("{} · #{} · {}", name, id.0, kind.label()),
            );
            let mut row = div().id(("binding-source", i as u64)).flex().flex_col().gap_1().child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Label::new(title).id(("binding-source-title", i as u64)).whitespace_normal())
                    .child(button("remove", i, "Remove".into(), false, Change::Remove(i))),
            );
            if !seen.insert(id) {
                row = row.child(
                    Label::new("Duplicate binding")
                        .id(("binding-source-duplicate", i as u64))
                        .text_color(appearance::to_hsla(appearance::current(cx).palette.error)),
                );
            }
            let variable = matches!(source, MkValueSource::Variable { .. });
            let incompatible = definition.filter(|(_, kind)| {
                matches!(source,
                MkValueSource::Literal(v) if !kind.accepts(v))
            });
            let label = incompatible
                .map_or_else(|| "Literal".into(), |(_, kind)| format!("Replace with {} value", kind.label()));
            let modes = div().flex().gap_1().child(button(
                "literal",
                i,
                label,
                !variable && incompatible.is_none(),
                Change::Source(i, literal_for_definition(definition.map(|(_, kind)| kind))),
            ));
            row = row.child(modes.child(button(
                "variable",
                i,
                "Variable".into(),
                variable,
                Change::Source(i, MkValueSource::Variable { name: String::new() }),
            )));
            let input = |offset: usize, label: &'static str| {
                Input::new(&editor.fields[i * 2 + offset]).aria_label(label).disabled(!enabled)
            };
            match source {
                MkValueSource::Variable { .. } => {
                    row = row.child(input(0, "Variable name"));
                    row = row.child(suggestions_button(self, ("binding-variable-suggestions", i as u64),
                        &context.variables, definition.map(|(_, kind)| kind), i * 2,
                        move |editor| match &editor.payload {
                            Payload::CallMacro(call) => call.arguments.get(i).is_some_and(|b| matches!(b.source, MkValueSource::Variable { .. })),
                            Payload::Return(payload) => payload.outputs.get(i).is_some_and(|b| matches!(b.source, MkValueSource::Variable { .. })),
                            _ => false,
                        }, enabled, cx));
                }
                MkValueSource::Literal(MkValue::Boolean(value)) => {
                    row = row.child(div().flex().gap_1().children([false, true].map(|v| {
                        button(
                            if v { "true" } else { "false" },
                            i,
                            v.to_string(),
                            *value == v,
                            Change::Source(i, MkValueSource::Literal(MkValue::Boolean(v))),
                        )
                    })));
                }
                MkValueSource::Literal(MkValue::Point(_)) => {
                    row = row.child(
                        div()
                            .flex()
                            .gap_1()
                            .child(Label::new("X").id(("binding-point-x", i as u64)))
                            .child(self.numeric_field(numeric_fields::Field::BindingX(i), "X", false, !enabled, cx))
                            .child(Label::new("Y").id(("binding-point-y", i as u64)))
                            .child(self.numeric_field(numeric_fields::Field::BindingY(i), "Y", false, !enabled, cx)),
                    );
                }
                MkValueSource::Literal(MkValue::Null) => row = row.child(Label::new("Null").id(("binding-null", i as u64))),
                MkValueSource::Literal(MkValue::Number(_)) => {
                    row = row.child(self.numeric_field(numeric_fields::Field::BindingNumber(i), "Literal value", false, !enabled, cx));
                }
                MkValueSource::Literal(_) => row = row.child(input(0, "Literal value")),
            }
            form = form.child(row);
        }
        for (i, (id, caption)) in available.into_iter().enumerate() {
            if !seen.contains(&id) {
                form = form.child(button("provide", i, caption, false, Change::Provide(i)));
            }
        }
        if let Payload::CallMacro(call) = &editor.payload {
            form = form.child(Label::new("Output mappings").id("binding-output-heading").text_size(px(18.)));
            let outputs = context
                .targets
                .iter()
                .find(|t| t.id == call.macro_id)
                .map(|t| t.signature.outputs.as_slice())
                .unwrap_or_default();
            seen.clear();
            for (i, mapping) in call.outputs.iter().enumerate() {
                let title = outputs.iter().find(|o| o.id == mapping.output_id).map_or_else(
                    || format!("Obsolete output #{}", mapping.output_id.0),
                    |o| format!("{} · #{} · {}", o.name, o.id.0, o.value_type.label()),
                );
                let mut mapping_row = div().id(("binding-output-row", i as u64))
                    .flex().flex_col().gap_1().child(
                        div().flex().items_center().gap_1()
                            .child(Label::new(title).id(("binding-output-title", i as u64)).whitespace_normal())
                            .child(button("unmap", i, "Remove".into(), false, Change::Unmap(i))),
                    );
                if !seen.insert(mapping.output_id) {
                    mapping_row = mapping_row.child(
                        Label::new("Duplicate binding")
                            .id(("binding-output-duplicate", i as u64))
                            .text_color(appearance::to_hsla(appearance::current(cx).palette.error)),
                    );
                }
                mapping_row = mapping_row.child(Label::new("Caller variable").id(("binding-caller-variable", i as u64))).child(
                    Input::new(&editor.fields[call.arguments.len() * 2 + i])
                        .aria_label("Caller variable")
                        .disabled(!enabled),
                );
                form = form.child(mapping_row);
            }
            for (i, output) in outputs.iter().enumerate() {
                if !seen.contains(&output.id) {
                    form = form.child(button(
                        "map",
                        i,
                        format!("Map {} ({})", output.name, output.value_type.label()),
                        false,
                        Change::Map(i),
                    ));
                }
            }
        }
        form.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn suggestions_filter_effective_types_and_explain_provenance_and_uncertainty() {
        use multi_launcher::mkmacro::{
            MkValue, authoring_analysis::{VariableAvailability, VariableUncertaintyReason},
        };
        let mut document = call_document();
        let step = |id, name: &str, value| MkStep {
            id, enabled: true, breakpoint: false, repeat: 1, delay_after_ms: 0,
            on_error: Default::default(), metadata: Default::default(),
            action: MkAction::SetVariable { name: name.into(), value },
        };
        document.macros[0].steps = vec![
            step(1, "shadow", MkValue::Number(1.)),
            step(2, "shadow", MkValue::String("later".into())),
            step(3, "amount", MkValue::Number(2.)),
        ];
        let catalog = VariableCatalog::before_macro(&document, 1, usize::MAX);
        let numbers = suggestions(&catalog, Some(MkValueType::Number));
        assert_eq!(numbers.len(), 1);
        assert_eq!(numbers[0].0, "amount");
        assert!(numbers[0].1.contains("Number"));
        assert!(numbers[0].2.contains("Produced by"));
        assert!(numbers[0].2.contains(VARIABLE_SCOPE));
        assert!(suggestions(&catalog, None).len() >= 2);
        let mut conditional = catalog.effective_variables().iter().find(|v| v.name == "amount").unwrap().clone();
        conditional.availability = VariableAvailability::PossiblyUnavailable;
        conditional.uncertainty_reasons.push(VariableUncertaintyReason::MayBeUnset);
        let (label, detail) = suggestion_text(&conditional);
        assert!(label.contains("⚠"));
        assert!(detail.contains("unset"));
        assert!(detail.contains(VARIABLE_SCOPE));
    }
    use action_draft::Kind;
    use multi_launcher::mkmacro::{MkPoint, MkReturnPayload, MkSignatureId};

    fn binding(id: u64, source: MkValueSource) -> MkReturnValueBinding {
        MkReturnValueBinding { output_id: MkSignatureId(id), source }
    }

    fn call_document() -> MkMacroDocument {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [
                {"id": 1, "name": "Caller", "enabled": true},
                {"id": 2, "name": "First", "enabled": true, "description": "Compute totals"},
                {"id": 3, "name": "Second", "enabled": true}
            ]
        }))
        .unwrap();
        for item in &mut document.macros[1..] {
            item.signature.parameters.push(multi_launcher::mkmacro::MkMacroParameter {
                id: MkSignatureId(9),
                name: "amount".into(),
                value_type: MkValueType::Number,
                input_kind: Default::default(),
                default_value: None,
                description: String::new(),
            });
            item.signature.outputs.push(MkMacroOutput {
                id: MkSignatureId(8),
                name: "answer".into(),
                value_type: MkValueType::Number,
                description: String::new(),
            });
        }
        document
    }

    #[::core::prelude::v1::test]
    fn mkmacro_call_target_captions_disambiguate_same_name_in_same_folder() {
        let mut document = call_document();
        document.macros[2].name = "First".into();
        let choices = targets(&document);
        assert_eq!(choices[1].caption, "First · #2 · Unfiled");
        assert_eq!(choices[2].caption, "First · #3 · Unfiled");
    }

    #[::core::prelude::v1::test]
    fn mkmacro_call_open_target_requires_current_confirmed_draft_and_composed_destination() {
        let document = call_document();
        let mut context = BindingContext {
            revision: Arc::new(()),
            controls: Arc::new(()),
            owner: 1,
            insertion: None,
            outputs: vec![],
            variables: VariableCatalog::before_macro(&document, 1, 0),
            targets: targets(&document),
            pending: None,
        };
        let request = OpenTarget { id: 2, controls: context.controls.clone() };
        let call = |macro_id| MkCallMacroPayload { macro_id, ..Default::default() };
        let draft = Payload::CallMacro(call(2));
        let composed = MkAction::CallMacro(call(2));
        assert!(request.current(&context, &draft, &composed));
        assert!(!request.current(&context, &draft, &MkAction::CallMacro(call(3))));
        assert!(!request.current(&context, &Payload::CallMacro(call(3)), &composed));
        for id in [0, 1, 99] {
            let invalid = OpenTarget { id, controls: context.controls.clone() };
            assert!(!invalid.current(&context, &Payload::CallMacro(call(id)), &MkAction::CallMacro(call(id))));
        }
        context.pending = Some(3);
        assert!(!request.current(&context, &draft, &composed));
        context.pending = None;
        context.controls = Arc::new(());
        assert!(!request.current(&context, &draft, &composed));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_call_target_confirmation_preserves_unfinished_fields_until_confirmed() {
        let document = call_document();
        let mut context = BindingContext {
            revision: Arc::new(()),
            controls: Arc::new(()),
            owner: 1,
            insertion: None,
            outputs: vec![],
            variables: VariableCatalog::before_macro(&document, 1, 0),
            targets: targets(&document),
            pending: None,
        };
        assert!(context.targets[1].searchable.contains("first unfiled compute totals"));
        let mut call = MkCallMacroPayload { macro_id: 2, ..Default::default() };
        let mut fields = vec!["label".to_owned(), "1".to_owned(), "0".to_owned()];
        let edit =
            |context: &mut BindingContext,
             call: &mut MkCallMacroPayload,
             fields: &mut Vec<String>,
             change| { context.edit_call(call, &change, fields, std::convert::identity) };
        assert!(!edit(&mut context, &mut call, &mut fields, Change::Select(1)));
        assert!(edit(&mut context, &mut call, &mut fields, Change::Map(0)));
        fields[0] = "destination".into();
        assert!(edit(&mut context, &mut call, &mut fields, Change::Provide(0)));
        fields[0] = "-".into();
        let before = call.clone();
        assert!(!edit(&mut context, &mut call, &mut fields, Change::Select(2)));
        assert!(context.pending.is_none());
        assert!(!edit(&mut context, &mut call, &mut fields, Change::Confirm(2)));
        assert_eq!(call, before);
        assert_eq!(fields, ["-", "", "destination", "label", "1", "0"]);
        for change in [Change::Select(3), Change::Cancel, Change::Select(3)] {
            assert!(edit(&mut context, &mut call, &mut fields, change));
            assert_eq!(call, before);
            assert_eq!(fields, ["-", "", "destination", "label", "1", "0"]);
        }
        assert!(!edit(&mut context, &mut call, &mut fields, Change::Select(2)));
        assert_eq!(context.pending, Some(3));
        assert!(!edit(&mut context, &mut call, &mut fields, Change::Confirm(2)));
        assert!(edit(&mut context, &mut call, &mut fields, Change::Confirm(3)));
        assert_eq!(call, MkCallMacroPayload { macro_id: 3, ..Default::default() });
        assert_eq!(fields, ["label", "1", "0"]);
        assert!(context.pending.is_none());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_call_catalog_typed_bindings_and_checked_candidate() {
        let mut document = call_document();
        let kind = Kind::CallMacro;
        assert!(Kind::ALL.contains(&kind));
        assert!(kind.matches_query("reusable macro"));
        assert_eq!(kind.category(), "Logic");
        let mut step = repeat_authoring::authored_step(
            kind.default_action(),
            step_fields::Common { repeat: 1, delay: 0 },
            action_draft::StepSettings::default(),
        );
        step.id = 10;
        document.macros[0].steps.push(step.clone());
        let before = document.clone();
        let check = |action| {
            let mut candidate = step.clone();
            candidate.action = action;
            check_candidate(&document, 1, Some(10), candidate)
        };
        assert!(check(kind.default_action()).is_err());
        let mut call = MkCallMacroPayload { macro_id: 2, ..Default::default() };
        assert!(check(MkAction::CallMacro(call.clone())).is_err());
        call.arguments.push(MkCallArgumentBinding {
            parameter_id: MkSignatureId(9),
            source: literal(MkValueType::Number),
        });
        call.outputs
            .push(MkCallOutputBinding { output_id: MkSignatureId(8), caller_variable: "answer".into() });
        let original = MkAction::CallMacro(call.clone());
        assert_eq!(Kind::of(&original), Some(kind));
        let draft = Payload::from_action(original).unwrap();
        assert_eq!(draft.values(), ["0", "", "answer"]);
        assert!(draft.compose(["NaN", "", "result"]).is_err());
        assert!(draft.compose(["1", ""]).is_err());
        assert!(check(draft.compose(["1", "", ""]).unwrap()).is_err());
        let edited = draft.compose(["1.25", "", "result"]).unwrap();
        call.arguments[0].source = MkValueSource::Literal(MkValue::Number(1.25));
        call.outputs[0].caller_variable = "result".into();
        assert_eq!(edited, MkAction::CallMacro(call.clone()));
        assert!(check(edited).is_ok());
        call.outputs[0].output_id = MkSignatureId(99);
        assert!(check(MkAction::CallMacro(call)).is_err());
        assert_eq!(document, before);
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
        assert_eq!(
            applied,
            MkAction::Return(MkReturnPayload {
                outputs: vec![
                    binding(9, MkValueSource::Literal(MkValue::Number(1.25))),
                    binding(2, MkValueSource::Literal(MkValue::Point(MkPoint { x: -2, y: 8 }))),
                    binding(7, MkValueSource::Literal(MkValue::String(" text ".into()))),
                    binding(3, MkValueSource::Literal(MkValue::Boolean(false))),
                    binding(4, MkValueSource::Variable { name: "next".into() }),
                ],
            })
        );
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
        }))
        .unwrap();
        let mut step = repeat_authoring::authored_step(
            Kind::Return.default_action(),
            step_fields::Common { repeat: 1, delay: 0 },
            action_draft::StepSettings::default(),
        );
        step.id = 10;
        document.macros[0].steps.push(step.clone());
        document.macros[0].playback.speed_percent = 0;
        assert!(analyze_document(&document).diagnostics.iter().any(|d| d.macro_id == 1
            && d.step_id.is_none()
            && d.code == "invalid_speed"
            && d.severity == DiagnosticSeverity::Fatal));
        assert!(check_candidate(&document, 1, Some(10), step.clone()).is_ok());

        let output = MkMacroOutput {
            id: MkSignatureId(8),
            name: "answer".into(),
            value_type: MkValueType::Number,
            description: String::new(),
        };
        document.macros[0].signature.outputs = vec![output.clone(), output];
        let before = document.clone();
        assert!(check_candidate(&document, 1, Some(10), step.clone()).is_err());
        assert!(check_candidate(&document, 1, None, step).is_err());
        assert_eq!(document, before);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_binding_candidate_uses_the_captured_insertion_boundary() {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 1, "name": "Owner"}]
        })).unwrap();
        let authored = |action| repeat_authoring::authored_step(
            action, step_fields::Common { repeat: 1, delay: 0 }, action_draft::StepSettings::default(),
        );
        for (id, value) in [(10, MkValue::Number(1.0)), (20, MkValue::String("text".into()))] {
            let mut step = authored(MkAction::SetVariable { name: "value".into(), value });
            step.id = id;
            document.macros[0].steps.push(step);
        }
        let step = authored(MkAction::WriteClipboardText(multi_launcher::mkmacro::MkWriteClipboardTextPayload {
            source: MkValueSource::Variable { name: "value".into() },
        }));
        let before = document.clone();
        assert!(check_candidate_at(&document, 1, None, Some(1), step.clone()).is_err());
        assert!(check_candidate_at(&document, 1, None, Some(2), step.clone()).is_ok());
        assert!(check_candidate_at(&document, 1, None, Some(3), step.clone()).is_err());
        assert!(check_candidate_at(&document, 1, None, None, step).is_err());
        assert_eq!(document, before);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_obsolete_variable_switches_to_null_without_rebinding() {
        let mut draft = Payload::Return(MkReturnPayload {
            outputs: vec![binding(99, MkValueSource::Variable { name: "old".into() })],
        });
        let Payload::Return(payload) = &mut draft else { unreachable!() };
        payload.outputs[0].source = literal_for_definition(None);
        assert_eq!(
            draft.compose(["", ""]).unwrap(),
            MkAction::Return(MkReturnPayload {
                outputs: vec![binding(99, MkValueSource::Literal(MkValue::Null))],
            })
        );
        let Payload::Return(payload) = &mut draft else { unreachable!() };
        payload.outputs.remove(0);
        assert_eq!(draft.compose([]).unwrap(), Kind::Return.default_action());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_return_checks_candidate_by_owner_and_step_before_commit() {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 1, "name": "Owner"}]
        }))
        .unwrap();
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
            id: MkSignatureId(8),
            name: "answer".into(),
            value_type: MkValueType::Number,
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
