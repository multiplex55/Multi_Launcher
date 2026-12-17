//! Explicit, read-only draft Preview with an opaque parameter continuation.
use super::{
    PASTE_SEQUENCES_FILE, PlaybackMode, PreparedSequenceRun, PreparedStepKind, SequenceDraft,
    SequenceId, SequenceInvocationContext, SequencePreflight, SequencePreflightError, SequenceSnapshot, SequenceStore,
    SequenceStoreError, Step, map_template_error,
};
use crate::common::persistence::LoadState;
use crate::hotkey::launcher_invocation::playback_shortcuts::SavedStartClaim;
use crate::platform::app_data::AppDataRoot;
use crate::plugins::{
    clipboard::{CLIPBOARD_FILE, load_history_typed},
    snippet_template::RenderIssueKind,
    snippets::{SNIPPETS_FILE, SnippetEntry, SnippetInputKind, load_snippets_for_reload},
};
use crate::snippet_prompt::{PromptIssue, PromptIssueKind, preview_prepared};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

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
    source_root: Option<AppDataRoot>,
    bound_claim: Option<SavedStartClaim>,
}

/// Only the canonical saved preflight can mint this bound playback marker.
#[derive(Clone, Copy)]
pub(super) struct SavedReadyBinding(SavedStartClaim);

impl SavedReadyBinding {
    pub(super) fn matches(self, claim: SavedStartClaim) -> bool { self.0 == claim }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRunPresentation {
    pub id: SequenceId,
    pub name: String,
}

pub struct SavedRunPreparation {
    pub presentation: SavedRunPresentation,
    pub preflight: ReferencePreview,
}

#[derive(Debug)]
pub enum SavedRunPreparationError {
    Store(SequenceStoreError),
    Missing,
    BindingChanged,
    InvocationChanged,
    Preflight(&'static str),
}

impl fmt::Display for SavedRunPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => write!(formatter, "Saved sequence could not be loaded: {error}"),
            Self::Missing => formatter.write_str("Saved sequence no longer exists."),
            Self::BindingChanged => formatter.write_str("The saved sequence shortcut changed."),
            Self::InvocationChanged => formatter.write_str("The saved sequence shortcut's foreground window changed."),
            Self::Preflight(message) => formatter.write_str(message),
        }
    }
}

/// Validate a checked saved Start against the same read-only snapshot used to
/// prepare its prompts and playback. No current editor draft participates.
pub fn prepare_bound_saved_sequence_snapshot(
    root: &AppDataRoot, snapshot: &SequenceSnapshot,
    claim: SavedStartClaim,
    context: SequenceInvocationContext,
) -> Result<SavedRunPreparation, SavedRunPreparationError> {
    let sequence = snapshot.sequence(claim.id()).ok_or(SavedRunPreparationError::Missing)?;
    if sequence.hotkey.as_ref().and_then(|chord| crate::hotkey::parse_hotkey(chord.as_str())) != Some(claim.hotkey()) {
        return Err(SavedRunPreparationError::BindingChanged);
    }
    if !context.matches_origin(claim.focus()) {
        return Err(SavedRunPreparationError::InvocationChanged);
    }
    let mut prepared = prepare_saved_sequence_snapshot(root, snapshot, claim.id(), context)?;
    match &mut prepared.preflight {
        ReferencePreview::Ready(ready) => bind_playback_ready(ready, claim),
        ReferencePreview::Prompt(prompt) => prompt.bound_claim = Some(claim),
    }
    Ok(prepared)
}

fn bind_playback_ready(ready: &mut ReferencePreviewReady, claim: SavedStartClaim) {
    if let Some(playback) = &mut ready.playback { playback.bind_saved_claim(SavedReadyBinding(claim)); }
}

impl std::error::Error for SavedRunPreparationError {}

/// Resolve and freeze the exact saved sequence on the caller's read worker.
/// The invocation context has already been captured by the accepting frontend.
pub fn begin_saved_reference_sequence_preview(
    root: &AppDataRoot,
    id: SequenceId,
    context: SequenceInvocationContext,
) -> Result<SavedRunPreparation, SavedRunPreparationError> {
    let snapshot = SequenceStore::new(root.path().join(PASTE_SEQUENCES_FILE)).load()
        .map_err(SavedRunPreparationError::Store)?;
    prepare_saved_sequence_snapshot(root, &snapshot, id, context)
}

/// Reuse the exact canonical snapshot when also opening a cold editor.
pub fn prepare_saved_sequence_snapshot(
    root: &AppDataRoot, snapshot: &SequenceSnapshot, id: SequenceId, context: SequenceInvocationContext,
) -> Result<SavedRunPreparation, SavedRunPreparationError> {
    let sequence = snapshot.sequence(id).ok_or(SavedRunPreparationError::Missing)?;
    let mut preflight = begin_using(SequenceDraft::from_sequence(sequence), context, |needs| {
        PreviewSources::read_from(needs, Some(root))
    })
    .map_err(|error| SavedRunPreparationError::Preflight(error.message()))?;
    if let ReferencePreview::Prompt(prompt) = &mut preflight {
        prompt.source_root = Some(root.clone());
    }
    Ok(SavedRunPreparation {
        presentation: SavedRunPresentation { id: sequence.id, name: sequence.name.clone() },
        preflight,
    })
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
        let source_root = self.source_root.clone();
        self.submit_using(values, |needs| PreviewSources::read_from(needs, source_root.as_ref()))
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
        match result.and_then(|run| {
            let mut ready = project_ready(run)?;
            if let Some(claim) = self.bound_claim { bind_playback_ready(&mut ready, claim); }
            Ok(ready)
        }) {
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
        Self::read_from(needs, None)
    }

    fn read_from(needs: SourceNeeds, root: Option<&AppDataRoot>) -> Result<Self, SequencePreflightError> {
        let source = |file: &str| root.map_or_else(|| PathBuf::from(file), |root| root.path().join(file));
        let snippets = if needs.snippets {
            match load_snippets_for_reload(source(SNIPPETS_FILE))
                .map_err(|_| SequencePreflightError::SnippetsUnavailable)?
            {
                LoadState::Loaded(entries) => entries,
                LoadState::Missing | LoadState::Empty => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let history = if needs.history {
            match load_history_typed(source(CLIPBOARD_FILE))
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
            source_root: None,
            bound_claim: None,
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

    #[test]
    fn named_saved_preparation_resolves_fresh_id_and_rechecks_prompt_sources_without_writing() {
        use super::{SavedRunPreparationError, begin_saved_reference_sequence_preview};
        use crate::paste_sequence::{PASTE_SEQUENCES_FILE, SequenceStore};
        use crate::platform::app_data::AppDataRoot;
        use crate::plugins::snippets::SNIPPETS_FILE;

        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(directory.path());
        let sequences_path = root.path().join(PASTE_SEQUENCES_FILE);
        let snippets_path = root.path().join(SNIPPETS_FILE);
        let store = SequenceStore::new(&sequences_path);
        let mut snapshot = store.load().unwrap();
        let id = snapshot.upsert(SequenceDraft::new(
            "Previously shown", vec![Step::LiteralText { text: "old step".into() }],
        )).unwrap();
        store.commit(&mut snapshot).unwrap();
        let shown = snapshot.saved_sequence_catalog();

        let mut saved = SequenceDraft::from_sequence(snapshot.sequence(id).unwrap());
        saved.name = "Current saved name".into();
        saved.steps = vec![snippet_step("recipient"), Step::LiteralText { text: "current saved tail".into() }];
        snapshot.upsert(saved).unwrap();
        store.commit(&mut snapshot).unwrap();
        let mut unsaved = SequenceDraft::from_sequence(snapshot.sequence(id).unwrap());
        unsaved.name = "Unsaved editor".into();
        unsaved.steps.clear();
        let bytes = std::fs::read(&sequences_path).unwrap();
        let entry = snippet("recipient", true);
        let snippets = serde_json::to_vec(&[entry.clone()]).unwrap();
        std::fs::write(&snippets_path, &snippets).unwrap();

        let result = begin_saved_reference_sequence_preview(&root, shown.sequences[0].id, context()).unwrap();
        assert_eq!(result.presentation.id, id);
        assert_eq!(result.presentation.name, "Current saved name");
        assert_ne!(result.presentation.name, unsaved.name);
        let prompt = prompt(result.preflight);
        assert_eq!(prompt.describe().fields[0].label, "Recipient");
        let values = HashMap::from([("name".into(), "Ada".into())]);
        assert!(matches!(prompt.preview(&values).unwrap().body, ReferencePromptBody::Hidden));

        let mut changed = entry;
        changed.text = "changed secret {{name}}".into();
        std::fs::write(&snippets_path, serde_json::to_vec(&[changed]).unwrap()).unwrap();
        let Err(rejected) = prompt.submit(&values) else { panic!("expected the current source check"); };
        std::fs::write(&snippets_path, &snippets).unwrap();
        let Ok(ReferencePreview::Ready(ready)) = rejected.prompt.submit(&values) else { panic!("expected reusable exact prompt"); };
        assert!(ready.playback.is_some());
        assert!(matches!(ready.steps.as_slice(), [ReferencePreviewStep::HiddenSnippet, ReferencePreviewStep::Literal(tail)] if tail == "current saved tail"));
        assert_eq!(std::fs::read(&sequences_path).unwrap(), bytes);
        assert_eq!(std::fs::read(&snippets_path).unwrap(), snippets);

        assert!(snapshot.remove(id));
        store.commit(&mut snapshot).unwrap();
        assert!(matches!(begin_saved_reference_sequence_preview(&root, id, context()), Err(SavedRunPreparationError::Missing)));
    }

    #[test]
    fn bound_saved_start_rechecks_id_chord_and_origin_before_read_only_prompt() {
        use super::{SavedRunPreparationError, prepare_bound_saved_sequence_snapshot};
        use crate::hotkey::launcher_invocation::playback_shortcuts::{PlaybackShortcutGeneration, saved_start_test_claims};
        use crate::paste_sequence::{HotkeyChord, PASTE_SEQUENCES_FILE, SequenceStore, SequenceTarget};
        use crate::paste_sequence::admission::PasteFocus;
        use crate::platform::app_data::AppDataRoot;
        use crate::plugins::snippets::SNIPPETS_FILE;

        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(directory.path());
        let path = root.path().join(PASTE_SEQUENCES_FILE);
        let store = SequenceStore::new(&path);
        let mut snapshot = store.load().unwrap();
        let mut draft = SequenceDraft::new("Bound fixture", vec![snippet_step("recipient"), snippet_step("second")]);
        draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
        let id = snapshot.upsert(draft).unwrap();
        let other_id = snapshot.upsert(SequenceDraft::new(
            "Unbound fixture", vec![Step::LiteralText { text: "fixture".into() }],
        )).unwrap();
        store.commit(&mut snapshot).unwrap();
        let sequence_bytes = std::fs::read(&path).unwrap();
        let snippets_path = root.path().join(SNIPPETS_FILE);
        let snippet_bytes = serde_json::to_vec(&[snippet("recipient", true), snippet("second", false)]).unwrap();
        std::fs::write(&snippets_path, &snippet_bytes).unwrap();

        let focus = PasteFocus { hwnd: 43, process_id: std::process::id().wrapping_add(1), thread_id: 8 };
        let origin = SequenceTarget::from_external_window(crate::active_window::ExternalForegroundWindow {
            hwnd: focus.hwnd, process_id: focus.process_id, thread_id: focus.thread_id, title: None,
        }, std::process::id()).unwrap();
        let timestamp = chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05+00:00").unwrap();
        let invoke = || SequenceInvocationContext::new(timestamp, None, Some(origin.clone()));
        let f13 = crate::hotkey::parse_hotkey("F13").unwrap();
        let f14 = crate::hotkey::parse_hotkey("F14").unwrap();
        let generation = PlaybackShortcutGeneration { observer: 2, routes: 5 };
        let [claim, another_edge] = saved_start_test_claims(id, f13, focus, generation);
        let [wrong_id, _] = saved_start_test_claims(other_id, f13, focus, generation);
        let [wrong_chord, _] = saved_start_test_claims(id, f14, focus, generation);
        let [wrong_focus, _] = saved_start_test_claims(id, f13, PasteFocus { thread_id: 9, ..focus }, generation);

        assert!(matches!(prepare_bound_saved_sequence_snapshot(&root, &snapshot, wrong_id, invoke()),
            Err(SavedRunPreparationError::BindingChanged)));
        assert!(matches!(prepare_bound_saved_sequence_snapshot(&root, &snapshot, wrong_chord, invoke()), Err(SavedRunPreparationError::BindingChanged)));
        assert!(matches!(prepare_bound_saved_sequence_snapshot(&root, &snapshot, wrong_focus, invoke()), Err(SavedRunPreparationError::InvocationChanged)));
        let prepared = prepare_bound_saved_sequence_snapshot(&root, &snapshot, claim, invoke()).unwrap();
        assert_eq!(prepared.presentation.id, id);
        let values = HashMap::from([("name".into(), "Ada".into())]);
        let first = prompt(prepared.preflight);
        let Ok(ReferencePreview::Prompt(second)) = first.submit(&values) else { panic!("expected second bound prompt"); };
        std::fs::write(&snippets_path, b"invalid fixture").unwrap();
        let Err(error) = second.submit(&values) else { panic!("expected failed source recheck"); };
        std::fs::write(&snippets_path, &snippet_bytes).unwrap();
        let Ok(ReferencePreview::Ready(mut ready)) = error.prompt.submit(&values) else { panic!("expected bound Ready after retry"); };
        let bound = ready.playback.take().unwrap();
        assert!(bound.bound_to_saved_claim(claim));

        use crate::paste_sequence::explicit_playback::{ExplicitPlayback, ExplicitStart};
        use crate::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutBridge;
        let (wake, _wake_receiver) = std::sync::mpsc::channel();
        let bridge = std::sync::Arc::new(PlaybackShortcutBridge::new(wake));
        let mut engine = ExplicitPlayback::default();
        let hwnd = std::num::NonZeroUsize::new(1).unwrap();
        let deadline = std::time::Instant::now();
        let mut bound = bound;
        for different in [
            another_edge,
            saved_start_test_claims(id, f13, focus, PlaybackShortcutGeneration { observer: 3, ..generation })[0],
            saved_start_test_claims(id, f13, focus, PlaybackShortcutGeneration { routes: 6, ..generation })[0],
            wrong_focus,
            wrong_chord,
        ] {
            let result = engine.start_from_saved_shortcut(bound, different, bridge.clone(), deadline, hwnd, None, false,
                || panic!("a different claim cannot reach execution"));
            let ExplicitStart::Rejected { ready, .. } = result else { panic!("expected mismatched claim refusal"); };
            assert!(ready.bound_to_saved_claim(claim));
            assert!(!engine.snapshot().pending);
            bound = ready;
        }
        let ordinary = super::prepare_saved_sequence_snapshot(&root, &snapshot, id, invoke()).unwrap();
        let Ok(ReferencePreview::Prompt(second)) = prompt(ordinary.preflight).submit(&values) else { panic!("expected second ordinary prompt"); };
        let Ok(ReferencePreview::Ready(mut ordinary)) = second.submit(&values) else { panic!("expected ordinary Ready"); };
        let result = engine.start_from_saved_shortcut(ordinary.playback.take().unwrap(), claim, bridge, deadline, hwnd, None, false,
            || panic!("same-ID ordinary Ready cannot reach execution"));
        assert!(matches!(result, ExplicitStart::Rejected { .. }));
        let result = engine.start(bound, hwnd, false);
        assert!(matches!(result, ExplicitStart::Rejected { .. }));
        assert!(!engine.snapshot().pending);
        assert_eq!(std::fs::read(&path).unwrap(), sequence_bytes);
        assert_eq!(std::fs::read(&snippets_path).unwrap(), snippet_bytes);
    }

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
