//! Frontend-neutral, process-local state for reviewing one completed recording.
//!
//! A review owns copied proposal data until the macro editor explicitly applies
//! it. It never owns or persists the macro document.

use super::{
    MkMacroDocument, MkStep, PlannedStep, RecordedStep, RecordingPlan, RecordingResult,
    RecordingSourceSpan, RecordingSuggestion, RecordingSuggestionId, RecordingTarget, ReviewStepId,
    SuggestionApplicationError, apply_suggestions,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingReviewMode {
    Generated,
    Editable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingReviewView {
    Literal,
    Cleaned,
    Actions,
}

#[derive(Debug, Clone, PartialEq)]
struct ReviewEditSnapshot {
    steps: Vec<PlannedStep>,
    selection: BTreeSet<ReviewStepId>,
    primary: Option<ReviewStepId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingReviewStatistics {
    pub duration: Duration,
    pub raw_event_count: u64,
    pub literal_action_count: usize,
    pub cleaned_action_count: usize,
    pub generated_action_count: usize,
    pub reduction_count: usize,
    pub reduction_percent: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingReviewError {
    UnknownSuggestion(RecordingSuggestionId),
    Suggestion(SuggestionApplicationError),
    NoSelection,
    MissingReviewStep(ReviewStepId),
    ManualEditsRequireConfirmation,
}

impl std::fmt::Display for RecordingReviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSuggestion(id) => write!(f, "Suggestion {} no longer exists", id.0),
            Self::Suggestion(error) => write!(f, "{error:?}"),
            Self::NoSelection => f.write_str("Select one or more reviewed actions"),
            Self::MissingReviewStep(id) => write!(f, "Reviewed action {} no longer exists", id.0),
            Self::ManualEditsRequireConfirmation => {
                f.write_str("Reconfiguring cleanup will discard manual review edits")
            }
        }
    }
}

impl std::error::Error for RecordingReviewError {}

/// One capture's complete, process-local review state.
///
/// `literal_steps` and `cleaned_plan` never change. Generated mode rebuilds
/// `generated_plan` atomically. Editable mode owns a detached working copy and a
/// deliberately small local history, so review operations cannot dirty the
/// document draft.
pub struct RecordingReviewSession {
    epoch: u64,
    pub target: RecordingTarget,
    recovery_target: Option<RecordingTarget>,
    pub literal_steps: Vec<RecordedStep>,
    pub cleaned_plan: RecordingPlan,
    pub suggestions: Vec<RecordingSuggestion>,
    pub enabled_suggestions: HashSet<RecordingSuggestionId>,
    generated_plan: Arc<RecordingPlan>,
    editable_steps: Option<Arc<Vec<PlannedStep>>>,
    pub mode: RecordingReviewMode,
    pub view: RecordingReviewView,
    pub selection: BTreeSet<ReviewStepId>,
    pub primary: Option<ReviewStepId>,
    undo: Arc<Vec<ReviewEditSnapshot>>,
    redo: Arc<Vec<ReviewEditSnapshot>>,
    pub statistics: RecordingReviewStatistics,
    pub dropped_event_count: u64,
    pub clipboard_observations: Vec<crate::mkmacro::ClipboardObservation>,
    pub click_inspections: Vec<crate::mkmacro::ClickInspection>,
    pub window_observations: Vec<crate::mkmacro::WindowObservation>,
    pub notes: Vec<crate::mkmacro::RecordingNote>,
    pub reconfigure_confirmation: bool,
    pub message: Option<String>,
    /// Ticket of the last preview submitted from this review. It is used only
    /// to stop/label that exact run and is never persisted.
    pub preview_ticket: Option<u64>,
    pub preview_state: Option<crate::mkmacro::RuntimeState>,
    pub preview_diagnostic: Option<crate::mkmacro::ExecutionDiagnostic>,
}

/// The portion of a review host frame that can be rolled back if it is rejected.
/// The immutable proposal is shared through `Arc`; transient capture data,
/// ownership epoch, and preview observations remain attached to the session.
#[derive(Clone)]
pub(crate) struct RecordingReviewCheckpoint {
    recovery_target: Option<RecordingTarget>,
    enabled_suggestions: HashSet<RecordingSuggestionId>,
    generated_plan: Arc<RecordingPlan>,
    editable_steps: Option<Arc<Vec<PlannedStep>>>,
    mode: RecordingReviewMode,
    view: RecordingReviewView,
    selection: BTreeSet<ReviewStepId>,
    primary: Option<ReviewStepId>,
    undo: Arc<Vec<ReviewEditSnapshot>>,
    redo: Arc<Vec<ReviewEditSnapshot>>,
    statistics: RecordingReviewStatistics,
    reconfigure_confirmation: bool,
    message: Option<String>,
}

impl RecordingReviewSession {
    pub fn new(result: RecordingResult) -> Self {
        let RecordingResult {
            target,
            literal_steps,
            plan: cleaned_plan,
            suggestions,
            clipboard_observations,
            click_inspections,
            window_observations,
            notes,
            dropped_event_count,
            capture_duration,
            raw_event_count,
            ..
        } = result;
        let mut enabled = HashSet::new();
        // Accept defaults one at a time. This gives overlapping producer output
        // deterministic conflict handling without ever losing the review.
        for suggestion in suggestions.iter().filter(|s| s.enabled_by_default) {
            let mut candidate = enabled.clone();
            candidate.insert(suggestion.id);
            if apply_suggestions(&cleaned_plan, &suggestions, &candidate).is_ok() {
                enabled = candidate;
            }
        }
        let mut generated_plan = apply_suggestions(&cleaned_plan, &suggestions, &enabled)
            .unwrap_or_else(|_| cleaned_plan.clone());
        assign_review_ids(&mut generated_plan.steps);
        let statistics = statistics(
            capture_duration,
            raw_event_count,
            literal_steps.len(),
            cleaned_plan.steps.len(),
            generated_plan.steps.len(),
        );
        Self {
            epoch: 0,
            target,
            recovery_target: None,
            literal_steps,
            cleaned_plan,
            suggestions,
            enabled_suggestions: enabled,
            generated_plan: Arc::new(generated_plan),
            editable_steps: None,
            mode: RecordingReviewMode::Generated,
            view: RecordingReviewView::Actions,
            selection: BTreeSet::new(),
            primary: None,
            undo: Arc::new(Vec::new()),
            redo: Arc::new(Vec::new()),
            statistics,
            dropped_event_count,
            clipboard_observations,
            click_inspections,
            window_observations,
            notes,
            reconfigure_confirmation: false,
            message: None,
            preview_ticket: None,
            preview_state: None,
            preview_diagnostic: None,
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Assign the manager-owned review identity once before opening or queueing
    /// the session. Zero is reserved for an unassigned session.
    pub fn assign_epoch(&mut self, epoch: u64) -> bool {
        if self.epoch != 0 || epoch == 0 {
            return false;
        }
        self.epoch = epoch;
        true
    }

    pub fn target(&self) -> RecordingTarget {
        self.target
    }

    pub fn literal_steps(&self) -> &[RecordedStep] {
        &self.literal_steps
    }

    pub fn cleaned_plan(&self) -> &RecordingPlan {
        &self.cleaned_plan
    }

    pub fn suggestions(&self) -> &[RecordingSuggestion] {
        &self.suggestions
    }

    pub fn enabled_suggestions(&self) -> &HashSet<RecordingSuggestionId> {
        &self.enabled_suggestions
    }

    pub fn mode(&self) -> RecordingReviewMode {
        self.mode
    }

    pub fn view(&self) -> RecordingReviewView {
        self.view
    }

    pub fn set_view(&mut self, view: RecordingReviewView) {
        self.view = view;
    }

    pub fn selection(&self) -> &BTreeSet<ReviewStepId> {
        &self.selection
    }

    pub fn primary(&self) -> Option<ReviewStepId> {
        self.primary
    }

    pub fn statistics(&self) -> &RecordingReviewStatistics {
        &self.statistics
    }

    pub fn dropped_event_count(&self) -> u64 {
        self.dropped_event_count
    }

    pub fn clipboard_observations(&self) -> &[crate::mkmacro::ClipboardObservation] {
        &self.clipboard_observations
    }

    pub fn click_inspections(&self) -> &[crate::mkmacro::ClickInspection] {
        &self.click_inspections
    }

    pub fn window_observations(&self) -> &[crate::mkmacro::WindowObservation] {
        &self.window_observations
    }

    pub fn notes(&self) -> &[crate::mkmacro::RecordingNote] {
        &self.notes
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn preview_ticket(&self) -> Option<u64> {
        self.preview_ticket
    }

    pub fn preview_state(&self) -> Option<crate::mkmacro::RuntimeState> {
        self.preview_state
    }

    pub fn preview_diagnostic(&self) -> Option<&crate::mkmacro::ExecutionDiagnostic> {
        self.preview_diagnostic.as_ref()
    }

    pub(crate) fn checkpoint(&self) -> RecordingReviewCheckpoint {
        RecordingReviewCheckpoint {
            recovery_target: self.recovery_target,
            enabled_suggestions: self.enabled_suggestions.clone(),
            generated_plan: self.generated_plan.clone(),
            editable_steps: self.editable_steps.clone(),
            mode: self.mode,
            view: self.view,
            selection: self.selection.clone(),
            primary: self.primary,
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            statistics: self.statistics.clone(),
            reconfigure_confirmation: self.reconfigure_confirmation,
            message: self.message.clone(),
        }
    }

    pub(crate) fn restore_checkpoint(&mut self, checkpoint: RecordingReviewCheckpoint) {
        self.recovery_target = checkpoint.recovery_target;
        self.enabled_suggestions = checkpoint.enabled_suggestions;
        self.generated_plan = checkpoint.generated_plan;
        self.editable_steps = checkpoint.editable_steps;
        self.mode = checkpoint.mode;
        self.view = checkpoint.view;
        self.selection = checkpoint.selection;
        self.primary = checkpoint.primary;
        self.undo = checkpoint.undo;
        self.redo = checkpoint.redo;
        self.statistics = checkpoint.statistics;
        self.reconfigure_confirmation = checkpoint.reconfigure_confirmation;
        self.message = checkpoint.message;
    }

    pub fn effective_target(&self) -> RecordingTarget {
        self.recovery_target.unwrap_or(self.target)
    }

    pub fn recover_append_to_original_macro(&mut self) {
        self.recovery_target = Some(RecordingTarget {
            macro_id: self.target.macro_id,
            macro_generation: self.target.macro_generation,
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        });
        self.message = None;
    }

    pub fn retarget_append(&mut self, macro_id: u64, macro_generation: u64) {
        self.recovery_target = Some(RecordingTarget {
            macro_id,
            macro_generation: Some(macro_generation),
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        });
        self.message = None;
    }

    pub fn proposed_steps(&self) -> &[PlannedStep] {
        self.editable_steps
            .as_deref()
            .map(Vec::as_slice)
            .unwrap_or(&self.generated_plan.steps)
    }

    pub fn proposal_plan(&self) -> RecordingPlan {
        RecordingPlan {
            steps: self.proposed_steps().to_vec(),
        }
    }

    /// Preview selection is a contiguous timeline slice from the first to the
    /// last selected row. Disjoint selections therefore retain intervening
    /// delays/actions instead of silently changing recorded timing.
    pub fn preview_plan(
        &self,
        selected_range: bool,
    ) -> Result<RecordingPlan, RecordingReviewError> {
        if !selected_range {
            return Ok(self.proposal_plan());
        }
        let (first, last) = self.selected_bounds()?;
        Ok(RecordingPlan {
            steps: self.proposed_steps()[first..=last].to_vec(),
        })
    }

    pub fn observe_preview(&mut self, snapshot: &crate::mkmacro::RuntimeSnapshot) {
        let Some(ticket) = self.preview_ticket else {
            return;
        };
        if snapshot.origin != (crate::mkmacro::RuntimeOrigin::RecordingPreview { ticket }) {
            return;
        }
        self.preview_state = Some(snapshot.state);
        if snapshot.state == crate::mkmacro::RuntimeState::Failed {
            self.preview_diagnostic = snapshot.latest_failure.clone();
        }
    }

    pub fn toggle_suggestion(
        &mut self,
        id: RecordingSuggestionId,
        enabled: bool,
    ) -> Result<(), RecordingReviewError> {
        if !self
            .suggestions
            .iter()
            .any(|suggestion| suggestion.id == id)
        {
            return Err(RecordingReviewError::UnknownSuggestion(id));
        }
        if self.mode == RecordingReviewMode::Editable {
            return Err(RecordingReviewError::ManualEditsRequireConfirmation);
        }
        let mut candidate = self.enabled_suggestions.clone();
        if enabled {
            candidate.insert(id);
        } else {
            candidate.remove(&id);
        }
        let mut plan = apply_suggestions(&self.cleaned_plan, &self.suggestions, &candidate)
            .map_err(RecordingReviewError::Suggestion)?;
        assign_review_ids(&mut plan.steps);
        self.enabled_suggestions = candidate;
        self.generated_plan = Arc::new(plan);
        self.clear_selection();
        self.update_generated_statistics();
        Ok(())
    }

    pub fn select(&mut self, id: ReviewStepId, toggle: bool, extend: bool) {
        let Some(clicked_index) = self
            .proposed_steps()
            .iter()
            .position(|step| step.review_id == id)
        else {
            return;
        };
        if extend
            && let Some(primary) = self.primary
            && let Some(primary_index) = self
                .proposed_steps()
                .iter()
                .position(|step| step.review_id == primary)
        {
            if !toggle {
                self.selection.clear();
            }
            let (first, last) = if primary_index <= clicked_index {
                (primary_index, clicked_index)
            } else {
                (clicked_index, primary_index)
            };
            let range: Vec<_> = self.proposed_steps()[first..=last]
                .iter()
                .map(|step| step.review_id)
                .collect();
            self.selection.extend(range);
        } else if toggle {
            if !self.selection.remove(&id) {
                self.selection.insert(id);
            }
        } else {
            self.selection.clear();
            self.selection.insert(id);
        }
        self.primary = self.selection.contains(&id).then_some(id);
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.primary = None;
    }

    pub fn delete_selected(&mut self) -> Result<(), RecordingReviewError> {
        if self.selection.is_empty() {
            return Err(RecordingReviewError::NoSelection);
        }
        self.begin_edit_operation();
        let selected = self.selection.clone();
        Arc::make_mut(self.editable_steps.as_mut().unwrap())
            .retain(|step| !selected.contains(&step.review_id));
        self.clear_selection();
        self.update_generated_statistics();
        Ok(())
    }

    pub fn trim_before_selection(&mut self) -> Result<(), RecordingReviewError> {
        let first = self.selected_bounds()?.0;
        self.begin_edit_operation();
        Arc::make_mut(self.editable_steps.as_mut().unwrap()).drain(..first);
        self.clear_selection();
        self.update_generated_statistics();
        Ok(())
    }

    pub fn trim_after_selection(&mut self) -> Result<(), RecordingReviewError> {
        let last = self.selected_bounds()?.1;
        self.begin_edit_operation();
        Arc::make_mut(self.editable_steps.as_mut().unwrap()).truncate(last + 1);
        self.clear_selection();
        self.update_generated_statistics();
        Ok(())
    }

    pub fn replace_step(
        &mut self,
        id: ReviewStepId,
        edited: &crate::mkmacro::MkStep,
    ) -> Result<(), RecordingReviewError> {
        if !self
            .proposed_steps()
            .iter()
            .any(|step| step.review_id == id)
        {
            return Err(RecordingReviewError::MissingReviewStep(id));
        }
        self.begin_edit_operation();
        let step = Arc::make_mut(self.editable_steps.as_mut().unwrap())
            .iter_mut()
            .find(|step| step.review_id == id)
            .ok_or(RecordingReviewError::MissingReviewStep(id))?;
        step.action = edited.action.clone();
        step.enabled = edited.enabled;
        step.breakpoint = edited.breakpoint;
        step.repeat = edited.repeat.max(1);
        step.delay_after_ms = edited.delay_after_ms;
        step.on_error = edited.on_error.clone();
        step.metadata = edited.metadata.clone();
        self.update_generated_statistics();
        Ok(())
    }

    pub fn step_for_editor(&self, id: ReviewStepId) -> Option<crate::mkmacro::MkStep> {
        let step = self
            .proposed_steps()
            .iter()
            .find(|step| step.review_id == id)?;
        Some(crate::mkmacro::MkStep {
            id: id.0,
            enabled: step.enabled,
            breakpoint: step.breakpoint,
            repeat: step.repeat,
            delay_after_ms: step.delay_after_ms,
            on_error: step.on_error.clone(),
            metadata: step.metadata.clone(),
            action: step.action.clone(),
        })
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = Arc::make_mut(&mut self.undo).pop() else {
            return false;
        };
        let current = self.snapshot();
        Arc::make_mut(&mut self.redo).push(current);
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = Arc::make_mut(&mut self.redo).pop() else {
            return false;
        };
        let current = self.snapshot();
        Arc::make_mut(&mut self.undo).push(current);
        self.restore(snapshot);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn reconfigure(&mut self, discard_edits: bool) -> Result<(), RecordingReviewError> {
        if self.mode == RecordingReviewMode::Editable && !discard_edits {
            return Err(RecordingReviewError::ManualEditsRequireConfirmation);
        }
        self.mode = RecordingReviewMode::Generated;
        self.editable_steps = None;
        Arc::make_mut(&mut self.undo).clear();
        Arc::make_mut(&mut self.redo).clear();
        self.clear_selection();
        self.reconfigure_confirmation = false;
        self.update_generated_statistics();
        Ok(())
    }

    pub fn clear_sensitive(&mut self) {
        self.clipboard_observations.clear();
        self.click_inspections.clear();
        self.window_observations.clear();
        self.notes.clear();
        for suggestion in &mut self.suggestions {
            suggestion.replacement.clear_sensitive();
        }
        // This method is a terminal Review cleanup boundary (Apply/Cancel/close).
        // Drop all materialized proposal actions too: an enabled Freeze Paste
        // suggestion may already have copied clipboard text into either plan.
        Arc::make_mut(&mut self.generated_plan).steps.clear();
        self.editable_steps = None;
    }

    fn selected_bounds(&self) -> Result<(usize, usize), RecordingReviewError> {
        let mut selected = self
            .proposed_steps()
            .iter()
            .enumerate()
            .filter(|(_, step)| self.selection.contains(&step.review_id))
            .map(|(index, _)| index);
        let first = selected.next().ok_or(RecordingReviewError::NoSelection)?;
        Ok((first, selected.next_back().unwrap_or(first)))
    }

    fn begin_edit_operation(&mut self) {
        if self.mode == RecordingReviewMode::Generated {
            self.editable_steps = Some(Arc::new(self.generated_plan.steps.clone()));
            self.mode = RecordingReviewMode::Editable;
        }
        let snapshot = self.snapshot();
        Arc::make_mut(&mut self.undo).push(snapshot);
        Arc::make_mut(&mut self.redo).clear();
    }

    fn snapshot(&self) -> ReviewEditSnapshot {
        ReviewEditSnapshot {
            steps: self.proposed_steps().to_vec(),
            selection: self.selection.clone(),
            primary: self.primary,
        }
    }

    fn restore(&mut self, snapshot: ReviewEditSnapshot) {
        self.mode = RecordingReviewMode::Editable;
        self.editable_steps = Some(Arc::new(snapshot.steps));
        self.selection = snapshot.selection;
        self.primary = snapshot.primary;
        self.update_generated_statistics();
    }

    fn update_generated_statistics(&mut self) {
        self.statistics.generated_action_count = self.proposed_steps().len();
        let base = self.statistics.literal_action_count;
        self.statistics.reduction_count =
            base.saturating_sub(self.statistics.generated_action_count);
        self.statistics.reduction_percent = if base == 0 {
            0.0
        } else {
            self.statistics.reduction_count as f32 * 100.0 / base as f32
        };
    }
}

fn statistics(
    duration: Duration,
    raw_event_count: u64,
    literal_action_count: usize,
    cleaned_action_count: usize,
    generated_action_count: usize,
) -> RecordingReviewStatistics {
    let reduction_count = literal_action_count.saturating_sub(generated_action_count);
    RecordingReviewStatistics {
        duration,
        raw_event_count,
        literal_action_count,
        cleaned_action_count,
        generated_action_count,
        reduction_count,
        reduction_percent: if literal_action_count == 0 {
            0.0
        } else {
            reduction_count as f32 * 100.0 / literal_action_count as f32
        },
    }
}

fn assign_review_ids(steps: &mut [PlannedStep]) {
    for (index, step) in steps.iter_mut().enumerate() {
        step.review_id = ReviewStepId(index as u64 + 1);
    }
}

/// Process-local identities for macro and step instances in a mutable draft.
///
/// Stable macro and step IDs can be removed and reused during one authoring
/// session. Generations distinguish the new instances from a captured
/// recording target. They are intentionally not part of persisted documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepInstanceGenerations {
    current_macros: HashMap<u64, u64>,
    current: HashMap<(u64, u64), u64>,
    next_macro: u64,
    next: u64,
}

impl Default for StepInstanceGenerations {
    fn default() -> Self {
        Self {
            current_macros: HashMap::new(),
            current: HashMap::new(),
            next_macro: 1,
            next: 1,
        }
    }
}

impl StepInstanceGenerations {
    pub fn for_document(document: &MkMacroDocument) -> Self {
        let mut generations = Self::default();
        generations.reconcile(document);
        generations
    }

    pub fn generation(&self, macro_id: u64, step_id: u64) -> Option<u64> {
        self.current.get(&(macro_id, step_id)).copied()
    }

    pub fn macro_generation(&self, macro_id: u64) -> Option<u64> {
        self.current_macros.get(&macro_id).copied()
    }

    /// Retain identities for surviving macros and rows, and assign a fresh
    /// generation to every instance added since the last observed revision.
    pub fn reconcile(&mut self, document: &MkMacroDocument) {
        let mut macro_occurrences = HashMap::new();
        for macro_item in &document.macros {
            *macro_occurrences.entry(macro_item.id).or_insert(0usize) += 1;
        }
        let current_macro_ids = macro_occurrences
            .into_iter()
            .filter_map(|(macro_id, count)| (count == 1).then_some(macro_id))
            .collect::<HashSet<_>>();
        self.current_macros
            .retain(|macro_id, _| current_macro_ids.contains(macro_id));
        for macro_item in &document.macros {
            if current_macro_ids.contains(&macro_item.id)
                && !self.current_macros.contains_key(&macro_item.id)
            {
                let generation = self.next_macro;
                self.next_macro = self.next_macro.wrapping_add(1).max(1);
                self.current_macros.insert(macro_item.id, generation);
            }
        }

        let current_steps = document
            .macros
            .iter()
            .filter(|macro_item| current_macro_ids.contains(&macro_item.id))
            .flat_map(|macro_item| {
                macro_item
                    .steps
                    .iter()
                    .map(move |step| (macro_item.id, step.id))
            })
            .collect::<HashSet<_>>();
        self.current
            .retain(|identity, _| current_steps.contains(identity));

        for macro_item in &document.macros {
            if !current_macro_ids.contains(&macro_item.id) {
                continue;
            }
            for step in &macro_item.steps {
                let identity = (macro_item.id, step.id);
                if !self.current.contains_key(&identity) {
                    let generation = self.next;
                    self.next = self.next.wrapping_add(1).max(1);
                    self.current.insert(identity, generation);
                }
            }
        }
    }
}

/// Errors returned by checked Recording Review insertion and its exact undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingInsertError {
    MissingTargetMacro,
    AmbiguousTargetMacro,
    MissingOrReusedAnchor,
    AmbiguousAnchor,
    Mutation(super::editor_mutation::MutationError),
    NothingToUndo,
    NothingToRedo,
    UndoTargetMissing,
    UndoTargetAmbiguous,
    RedoTargetMissing,
    RedoTargetAmbiguous,
    UndoConflict,
    RedoConflict,
}

impl std::fmt::Display for RecordingInsertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingTargetMacro => f.write_str(
                "The original recording target macro no longer exists. Choose a target macro or cancel.",
            ),
            Self::AmbiguousTargetMacro => {
                f.write_str("The recording target macro ID is ambiguous.")
            }
            Self::MissingOrReusedAnchor => f.write_str(
                "The original insertion step no longer exists. Choose Append to end or cancel.",
            ),
            Self::AmbiguousAnchor => f.write_str(
                "The original insertion step is ambiguous. Choose Append to end or cancel.",
            ),
            Self::Mutation(error) => std::fmt::Display::fmt(error, f),
            Self::NothingToUndo => f.write_str("No recording insertion is available to undo"),
            Self::NothingToRedo => f.write_str("No recording insertion is available to redo"),
            Self::UndoTargetMissing => f.write_str("The recording target macro no longer exists"),
            Self::UndoTargetAmbiguous => {
                f.write_str("The recording target macro ID is ambiguous; undo was refused")
            }
            Self::RedoTargetMissing => f.write_str("The recording target macro no longer exists"),
            Self::RedoTargetAmbiguous => {
                f.write_str("The recording target macro ID is ambiguous; redo was refused")
            }
            Self::UndoConflict => f.write_str(
                "The inserted recording changed and cannot be undone as one transaction",
            ),
            Self::RedoConflict => f.write_str(
                "The macro changed after undo; the recording transaction cannot be redone safely",
            ),
        }
    }
}

impl std::error::Error for RecordingInsertError {}

/// Exact per-macro before/after history for an explicitly applied review.
///
/// This core only edits the supplied draft. Persistence and frontend dirty,
/// selection, preview and queue state remain with the caller.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordingInsertHistory {
    undo: Vec<RecordingInsertTransaction>,
    redo: Vec<RecordingInsertTransaction>,
}

#[derive(Debug, Clone, PartialEq)]
struct RecordingInsertTransaction {
    macro_id: u64,
    macro_generation: u64,
    before: Vec<MkStep>,
    after: Vec<MkStep>,
}

impl RecordingInsertHistory {
    pub fn apply(
        &mut self,
        document: &mut MkMacroDocument,
        target: RecordingTarget,
        plan: &RecordingPlan,
        generations: &StepInstanceGenerations,
    ) -> Result<Vec<u64>, RecordingInsertError> {
        let Some(macro_generation) = target.macro_generation else {
            return Err(RecordingInsertError::MissingTargetMacro);
        };
        let macro_index = validate_recording_target(document, target, generations)?;
        let fragment = super::materialize_plan(plan, 0);
        let before = document.macros[macro_index].steps.clone();
        let anchor = target.insertion_anchor_step_id.map_or(
            super::editor_mutation::InsertionAnchor::End,
            super::editor_mutation::InsertionAnchor::After,
        );
        let inserted = super::editor_mutation::insert_fragment(
            &mut document.macros[macro_index].steps,
            &fragment,
            anchor,
        )
        .map_err(RecordingInsertError::Mutation)?;
        let ids = inserted.inserted_ids;
        let after = document.macros[macro_index].steps.clone();

        self.undo.push(RecordingInsertTransaction {
            macro_id: target.macro_id,
            macro_generation,
            before,
            after,
        });
        self.redo.clear();
        Ok(ids)
    }

    pub fn can_undo(
        &self,
        document: &MkMacroDocument,
        generations: &StepInstanceGenerations,
    ) -> bool {
        self.undo.last().is_some_and(|transaction| {
            macro_with_lifetime_and_steps(
                document,
                generations,
                transaction.macro_id,
                transaction.macro_generation,
                &transaction.after,
            )
        })
    }

    pub fn can_redo(
        &self,
        document: &MkMacroDocument,
        generations: &StepInstanceGenerations,
    ) -> bool {
        self.redo.last().is_some_and(|transaction| {
            macro_with_lifetime_and_steps(
                document,
                generations,
                transaction.macro_id,
                transaction.macro_generation,
                &transaction.before,
            )
        })
    }

    pub fn undo(
        &mut self,
        document: &mut MkMacroDocument,
        generations: &StepInstanceGenerations,
    ) -> Result<(), RecordingInsertError> {
        let transaction = self
            .undo
            .last()
            .ok_or(RecordingInsertError::NothingToUndo)?;
        let macro_index =
            unique_macro_index(document, transaction.macro_id).map_err(|error| match error {
                RecordingInsertError::MissingTargetMacro => RecordingInsertError::UndoTargetMissing,
                _ => RecordingInsertError::UndoTargetAmbiguous,
            })?;
        if generations.macro_generation(transaction.macro_id) != Some(transaction.macro_generation)
        {
            return Err(RecordingInsertError::UndoTargetMissing);
        }
        if document.macros[macro_index].steps != transaction.after {
            return Err(RecordingInsertError::UndoConflict);
        }

        let Some(transaction) = self.undo.pop() else {
            return Err(RecordingInsertError::NothingToUndo);
        };
        document.macros[macro_index].steps = transaction.before.clone();
        self.redo.push(transaction);
        Ok(())
    }

    pub fn redo(
        &mut self,
        document: &mut MkMacroDocument,
        generations: &StepInstanceGenerations,
    ) -> Result<(), RecordingInsertError> {
        let transaction = self
            .redo
            .last()
            .ok_or(RecordingInsertError::NothingToRedo)?;
        let macro_index =
            unique_macro_index(document, transaction.macro_id).map_err(|error| match error {
                RecordingInsertError::MissingTargetMacro => RecordingInsertError::RedoTargetMissing,
                _ => RecordingInsertError::RedoTargetAmbiguous,
            })?;
        if generations.macro_generation(transaction.macro_id) != Some(transaction.macro_generation)
        {
            return Err(RecordingInsertError::RedoTargetMissing);
        }
        if document.macros[macro_index].steps != transaction.before {
            return Err(RecordingInsertError::RedoConflict);
        }

        let Some(transaction) = self.redo.pop() else {
            return Err(RecordingInsertError::NothingToRedo);
        };
        document.macros[macro_index].steps = transaction.after.clone();
        self.undo.push(transaction);
        Ok(())
    }
}

pub fn validate_recording_target(
    document: &MkMacroDocument,
    target: RecordingTarget,
    generations: &StepInstanceGenerations,
) -> Result<usize, RecordingInsertError> {
    let macro_index = validate_recording_macro_instance(document, target, generations)?;
    if let Some(anchor_id) = target.insertion_anchor_step_id {
        let mut anchors = document.macros[macro_index]
            .steps
            .iter()
            .filter(|step| step.id == anchor_id);
        let Some(anchor) = anchors.next() else {
            return Err(RecordingInsertError::MissingOrReusedAnchor);
        };
        if anchors.next().is_some() {
            return Err(RecordingInsertError::AmbiguousAnchor);
        }
        if target
            .insertion_anchor_generation
            .is_some_and(|generation| {
                generations.generation(target.macro_id, anchor.id) != Some(generation)
            })
        {
            return Err(RecordingInsertError::MissingOrReusedAnchor);
        }
    }
    Ok(macro_index)
}

/// Build an isolated document for trial playback of the current review plan.
///
/// The target macro instance must still be the exact live instance captured by
/// the recording. Its insertion anchor is intentionally irrelevant to preview
/// playback: the proposal replaces steps only in the cloned target macro.
/// Dependencies and all other document data remain available to the runtime,
/// while the caller's draft is never mutated.
pub fn recording_review_preview_document(
    document: &MkMacroDocument,
    target: RecordingTarget,
    plan: &RecordingPlan,
    generations: &StepInstanceGenerations,
) -> Result<MkMacroDocument, RecordingInsertError> {
    let macro_index = validate_recording_macro_instance(document, target, generations)?;
    let mut preview_document = document.clone();
    let preview = &mut preview_document.macros[macro_index];
    preview.name = format!("{} — Recording Preview", preview.name);
    preview.enabled = true;
    preview.hotkey = None;
    // A recording proposal is an argument/output-free fragment. Keep the
    // target ID, playback settings and document dependency closure, while
    // preventing unrelated required parameters/Return contracts from
    // blocking it. The authored draft remains untouched.
    preview.signature = Default::default();
    preview.steps = super::materialize_plan(plan, 0);
    Ok(preview_document)
}

fn validate_recording_macro_instance(
    document: &MkMacroDocument,
    target: RecordingTarget,
    generations: &StepInstanceGenerations,
) -> Result<usize, RecordingInsertError> {
    let macro_index = unique_macro_index(document, target.macro_id)?;
    if target.macro_generation.is_none()
        || generations.macro_generation(target.macro_id) != target.macro_generation
    {
        return Err(RecordingInsertError::MissingTargetMacro);
    }
    Ok(macro_index)
}

fn unique_macro_index(
    document: &MkMacroDocument,
    macro_id: u64,
) -> Result<usize, RecordingInsertError> {
    let mut matching = document
        .macros
        .iter()
        .enumerate()
        .filter(|(_, macro_item)| macro_item.id == macro_id)
        .map(|(index, _)| index);
    let Some(index) = matching.next() else {
        return Err(RecordingInsertError::MissingTargetMacro);
    };
    if matching.next().is_some() {
        return Err(RecordingInsertError::AmbiguousTargetMacro);
    }
    Ok(index)
}

fn macro_with_lifetime_and_steps(
    document: &MkMacroDocument,
    generations: &StepInstanceGenerations,
    macro_id: u64,
    macro_generation: u64,
    steps: &[MkStep],
) -> bool {
    unique_macro_index(document, macro_id)
        .ok()
        .is_some_and(|index| {
            generations.macro_generation(macro_id) == Some(macro_generation)
                && document.macros[index].steps.as_slice() == steps
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delay_step(id: u64, fixed_ms: u64) -> MkStep {
        MkStep {
            id,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: super::super::MkAction::Delay(super::super::MkDelayPayload {
                fixed_ms,
                ..Default::default()
            }),
        }
    }

    fn macro_item(id: u64, steps: Vec<MkStep>) -> super::super::MkMacro {
        super::super::MkMacro {
            id,
            name: format!("Macro {id}"),
            description: String::new(),
            enabled: true,
            hotkey: None,
            hotkey_scope: Default::default(),
            folder_id: None,
            playback: Default::default(),
            signature: Default::default(),
            steps,
        }
    }

    fn delay_plan(fixed_ms: u64) -> RecordingPlan {
        RecordingPlan {
            steps: vec![PlannedStep {
                review_id: ReviewStepId(1),
                source: RecordingSourceSpan { first: 0, last: 0 },
                association_source: 0,
                provenance: super::super::RecordingProvenance::Literal,
                action: super::super::MkAction::Delay(super::super::MkDelayPayload {
                    fixed_ms,
                    ..Default::default()
                }),
                enabled: true,
                breakpoint: false,
                delay_after_ms: 0,
                repeat: 1,
                on_error: Default::default(),
                metadata: Default::default(),
            }],
        }
    }

    fn empty_recording() -> RecordingResult {
        RecordingResult {
            target: RecordingTarget {
                macro_id: 7,
                macro_generation: Some(7),
                insertion_anchor_step_id: None,
                insertion_anchor_generation: None,
            },
            literal_steps: Vec::new(),
            plan: RecordingPlan { steps: Vec::new() },
            suggestions: Vec::new(),
            clipboard_observations: Vec::new(),
            click_inspections: Vec::new(),
            window_observations: Vec::new(),
            notes: Vec::new(),
            dropped_event_count: 0,
            capture_duration: Duration::ZERO,
            raw_event_count: 0,
        }
    }

    #[test]
    fn rejected_checkpoint_restores_state_while_sharing_the_generated_plan() {
        let mut review = RecordingReviewSession::new(empty_recording());
        let generated = review.generated_plan.clone();
        let checkpoint = review.checkpoint();
        assert!(Arc::ptr_eq(&generated, &checkpoint.generated_plan));

        review.view = RecordingReviewView::Literal;
        review.restore_checkpoint(checkpoint);

        assert_eq!(review.view, RecordingReviewView::Actions);
        assert!(Arc::ptr_eq(&generated, &review.generated_plan));
    }

    #[test]
    fn review_epoch_is_nonzero_and_assigned_once() {
        let mut review = RecordingReviewSession::new(empty_recording());
        assert_eq!(review.epoch(), 0);
        assert!(!review.assign_epoch(0));
        assert!(review.assign_epoch(7));
        assert_eq!(review.epoch(), 7);
        assert!(!review.assign_epoch(8));
        assert_eq!(review.epoch(), 7);
    }

    #[test]
    fn step_instance_generations_preserve_survivors_and_reassign_removed_ids() {
        let mut document = MkMacroDocument {
            macros: vec![macro_item(
                7,
                vec![
                    delay_step(10, 100),
                    delay_step(11, 200),
                    delay_step(12, 300),
                ],
            )],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let macro_generation = generations.macro_generation(7).unwrap();
        let first = generations.generation(7, 10).unwrap();
        let removed = generations.generation(7, 11).unwrap();
        let last = generations.generation(7, 12).unwrap();

        document.macros[0].steps.retain(|step| step.id != 11);
        document.macros[0].steps.push(delay_step(13, 400));
        generations.reconcile(&document);

        assert_eq!(generations.generation(7, 10), Some(first));
        assert_eq!(generations.generation(7, 12), Some(last));
        assert_eq!(generations.generation(7, 11), None);
        let added = generations.generation(7, 13).unwrap();
        assert_ne!(added, removed);

        document.macros[0].steps.push(delay_step(11, 500));
        generations.reconcile(&document);
        assert_ne!(generations.generation(7, 11), Some(removed));
        assert_eq!(generations.generation(7, 10), Some(first));
        assert_eq!(generations.generation(7, 12), Some(last));
        assert_eq!(generations.macro_generation(7), Some(macro_generation));
    }

    #[test]
    fn macro_instance_generation_rejects_a_deleted_and_recreated_target() {
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, Vec::new()), macro_item(8, Vec::new())],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let captured_generation = generations.macro_generation(7).unwrap();
        let target = RecordingTarget {
            macro_id: 7,
            macro_generation: Some(captured_generation),
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        };
        let mut history = RecordingInsertHistory::default();
        let untargeted = RecordingTarget {
            macro_generation: None,
            ..target
        };
        assert_eq!(
            history.apply(&mut document, untargeted, &delay_plan(300), &generations),
            Err(RecordingInsertError::MissingTargetMacro)
        );

        document.macros.retain(|macro_item| macro_item.id != 7);
        generations.reconcile(&document);
        assert_eq!(generations.macro_generation(7), None);

        document.macros.push(macro_item(7, Vec::new()));
        generations.reconcile(&document);
        let replacement_generation = generations.macro_generation(7).unwrap();
        assert_ne!(replacement_generation, captured_generation);

        let before = document.clone();
        assert_eq!(
            history.apply(&mut document, target, &delay_plan(400), &generations),
            Err(RecordingInsertError::MissingTargetMacro)
        );
        assert_eq!(document, before);
        assert!(!history.can_undo(&document, &generations));

        let retargeted = RecordingTarget {
            macro_generation: Some(replacement_generation),
            ..target
        };
        assert!(
            history
                .apply(&mut document, retargeted, &delay_plan(400), &generations)
                .is_ok()
        );
    }

    #[test]
    fn recording_review_preview_clones_only_the_live_macro_for_trial_playback() {
        let signature = super::super::MkMacroSignature {
            parameters: vec![super::super::MkMacroParameter {
                id: super::super::MkSignatureId(1),
                name: "required".into(),
                value_type: super::super::MkValueType::String,
                input_kind: super::super::MkParameterInputKind::Text,
                description: String::new(),
                default_value: None,
            }],
            outputs: vec![super::super::MkMacroOutput {
                id: super::super::MkSignatureId(2),
                name: "result".into(),
                value_type: super::super::MkValueType::String,
                description: String::new(),
            }],
        };
        let mut root = macro_item(7, vec![delay_step(90, 100)]);
        root.name = "Root".into();
        root.enabled = false;
        root.hotkey = Some(super::super::MkHotkey {
            key: super::super::MkKey::Function(8),
            modifiers: Vec::new(),
        });
        root.playback.speed_percent = 125;
        root.signature = signature;
        let callee = macro_item(8, vec![delay_step(91, 200)]);
        let document = MkMacroDocument {
            macros: vec![root, callee],
            folders: vec![super::super::MkMacroFolder {
                id: 3,
                name: "Folder".into(),
            }],
            ..Default::default()
        };
        let before = document.clone();
        let generations = StepInstanceGenerations::for_document(&document);
        let plan = delay_plan(500);
        let target = RecordingTarget {
            macro_id: 7,
            macro_generation: generations.macro_generation(7),
            // A stale/missing insertion point must not prevent trial playback.
            insertion_anchor_step_id: Some(999),
            insertion_anchor_generation: Some(1000),
        };

        let preview = recording_review_preview_document(&document, target, &plan, &generations)
            .expect("the exact live macro should be previewable without its insertion anchor");

        let mut expected = before.clone();
        let preview_root = &mut expected.macros[0];
        preview_root.name = "Root — Recording Preview".into();
        preview_root.enabled = true;
        preview_root.hotkey = None;
        preview_root.signature = Default::default();
        preview_root.steps = crate::mkmacro::materialize_plan(&plan, 0);
        assert_eq!(preview, expected);
        assert_eq!(document, before, "trial playback must not mutate the draft");
        assert_eq!(preview.macros[0].playback.speed_percent, 125);
        assert_eq!(preview.macros[1], before.macros[1]);
        assert_eq!(preview.folders, before.folders);
    }

    #[test]
    fn recording_review_preview_rejects_a_reused_macro_id() {
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, Vec::new())],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let target = RecordingTarget {
            macro_id: 7,
            macro_generation: generations.macro_generation(7),
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        };
        document.macros.clear();
        generations.reconcile(&document);
        document.macros.push(macro_item(7, Vec::new()));
        generations.reconcile(&document);

        assert_eq!(
            recording_review_preview_document(
                &document,
                target,
                &RecordingPlan { steps: Vec::new() },
                &generations,
            ),
            Err(RecordingInsertError::MissingTargetMacro)
        );
    }

    #[test]
    fn ambiguous_macro_ids_retire_their_tracked_instances() {
        let original_macro = macro_item(7, vec![delay_step(10, 100)]);
        let mut document = MkMacroDocument {
            macros: vec![original_macro.clone()],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let original_macro_generation = generations.macro_generation(7).unwrap();
        let original_step_generation = generations.generation(7, 10).unwrap();

        document.macros.push(original_macro);
        generations.reconcile(&document);
        assert_eq!(generations.macro_generation(7), None);
        assert_eq!(generations.generation(7, 10), None);

        document.macros.pop();
        generations.reconcile(&document);
        assert_ne!(
            generations.macro_generation(7),
            Some(original_macro_generation)
        );
        assert_ne!(
            generations.generation(7, 10),
            Some(original_step_generation)
        );
    }

    #[test]
    fn recording_review_recovery_preserves_or_replaces_macro_generation_explicitly() {
        let mut recording = empty_recording();
        recording.target.macro_generation = Some(11);
        let mut review = RecordingReviewSession::new(recording);

        review.recover_append_to_original_macro();
        assert_eq!(review.effective_target().macro_id, 7);
        assert_eq!(review.effective_target().macro_generation, Some(11));
        assert_eq!(review.effective_target().insertion_anchor_step_id, None);

        review.retarget_append(19, 23);
        assert_eq!(review.effective_target().macro_id, 19);
        assert_eq!(review.effective_target().macro_generation, Some(23));
        assert_eq!(review.effective_target().insertion_anchor_step_id, None);
    }

    #[test]
    fn recording_history_cannot_reach_a_recreated_macro_instance() {
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, Vec::new())],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let target = RecordingTarget {
            macro_id: 7,
            macro_generation: generations.macro_generation(7),
            insertion_anchor_step_id: None,
            insertion_anchor_generation: None,
        };

        let mut redo_history = RecordingInsertHistory::default();
        redo_history
            .apply(&mut document, target, &delay_plan(400), &generations)
            .unwrap();
        redo_history.undo(&mut document, &generations).unwrap();
        assert!(redo_history.can_redo(&document, &generations));

        document.macros.clear();
        generations.reconcile(&document);
        document.macros.push(macro_item(7, Vec::new()));
        generations.reconcile(&document);
        let before_redo = document.clone();
        assert!(!redo_history.can_redo(&document, &generations));
        assert_eq!(
            redo_history.redo(&mut document, &generations),
            Err(RecordingInsertError::RedoTargetMissing)
        );
        assert_eq!(document, before_redo);

        let target = RecordingTarget {
            macro_generation: generations.macro_generation(7),
            ..target
        };
        let mut undo_history = RecordingInsertHistory::default();
        undo_history
            .apply(&mut document, target, &delay_plan(600), &generations)
            .unwrap();
        assert!(undo_history.can_undo(&document, &generations));
        let replaced_steps = document.macros[0].steps.clone();
        document.macros.clear();
        generations.reconcile(&document);
        document.macros.push(macro_item(7, replaced_steps));
        generations.reconcile(&document);
        let before_undo = document.clone();
        assert!(!undo_history.can_undo(&document, &generations));
        assert_eq!(
            undo_history.undo(&mut document, &generations),
            Err(RecordingInsertError::UndoTargetMissing)
        );
        assert_eq!(document, before_undo);
    }

    #[test]
    fn recording_insert_checks_reused_and_ambiguous_anchors_before_mutation() {
        let original = delay_step(10, 100);
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, vec![original.clone()])],
            ..Default::default()
        };
        let mut generations = StepInstanceGenerations::for_document(&document);
        let captured_generation = generations.generation(7, 10).unwrap();
        document.macros[0].steps.clear();
        generations.reconcile(&document);
        document.macros[0].steps.push(delay_step(10, 100));
        generations.reconcile(&document);

        let stale_target = RecordingTarget {
            macro_id: 7,
            macro_generation: generations.macro_generation(7),
            insertion_anchor_step_id: Some(10),
            insertion_anchor_generation: Some(captured_generation),
        };
        let before = document.clone();
        let mut history = RecordingInsertHistory::default();
        assert_eq!(
            history.apply(&mut document, stale_target, &delay_plan(400), &generations),
            Err(RecordingInsertError::MissingOrReusedAnchor)
        );
        assert_eq!(document, before);
        assert!(!history.can_undo(&document, &generations));

        document.macros[0].steps.push(original);
        let duplicate_target = RecordingTarget {
            insertion_anchor_generation: Some(generations.generation(7, 10).unwrap()),
            ..stale_target
        };
        assert_eq!(
            history.apply(
                &mut document,
                duplicate_target,
                &delay_plan(400),
                &generations
            ),
            Err(RecordingInsertError::AmbiguousAnchor)
        );
    }

    #[test]
    fn recording_insert_history_undoes_and_redoes_one_exact_macro_transaction() {
        let before = vec![delay_step(1, 100), delay_step(2, 200)];
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, before.clone()), macro_item(8, vec![])],
            ..Default::default()
        };
        let generations = StepInstanceGenerations::for_document(&document);
        let mut history = RecordingInsertHistory::default();
        let target = RecordingTarget {
            macro_id: 7,
            macro_generation: generations.macro_generation(7),
            insertion_anchor_step_id: Some(1),
            insertion_anchor_generation: generations.generation(7, 1),
        };
        let inserted = history
            .apply(&mut document, target, &delay_plan(400), &generations)
            .unwrap();

        assert_eq!(inserted.len(), 1);
        assert_eq!(
            document.macros[0]
                .steps
                .iter()
                .map(|step| step.id)
                .collect::<Vec<_>>(),
            vec![1, inserted[0], 2]
        );
        assert!(history.can_undo(&document, &generations));

        document.macros[1].steps.push(delay_step(3, 300));
        assert!(history.can_undo(&document, &generations));
        history.undo(&mut document, &generations).unwrap();
        assert_eq!(document.macros[0].steps, before);
        assert!(history.can_redo(&document, &generations));

        history.redo(&mut document, &generations).unwrap();
        assert_eq!(document.macros[0].steps[1].id, inserted[0]);
        assert_eq!(document.macros[0].steps[0], before[0]);
        assert_eq!(document.macros[0].steps[2], before[1]);
        assert!(history.can_undo(&document, &generations));

        document.macros[0].steps[0].delay_after_ms = 25;
        let changed = document.macros[0].steps.clone();
        assert!(!history.can_undo(&document, &generations));
        assert_eq!(
            history.undo(&mut document, &generations),
            Err(RecordingInsertError::UndoConflict)
        );
        assert_eq!(document.macros[0].steps, changed);
        document.macros[0].steps[0].delay_after_ms = 0;
        assert!(history.can_undo(&document, &generations));
    }

    #[test]
    fn recording_insert_edits_only_the_draft_and_does_not_save() {
        let directory = tempfile::tempdir().unwrap();
        let store = super::super::MkMacroStore::empty_for_test(directory.path());
        let persisted = store.snapshot();
        let mut document = MkMacroDocument {
            macros: vec![macro_item(7, vec![delay_step(1, 100)])],
            ..Default::default()
        };
        let generations = StepInstanceGenerations::for_document(&document);
        let mut history = RecordingInsertHistory::default();

        history
            .apply(
                &mut document,
                RecordingTarget {
                    macro_id: 7,
                    macro_generation: generations.macro_generation(7),
                    insertion_anchor_step_id: None,
                    insertion_anchor_generation: None,
                },
                &delay_plan(400),
                &generations,
            )
            .unwrap();

        assert_eq!(document.macros[0].steps.len(), 2);
        assert_eq!(store.snapshot(), persisted);
        assert!(!directory.path().join(super::super::MKMACROS_FILE).exists());
    }
}
