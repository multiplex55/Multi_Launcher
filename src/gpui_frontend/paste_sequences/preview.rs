use super::*;
use multi_launcher::paste_sequence::{LiteralSequencePreview, preview_literal_sequence_draft};

#[derive(Default)]
pub(super) enum DraftPreview {
    #[default]
    Idle,
    Ready {
        basis: SequenceDraft,
        content: LiteralSequencePreview,
        scroll: ScrollHandle,
    },
    Error(String),
}

impl DraftPreview {
    pub(super) fn clear(&mut self) {
        *self = Self::Idle;
    }

    fn reconcile(&mut self, current: Result<SequenceDraft, String>) -> bool {
        let changed = match self {
            Self::Idle => false,
            Self::Error(_) => true,
            Self::Ready { basis, .. } => !current.is_ok_and(|mut draft| {
                // Saving a new draft can assign its ID without changing its contents.
                draft.id = basis.id;
                &draft == basis
            }),
        };
        if changed {
            self.clear();
        }
        changed
    }

    pub(super) fn run_status(&self) -> &'static str {
        match self {
            Self::Ready { .. } => "Run status: Ready; no text has been pasted",
            Self::Idle | Self::Error(_) => "Run status: Idle",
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

    pub(super) fn preview_current(&mut self, cx: &App) {
        let preview = self.draft.compose(cx).and_then(|draft| {
            let context = self.invocation.as_ref().ok_or_else(|| {
                "Invocation context is unavailable. Close and reopen this editor.".to_owned()
            })?;
            let content =
                preview_literal_sequence_draft(draft.clone(), context).map_err(str::to_owned)?;
            Ok(DraftPreview::Ready {
                basis: draft,
                content,
                scroll: ScrollHandle::new(),
            })
        });
        self.preview = preview.unwrap_or_else(DraftPreview::Error);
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
        for (index, text) in content.steps.iter().enumerate() {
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
                            .child(Label::new(text.clone())),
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
    use multi_launcher::paste_sequence::{
        LiteralSequencePreview, PlaybackMode, SequenceDraft, Step,
    };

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
            content: LiteralSequencePreview {
                mode: PlaybackMode::Automatic,
                delay_ms: 0,
                target_label: String::new(),
                steps: vec!["Before".into()],
            },
            scroll: ScrollHandle::new(),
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
