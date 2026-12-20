use super::*;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, ReferencePreviewPrompt, ReferencePromptBody, ReferencePromptDescription,
};
use multi_launcher::plugins::snippets::SnippetInputKind;
use multi_launcher::snippet_prompt::PromptIssueKind;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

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

fn same_prompt(token: &Arc<()>, stage: &Arc<()>, expected_token: &Arc<()>, expected_stage: &Arc<()>) -> bool {
    Arc::ptr_eq(token, expected_token) && Arc::ptr_eq(stage, expected_stage)
}

pub(super) fn take_jump_controller(controller: &mut JumpModeController) -> JumpModeController {
    controller.retire();
    let fresh = controller.fresh();
    std::mem::replace(controller, fresh)
}

#[derive(Debug, PartialEq, Eq)]
enum PromptTarget {
    Field(usize),
    Submit,
    Cancel,
}

fn field_target(index: usize, key: &str) -> String {
    format!("field-{index}-{key}")
}

fn prompt_target(name: &str, editable: bool, fields: &[multi_launcher::paste_sequence::reference_preview::ReferencePromptField]) -> Option<PromptTarget> {
    match name {
        "cancel" => Some(PromptTarget::Cancel),
        "submit" if editable => Some(PromptTarget::Submit),
        _ if editable => {
            let index = name.strip_prefix("field-")?.split_once('-')?.0.parse::<usize>().ok()?;
            let field = fields.get(index)?;
            (name == field_target(index, &field.key)).then_some(PromptTarget::Field(index))
        }
        _ => None,
    }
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
    jump: Rc<RefCell<scoped_jump::ScopedJump>>,
    submit_focus: FocusHandle,
    cancel_focus: FocusHandle,
    pub(super) error: Option<&'static str>,
}

impl PromptView {
    pub(super) fn new<T: 'static>(
        token: Arc<()>,
        draft: Option<(SequenceDraft, preview::PrepareIntent)>,
        flow: ReferencePreviewPrompt,
        return_focus: Option<FocusHandle>,
        jump: JumpModeController,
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
            jump: Rc::new(RefCell::new(scoped_jump::ScopedJump::new("paste-parameter-prompt", jump))),
            submit_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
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

    fn target_focus(&self, name: &str, cx: &App) -> Option<FocusHandle> {
        let index = match prompt_target(name, self.flow.is_some(), &self.description.fields)? {
            PromptTarget::Submit => return Some(self.submit_focus.clone()),
            PromptTarget::Cancel => return Some(self.cancel_focus.clone()),
            PromptTarget::Field(index) => index,
        };
        match &self.fields.get(index)?.input {
            FieldInput::Single(input) => Some(input.focus_handle(cx).clone()),
            FieldInput::Multi(input) => Some(input.focus_handle(cx).clone()),
        }
    }

    fn field_target(&self, index: usize) -> Option<String> {
        Some(field_target(index, &self.description.fields.get(index)?.key))
    }

    pub(super) fn handle_jump<T: 'static>(&self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<T>) -> bool {
        let mut jump = self.jump.borrow_mut();
        if scoped_jump::consume_owned_held(&mut jump.controller, receipt) { return true; }
        if !jump.controller.should_process_key_down(receipt) { return false; }
        let frame = jump.frame.clone();
        let frame = frame.borrow();
        let retired = jump.controller.reconcile_frame(frame.as_ref());
        let generation = jump.generation;
        let outcome = jump.controller.process_key_down(receipt, frame.as_ref(), generation);
        if let Some(target) = outcome.selected_target.filter(|id| frame.as_ref().is_some_and(|f| f.has_target(id)))
            && let SemanticTargetId::Named(name) = target.semantic()
            && let Some(focus) = self.target_focus(name, cx)
        {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }

    fn retire_jump(&self) {
        let mut jump = self.jump.borrow_mut();
        jump.controller.retire();
        *jump.frame.borrow_mut() = None;
    }

    pub(super) fn take_jump(&self) -> JumpModeController {
        self.retire_jump();
        let mut jump = self.jump.borrow_mut();
        let replacement = scoped_jump::ScopedJump::new("paste-parameter-prompt", jump.controller.fresh());
        std::mem::replace(&mut *jump, replacement).controller
    }

    pub(super) fn reset_jump(&self) {
        let controller = self.take_jump();
        *self.jump.borrow_mut() = scoped_jump::ScopedJump::new("paste-parameter-prompt", controller);
    }
}

impl Drop for PromptView {
    fn drop(&mut self) { self.retire_jump(); }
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
    pub(in crate::gpui_frontend) fn handle_prompt_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !self.live(&self.receipt(), window) || !window.is_window_active() {
            if let Some(prompt) = &self.prompt { prompt.retire_jump(); }
            return false;
        }
        self.prompt.as_ref().is_some_and(|prompt| prompt.handle_jump(receipt, window, cx))
    }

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
        self.jump.controller.retire();
        *self.jump.frame.borrow_mut() = None;
        self.jump_scope = None;
        self.jump_draft = None;
        self.prompt = Some(PromptView::new(
            token.clone(),
            Some((basis, intent)),
            flow,
            return_focus,
            take_jump_controller(&mut self.jump.controller),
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
                let token = prompt.token.clone();
                let owner = owner.clone();
                let mount = mount.clone();
                let current_stage = stage.clone();
                let current_token = token.clone();
                let current_mount = mount.clone();
                render_prompt(prompt, app, owner.clone(), move |view, _, window| {
                    view.current_prompt(&current_token, &current_stage, &current_mount, window)
                }, move |action, window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.current_prompt(&token, &stage, &mount, window) {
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
        token: &Arc<()>,
        stage: &Arc<()>,
        mount: &utility_mount::MountReceipt,
        window: &Window,
    ) -> bool {
        self.live(mount, window)
            && self
                .prompt
                .as_ref()
                .is_some_and(|prompt| same_prompt(&prompt.token, &prompt.stage, token, stage))
    }

    pub(super) fn dismiss_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        self.jump.controller = prompt.take_jump();
        window.close_dialog(cx);
        if window.is_window_active() && self.native.is_none_or(|native|
            current_foreground_identity() == Some(native.identity))
        {
            prompt.return_focus.take()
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
        prompt.reset_jump();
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
                if !view.current_prompt(&token, &stage, &mount, window) {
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
                        let next = PromptView::new(token, Some((basis, intent)), flow, return_focus, prompt.take_jump(), window, cx);
                        next.initial_focus(cx).focus(window, cx);
                        view.prompt = Some(next);
                    }
                    Err(error) => {
                        if let Some(prompt) = view.prompt.as_mut() {
                            prompt.description = error.prompt.describe();
                            prompt.flow = Some(error.prompt);
                            prompt.error = Some(error.message);
                            prompt.reset_jump();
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

pub(super) fn render_prompt<T: 'static>(
    prompt: &PromptView,
    cx: &App,
    owner: WeakEntity<T>,
    current: impl Fn(&T, &App, &Window) -> bool + 'static,
    invoke: impl Fn(PromptAction, &mut Window, &mut App) + Clone + 'static,
) -> (AnyElement, AnyElement) {
    let jump = prompt.jump.borrow();
    let draft = jump.begin();
    let wrap = |element: AnyElement, name: String, label: &str, kind: TargetKind, order: u64| {
        if prompt.flow.is_none() && name != "cancel" {
            element
        } else {
            jump.wrap(element, name, label, kind, order, draft.clone(), cx)
        }
    };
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
        let input = wrap(input, prompt.field_target(index).expect("field exists"), &label,
            TargetKind::TextEntry, index as u64);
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
    let submit = wrap(
        Button::new("paste-prompt-prepare")
            .label(submit_label).tab_stop(true).track_focus(&prompt.submit_focus)
            .disabled(prompt.flow.is_none())
            .on_click(move |_, window, cx| submit(PromptAction::Submit, window, cx))
            .into_any_element(),
        "submit".into(), submit_label, TargetKind::Button, u64::MAX - 1,
    );
    let cancel = wrap(
        Button::new("paste-prompt-cancel")
            .label("Cancel").tab_stop(true).track_focus(&prompt.cancel_focus)
            .on_click(move |_, window, cx| cancel(PromptAction::Cancel, window, cx))
            .into_any_element(),
        "cancel".into(), "Cancel", TargetKind::Button, u64::MAX,
    );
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
                    .child(submit)
                    .child(cancel),
            ),
        invoke,
    );
    let mut footer = footer.into_any_element();
    if let Some(draft) = draft {
        let slot = jump.frame.clone();
        let controller = prompt.jump.clone();
        let generation = jump.generation;
        let expected = jump.controller.session_generation();
        let targets = Rc::new(jump.controller.target_ids().to_vec());
        let alphabet = jump.controller.alphabet();
        let metrics = appearance::current(cx).metrics;
        let publisher = jump_geometry_publisher(draft, slot, owner, expected, targets, alphabet, metrics,
            move |owner, frame, window, cx, changed| {
                let mut jump = controller.borrow_mut();
                if jump.generation != generation { return; }
                if !current(owner, cx, window) || !window.is_window_active() {
                    if jump.controller.retire() { cx.notify(); }
                    return;
                }
                let retired = jump.controller.reconcile_frame(Some(frame));
                if retired || (changed && jump.controller.is_active() && frame.matches_active_session) {
                    cx.notify();
                }
            });
        footer = div().child(footer).child(publisher).into_any_element();
    }
    (body.into_any_element(), footer)
}

fn prompt_keys(
    panel: Stateful<Div>,
    invoke: impl Fn(PromptAction, &mut Window, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let keys = invoke.clone();
    panel
        .key_context("PasteParameterPrompt")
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
    use super::{PromptAction, PromptTarget, field_target, prompt_key, prompt_target, same_prompt, take_jump_controller};
    use crate::gpui_frontend::{JumpModeController, PhysicalKeydown, scoped_jump};
    use gpui_kit::Modifiers;
    use multi_launcher::settings::{HintAlphabet, JumpModeChord};
    use multi_launcher::paste_sequence::reference_preview::ReferencePromptField;
    use multi_launcher::plugins::snippets::SnippetInputKind;
    use std::sync::Arc;

    fn field(key: &str) -> ReferencePromptField {
        ReferencePromptField {
            key: key.into(), label: key.into(), input_kind: SnippetInputKind::SingleLine,
            required: true, default_value: String::new(),
        }
    }

    #[test]
    fn prompt_targets_resolve_only_current_enabled_controls() {
        let fields = vec![field("first"), field("second")];
        let first = field_target(0, "first");
        assert_eq!(prompt_target(&first, true, &fields), Some(PromptTarget::Field(0)));
        assert_eq!(prompt_target("submit", true, &fields), Some(PromptTarget::Submit));
        assert_eq!(prompt_target("cancel", false, &fields), Some(PromptTarget::Cancel));
        assert_eq!(prompt_target("submit", false, &fields), None);
        assert_eq!(prompt_target(&first, false, &fields), None);
        let reordered = vec![field("second"), field("first")];
        assert_eq!(prompt_target(&first, true, &reordered), None);
        assert_eq!(prompt_target(&field_target(1, "first"), true, &reordered), Some(PromptTarget::Field(1)));
        assert_eq!(prompt_target("new-sequence", true, &fields), None);
    }

    #[test]
    fn prompt_token_and_stage_both_expire_old_targets() {
        let token = Arc::new(());
        let stage = Arc::new(());
        assert!(same_prompt(&token, &stage, &token, &stage));
        assert!(!same_prompt(&token, &stage, &Arc::new(()), &stage));
        assert!(!same_prompt(&token, &stage, &token, &Arc::new(())));
    }

    #[test]
    fn prompt_host_replacement_retires_the_old_mount() {
        let owner = crate::gpui_frontend::utility_mount::MountOwner::default();
        let previous = owner.attach();
        let replacement = owner.attach();
        assert!(!previous.is_current());
        assert!(!previous.matches(&replacement));
        assert!(replacement.is_current());
        owner.retire();
        assert!(!replacement.is_current());
    }

    #[test]
    fn held_leader_and_hint_remain_owned_across_prompt_transitions() {
        let mut parent = JumpModeController::new(true, JumpModeChord::default(), HintAlphabet::default());
        parent.held_owned_vkeys.extend([0x20, b'A' as u16]);
        let mut child = take_jump_controller(&mut parent);
        for key in [0x20, b'A' as u16] {
            let receipt = PhysicalKeydown {
                hwnd: 0, virtual_key: key, scan_code: 0, extended: false,
                modifiers: Modifiers::default(), held: true,
            };
            assert!(scoped_jump::consume_owned_held(&mut child, receipt));
        }
        parent = take_jump_controller(&mut child);
        assert!(parent.owns_key(0x20));
        assert!(parent.owns_key(b'A' as u16));
    }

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
