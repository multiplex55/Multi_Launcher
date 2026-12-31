use super::*;
use multi_launcher::paste_sequence::preview_literal_sequence_draft;
use multi_launcher::paste_sequence::reference_preview::{
    ReferencePreview, ReferencePreviewReady, ReferencePreviewStep, begin_reference_sequence_preview,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PrepareIntent {
    Preview,
    RunOnce(u64),
    Run(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadyDispatch {
    Preview,
    Submitted,
    NotStarted,
}

const AUTOSTART_RETRY: &str = "Playback did not start. Select Start to retry.";

fn context_caption(origin: Option<&str>) -> String {
    match origin {
        Some(label) => format!("Template context captured from: {label}"),
        None => "No origin needed; start playback, then focus an eligible application.".into(),
    }
}

impl PrepareIntent {
    fn dispatch_ready(self, current_generation: Option<u64>, start: impl FnOnce() -> bool) -> ReadyDispatch {
        let generation = match self {
            Self::Preview => return ReadyDispatch::Preview,
            Self::RunOnce(generation) | Self::Run(generation) => generation,
        };
        if current_generation == Some(generation) && start() {
            ReadyDispatch::Submitted
        } else {
            ReadyDispatch::NotStarted
        }
    }

    pub(super) fn memory_only_status(self) -> Option<String> {
        matches!(self, Self::RunOnce(_))
            .then(|| "Run Once is memory-only; nothing was written to the saved sequence file.".into())
    }
}

#[derive(Default)]
pub(super) enum DraftPreview {
    #[default]
    Idle,
    Ready {
        basis: SequenceDraft,
        content: ReferencePreviewReady,
        scroll: ScrollHandle,
        identity: Arc<()>,
        cancelled: bool,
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
            cancelled: false,
        }
    }

    pub(super) fn was_cancelled(&self) -> bool {
        matches!(self, Self::Ready { cancelled: true, .. })
    }

    pub(super) fn cancel_ready(&mut self, expected: &Arc<()>) -> bool {
        let Self::Ready { identity, content, cancelled, .. } = self else { return false; };
        if !take_prepared_for_cancel(identity, expected, &mut content.playback) {
            return false;
        }
        *cancelled = true;
        true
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
            Self::Ready { cancelled: true, .. } => "Run status: Cancelled",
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

fn take_prepared_for_cancel<T>(identity: &mut Arc<()>, expected: &Arc<()>, token: &mut Option<T>) -> bool {
    if !Arc::ptr_eq(identity, expected) || token.take().is_none() {
        return false;
    }
    // Reject any late autostart delivery tied to the old Ready preview.
    *identity = Arc::new(());
    true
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
            self.defer_retire_preparation(cx);
            cx.notify();
        }
    }

    pub(super) fn prepare_current(
        &mut self, intent: PrepareIntent, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.status = None;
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
        let context = context.clone();
        let token = Arc::new(());
        if !self.register_editor_preparation(token.clone(), window, cx) {
            self.status = Some("Finish the current Paste Sequences preparation first.".into());
            return;
        }
        if draft
            .steps
            .iter()
            .all(|step| matches!(step, Step::LiteralText { .. }))
        {
            match preview_literal_sequence_draft(draft.clone(), &context) {
                Ok(content) => self.finish_preflight(
                    intent,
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
                    }, window, cx,
                ),
                Err(error) => {
                    if !self.finish_editor_preparation(window, cx) {
                        self.preview = DraftPreview::Error(error.into());
                    }
                }
            }
            return;
        }

        let mount = self.receipt();
        let draft_input = self.draft.name.entity_id();
        let return_focus = self.owns_focus(window, cx).then(|| window.focused(cx)).flatten()
            .or_else(|| self.last_editor_focus.clone());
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
                    if view.preparation.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &token)) {
                        view.defer_retire_preparation(cx);
                    }
                    return;
                }
                let Some(basis) = view.preview.pending_basis(&token).cloned() else {
                    return;
                };
                if view.preparation_was_cancelled(&token, window, cx) { return; }
                view.preview.clear();
                if view.draft.compose(cx).ok().as_ref() != Some(&basis) {
                    view.finish_editor_preparation(window, cx);
                    cx.notify();
                    return;
                }
                match result {
                    Ok(ReferencePreview::Ready(content)) => {
                        view.finish_preflight(intent, basis, content, window, cx)
                    }
                    Ok(ReferencePreview::Prompt(flow)) => {
                        view.open_reference_prompt(token, basis, flow, intent, return_focus, window, cx)
                    }
                    Err(error) => {
                        if !view.finish_editor_preparation(window, cx) {
                            view.preview = DraftPreview::Error(error.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn finish_preflight(
        &mut self,
        intent: PrepareIntent,
        basis: SequenceDraft,
        content: ReferencePreviewReady,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancelled = match intent {
            PrepareIntent::Preview => self.finish_editor_preparation(window, cx),
            _ => self.preparation.clone().is_some_and(|token| {
                self.preparation_was_cancelled(&token, window, cx)
            }),
        };
        if cancelled {
            return;
        }
        self.preview = DraftPreview::ready(basis, content);
        self.status = intent.memory_only_status();
        let generation = self.ready_run_generation(cx);
        match intent.dispatch_ready(generation, || self.request_playback(Some(intent), window, cx)) {
            ReadyDispatch::Submitted => {}
            ReadyDispatch::Preview => {}
            ReadyDispatch::NotStarted => {
                if !self.finish_editor_preparation(window, cx) {
                    self.note_autostart_refused(intent);
                }
            }
        }
    }

    pub(super) fn note_autostart_refused(&mut self, intent: PrepareIntent) {
        self.status = Some(intent.memory_only_status().map_or_else(
            || AUTOSTART_RETRY.to_owned(),
            |status| format!("{status} {AUTOSTART_RETRY}"),
        ));
    }

    pub(super) fn clear_autostart_retry(&mut self) {
        if let Some(status) = &self.status && let Some(prefix) = status.strip_suffix(AUTOSTART_RETRY) {
            let prefix = prefix.trim_end();
            self.status = (!prefix.is_empty()).then(|| prefix.to_owned());
        }
    }

    pub(super) fn preview_context_label(&self) -> Option<Label> {
        let origin = self.invocation.as_ref().and_then(SequenceInvocationContext::origin_label);
        Some(Label::new(context_caption(origin)))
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
                .child(Label::new("Template values stay frozen from invocation; the paste target may change between steps.").text_sm())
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
    use super::{DraftPreview, PrepareIntent, ReadyDispatch};
    use gpui_kit::ScrollHandle;
    use multi_launcher::paste_sequence::reference_preview::{
        ReferencePreviewReady, ReferencePreviewStep,
    };
    use multi_launcher::paste_sequence::{PlaybackMode, SequenceDraft, SequenceStore, Step};
    use std::sync::Arc;

    #[test]
    fn paste_context_caption_distinguishes_captured_origin_from_no_origin() {
        assert_eq!(super::context_caption(Some("Editor")), "Template context captured from: Editor");
        assert_eq!(super::context_caption(None), "No origin needed; start playback, then focus an eligible application.");
    }

    #[test]
    fn paste_run_preflight_is_memory_only_and_autostarts_only_current_intents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("paste-sequences.json");
        let store = SequenceStore::new(&path);
        let mut saved = store.load().unwrap();
        let original = SequenceDraft::new("Saved", vec![Step::LiteralText { text: "before".into() }]);
        let id = saved.upsert(original).unwrap();
        store.commit(&mut saved).unwrap();
        let saved_bytes = std::fs::read(&path).unwrap();
        let mut draft = SequenceDraft::from_sequence(saved.sequence(id).unwrap());
        draft.steps[0] = Step::LiteralText { text: "unsaved Recipient".into() };
        for (intent, generation, can_start, expected) in [
            (PrepareIntent::Preview, Some(4), true, ReadyDispatch::Preview),
            (PrepareIntent::RunOnce(4), Some(4), true, ReadyDispatch::Submitted),
            (PrepareIntent::Run(4), Some(4), true, ReadyDispatch::Submitted),
            (PrepareIntent::RunOnce(4), None, true, ReadyDispatch::NotStarted),
            (PrepareIntent::Run(4), Some(5), true, ReadyDispatch::NotStarted),
            (PrepareIntent::RunOnce(4), Some(4), false, ReadyDispatch::NotStarted),
        ] {
            let ready_identity = Arc::new(());
            let mut token = Some((ready_identity.clone(), draft.clone()));
            let mut attempts = 0;
            assert_eq!(intent.dispatch_ready(generation, || {
                attempts += 1;
                if !can_start { return false; }
                let (identity, prepared_draft) = token.take().expect("one Ready handoff");
                assert!(Arc::ptr_eq(&ready_identity, &identity));
                assert_eq!(prepared_draft.steps, [Step::LiteralText { text: "unsaved Recipient".into() }]);
                true
            }), expected);
            assert!(attempts <= 1);
            assert_eq!(attempts == 1, !matches!(intent, PrepareIntent::Preview) && generation == Some(4));
            assert_eq!(token.is_none(), expected == ReadyDispatch::Submitted);
            assert_eq!(intent.memory_only_status().is_some(), matches!(intent, PrepareIntent::RunOnce(_)));
        }
        assert_eq!(std::fs::read(path).unwrap(), saved_bytes);
    }

    #[test]
    fn ready_cancel_takes_only_the_current_prepared_token_and_rotates_its_identity() {
        let issued = Arc::new(());
        let mut current = issued.clone();
        let successor = Arc::new(());
        let mut prepared = Some("ready");
        assert!(!super::take_prepared_for_cancel(&mut current, &successor, &mut prepared));
        assert_eq!(prepared, Some("ready"));
        assert!(super::take_prepared_for_cancel(&mut current, &issued, &mut prepared));
        assert!(!Arc::ptr_eq(&current, &issued));
        assert!(prepared.is_none());
        assert!(!super::take_prepared_for_cancel(&mut current, &issued, &mut prepared));
        let mut idle = DraftPreview::Idle;
        assert!(!idle.cancel_ready(&issued));
        assert_eq!(idle.run_status(), "Run status: Idle");
    }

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
            cancelled: false,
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
