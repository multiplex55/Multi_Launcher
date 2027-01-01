//! Transient inputs for an editor invocation. Values never enter the macro draft.
use super::*;
mod number;
use multi_launcher::mkmacro::{
    prepare_parameters, MkInvocationSubset, MkInvocationValues, MkMacroParameter, MkParameterInputKind,
    MkPoint, MkValue, MkValueType,
};

pub(super) struct Field {
    number: number::State,
    pub(super) parameter: MkMacroParameter,
    pub(super) input: Entity<InputState>,
    pub(super) y: Option<Entity<InputState>>,
}

pub(super) struct Prompt {
    token: Arc<()>,
    selected: u64,
    revision: Arc<()>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    field_host: WindowId,
    selection: Arc<()>,
    selected_steps: std::collections::BTreeSet<u64>,
    focus: FocusHandle,
    macro_name: String,
    macro_description: String,
    debug: bool,
    subset: MkInvocationSubset,
    fields: Vec<Field>,
    _subscriptions: Vec<Subscription>,
}

fn guidance(default: Option<&MkValue>) -> String {
    let value = match default {
        None => return "Required • no default".into(),
        Some(MkValue::String(value)) => format!("{value:?}"),
        Some(MkValue::Number(value)) => value.to_string(),
        Some(MkValue::Boolean(value)) => value.to_string(),
        Some(MkValue::Point(point)) => format!("({}, {})", point.x, point.y),
        Some(MkValue::Null) => "null".into(),
    };
    format!("Default: {value}")
}

fn choice_id(parameter: u64, index: usize) -> String {
    format!("invocation-choice-{parameter}-{index}")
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
        Self { parameter, input, y, number: Default::default() }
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
            && view.host == self.host && window.window_handle() == self.host
            && view.field_host == self.field_host && window.window_handle().window_id() == self.field_host
            && view.selected == Some(self.selected)
            && view.step_selection.ids == self.selected_steps
            && Arc::ptr_eq(&view.step_selection_epoch, &self.selection)
            && Arc::ptr_eq(view.draft.revision(), &self.revision)
            && !view.fenced()
    }

    fn values(&self, cx: &App) -> Result<MkInvocationValues, String> {
        let mut values = MkInvocationValues::new();
        let mut parameters = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            values.insert(field.parameter.id, field.value(cx)
                .map_err(|error| format!("{}: {error}", field.parameter.name))?);
            parameters.push(field.parameter.clone());
        }
        prepare_parameters(&parameters, &[], &values)
            .map(|prepared| prepared.values).map_err(|error| error.to_string())
    }

    fn initial_focus(&self, cx: &App) -> FocusHandle {
        match self.fields.first() {
            Some(field) if field.parameter.value_type != MkValueType::Boolean
                && !matches!(field.parameter.input_kind, MkParameterInputKind::Choice(_)) =>
                field.input.focus_handle(cx),
            _ => self.focus.clone(),
        }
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
        let macro_name = item.name.clone();
        let macro_description = item.description.clone();
        let parameters = item.signature.parameters.clone();
        let fields: Vec<_> = parameters.into_iter().map(|parameter| Field::new(parameter, window, cx)).collect();
        let token = Arc::new(());
        let focus_token = token.clone();
        let subscriptions = fields.iter()
            .flat_map(|field| std::iter::once(&field.input).chain(field.y.iter()))
            .map(|input| {
                let token = token.clone();
                cx.subscribe(input, move |view, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change | InputEvent::Blur)
                        && view.invocation_token_current(&token)
                    {
                        cx.notify();
                    }
                })
            }).collect();
        self.invocation_parameters = Some(Prompt {
            token, macro_name, macro_description, _subscriptions: subscriptions,
            selected: id, revision: self.draft.revision().clone(), mount: self.mount.clone(),
            host: self.host, field_host: self.field_host, selection: self.step_selection_epoch.clone(),
            selected_steps: self.step_selection.ids.clone(), focus: cx.focus_handle(), debug, subset, fields,
        });
        cx.notify();
        let owner = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = owner.update(app, |view, cx| {
                let Some(prompt) = view.invocation_parameters.as_ref() else { return; };
                if !view.invocation_token_current(&focus_token) || !prompt.current(view, window)
                    || window.has_active_dialog(cx) || window.has_active_prompt() || cx.has_active_drag()
                { return; }
                prompt.initial_focus(cx).focus(window, cx);
            });
        });
    }

    fn browse_invocation_parameter(&mut self, token: Arc<()>, id: multi_launcher::mkmacro::MkSignatureId,
        folder: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.invocation_token_current(&token) { return; }
        let Some(prompt) = self.invocation_parameters.as_ref() else { return; };
        if !prompt.current(self, window) { return; }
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
        let current = prompt.current(self, window) && !window.has_active_dialog(cx)
            && !window.has_active_prompt() && !cx.has_active_drag();
        if !submit {
            self.invocation_parameters = None;
            if current { self.focus.focus(window, cx); }
            cx.notify();
            return;
        }
        if !current {
            self.invocation_parameters = None;
            self.status = Some("The macro parameter request changed.".into());
            cx.notify();
            return;
        }
        let values = match prompt.values(cx) {
            Ok(values) => values,
            Err(_) => { cx.notify(); return; } // Inline validation follows the current inputs.
        };
        let prompt = self.invocation_parameters.take().unwrap();
        self.status = None;
        self.focus.focus(window, cx);
        if prompt.debug && prompt.subset != MkInvocationSubset::Whole {
            self.begin_debug_subset_preflight(prompt.subset, Some(values), window, cx);
        } else {
            self.start_run_mode_with_arguments(prompt.debug, prompt.subset, Some(values), window, cx);
        }
        cx.notify();
    }

    fn escape_invocation_parameters(&mut self, token: &Arc<()>, held: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.invocation_token_current(token) || window.has_active_dialog(cx) || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.invocation_parameters.as_ref().is_some_and(|prompt| prompt.fields.iter().any(|field| field.composing(cx)))
        { return; }
        window.prevent_default();
        cx.stop_propagation();
        if !held { self.finish_invocation_parameters(token, false, window, cx); }
    }

    pub(super) fn invocation_parameters_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(prompt) = self.invocation_parameters.as_ref() else {
            return div().into_any_element();
        };
        let token = prompt.token.clone();
        let fields = prompt.fields.iter().map(|field| {
            let id = field.parameter.id.0;
            let mut row = div().id(("invocation-parameter", id)).flex().flex_col().flex_shrink_0().gap_1()
                .child(Label::new(format!("{} ({})", field.parameter.name, field.parameter.value_type.label())));
            if !field.parameter.description.is_empty() {
                row = row.child(Label::new(field.parameter.description.clone()));
            }
            row = row.child(Label::new(guidance(field.parameter.default_value.as_ref())));
            let choices = match &field.parameter.input_kind {
                MkParameterInputKind::Choice(options) => Some(options.clone()),
                _ if field.parameter.value_type == MkValueType::Boolean => Some(vec!["true".into(), "false".into()]),
                _ => None,
            };
            if let Some(choices) = choices {
                let input = field.input.clone();
                let current = input.read(cx).value().to_string();
                for (index, choice) in choices.into_iter().enumerate() {
                    let value = choice.clone();
                    let input = input.clone();
                    let token = token.clone();
                    row = row.child(Button::new(choice_id(id, index)).selected(current == choice).label(choice).small().tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.invocation_token_current(&token)
                                || !view.invocation_parameters.as_ref().is_some_and(|prompt| prompt.current(view, window))
                            { return; }
                            input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                            cx.notify();
                        })));
                }
                if matches!(field.parameter.input_kind, MkParameterInputKind::Choice(_)) {
                    row = row.child(Label::new("Choose one of the configured options."));
                }
                row.child(Label::new(if current.is_empty() { "Choose an option…".to_owned() } else { current }))
            } else {
                let numeric = |input: &Entity<InputState>, label, cx: &mut Context<Self>| {
                    let request = token.clone();
                    field.typed_input(input, label, true, false, token.clone(),
                        move |view: &Manager, window, cx| {
                            view.invocation_token_current(&request)
                                && view.field_host == window.window_handle().window_id()
                                && view.invocation_parameters.as_ref().is_some_and(|prompt| {
                                    prompt.current(view, window)
                                        && !prompt.fields.iter().any(|field| field.composing(cx))
                                })
                        }, cx)
                };
                row = row.child(numeric(&field.input, field.parameter.name.clone(), cx));
                if let Some(y) = &field.y {
                    row = row.child(numeric(y, "Y coordinate".into(), cx));
                }
                if matches!(field.parameter.input_kind, MkParameterInputKind::File | MkParameterInputKind::Folder) {
                    let folder = field.parameter.input_kind == MkParameterInputKind::Folder;
                    let parameter = field.parameter.id;
                    let token = token.clone();
                    row = row.child(Button::new(("invocation-browse", id))
                        .label(if folder { "Browse for folder…" } else { "Browse for file…" }).small()
                        .on_click(cx.listener(move |view, _, window, cx| view.browse_invocation_parameter(token.clone(), parameter, folder, window, cx))))
                        .child(Label::new("Enter a path or choose one. Choosing a path does not run the macro."));
                }
                row
            }
        }).collect::<Vec<_>>();
        let validation = prompt.values(cx).err();
        let valid = validation.is_none();
        let submit_token = token.clone();
        let cancel_token = token.clone();
        let escape_action = token.clone();
        let escape_input = token.clone();
        div().id("mkmacro-invocation-parameters").track_focus(&prompt.focus).flex().flex_col().size_full().gap_2().p_2()
            .child(Label::new("Macro parameters"))
            .child(div().id("mkmacro-invocation-fields").flex().flex_col().gap_2()
                .min_h(px(0.)).flex_1().overflow_y_scroll()
                .child(Label::new(prompt.macro_name.clone()).font_weight(FontWeight::SEMIBOLD))
                .when(!prompt.macro_description.is_empty(), |list| list.child(Label::new(prompt.macro_description.clone())))
                .children(fields))
            .children(validation.map(|error| Label::new(error).text_color(cx.theme().danger)))
            .children(self.status.clone().map(|error| Label::new(error).text_color(cx.theme().danger)))
            .child(div().flex().gap_2()
                .child(Button::new("mkmacro-invocation-submit").label("Run").tab_stop(valid).disabled(!valid)
                    .on_click(cx.listener(move |view, _, window, cx| view.finish_invocation_parameters(&submit_token, true, window, cx))))
                .child(Button::new("mkmacro-invocation-cancel").label("Cancel").tab_stop(true)
                    .on_click(cx.listener(move |view, _, window, cx| view.finish_invocation_parameters(&cancel_token, false, window, cx)))))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                view.escape_invocation_parameters(&token, false, window, cx);
            }))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                view.escape_invocation_parameters(&escape_input, false, window, cx);
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default() {
                    view.escape_invocation_parameters(&escape_action, event.is_held, window, cx);
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::current_token;
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn invocation_parameter_guidance_distinguishes_required_and_typed_defaults() {
        use super::{guidance, MkPoint, MkValue};
        assert_eq!(guidance(None), "Required • no default");
        assert_eq!(guidance(Some(&MkValue::String(String::new()))), "Default: \"\"");
        assert_eq!(guidance(Some(&MkValue::String("項目\nλ".into()))), "Default: \"項目\\nλ\"");
        assert_eq!(guidance(Some(&MkValue::Number(1.25))), "Default: 1.25");
        assert_eq!(guidance(Some(&MkValue::Boolean(false))), "Default: false");
        assert_eq!(guidance(Some(&MkValue::Point(MkPoint { x: -3, y: 7 }))), "Default: (-3, 7)");
        assert_ne!(super::choice_id(1, 23), super::choice_id(12, 3));
        assert_ne!(super::choice_id(1, 0), super::choice_id(2, 0));
    }

    #[::core::prelude::v1::test]
    fn invocation_parameter_run_revalidates_choice_and_both_point_coordinates() {
        use super::*;
        use multi_launcher::mkmacro::MkSignatureId;
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, _) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Host)).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            let owner = utility_mount::MountOwner::default();
            let mode = Field::new(MkMacroParameter {
                id: MkSignatureId(1), name: "mode".into(), description: String::new(),
                value_type: MkValueType::String, default_value: None,
                input_kind: MkParameterInputKind::Choice(vec!["blue".into(), "red".into()]),
            }, window, cx);
            let position = Field::new(MkMacroParameter {
                id: MkSignatureId(2), name: "position".into(), description: String::new(),
                value_type: MkValueType::Point, default_value: None,
                input_kind: MkParameterInputKind::Text,
            }, window, cx);
            let mut prompt = Prompt {
                token: Arc::new(()), selected: 1, revision: Arc::new(()), mount: owner.attach(),
                host: window.window_handle(), field_host: window.window_handle().window_id(),
                selection: Arc::new(()), selected_steps: Default::default(), focus: cx.focus_handle(),
                macro_name: "Paint".into(), macro_description: String::new(),
                debug: false, subset: MkInvocationSubset::Whole, fields: vec![mode, position],
                _subscriptions: Vec::new(),
            };
            assert_eq!(prompt.initial_focus(cx), prompt.focus);
            prompt.fields[0].parameter.input_kind = MkParameterInputKind::Text;
            prompt.fields[0].parameter.value_type = MkValueType::Boolean;
            assert_eq!(prompt.initial_focus(cx), prompt.focus);
            prompt.fields.swap(0, 1);
            assert_eq!(prompt.initial_focus(cx), prompt.fields[0].input.focus_handle(cx));
            prompt.fields.swap(0, 1);
            prompt.fields[0].parameter.input_kind = MkParameterInputKind::Choice(vec!["blue".into(), "red".into()]);
            prompt.fields[0].parameter.value_type = MkValueType::String;
            assert!(prompt.values(cx).is_err());
            prompt.fields[0].input.update(cx, |input, cx| input.set_value("blue", window, cx));
            assert!(prompt.values(cx).is_ok());
            for coordinate in [&prompt.fields[1].input, prompt.fields[1].y.as_ref().unwrap()] {
                coordinate.update(cx, |input, cx| input.set_value("-", window, cx));
                assert!(prompt.values(cx).unwrap_err().contains("position"));
                coordinate.update(cx, |input, cx| input.set_value("-7", window, cx));
                assert!(prompt.values(cx).is_ok());
            }
            assert_eq!(prompt.values(cx).unwrap()[&MkSignatureId(2)], MkValue::Point(MkPoint { x: -7, y: -7 }));
        });
    }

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
