//! Transient inputs for an editor invocation. Values never enter the macro draft.
use super::*;
use multi_launcher::mkmacro::{
    prepare_parameters, MkInvocationSubset, MkInvocationValues, MkMacroParameter, MkParameterInputKind,
    MkPoint, MkValue, MkValueType,
};

pub(super) struct Field {
    pub(super) parameter: MkMacroParameter,
    pub(super) input: Entity<InputState>,
    pub(super) y: Option<Entity<InputState>>,
}

pub(super) struct Prompt {
    token: Arc<()>,
    selected: u64,
    revision: Arc<()>,
    mount: utility_mount::MountReceipt,
    debug: bool,
    subset: MkInvocationSubset,
    fields: Vec<Field>,
}

fn current_token(current: Option<&Arc<()>>, expected: &Arc<()>) -> bool {
    current.is_some_and(|current| Arc::ptr_eq(current, expected))
}

impl Field {
    pub(super) fn new(parameter: MkMacroParameter, window: &mut Window, cx: &mut App) -> Self {
        let (text, y) = match &parameter.default_value {
            Some(MkValue::String(value)) => (value.clone(), None),
            Some(MkValue::Number(value)) => (value.to_string(), None),
            Some(MkValue::Boolean(value)) => (value.to_string(), None),
            Some(MkValue::Point(point)) => (point.x.to_string(), Some(point.y.to_string())),
            _ => match parameter.value_type {
                MkValueType::String => (String::new(), None),
                MkValueType::Number => ("0".into(), None),
                MkValueType::Boolean => ("false".into(), None),
                MkValueType::Point => ("0".into(), Some("0".into())),
            },
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let y = y.map(|text| cx.new(|cx| InputState::new(window, cx).default_value(text)));
        Self { parameter, input, y }
    }

    pub(super) fn value(&self, cx: &App) -> Result<MkValue, String> {
        let read = |field: &Entity<InputState>| {
            let input = field.read(cx);
            if input.has_active_composition() {
                return Err("Finish entering the parameter first.".to_owned());
            }
            Ok(input.value().to_string())
        };
        let text = read(&self.input)?;
        match self.parameter.value_type {
            MkValueType::String => Ok(MkValue::String(text)),
            MkValueType::Number => text.trim().parse::<f64>().ok().filter(|value| value.is_finite())
                .map(MkValue::Number).ok_or_else(|| "Enter a finite number.".into()),
            MkValueType::Boolean => text.parse::<bool>().map(MkValue::Boolean)
                .map_err(|_| "Choose true or false.".into()),
            MkValueType::Point => {
                let coordinate = |text: &str| text.trim().parse::<i32>()
                    .map_err(|_| "Enter a signed whole number for each coordinate.".to_owned());
                let y = self.y.as_ref().ok_or("Missing point coordinate.")?;
                Ok(MkValue::Point(MkPoint { x: coordinate(&text)?, y: coordinate(&read(y)?)? }))
            }
        }
    }
}

impl Prompt {
    fn current(&self, view: &Manager, window: &Window) -> bool {
        self.mount.is_current() && self.mount.matches(&view.mount)
            && view.live(&self.mount, window) && window.is_window_active()
            && view.selected == Some(self.selected)
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && !view.fenced()
    }

    fn values(&self, cx: &App) -> Result<MkInvocationValues, String> {
        let mut values = MkInvocationValues::new();
        let mut parameters = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            values.insert(field.parameter.id, field.value(cx)?);
            parameters.push(field.parameter.clone());
        }
        prepare_parameters(&parameters, &[], &values)
            .map(|prepared| prepared.values).map_err(|error| error.to_string())
    }
}

impl Manager {
    fn invocation_token_current(&self, token: &Arc<()>) -> bool {
        current_token(self.invocation_parameters.as_ref().map(|prompt| &prompt.token), token)
    }

    pub(super) fn open_invocation_parameters(&mut self, debug: bool, subset: MkInvocationSubset,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.selected() else { return; };
        let id = item.id;
        let parameters = item.signature.parameters.clone();
        let fields = parameters.into_iter().map(|parameter| Field::new(parameter, window, cx)).collect();
        self.invocation_parameters = Some(Prompt {
            token: Arc::new(()),
            selected: id, revision: self.draft.revision().clone(), mount: self.mount.clone(),
            debug, subset, fields,
        });
        cx.notify();
    }

    fn browse_invocation_parameter(&mut self, token: Arc<()>, id: multi_launcher::mkmacro::MkSignatureId,
        folder: bool, cx: &mut Context<Self>) {
        if !self.invocation_token_current(&token) { return; }
        let Some(prompt) = self.invocation_parameters.as_ref() else { return; };
        if !prompt.mount.is_current() { return; }
        let host = self.host;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !folder, directories: folder, multiple: false,
            prompt: Some(if folder { "Choose a folder" } else { "Choose a file" }.into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = picker.await else { return; };
            let Some(path) = paths.into_iter().next() else { return; };
            let Some(path) = path.to_str().map(str::to_owned) else { return; };
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |view, cx| {
                    let Some(prompt) = view.invocation_parameters.as_ref() else { return; };
                    if !view.invocation_token_current(&token) || !prompt.current(view, window) { return; }
                    let Some(field) = prompt.fields.iter().find(|field| field.parameter.id == id) else { return; };
                    let expected = if folder { MkParameterInputKind::Folder } else { MkParameterInputKind::File };
                    if field.parameter.input_kind != expected { return; }
                    field.input.update(cx, |input, cx| input.set_value(path, window, cx));
                    cx.notify();
                });
            });
        }).detach();
    }

    fn finish_invocation_parameters(&mut self, token: &Arc<()>, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.invocation_token_current(token) { return; }
        let Some(prompt) = self.invocation_parameters.as_ref() else { return; };
        if !submit {
            self.invocation_parameters = None;
            cx.notify();
            return;
        }
        if !prompt.current(self, window) || window.has_active_dialog(cx) || window.has_active_prompt() {
            self.invocation_parameters = None;
            self.status = Some("The macro parameter request changed.".into());
            cx.notify();
            return;
        }
        let values = match prompt.values(cx) {
            Ok(values) => values,
            Err(error) => { self.status = Some(error); cx.notify(); return; }
        };
        let prompt = self.invocation_parameters.take().unwrap();
        self.status = None;
        self.start_run_mode_with_arguments(prompt.debug, prompt.subset, Some(values), window, cx);
        cx.notify();
    }

    pub(super) fn invocation_parameters_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(prompt) = self.invocation_parameters.as_ref() else {
            return div().into_any_element();
        };
        let token = prompt.token.clone();
        let fields = prompt.fields.iter().map(|field| {
            let id = field.parameter.id.0;
            let mut row = div().id(("invocation-parameter", id)).flex().flex_col().gap_1()
                .child(Label::new(format!("{} ({})", field.parameter.name, field.parameter.value_type.label())));
            if !field.parameter.description.is_empty() {
                row = row.child(Label::new(field.parameter.description.clone()));
            }
            let choices = match &field.parameter.input_kind {
                MkParameterInputKind::Choice(options) => Some(options.clone()),
                _ if field.parameter.value_type == MkValueType::Boolean => Some(vec!["true".into(), "false".into()]),
                _ => None,
            };
            if let Some(choices) = choices {
                let input = field.input.clone();
                for (index, choice) in choices.into_iter().enumerate() {
                    let value = choice.clone();
                    let input = input.clone();
                    let token = token.clone();
                    row = row.child(Button::new(("invocation-choice", index)).label(choice).small()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.invocation_token_current(&token) { return; }
                            input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                            cx.notify();
                        })));
                }
                row.child(Label::new(field.input.read(cx).value().to_string()))
            } else {
                row = row.child(Input::new(&field.input).small().aria_label(field.parameter.name.clone()));
                if let Some(y) = &field.y {
                    row = row.child(Input::new(y).small().aria_label("Y coordinate"));
                }
                if matches!(field.parameter.input_kind, MkParameterInputKind::File | MkParameterInputKind::Folder) {
                    let folder = field.parameter.input_kind == MkParameterInputKind::Folder;
                    let parameter = field.parameter.id;
                    let token = token.clone();
                    row = row.child(Button::new(("invocation-browse", id)).label("Browse…").small()
                        .on_click(cx.listener(move |view, _, _, cx| view.browse_invocation_parameter(token.clone(), parameter, folder, cx))));
                }
                row
            }
        }).collect::<Vec<_>>();
        let validation = prompt.values(cx).err();
        let valid = validation.is_none();
        let submit_token = token.clone();
        let cancel_token = token.clone();
        div().id("mkmacro-invocation-parameters").flex().flex_col().size_full().gap_2().p_2()
            .child(Label::new("Macro parameters"))
            .child(div().id("mkmacro-invocation-fields").flex().flex_col().gap_2()
                .min_h(px(0.)).overflow_y_scroll().children(fields))
            .children(validation.map(|error| Label::new(error).text_color(cx.theme().danger)))
            .children(self.status.clone().map(|error| Label::new(error).text_color(cx.theme().danger)))
            .child(div().flex().gap_2()
                .child(Button::new("mkmacro-invocation-submit").label("Run").disabled(!valid)
                    .on_click(cx.listener(move |view, _, window, cx| view.finish_invocation_parameters(&submit_token, true, window, cx))))
                .child(Button::new("mkmacro-invocation-cancel").label("Cancel")
                    .on_click(cx.listener(move |view, _, window, cx| view.finish_invocation_parameters(&cancel_token, false, window, cx)))))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                if !view.invocation_token_current(&token) { return; }
                window.prevent_default();
                cx.stop_propagation();
                view.finish_invocation_parameters(&token, false, window, cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::current_token;
    use std::sync::Arc;

    #[test]
    fn stale_prompt_callbacks_cannot_claim_a_successor() {
        let old = Arc::new(());
        let successor = Arc::new(());
        assert!(current_token(Some(&old), &old));
        assert!(!current_token(None, &old));
        assert!(!current_token(Some(&successor), &old));
        assert!(current_token(Some(&successor), &successor));
    }
}
