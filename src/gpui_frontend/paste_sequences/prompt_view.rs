use super::*;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, ReferencePreviewPrompt, ReferencePromptBody, ReferencePromptDescription,
};
use multi_launcher::plugins::snippets::SnippetInputKind;
use multi_launcher::snippet_prompt::PromptIssueKind;

enum FieldInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}

struct PromptField {
    input: FieldInput,
    initial_display: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PromptAction {
    Submit,
    Cancel,
}

fn prompt_key(key: &str, modifiers: Modifiers) -> Option<PromptAction> {
    match key {
        "escape" if modifiers == Modifiers::default() => Some(PromptAction::Cancel),
        "enter"
            if modifiers
                == Modifiers {
                    control: true,
                    ..Modifiers::default()
                } =>
        {
            Some(PromptAction::Submit)
        }
        _ => None,
    }
}

impl FieldInput {
    fn value(&self, cx: &App) -> String {
        match self {
            Self::Single(input) => input.read(cx).value().to_string(),
            Self::Multi(input) => input.read(cx).value().to_string(),
        }
    }
}

pub(super) struct PromptView {
    pub(super) token: Arc<()>,
    pub(super) stage: Arc<()>,
    draft: Option<(SequenceDraft, preview::PrepareIntent)>,
    pub(super) flow: Option<ReferencePreviewPrompt>,
    pub(super) description: ReferencePromptDescription,
    fields: Vec<PromptField>,
    _watches: Vec<Subscription>,
    pub(super) return_focus: Option<FocusHandle>,
    focus: FocusHandle,
    pub(super) error: Option<&'static str>,
}

impl PromptView {
    pub(super) fn new<T: 'static>(
        token: Arc<()>,
        draft: Option<(SequenceDraft, preview::PrepareIntent)>,
        flow: ReferencePreviewPrompt,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let description = flow.describe();
        let mut watches = Vec::new();
        let mut fields = Vec::new();
        for field in &description.fields {
            let input = match field.input_kind {
                SnippetInputKind::SingleLine => {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx).default_value(field.default_value.clone())
                    });
                    watches.push(cx.subscribe_in(&input, window, prompt_input_changed));
                    FieldInput::Single(input)
                }
                SnippetInputKind::Multiline => {
                    let input = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(3, 8)
                            .default_value(field.default_value.clone())
                    });
                    watches.push(cx.subscribe_in(&input, window, prompt_input_changed));
                    FieldInput::Multi(input)
                }
            };
            fields.push(PromptField {
                initial_display: input.value(cx),
                input,
            });
        }
        Self {
            token,
            stage: Arc::new(()),
            draft,
            flow: Some(flow),
            description,
            fields,
            _watches: watches,
            return_focus,
            focus: cx.focus_handle(),
            error: None,
        }
    }

    pub(super) fn values(&self, cx: &App) -> HashMap<String, String> {
        self.description
            .fields
            .iter()
            .zip(&self.fields)
            .map(|(field, control)| {
                let mut value = control.input.value(cx);
                if value == control.initial_display {
                    value.clone_from(&field.default_value);
                }
                (field.key.clone(), value)
            })
            .collect()
    }

    pub(super) fn initial_focus(&self, cx: &App) -> FocusHandle {
        let fields = &self.description.fields;
        let first = fields
            .iter()
            .position(|f| f.required && f.default_value.trim().is_empty())
            .unwrap_or(0);
        match self.fields.get(first).map(|field| &field.input) {
            Some(FieldInput::Single(input)) => input.focus_handle(cx).clone(),
            Some(FieldInput::Multi(input)) => input.focus_handle(cx).clone(),
            None => self.focus.clone(),
        }
    }
}

fn prompt_input_changed<T, V: 'static>(
    _: &mut V,
    _: &Entity<T>,
    event: &InputEvent,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    if matches!(event, InputEvent::Change) {
        window.refresh();
        cx.notify();
    }
}

impl PasteSequencesView {
    pub(super) fn open_reference_prompt(
        &mut self,
        token: Arc<()>,
        basis: SequenceDraft,
        flow: ReferencePreviewPrompt,
        intent: preview::PrepareIntent,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            if !self.finish_editor_preparation(window, cx) {
                self.preview = preview::DraftPreview::Error(
                    "Close the active dialog and try again.".into(),
                );
            }
            return;
        }
        self.prompt = Some(PromptView::new(
            token.clone(),
            Some((basis, intent)),
            flow,
            return_focus,
            window,
            cx,
        ));
        let owner = cx.weak_entity();
        let mount = self.receipt();
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, app| {
            let view = owner.upgrade();
            let prompt = view
                .as_ref()
                .filter(|owner| owner.read(app).live(&mount, window))
                .and_then(|owner| owner.read(app).prompt.as_ref())
                .filter(|prompt| Arc::ptr_eq(&prompt.token, &token));
            let title = prompt.map_or_else(
                || "Prepare Sequence".to_owned(),
                |prompt| {
                    let spec = &prompt.description;
                    format!(
                        "Prepare Sequence — Step {} of {} — {}",
                        spec.step_index + 1,
                        spec.step_count,
                        spec.alias
                    )
                },
            );
            let focus = first
                .replace(false)
                .then(|| prompt.map(|prompt| prompt.initial_focus(app)))
                .flatten();
            let surfaces = prompt.map(|prompt| {
                let stage = prompt.stage.clone();
                let owner = owner.clone();
                let mount = mount.clone();
                render_prompt(prompt, app, move |action, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current_prompt(&stage, &mount, window) {
                            match action {
                                PromptAction::Submit => view.submit_prompt(window, cx),
                                PromptAction::Cancel => {
                                    view.dismiss_prompt(window, cx);
                                    view.defer_retire_preparation(cx);
                                }
                            }
                        }
                    });
                })
            });
            if let Some(focus) = focus {
                focus.focus(window, app);
            }
            let dialog = dialog
                .title(title)
                .width(px(620.0))
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false);
            if let Some((body, footer)) = surfaces {
                dialog.child(body).footer(footer)
            } else {
                dialog
            }
        });
        self.status = intent.memory_only_status();
    }

    fn current_prompt(
        &self,
        stage: &Arc<()>,
        mount: &utility_mount::MountReceipt,
        window: &Window,
    ) -> bool {
        self.live(mount, window)
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| Arc::ptr_eq(&prompt.stage, stage))
    }

    pub(super) fn dismiss_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        window.close_dialog(cx);
        if window.is_window_active() && self.native.is_none_or(|native|
            current_foreground_identity() == Some(native.identity))
        {
            prompt.return_focus
                .unwrap_or_else(|| self.draft.name.focus_handle(cx).clone())
                .focus(window, cx);
        }
        cx.notify();
    }

    fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(token) = self.prompt.as_ref().map(|prompt| prompt.token.clone())
            && self.preparation_was_cancelled(&token, window, cx)
        {
            return;
        }
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let Some((basis, _)) = &prompt.draft else { return; };
        if self.draft.compose(cx).ok().as_ref() != Some(basis) {
            self.dismiss_prompt(window, cx);
            self.finish_editor_preparation(window, cx);
            return;
        }
        let values = prompt.values(cx);
        let Some(flow) = prompt.flow.take() else {
            return;
        };
        let token = prompt.token.clone();
        let stage = prompt.stage.clone();
        prompt.error = None;
        let mount = self.receipt();
        window.refresh();
        cx.notify();
        cx.spawn_in(window, async move |owner, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { flow.submit(&values) })
                .await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if !view.current_prompt(&stage, &mount, window) {
                    return;
                }
                if view.preparation_was_cancelled(&token, window, cx) { return; }
                let Some(prompt) = view.prompt.as_ref() else {
                    return;
                };
                let Some((basis, intent)) = prompt.draft.clone() else { return; };
                if view.draft.compose(cx).ok().as_ref() != Some(&basis) {
                    view.dismiss_prompt(window, cx);
                    view.finish_editor_preparation(window, cx);
                    return;
                }
                match result {
                    Ok(ReferencePreview::Ready(content)) => {
                        view.dismiss_prompt(window, cx);
                        view.finish_preflight(intent, basis, content, window, cx);
                    }
                    Ok(ReferencePreview::Prompt(flow)) => {
                        let return_focus = prompt.return_focus.clone();
                        let next = PromptView::new(token, Some((basis, intent)), flow, return_focus, window, cx);
                        next.initial_focus(cx).focus(window, cx);
                        view.prompt = Some(next);
                    }
                    Err(error) => {
                        if let Some(prompt) = view.prompt.as_mut() {
                            prompt.description = error.prompt.describe();
                            prompt.flow = Some(error.prompt);
                            prompt.error = Some(error.message);
                        }
                    }
                }
                window.refresh();
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn render_prompt(
    prompt: &PromptView,
    cx: &App,
    invoke: impl Fn(PromptAction, &mut Window, &mut App) + Clone + 'static,
) -> (AnyElement, AnyElement) {
    let spec = &prompt.description;
    let mut fields = div().flex().flex_col().gap_2().child(Label::new(format!(
        "Sequence step {} of {} · prompt {} of {}",
        spec.step_index + 1,
        spec.step_count,
        spec.prompt_index + 1,
        spec.prompt_count,
    )));
    for (index, (field, control)) in spec.fields.iter().zip(&prompt.fields).enumerate() {
        let label = if field.required {
            format!("{} · Required", field.label)
        } else {
            field.label.clone()
        };
        let input = match &control.input {
            FieldInput::Single(input) => Input::new(input)
                .aria_label(label.clone())
                .tab_index(0)
                .readonly(prompt.flow.is_none())
                .into_any_element(),
            FieldInput::Multi(input) => Textarea::new(input)
                .aria_label(label.clone())
                .tab_index(0)
                .readonly(prompt.flow.is_none())
                .into_any_element(),
        };
        fields = fields.child(
            div()
                .id(("paste-prompt-field", index))
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new(label))
                .child(input),
        );
    }
    let result = prompt
        .flow
        .as_ref()
        .map(|flow| flow.preview(&prompt.values(cx)));
    let mut preview_region = div().flex().flex_col().gap_1().child(Label::new("Preview"));
    match result {
        Some(Ok(result)) => {
            let body = match result.body {
                ReferencePromptBody::Visible(text) => text,
                ReferencePromptBody::Hidden => "Contents are hidden.".to_owned(),
            };
            for (index, issue) in result.issues.into_iter().enumerate() {
                let label = spec
                    .fields
                    .iter()
                    .find(|field| field.key == issue.key)
                    .map_or(issue.key.as_str(), |field| field.label.as_str());
                let message = match issue.kind {
                    PromptIssueKind::RequiredValueEmpty | PromptIssueKind::MissingValue => {
                        "Enter a value for this required field."
                    }
                    PromptIssueKind::InvalidConfiguration => {
                        "This field is not configured correctly."
                    }
                    PromptIssueKind::SystemVariableFormatting => "A template value is unavailable.",
                };
                preview_region = preview_region.child(
                    Label::new(format!("{label}: {message}")).id(("paste-prompt-issue", index)),
                );
            }
            preview_region = preview_region.child(
                div()
                    .id("paste-prompt-text")
                    .max_h(px(120.0))
                    .overflow_y_scroll()
                    .child(Label::new(body).whitespace_normal()),
            );
        }
        Some(Err(error)) => preview_region = preview_region.child(Label::new(error)),
        None => preview_region = preview_region.child(Label::new("Checking the draft…")),
    }
    let body = prompt_keys(
        div()
            .id("paste-prompt-body")
            .track_focus(&prompt.focus)
            .flex()
            .flex_col()
            .gap_2()
            .child(fields.into_any_element())
            .child(preview_region.into_any_element()),
        invoke.clone(),
    );
    let submit_label = if spec.prompt_index + 1 < spec.prompt_count {
        "Continue"
    } else {
        "Prepare"
    };
    let submit = invoke.clone();
    let cancel = invoke.clone();
    let footer = prompt_keys(
        div()
            .id("paste-prompt-footer")
            .flex()
            .flex_col()
            .gap_1()
            .children(prompt.error.map(Label::new))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("paste-prompt-prepare")
                            .label(submit_label)
                            .tab_stop(true)
                            .disabled(prompt.flow.is_none())
                            .on_click(move |_, window, cx| {
                                submit(PromptAction::Submit, window, cx)
                            }),
                    )
                    .child(
                        Button::new("paste-prompt-cancel")
                            .label("Cancel")
                            .tab_stop(true)
                            .on_click(move |_, window, cx| {
                                cancel(PromptAction::Cancel, window, cx)
                            }),
                    ),
            ),
        invoke,
    );
    (body.into_any_element(), footer.into_any_element())
}

fn prompt_keys(
    panel: Stateful<Div>,
    invoke: impl Fn(PromptAction, &mut Window, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let keys = invoke.clone();
    panel
        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
            if let Some(action) =
                prompt_key(event.keystroke.key.as_str(), event.keystroke.modifiers)
            {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    keys(action, window, cx);
                }
            }
        })
        .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
            cx.stop_propagation();
            invoke(PromptAction::Cancel, window, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::{PromptAction, prompt_key};
    use gpui_kit::Modifiers;

    #[test]
    fn paste_prompt_submit_chord_preserves_plain_and_modified_enter() {
        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        assert_eq!(prompt_key("enter", control), Some(PromptAction::Submit));
        assert_eq!(prompt_key("enter", Modifiers::default()), None);
        for modifiers in [
            Modifiers {
                shift: true,
                ..control
            },
            Modifiers {
                alt: true,
                ..control
            },
            Modifiers {
                platform: true,
                ..control
            },
        ] {
            assert_eq!(prompt_key("enter", modifiers), None);
        }
        assert_eq!(
            prompt_key("escape", Modifiers::default()),
            Some(PromptAction::Cancel)
        );
    }
}
