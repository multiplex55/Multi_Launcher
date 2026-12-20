use super::*;
use multi_launcher::mkmacro::{
    DiagnosticSeverity, MkValueSource, MkValueType,
    authoring_analysis::{VariableCatalog, VariableValueType, clipboard_text_source_diagnostics},
    variables::{is_builtin, validate_variable_reference},
};

enum Change {
    Mode(bool),
    Replace,
    Choose(String),
}

fn source_diagnostic(source: &MkValueSource, catalog: &VariableCatalog) -> Option<(DiagnosticSeverity, String)> {
    if let MkValueSource::Variable { name } = source {
        if let Err(error) = validate_variable_reference(name) {
            return Some((DiagnosticSeverity::Fatal, error.to_owned()));
        }
    }
    if let Some(diagnostic) = clipboard_text_source_diagnostics(source, catalog, 0, 0).into_iter().next() {
        return Some((diagnostic.severity, diagnostic.message));
    }
    if let MkValueSource::Variable { name } = source {
        if !is_builtin(name) && !catalog.effective_variables().iter().any(|entry| entry.name == *name) {
            return Some((DiagnosticSeverity::Warning, "No reachable prior definition is known for this variable.".into()));
        }
    }
    None
}

impl Editor {
    pub(super) fn clipboard_write_diagnostic(&self, cx: &App) -> Option<(DiagnosticSeverity, String)> {
        let action_draft::Payload::WriteClipboardText(payload) = &self.payload else { return None };
        let source = match &payload.source {
            MkValueSource::Variable { .. } => {
                let name = self.fields[0].read(cx).value().to_string();
                MkValueSource::Variable { name }
            }
            source => source.clone(),
        };
        let empty = VariableCatalog::default();
        let catalog = self.binding_context.as_ref().map_or(&empty, |context| context.variables());
        source_diagnostic(&source, catalog)
    }
}

impl Pane {
    pub(super) fn clipboard_write_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element() };
        let action_draft::Payload::WriteClipboardText(payload) = &editor.payload else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let variable = matches!(payload.source, MkValueSource::Variable { .. });
        let incompatible = matches!(&payload.source, MkValueSource::Literal(value) if !matches!(value, MkValue::String(_)));
        let button = |id: (&'static str, u64), label: String, selected: bool, change: Change| {
            let mount = self.mount.clone();
            let draft = editor.comment.entity_id();
            Button::new(id).small().label(label).selected(selected)
                .disabled(!enabled).tab_stop(enabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if selected || !mount.is_current() || !mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx)
                        || !window.is_window_active() || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                    { return; }
                    let Some(editor) = pane.editor.as_mut() else { return };
                    if editor.comment.entity_id() != draft { return; }
                    match &change {
                        Change::Mode(next) => {
                            if !editor.payload.select_clipboard_source_mode(*next) { return; }
                            editor.clipboard_literal_initial = Some(String::new());
                            editor.fields[0].update(cx, |field, cx| field.set_value("", window, cx));
                            if let Some(text) = &editor.text {
                                text.update(cx, |text, cx| text.set_value("", window, cx));
                            }
                        }
                        Change::Replace => {
                            let action_draft::Payload::WriteClipboardText(payload) = &mut editor.payload else { return };
                            if !matches!(&payload.source, MkValueSource::Literal(value) if !matches!(value, MkValue::String(_))) { return; }
                            payload.source = MkValueSource::Literal(MkValue::String(String::new()));
                            editor.clipboard_literal_initial = Some(String::new());
                        }
                        Change::Choose(name) => {
                            let action_draft::Payload::WriteClipboardText(payload) = &editor.payload else { return };
                            if !matches!(payload.source, MkValueSource::Variable { .. }) { return; }
                            editor.fields[0].update(cx, |field, cx| field.set_value(name.clone(), window, cx));
                        }
                    }
                    editor.error = None;
                    cx.notify();
                }))
        };
        let mut form = div().id("mkmacro-write-clipboard").flex().flex_col().gap_2()
            .child(Label::new("Write Clipboard Text").text_size(px(18.)))
            .child(div().flex().gap_1()
                .child(button(("clipboard-literal", 0), "Literal".into(), !variable && !incompatible, Change::Mode(false)))
                .child(button(("clipboard-variable", 0), "Variable".into(), variable, Change::Mode(true))));
        if variable {
            form = form.child(Label::new("Variable"))
                .child(Input::new(&editor.fields[0]).aria_label("String variable name").disabled(!enabled));
            if let Some(context) = &editor.binding_context {
                let mut choices = div().flex().flex_wrap().gap_1();
                for (index, descriptor) in context.variables().effective_variables().iter().enumerate() {
                    if descriptor.value_type != VariableValueType::Known(MkValueType::String) { continue; }
                    let label = format!("{}{}", descriptor.name, descriptor.warning_marker().unwrap_or(""));
                    choices = choices.child(button(("clipboard-suggestion", index as u64), label, false, Change::Choose(descriptor.name.clone())));
                }
                form = form.child(choices);
            }
        } else if incompatible {
            form = form.child(button(("clipboard-replace", 0), "Replace with String value".into(), false, Change::Replace));
        } else if let Some(text) = &editor.text {
            form = form.child(Label::new("Text"))
                .child(Textarea::new(text).aria_label("Clipboard text").disabled(!enabled));
        }
        form = form.child(Label::new("Writes the selected String exactly; ${...} text is not expanded."));
        if let Some((_, message)) = editor.clipboard_write_diagnostic(cx) {
            form = form.child(Label::new(message));
        }
        form.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use action_draft::{Kind, Payload};
    use multi_launcher::mkmacro::{MkAction, MkWriteClipboardTextPayload};

    fn action(source: MkValueSource) -> MkAction {
        MkAction::WriteClipboardText(MkWriteClipboardTextPayload { source })
    }

    #[::core::prelude::v1::test]
    fn clipboard_write_defaults_and_exact_sources_roundtrip() {
        let default = action(MkValueSource::Literal(MkValue::String(String::new())));
        assert_eq!(Kind::WriteClipboardText.default_action(), default);
        assert!(Kind::WriteClipboardText.matches_query("clipboard"));
        for source in [
            MkValueSource::Literal(MkValue::String("  ${name}\r\nsecond line  ".into())),
            MkValueSource::Variable { name: "  historical 名称  ".into() },
        ] {
            let original = action(source);
            assert_eq!(Kind::of(&original), Some(Kind::WriteClipboardText));
            let draft = Payload::from_action(original.clone()).unwrap();
            let fields = draft.values();
            assert_eq!(draft.compose([fields[0].as_str()]), Ok(original));
            assert_eq!(draft.clipboard_observed_field(), Some(0));
        }
    }

    #[::core::prelude::v1::test]
    fn clipboard_write_mode_changes_are_explicit_and_invalid_sources_remain_repairable() {
        let original = action(MkValueSource::Literal(MkValue::Number(3.0)));
        let mut draft = Payload::from_action(original).unwrap();
        assert!(draft.compose([""]).is_err());
        assert!(draft.select_clipboard_source_mode(true));
        assert!(!draft.select_clipboard_source_mode(true));
        assert!(draft.compose([""]).is_err());
        assert_eq!(draft.compose(["mouse.x"]), Ok(action(MkValueSource::Variable { name: "mouse.x".into() })));
        assert!(draft.select_clipboard_source_mode(false));
        assert_eq!(draft.compose([""]), Ok(action(MkValueSource::Literal(MkValue::String(String::new())))));
        assert_eq!(draft.clipboard_observed_field(), Some(0));
        assert_eq!(Payload::from_action(MkAction::PromptInput(Default::default())).unwrap().clipboard_observed_field(), Some(3));
    }

    #[::core::prelude::v1::test]
    fn clipboard_write_diagnostics_preserve_runtime_reference_semantics() {
        let catalog = VariableCatalog::default();
        assert!(source_diagnostic(&MkValueSource::Literal(MkValue::String("${mouse.x}".into())), &catalog).is_none());
        assert!(matches!(source_diagnostic(&MkValueSource::Literal(MkValue::Boolean(true)), &catalog), Some((DiagnosticSeverity::Fatal, _))));
        assert!(matches!(source_diagnostic(&MkValueSource::Variable { name: String::new() }, &catalog), Some((DiagnosticSeverity::Fatal, _))));
        assert!(matches!(source_diagnostic(&MkValueSource::Variable { name: "mouse.x".into() }, &catalog), Some((DiagnosticSeverity::Fatal, _))));
        assert!(source_diagnostic(&MkValueSource::Variable { name: "active_window.title".into() }, &catalog).is_none());
        assert!(matches!(source_diagnostic(&MkValueSource::Variable { name: "missing 名称".into() }, &catalog), Some((DiagnosticSeverity::Warning, _))));
    }
}
