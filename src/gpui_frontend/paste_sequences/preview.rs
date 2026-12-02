use super::*;
use multi_launcher::paste_sequence::preview_literal_sequence_draft;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, ReferencePreviewReady, ReferencePreviewStep, begin_reference_sequence_preview,
};

#[derive(Default)]
pub(super) enum DraftPreview {
    #[default]
    Idle,
    Ready {
        basis: SequenceDraft,
        content: ReferencePreviewReady,
        scroll: ScrollHandle,
        identity: Arc<()>,
    },
    Preparing {
        token: Arc<()>,
        basis: SequenceDraft,
    },
    Error(String),
}

impl DraftPreview {
    pub(super) fn clear(&mut self) {
        *self = Self::Idle;
    }

    pub(super) fn ready(basis: SequenceDraft, content: ReferencePreviewReady) -> Self {
        Self::Ready {
            basis,
            content,
            scroll: ScrollHandle::new(),
            identity: Arc::new(()),
        }
    }

    pub(super) fn preparing(&self) -> bool {
        matches!(self, Self::Preparing { .. })
    }

    fn pending_basis(&self, issued: &Arc<()>) -> Option<&SequenceDraft> {
        match self {
            Self::Preparing { token, basis } if Arc::ptr_eq(token, issued) => Some(basis),
            _ => None,
        }
    }

    fn reconcile(&mut self, current: Result<SequenceDraft, String>) -> bool {
        let changed = match self {
            Self::Idle => false,
            Self::Error(_) => true,
            Self::Ready { basis, .. } | Self::Preparing { basis, .. } => {
                !current.is_ok_and(|mut draft| {
                    // Saving a new draft can assign its ID without changing its contents.
                    draft.id = basis.id;
                    &draft == basis
                })
            }
        };
        if changed {
            self.clear();
        }
        changed
    }

    pub(super) fn run_status(&self) -> &'static str {
        match self {
            Self::Ready { content, .. } if content.playback.is_some() =>
                "Run status: Ready; no text has been pasted",
            Self::Ready { .. } => "Run status: Idle",
            Self::Idle | Self::Error(_) => "Run status: Idle",
            Self::Preparing { .. } => "Run status: Preparing steps and prompts",
        }
    }

    pub(super) fn error(&self) -> Option<&str> {
        match self {
            Self::Error(error) => Some(error),
            _ => None,
        }
    }
}

impl PasteSequencesView {
    pub(super) fn watch_draft_inputs(&mut self, cx: &mut Context<Self>) {
        self.draft_subscriptions = std::iter::once(watch_input(&self.draft.name, cx))
            .chain(std::iter::once(watch_input(&self.draft.delay, cx)))
            .chain(self.draft.steps.iter().filter_map(|(_, step)| match step {
                StepEditor::Literal(field) => Some(watch_input(field, cx)),
                StepEditor::Reference(_) => None,
            }))
            .collect();
    }

    pub(super) fn reconcile_preview(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.preview, DraftPreview::Idle)
            && self.preview.reconcile(self.draft.compose(cx))
        {
            cx.notify();
        }
    }

    pub(super) fn preview_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = match self.draft.compose(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.preview = DraftPreview::Error(error);
                return;
            }
        };
        let Some(context) = self.invocation.as_ref() else {
            self.preview = DraftPreview::Error(
                "Invocation context is unavailable. Close and reopen this editor.".into(),
            );
            return;
        };
        if draft
            .steps
            .iter()
            .all(|step| matches!(step, Step::LiteralText { .. }))
        {
            self.preview = match preview_literal_sequence_draft(draft.clone(), context) {
                Ok(content) => DraftPreview::ready(
                    draft,
                    ReferencePreviewReady {
                        playback: Some(content.playback),
                        mode: content.mode,
                        delay_ms: content.delay_ms,
                        target_label: content.target_label,
                        steps: content
                            .steps
                            .into_iter()
                            .map(ReferencePreviewStep::Literal)
                            .collect(),
                    },
                ),
                Err(error) => DraftPreview::Error(error.into()),
            };
            return;
        }

        let context = context.clone();
        let mount = self.receipt();
        let draft_input = self.draft.name.entity_id();
        let token = Arc::new(());
        self.preview = DraftPreview::Preparing {
            token: token.clone(),
            basis: draft.clone(),
        };
        cx.spawn_in(window, async move |owner, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { begin_reference_sequence_preview(draft, context) })
                .await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if !view.live(&mount, window) || view.draft.name.entity_id() != draft_input {
                    return;
                }
                let Some(basis) = view.preview.pending_basis(&token).cloned() else {
                    return;
                };
                view.preview.clear();
                if view.draft.compose(cx).ok().as_ref() != Some(&basis) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(ReferencePreview::Ready(content)) => {
                        view.preview = DraftPreview::ready(basis, content)
                    }
                    Ok(ReferencePreview::Prompt(flow)) => {
                        view.open_reference_prompt(token, basis, flow, window, cx)
                    }
                    Err(error) => view.preview = DraftPreview::Error(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn preview_context_label(&self) -> Option<Label> {
        self.invocation
            .as_ref()
            .and_then(SequenceInvocationContext::origin_label)
            .map(|label| Label::new(format!("Template context captured from: {label}")))
    }

    #[inline(never)]
    pub(super) fn preview_body(&self, cx: &App) -> Option<AnyElement> {
        let DraftPreview::Ready {
            content, scroll, ..
        } = &self.preview
        else {
            return None;
        };
        let mode = match content.mode {
            PlaybackMode::Automatic => "Automatic",
            PlaybackMode::ManualAdvance => "Manual advance",
            PlaybackMode::PasteToAdvance => "Paste-to-Advance (Ctrl+V)",
        };
        let mut rows = div()
            .id("paste-preview-rows")
            .max_h(px(112.0))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .flex()
            .flex_col()
            .gap_1();
        let mono_family = cx.theme().mono_font_family.clone();
        for (index, step) in content.steps.iter().enumerate() {
            let text = match step {
                ReferencePreviewStep::Literal(text)
                | ReferencePreviewStep::Snippet(text)
                | ReferencePreviewStep::ClipboardHistory(text) => text.as_str(),
                ReferencePreviewStep::HiddenSnippet => "Hidden snippet contents",
            };
            rows = rows.child(
                div()
                    .id(("paste-preview-step", index))
                    .flex_shrink_0()
                    .flex()
                    .gap_1()
                    .child(Label::new(format!("{}.", index + 1)))
                    .child(
                        div()
                            .min_w(px(0.))
                            .font_family(mono_family.clone())
                            .child(Label::new(text.to_owned())),
                    )
                    .into_any_element(),
            );
        }
        Some(
            div()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new(format!(
                    "Preview · {} steps · {mode}",
                    content.steps.len()
                )))
                .children((content.mode != PlaybackMode::PasteToAdvance).then(|| {
                    Label::new(format!(
                        "Delay / minimum Next cooldown: {} ms",
                        content.delay_ms
                    ))
                }))
                .child(Label::new(format!(
                    "Paste target: {}",
                    content.target_label
                )))
                .child(rows.into_any_element())
                .into_any_element(),
        )
    }
}

fn watch_input<T: EventEmitter<InputEvent> + 'static>(
    input: &Entity<T>,
    cx: &mut Context<PasteSequencesView>,
) -> Subscription {
    cx.subscribe(input, |view, input, event: &InputEvent, cx| {
        let id = input.entity_id();
        if view.open
            && matches!(event, InputEvent::Change)
            && (view.draft.name.entity_id() == id
                || view.draft.delay.entity_id() == id
                || view.draft.steps.iter().any(|(_, step)| {
                    matches!(step, StepEditor::Literal(field) if field.entity_id() == id)
                }))
        {
            view.reconcile_preview(cx);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::DraftPreview;
    use gpui_kit::ScrollHandle;
    use multi_launcher::paste_sequence::reference_preview::{
        ReferencePreviewReady, ReferencePreviewStep,
    };
    use multi_launcher::paste_sequence::{PlaybackMode, SequenceDraft, Step};
    use std::sync::Arc;

    #[test]
    fn paste_reference_preparing_rejects_retired_or_replaced_completion() {
        let draft = SequenceDraft::new("Draft", vec![Step::clipboard_history_reference("Record")]);
        let original = Arc::new(());
        let next = Arc::new(());
        let mut preview = DraftPreview::Preparing {
            token: original.clone(),
            basis: draft.clone(),
        };
        assert!(preview.pending_basis(&original).is_some());
        assert!(preview.pending_basis(&next).is_none());
        let mut changed = draft.clone();
        changed.name.push('!');
        assert!(preview.reconcile(Ok(changed)));
        assert!(preview.pending_basis(&original).is_none());
        preview = DraftPreview::Preparing {
            token: next.clone(),
            basis: draft,
        };
        assert!(preview.pending_basis(&original).is_none());
        assert!(preview.pending_basis(&next).is_some());
    }

    #[test]
    fn paste_preview_retains_equal_transfer_and_never_resurrects_after_edit() {
        let draft = SequenceDraft::new(
            "Example",
            vec![Step::LiteralText {
                text: "Before".into(),
            }],
        );
        let mut preview = DraftPreview::Ready {
            basis: draft.clone(),
            content: ReferencePreviewReady {
                playback: None,
                mode: PlaybackMode::Automatic,
                delay_ms: 0,
                target_label: String::new(),
                steps: vec![ReferencePreviewStep::Literal("Before".into())],
            },
            scroll: ScrollHandle::new(),
            identity: std::sync::Arc::new(()),
        };

        assert!(!preview.reconcile(Ok(draft.clone())));
        assert!(matches!(preview, DraftPreview::Ready { .. }));

        let mut edited = draft.clone();
        edited.steps[0] = Step::LiteralText {
            text: "After".into(),
        };
        assert!(preview.reconcile(Ok(edited)));
        assert!(matches!(preview, DraftPreview::Idle));

        assert!(!preview.reconcile(Ok(draft)));
        assert!(matches!(preview, DraftPreview::Idle));
    }
}
