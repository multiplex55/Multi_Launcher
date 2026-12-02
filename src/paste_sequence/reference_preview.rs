//! Explicit, read-only draft Preview with an opaque parameter continuation.
use super::{
    PlaybackMode, PreparedSequenceRun, PreparedStepKind, SequenceDraft, SequenceInvocationContext,
    SequencePreflight, SequencePreflightError, Step, map_template_error,
};
use crate::common::persistence::LoadState;
use crate::plugins::{
    clipboard::{CLIPBOARD_FILE, load_history_typed},
    snippet_template::RenderIssueKind,
    snippets::{SNIPPETS_FILE, SnippetEntry, SnippetInputKind, load_snippets_for_reload},
};
use crate::snippet_prompt::{PromptIssue, PromptIssueKind, preview_prepared};
use std::collections::HashMap;

pub enum ReferencePreview {
    Prompt(ReferencePreviewPrompt),
    Ready(ReferencePreviewReady),
}

/// Frozen output for the editor that requested Preview.
pub struct ReferencePreviewReady {
    pub playback: Option<super::explicit_playback::ExplicitPlaybackReady>,
    pub mode: PlaybackMode,
    pub delay_ms: u32,
    pub target_label: String,
    pub steps: Vec<ReferencePreviewStep>,
}

pub enum ReferencePreviewStep {
    Literal(String),
    Snippet(String),
    HiddenSnippet,
    ClipboardHistory(String),
}

#[derive(PartialEq, Eq)]
pub struct ReferencePromptField {
    pub key: String,
    pub label: String,
    pub input_kind: SnippetInputKind,
    pub required: bool,
    pub default_value: String,
}

pub struct ReferencePromptDescription {
    /// Zero-based position in the sequence.
    pub step_index: usize,
    pub step_count: usize,
    /// Zero-based position among the sequence's parameter prompts.
    pub prompt_index: usize,
    pub prompt_count: usize,
    pub alias: String,
    pub hidden: bool,
    pub fields: Vec<ReferencePromptField>,
}

pub struct ReferencePromptPreview {
    pub body: ReferencePromptBody,
    pub issues: Vec<PromptIssue>,
}

pub enum ReferencePromptBody {
    Visible(String),
    Hidden,
}

/// Holds only a preflight with a current unresolved prompt.
pub struct ReferencePreviewPrompt {
    flow: SequencePreflight,
    body_withheld: bool,
}

pub struct ReferencePromptSubmissionError {
    pub prompt: ReferencePreviewPrompt,
    pub message: &'static str,
}

/// Starts an explicit preview. Source I/O is synchronous and belongs on the
/// invoking editor's background worker.
pub fn begin_reference_sequence_preview(
    draft: SequenceDraft,
    context: SequenceInvocationContext,
) -> Result<ReferencePreview, &'static str> {
    begin_using(draft, context, PreviewSources::read).map_err(SequencePreflightError::message)
}

impl ReferencePreviewPrompt {
    pub fn describe(&self) -> ReferencePromptDescription {
        let prompt = &self.flow.prompts[self.flow.prompt_cursor];
        ReferencePromptDescription {
            step_index: prompt.step_index,
            step_count: self.flow.sequence.steps.len(),
            prompt_index: self.flow.prompt_cursor,
            prompt_count: self.flow.prompts.len(),
            alias: prompt.alias.clone(),
            hidden: self.body_withheld || prompt.entry_snapshot.hide_contents,
            fields: prompt
                .prepared
                .fields
                .iter()
                .map(|field| ReferencePromptField {
                    key: field.name.clone(),
                    label: field.display_label().into_owned(),
                    input_kind: field.input_kind,
                    required: field.required,
                    default_value: field.default_value.clone(),
                })
                .collect(),
        }
    }

    /// Evaluates only the active prompt with its frozen invocation context.
    pub fn preview(
        &self,
        values: &HashMap<String, String>,
    ) -> Result<ReferencePromptPreview, &'static str> {
        let prompt = &self.flow.prompts[self.flow.prompt_cursor];
        let preview = preview_prepared(
            &prompt.prepared,
            values,
            Some(self.flow.context.snippet_context()),
        )
        .map_err(|error| map_template_error(error).message())?;
        let body = if self.body_withheld || prompt.entry_snapshot.hide_contents {
            ReferencePromptBody::Hidden
        } else {
            ReferencePromptBody::Visible(preview.text)
        };
        let issues = preview
            .validation_errors
            .into_iter()
            .map(|issue| PromptIssue {
                key: issue.key,
                kind: match issue.kind {
                    RenderIssueKind::DuplicateFieldDefinition
                    | RenderIssueKind::MissingFieldDefinition => {
                        PromptIssueKind::InvalidConfiguration
                    }
                    RenderIssueKind::MissingValue => PromptIssueKind::MissingValue,
                    RenderIssueKind::RequiredValueEmpty => PromptIssueKind::RequiredValueEmpty,
                    RenderIssueKind::SystemVariableFormatting => {
                        PromptIssueKind::SystemVariableFormatting
                    }
                },
            })
            .collect();
        Ok(ReferencePromptPreview { body, issues })
    }

    /// The final submission reopens referenced sources. An error returns the
    /// same prompt, and the editor retains its field values.
    pub fn submit(
        self,
        values: &HashMap<String, String>,
    ) -> Result<ReferencePreview, ReferencePromptSubmissionError> {
        self.submit_using(values, PreviewSources::read)
    }

    fn submit_using(
        mut self,
        values: &HashMap<String, String>,
        read: impl FnOnce(SourceNeeds) -> Result<PreviewSources, SequencePreflightError>,
    ) -> Result<ReferencePreview, ReferencePromptSubmissionError> {
        let result = if self.flow.prompt_cursor + 1 < self.flow.prompts.len() {
            match self.flow.submit_current_prompt(values) {
                Ok(_) => return Ok(ReferencePreview::Prompt(self)),
                Err(error) => Err(error),
            }
        } else {
            let needs = SourceNeeds {
                snippets: !self.flow.snippets.is_empty(),
                history: self.flow.requires_history(),
            };
            read(needs).and_then(|sources| {
                self.flow
                    .finish_with_current_prompt(values, &sources.snippets, &sources.history)
            })
        };
        match result.and_then(project_ready) {
            Ok(ready) => Ok(ReferencePreview::Ready(ready)),
            Err(error) => {
                // A failed source check revokes the old body's visibility.
                // Keep the continuation so a corrected source can be retried.
                self.body_withheld |= matches!(
                    error,
                    SequencePreflightError::MissingSnippet
                        | SequencePreflightError::AmbiguousSnippet
                        | SequencePreflightError::StaleSnippet
                        | SequencePreflightError::MissingHistoryItem
                        | SequencePreflightError::HistoryUnavailable
                        | SequencePreflightError::SnippetsUnavailable
                );
                Err(ReferencePromptSubmissionError {
                    prompt: self,
                    message: error.message(),
                })
            }
        }
    }
}

#[derive(PartialEq, Eq)]
struct SourceNeeds {
    snippets: bool,
    history: bool,
}

struct PreviewSources {
    snippets: Vec<SnippetEntry>,
    history: Vec<String>,
}

impl PreviewSources {
    fn read(needs: SourceNeeds) -> Result<Self, SequencePreflightError> {
        let snippets = if needs.snippets {
            match load_snippets_for_reload(SNIPPETS_FILE)
                .map_err(|_| SequencePreflightError::SnippetsUnavailable)?
            {
                LoadState::Loaded(entries) => entries,
                LoadState::Missing | LoadState::Empty => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let history = if needs.history {
            match load_history_typed(CLIPBOARD_FILE)
                .map_err(|_| SequencePreflightError::HistoryUnavailable)?
            {
                LoadState::Loaded(entries) => entries,
                LoadState::Missing | LoadState::Empty => Vec::new(),
            }
        } else {
            Vec::new()
        };
        Ok(Self { snippets, history })
    }
}

fn begin_using(
    draft: SequenceDraft,
    context: SequenceInvocationContext,
    read: impl FnOnce(SourceNeeds) -> Result<PreviewSources, SequencePreflightError>,
) -> Result<ReferencePreview, SequencePreflightError> {
    let sources = read(SourceNeeds {
        snippets: draft
            .steps
            .iter()
            .any(|step| matches!(step, Step::SnippetRef { .. })),
        history: draft
            .steps
            .iter()
            .any(|step| matches!(step, Step::ClipboardSnapshotOrRef { .. })),
    })?;
    let flow = SequencePreflight::begin_draft(draft, &sources.snippets, &sources.history, context)?;
    if flow.prompts.is_empty() {
        let run = flow.finish(&sources.snippets, &sources.history)?;
        project_ready(run).map(ReferencePreview::Ready)
    } else {
        Ok(ReferencePreview::Prompt(ReferencePreviewPrompt {
            flow,
            body_withheld: false,
        }))
    }
}

fn project_ready(
    run: PreparedSequenceRun,
) -> Result<ReferencePreviewReady, SequencePreflightError> {
    let preview = run.preview();
    let steps = preview
        .steps
        .into_iter()
        .map(|step| match (step.kind, step.text) {
            (PreparedStepKind::LiteralText, Some(text)) => Ok(ReferencePreviewStep::Literal(text)),
            (PreparedStepKind::Snippet, Some(text)) => Ok(ReferencePreviewStep::Snippet(text)),
            (PreparedStepKind::Snippet, None) => Ok(ReferencePreviewStep::HiddenSnippet),
            (PreparedStepKind::ClipboardHistory, Some(text)) => {
                Ok(ReferencePreviewStep::ClipboardHistory(text))
            }
            (_, None) => Err(SequencePreflightError::NotReady),
        })
        .collect::<Result<_, _>>()?;
    Ok(ReferencePreviewReady {
        playback: Some(super::explicit_playback::ExplicitPlaybackReady::from_prepared(run)),
        mode: preview.mode,
        delay_ms: preview.delay_ms,
        target_label: preview.target_label,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        PreviewSources, ReferencePreview, ReferencePreviewPrompt, ReferencePreviewStep,
        ReferencePromptBody, SourceNeeds, begin_using,
    };
    use crate::paste_sequence::{
        PlaybackMode, SequenceDraft, SequenceInvocationContext, SequencePreflightError, Step,
    };
    use crate::plugins::snippets::{SnippetEntry, SnippetFieldDefinition, SnippetInputKind};
    use crate::snippet_prompt::PromptIssueKind;
    use std::collections::HashMap;

    fn context() -> SequenceInvocationContext {
        let timestamp = chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05+00:00").unwrap();
        SequenceInvocationContext::new(timestamp, Some("protected clipboard fixture".into()), None)
    }

    fn snippet(alias: &str, hidden: bool) -> SnippetEntry {
        SnippetEntry {
            alias: alias.into(),
            text: if hidden {
                "secret body {{name}}"
            } else {
                "visible {{name}}"
            }
            .into(),
            hide_contents: hidden,
            prompt_for_fields: true,
            fields: vec![SnippetFieldDefinition {
                name: "name".into(),
                label: "Recipient".into(),
                default_value: "Default".into(),
                required: true,
                input_kind: SnippetInputKind::SingleLine,
            }],
            tags: Vec::new(),
        }
    }

    fn snippet_step(alias: &str) -> Step {
        Step::SnippetRef {
            alias: alias.into(),
        }
    }

    fn prompt(preview: ReferencePreview) -> ReferencePreviewPrompt {
        match preview {
            ReferencePreview::Prompt(prompt) => prompt,
            ReferencePreview::Ready(_) => panic!("expected a parameter prompt"),
        }
    }

    #[test]
    fn reference_preview_freezes_mixed_order_and_masks_hidden_prompt_and_output() {
        let snippets = vec![snippet("hidden", true), snippet("visible", false)];
        let mut draft = SequenceDraft::new(
            "Mixed",
            vec![
                Step::LiteralText {
                    text: "literal".into(),
                },
                snippet_step("hidden"),
                Step::clipboard_history_reference("chosen history item"),
                snippet_step("visible"),
            ],
        );
        draft.mode = PlaybackMode::ManualAdvance;
        draft.delay_ms = 250;
        let first = prompt(
            begin_using(draft, context(), |needs| {
                assert!(needs.snippets && needs.history);
                Ok(PreviewSources {
                    snippets: snippets.clone(),
                    history: vec![
                        "chosen history item".into(),
                        "unrelated history item".into(),
                    ],
                })
            })
            .unwrap(),
        );
        let description = first.describe();
        assert_eq!((description.step_index, description.step_count), (1, 4));
        assert_eq!((description.prompt_index, description.prompt_count), (0, 2));
        assert!(description.hidden);
        assert_eq!(description.fields[0].label, "Recipient");
        assert_eq!(description.fields[0].default_value, "Default");
        let empty = HashMap::from([("name".into(), String::new())]);
        let masked = first.preview(&empty).unwrap();
        assert!(matches!(masked.body, ReferencePromptBody::Hidden));
        assert_eq!(masked.issues[0].kind, PromptIssueKind::RequiredValueEmpty);
        let Err(refusal) =
            first.submit_using(&empty, |_| panic!("intermediate prompt read sources"))
        else {
            panic!("a required field was accepted empty");
        };
        assert_eq!(
            refusal.message,
            SequencePreflightError::RequiredValues.message()
        );
        assert_eq!(refusal.prompt.describe().prompt_index, 0);

        let values = HashMap::from([("name".into(), "Ada".into())]);
        let Ok(next) = refusal
            .prompt
            .submit_using(&values, |_| panic!("intermediate prompt read sources"))
        else {
            panic!("valid intermediate values were refused");
        };
        let next = prompt(next);
        assert_eq!(next.describe().step_index, 3);
        let visible = next.preview(&values).unwrap();
        assert!(
            matches!(visible.body, ReferencePromptBody::Visible(text) if text == "visible Ada")
        );
        assert!(visible.issues.is_empty());
        let Ok(ReferencePreview::Ready(ready)) = next.submit_using(&values, |needs| {
            assert!(needs.snippets && needs.history);
            Ok(PreviewSources {
                snippets,
                history: vec![
                    "unrelated history item".into(),
                    "chosen history item".into(),
                ],
            })
        }) else {
            panic!("expected Ready after the last valid prompt");
        };
        assert_eq!(ready.mode, PlaybackMode::ManualAdvance);
        assert_eq!(ready.delay_ms, 250);
        assert!(matches!(ready.steps.as_slice(), [
            ReferencePreviewStep::Literal(literal),
            ReferencePreviewStep::HiddenSnippet,
            ReferencePreviewStep::ClipboardHistory(history),
            ReferencePreviewStep::Snippet(snippet),
        ] if literal == "literal" && history == "chosen history item" && snippet == "visible Ada"));
    }

    #[test]
    fn reference_preview_last_prompt_rechecks_sources_without_losing_prompt() {
        let initial = snippet("visible", false);
        let draft = SequenceDraft::new(
            "Mixed",
            vec![
                snippet_step("visible"),
                Step::clipboard_history_reference("chosen history item"),
            ],
        );
        let fresh_sources = || PreviewSources {
            snippets: vec![initial.clone()],
            history: vec!["chosen history item".into()],
        };
        let start_prompt =
            || prompt(begin_using(draft.clone(), context(), |_| Ok(fresh_sources())).unwrap());
        let values = HashMap::from([("name".into(), "Ada".into())]);
        let empty = HashMap::from([("name".into(), String::new())]);
        let Err(required) = start_prompt().submit_using(&empty, |_| Ok(fresh_sources())) else {
            panic!("a required field was accepted empty");
        };
        assert_eq!(
            required.message,
            SequencePreflightError::RequiredValues.message()
        );
        let validation = required.prompt.preview(&empty).unwrap();
        assert!(matches!(validation.body, ReferencePromptBody::Visible(_)));
        assert_eq!(
            validation.issues[0].kind,
            PromptIssueKind::RequiredValueEmpty
        );

        let mut changed = initial.clone();
        changed.hide_contents = true;
        let cases = [
            (
                SequencePreflightError::StaleSnippet,
                Ok(PreviewSources {
                    snippets: vec![changed],
                    ..fresh_sources()
                }),
            ),
            (
                SequencePreflightError::MissingSnippet,
                Ok(PreviewSources {
                    snippets: vec![],
                    ..fresh_sources()
                }),
            ),
            (
                SequencePreflightError::AmbiguousSnippet,
                Ok(PreviewSources {
                    snippets: vec![initial.clone(), initial.clone()],
                    ..fresh_sources()
                }),
            ),
            (
                SequencePreflightError::SnippetsUnavailable,
                Err(SequencePreflightError::SnippetsUnavailable),
            ),
            (
                SequencePreflightError::MissingHistoryItem,
                Ok(PreviewSources {
                    history: vec![],
                    ..fresh_sources()
                }),
            ),
            (
                SequencePreflightError::HistoryUnavailable,
                Err(SequencePreflightError::HistoryUnavailable),
            ),
        ];
        for (expected, latest) in cases {
            let pending = start_prompt();
            assert!(matches!(
                pending.preview(&values).unwrap().body,
                ReferencePromptBody::Visible(text) if text == "visible Ada"
            ));
            let Err(refusal) = pending.submit_using(&values, |_| latest) else {
                panic!("invalid sources were accepted");
            };
            assert_eq!(refusal.message, expected.message());
            assert_eq!(refusal.prompt.describe().prompt_index, 0);
            assert!(refusal.prompt.describe().hidden);
            assert!(matches!(
                refusal.prompt.preview(&values).unwrap().body,
                ReferencePromptBody::Hidden
            ));
            assert!(matches!(
                refusal
                    .prompt
                    .submit_using(&values, |_| Ok(fresh_sources())),
                Ok(ReferencePreview::Ready(_))
            ));
        }
    }

    #[test]
    fn reference_preview_reads_only_referenced_source_and_freezes_without_prompt() {
        let draft = SequenceDraft::new(
            "History",
            vec![Step::clipboard_history_reference("chosen history item")],
        );
        let ReferencePreview::Ready(ready) = begin_using(draft, context(), |needs| {
            assert!(
                needs
                    == SourceNeeds {
                        snippets: false,
                        history: true
                    }
            );
            Ok(PreviewSources {
                snippets: vec![],
                history: vec!["chosen history item".into()],
            })
        })
        .unwrap() else {
            panic!("history-only preview should not prompt");
        };
        assert!(
            matches!(ready.steps.as_slice(), [ReferencePreviewStep::ClipboardHistory(text)] if text == "chosen history item")
        );
    }
}
