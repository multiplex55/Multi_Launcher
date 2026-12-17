//! Checked, source-backed operations for Calculation Pad editable inputs.
//!
//! This is the shared boundary used by frontends to choose literal inputs,
//! configure them, and prepare transient drafts without persisting editor
//! state. Every action is tied to the source/evaluation basis and the exact
//! persisted selection observed by [`project`].

use super::{
    CalculationPadSession, EvaluationBasis, InputConfig, InputControl, InputKind, LineId,
    PadInputReference,
};

const MAX_SELECTED_INPUTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditableInputError {
    NoDocument,
    PendingTransition,
    StaleSource,
    StaleSelection,
    Unavailable,
    TooManySelections,
    InvalidSettings(String),
    InvalidValue(String),
    SliderUnavailable,
}

impl std::fmt::Display for EditableInputError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDocument => formatter.write_str("No document is open."),
            Self::PendingTransition => {
                formatter.write_str("Resolve the pending document transition first.")
            }
            Self::StaleSource => formatter.write_str("Source changed; reset this draft."),
            Self::StaleSelection => {
                formatter.write_str("Input selection changed; refresh editable inputs.")
            }
            Self::Unavailable => {
                formatter.write_str("This selected input is unavailable or changed.")
            }
            Self::TooManySelections => {
                formatter.write_str("At most 64 editable inputs can be selected.")
            }
            Self::InvalidSettings(message) | Self::InvalidValue(message) => {
                formatter.write_str(message)
            }
            Self::SliderUnavailable => {
                formatter.write_str("Slider unavailable for this range or value; use the field.")
            }
        }
    }
}

impl std::error::Error for EditableInputError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditableInputControl {
    Field,
    Stepper,
    Slider,
}

impl From<InputControl> for EditableInputControl {
    fn from(control: InputControl) -> Self {
        match control {
            InputControl::Field => Self::Field,
            InputControl::Stepper => Self::Stepper,
            InputControl::Slider => Self::Slider,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditableInputSettings {
    pub label: String,
    pub description: String,
    pub suffix: String,
    pub minimum: Option<String>,
    pub maximum: Option<String>,
    pub step: Option<String>,
    pub control: EditableInputControl,
}

impl Default for EditableInputControl {
    fn default() -> Self {
        Self::Field
    }
}

impl From<&InputConfig> for EditableInputSettings {
    fn from(config: &InputConfig) -> Self {
        Self {
            label: config.label.clone(),
            description: config.description.clone(),
            suffix: config.suffix.clone(),
            minimum: config.minimum.clone(),
            maximum: config.maximum.clone(),
            step: config.step.clone(),
            control: config.control.into(),
        }
    }
}

impl From<EditableInputSettings> for InputConfig {
    fn from(settings: EditableInputSettings) -> Self {
        let control = match settings.control {
            EditableInputControl::Field => InputControl::Field,
            EditableInputControl::Stepper => InputControl::Stepper,
            EditableInputControl::Slider => InputControl::Slider,
        };
        Self {
            label: settings.label,
            description: settings.description,
            suffix: settings.suffix,
            minimum: settings.minimum,
            maximum: settings.maximum,
            step: settings.step,
            control,
            // The session derives a type anchor from the current literal when
            // checked settings are saved. Serialized anchors stay internal.
            anchor: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableInputsProjection {
    pub basis: EvaluationBasis,
    pub choices: Vec<EditableInputChoice>,
    pub rows: Vec<EditableInputRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableInputChoice {
    pub id: LineId,
    pub name: String,
    /// Zero-based physical source line.
    pub line: usize,
    pub selected: bool,
    pub receipt: EditableInputReceipt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableInputRow {
    pub id: LineId,
    pub name: String,
    /// Zero-based line for the matching literal; absent if its name no longer resolves.
    pub line: Option<usize>,
    pub settings: EditableInputSettings,
    pub literal: Option<EditableInputLiteral>,
    pub receipt: EditableInputReceipt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableInputLiteral {
    pub value: String,
    pub origin: EvaluationBasis,
    pub original_line: String,
    pub diagnostic: Option<String>,
}

/// Opaque receipt for one exact chooser or persisted-row state.
///
/// Callers may retain and compare receipts, but cannot manufacture a valid
/// receipt or alter its source identity and configuration baseline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableInputReceipt {
    basis: EvaluationBasis,
    id: LineId,
    name: String,
    target: ReceiptTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReceiptTarget {
    Choice {
        line: usize,
        original_line: String,
        current_selection: Option<PadInputReference>,
    },
    Selected {
        current_selection: PadInputReference,
        original_line: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepDirection {
    Decrease,
    Increase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditableInputSliderProjection {
    Grid {
        fraction: f64,
        index: u32,
        count: u32,
        step: String,
    },
    Continuous {
        minimum: f64,
        maximum: f64,
        value: f64,
        step: Option<f64>,
    },
}

/// Project canonical input choices and saved selections for one exact basis.
/// Draft strings and native slider state are intentionally not included.
pub fn project(
    session: &CalculationPadSession,
) -> Result<EditableInputsProjection, EditableInputError> {
    let basis = session
        .evaluation_basis()
        .ok_or(EditableInputError::NoDocument)?;
    let line_ids = session.line_ids().ok_or(EditableInputError::NoDocument)?;
    let view = session
        .view_metadata()
        .ok_or(EditableInputError::NoDocument)?;
    let inputs = session
        .editable_input_literals()
        .ok_or(EditableInputError::NoDocument)?;

    let choices = inputs
        .iter()
        .filter_map(|input| {
            let id = *line_ids.get(input.line)?;
            let current_selection = view
                .inputs
                .iter()
                .find(|selected| selected.id == id)
                .cloned();
            Some(EditableInputChoice {
                id,
                name: input.name.clone(),
                line: input.line,
                selected: current_selection
                    .as_ref()
                    .is_some_and(|selected| !selected.unavailable && selected.name == input.name),
                receipt: EditableInputReceipt {
                    basis,
                    id,
                    name: input.name.clone(),
                    target: ReceiptTarget::Choice {
                        line: input.line,
                        original_line: input.source_line.clone(),
                        current_selection,
                    },
                },
            })
        })
        .collect();

    let rows = view
        .inputs
        .iter()
        .map(|selected| {
            let id_line = line_ids.iter().position(|id| *id == selected.id);
            let descriptor = id_line.and_then(|line| {
                inputs
                    .iter()
                    .find(|input| input.line == line && input.name == selected.name)
            });
            let literal = if selected.unavailable {
                None
            } else {
                descriptor.map(|input| {
                    let diagnostic =
                        match super::input::project(input.clone(), selected.config.clone()) {
                            Ok(projection) => projection.current_error,
                            Err(error) => Some(error),
                        };
                    EditableInputLiteral {
                        value: input.value.clone(),
                        origin: basis,
                        original_line: input.source_line.clone(),
                        diagnostic,
                    }
                })
            };
            EditableInputRow {
                id: selected.id,
                name: selected.name.clone(),
                line: descriptor.map(|input| input.line),
                settings: (&selected.config).into(),
                literal,
                receipt: EditableInputReceipt {
                    basis,
                    id: selected.id,
                    name: selected.name.clone(),
                    target: ReceiptTarget::Selected {
                        current_selection: selected.clone(),
                        original_line: descriptor.map(|input| input.source_line.clone()),
                    },
                },
            }
        })
        .collect();

    Ok(EditableInputsProjection {
        basis,
        choices,
        rows,
    })
}

/// Check and persist a chooser change. Selecting an unavailable or replaced
/// identity uses stock behavior: remove the old row and append a fresh default.
pub fn select(
    session: &mut CalculationPadSession,
    receipt: &EditableInputReceipt,
    checked: bool,
) -> Result<(), EditableInputError> {
    let (_, _, expected_selection) = verify_choice(session, receipt)?;
    let mut view = session
        .view_metadata()
        .cloned()
        .ok_or(EditableInputError::NoDocument)?;
    let index = view
        .inputs
        .iter()
        .position(|selected| selected.id == receipt.id);

    if checked {
        if index.is_some_and(|index| {
            let selected = &view.inputs[index];
            selected.name == receipt.name && !selected.unavailable
        }) {
            return Ok(());
        }
        if index.is_none() && view.inputs.len() >= MAX_SELECTED_INPUTS {
            return Err(EditableInputError::TooManySelections);
        }
        if let Some(index) = index {
            view.inputs.remove(index);
        }
        view.inputs.push(PadInputReference {
            id: receipt.id,
            name: receipt.name.clone(),
            unavailable: false,
            config: InputConfig::default(),
        });
    } else if let (Some(index), Some(expected)) = (index, expected_selection.as_ref())
        && expected.id == receipt.id
        && expected.name == receipt.name
        && !expected.unavailable
        && view.inputs[index] == *expected
    {
        view.inputs.remove(index);
    } else {
        return Ok(());
    }

    session
        .set_view_metadata(view)
        .map_err(|error| EditableInputError::InvalidSettings(error.into()))
}

/// Remove the exact selected row represented by a current projection receipt.
pub fn remove(
    session: &mut CalculationPadSession,
    receipt: &EditableInputReceipt,
) -> Result<(), EditableInputError> {
    let selected = verify_selected(session, receipt, false)?;
    let mut view = session
        .view_metadata()
        .cloned()
        .ok_or(EditableInputError::NoDocument)?;
    view.inputs.retain(|input| input.id != selected.id);
    session
        .set_view_metadata(view)
        .map_err(|error| EditableInputError::InvalidSettings(error.into()))
}

/// Save typed input settings against the exact selected row and current source.
pub fn configure(
    session: &mut CalculationPadSession,
    receipt: &EditableInputReceipt,
    settings: EditableInputSettings,
) -> Result<(), EditableInputError> {
    let selected = verify_selected(session, receipt, true)?;
    let _: super::input::InputProjection = session
        .input_projection(selected.id)
        .map_err(EditableInputError::InvalidSettings)?;
    session
        .configure_input(selected.id, settings.into())
        .map_err(EditableInputError::InvalidSettings)
}

/// Apply a literal draft through the session's exact source replacement path.
pub fn apply(
    session: &mut CalculationPadSession,
    receipt: &EditableInputReceipt,
    value: &str,
) -> Result<bool, EditableInputError> {
    let selected = verify_selected(session, receipt, true)?;
    let original_line = selected
        .original_line
        .as_deref()
        .ok_or(EditableInputError::Unavailable)?;
    session
        .apply_input(
            receipt.basis,
            selected.id,
            original_line,
            &selected.current_selection.config,
            value,
        )
        .map_err(EditableInputError::InvalidValue)
}

/// Calculate a transient one-step draft from the latest unsaved field value.
pub fn step_draft(
    session: &CalculationPadSession,
    receipt: &EditableInputReceipt,
    value: &str,
    direction: StepDirection,
) -> Result<String, EditableInputError> {
    let selected = verify_selected(session, receipt, true)?;
    let projection = session
        .input_projection(selected.id)
        .map_err(EditableInputError::InvalidSettings)?;
    super::input::step_value(
        &projection.descriptor.kind,
        &selected.current_selection.config,
        value,
        direction == StepDirection::Increase,
    )
    .map_err(EditableInputError::InvalidValue)
}

/// Project slider mapping from the latest unsaved field value.
pub fn slider_projection(
    session: &CalculationPadSession,
    receipt: &EditableInputReceipt,
    value: &str,
) -> Result<Option<EditableInputSliderProjection>, EditableInputError> {
    let selected = verify_selected(session, receipt, true)?;
    if selected.current_selection.config.control != InputControl::Slider {
        return Ok(None);
    }
    let projection = session
        .input_projection(selected.id)
        .map_err(EditableInputError::InvalidSettings)?;
    let kind = &projection.descriptor.kind;
    let config = &selected.current_selection.config;
    if let Some((index, count)) = super::input::exact_grid(kind, config, value) {
        return Ok(Some(EditableInputSliderProjection::Grid {
            fraction: index as f64 / count as f64,
            index,
            count,
            step: config.step.clone().unwrap_or_else(|| "1".into()),
        }));
    }
    if matches!(kind, InputKind::Scalar | InputKind::Quantity { .. })
        && let Some((minimum, maximum, value, step)) =
            super::input::slider_values(kind, config, value)
    {
        return Ok(Some(EditableInputSliderProjection::Continuous {
            minimum,
            maximum,
            value,
            step,
        }));
    }
    Ok(None)
}

/// Convert a normalized slider position into a transient source literal.
pub fn slider_draft(
    session: &CalculationPadSession,
    receipt: &EditableInputReceipt,
    value: &str,
    fraction: f64,
) -> Result<String, EditableInputError> {
    if !fraction.is_finite() {
        return Err(EditableInputError::InvalidValue(
            "Slider position must be finite.".into(),
        ));
    }
    let selected = verify_selected(session, receipt, true)?;
    let projection = session
        .input_projection(selected.id)
        .map_err(EditableInputError::InvalidSettings)?;
    let config = &selected.current_selection.config;
    match slider_projection(session, receipt, value)? {
        Some(EditableInputSliderProjection::Grid { count, .. }) => {
            let index = (fraction.clamp(0.0, 1.0) * f64::from(count)).round() as u32;
            super::input::exact_grid_value(&projection.descriptor.kind, config, index)
                .ok_or_else(|| EditableInputError::SliderUnavailable)
        }
        Some(EditableInputSliderProjection::Continuous {
            minimum,
            maximum,
            step,
            ..
        }) => {
            let fraction = fraction.clamp(0.0, 1.0);
            let raw = minimum + (maximum - minimum) * fraction;
            let snapped = step.map_or(raw, |step| {
                minimum + ((raw - minimum) / step).round() * step
            });
            let snapped = snapped.clamp(minimum, maximum);
            if !snapped.is_finite() {
                return Err(EditableInputError::InvalidValue(
                    "Slider value exceeds the numeric range.".into(),
                ));
            }
            super::input::validate_value(&projection.descriptor.kind, config, &snapped.to_string())
                .map_err(EditableInputError::InvalidValue)?;
            Ok(snapped.to_string())
        }
        None => Err(EditableInputError::SliderUnavailable),
    }
}

struct VerifiedSelection {
    id: LineId,
    current_selection: PadInputReference,
    original_line: Option<String>,
}

fn verify_choice(
    session: &CalculationPadSession,
    receipt: &EditableInputReceipt,
) -> Result<(usize, String, Option<PadInputReference>), EditableInputError> {
    ensure_current_basis(session, receipt.basis)?;
    let ReceiptTarget::Choice {
        line,
        original_line,
        current_selection,
    } = &receipt.target
    else {
        return Err(EditableInputError::StaleSelection);
    };
    let ids = session.line_ids().ok_or(EditableInputError::NoDocument)?;
    let inputs = session
        .editable_input_literals()
        .ok_or(EditableInputError::NoDocument)?;
    if ids.get(*line) != Some(&receipt.id)
        || !inputs.iter().any(|input| {
            input.line == *line && input.name == receipt.name && input.source_line == *original_line
        })
    {
        return Err(EditableInputError::StaleSource);
    }
    let current = session
        .view_metadata()
        .ok_or(EditableInputError::NoDocument)?
        .inputs
        .iter()
        .find(|selected| selected.id == receipt.id)
        .cloned();
    if &current != current_selection {
        return Err(EditableInputError::StaleSelection);
    }
    Ok((*line, original_line.clone(), current))
}

fn verify_selected(
    session: &CalculationPadSession,
    receipt: &EditableInputReceipt,
    require_available: bool,
) -> Result<VerifiedSelection, EditableInputError> {
    ensure_current_basis(session, receipt.basis)?;
    let ReceiptTarget::Selected {
        current_selection,
        original_line,
    } = &receipt.target
    else {
        return Err(EditableInputError::StaleSelection);
    };
    let current = session
        .view_metadata()
        .ok_or(EditableInputError::NoDocument)?
        .inputs
        .iter()
        .find(|selected| selected.id == receipt.id)
        .cloned()
        .ok_or(EditableInputError::StaleSelection)?;
    if current != *current_selection || current.name != receipt.name {
        return Err(EditableInputError::StaleSelection);
    }
    if require_available {
        if current.unavailable {
            return Err(EditableInputError::Unavailable);
        }
        let ids = session.line_ids().ok_or(EditableInputError::NoDocument)?;
        let inputs = session
            .editable_input_literals()
            .ok_or(EditableInputError::NoDocument)?;
        let line = ids
            .iter()
            .position(|id| *id == receipt.id)
            .ok_or(EditableInputError::Unavailable)?;
        let descriptor = inputs
            .iter()
            .find(|input| input.line == line && input.name == receipt.name)
            .cloned()
            .ok_or(EditableInputError::Unavailable)?;
        if original_line.as_deref() != Some(descriptor.source_line.as_str()) {
            return Err(EditableInputError::StaleSource);
        }
    }
    Ok(VerifiedSelection {
        id: receipt.id,
        current_selection: current,
        original_line: original_line.clone(),
    })
}

fn ensure_no_transition(session: &CalculationPadSession) -> Result<(), EditableInputError> {
    if session.pending_transition().is_some() {
        Err(EditableInputError::PendingTransition)
    } else {
        Ok(())
    }
}

fn ensure_current_basis(
    session: &CalculationPadSession,
    basis: EvaluationBasis,
) -> Result<(), EditableInputError> {
    ensure_no_transition(session)?;
    match session.evaluation_basis() {
        None => Err(EditableInputError::NoDocument),
        Some(current) if current == basis => Ok(()),
        Some(_) => Err(EditableInputError::StaleSource),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EditableInputControl, EditableInputError, EditableInputSettings,
        EditableInputSliderProjection, StepDirection, apply, configure, project, remove, select,
        slider_draft, slider_projection, step_draft,
    };
    use crate::{calculation_pad::CalculationPadSession, platform::app_data::AppDataRoot};

    fn session() -> (tempfile::TempDir, CalculationPadSession) {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(directory.path().join("app-data"));
        (directory, CalculationPadSession::new(&root))
    }

    #[test]
    fn checked_input_flow_keeps_drafts_transient_and_apply_undo_exact() {
        let (_directory, mut session) = session();
        session
            .replace_source("x = decimal(\"2\") # keep\ny = x * 3")
            .unwrap();

        let chooser = project(&session).unwrap();
        let choice = chooser
            .choices
            .iter()
            .find(|choice| choice.name == "x")
            .unwrap();
        assert_eq!(choice.line, 0);
        assert!(!choice.selected);
        select(&mut session, &choice.receipt, true).unwrap();

        let row = project(&session).unwrap().rows.remove(0);
        let literal = row.literal.as_ref().unwrap();
        assert_eq!(literal.value, "2");
        assert_eq!(literal.original_line, "x = decimal(\"2\") # keep");
        assert_eq!(
            step_draft(&session, &row.receipt, "2", StepDirection::Increase).unwrap(),
            "3"
        );

        let settings = EditableInputSettings {
            label: "Amount".into(),
            description: "Editable quantity".into(),
            suffix: "units".into(),
            minimum: Some("0".into()),
            maximum: Some("10".into()),
            step: Some("1".into()),
            control: EditableInputControl::Slider,
        };
        configure(&mut session, &row.receipt, settings).unwrap();
        let configured = project(&session).unwrap().rows.remove(0);
        assert_eq!(
            slider_projection(&session, &configured.receipt, "2").unwrap(),
            Some(EditableInputSliderProjection::Grid {
                fraction: 0.2,
                index: 2,
                count: 10,
                step: "1".into(),
            })
        );
        let draft = slider_draft(&session, &configured.receipt, "2", 0.7).unwrap();
        assert_eq!(draft, "7");
        assert_eq!(
            session.source(),
            Some("x = decimal(\"2\") # keep\ny = x * 3")
        );

        assert!(apply(&mut session, &configured.receipt, &draft).unwrap());
        assert_eq!(
            session.source(),
            Some("x = decimal(\"7\") # keep\ny = x * 3")
        );
        assert!(session.undo());
        assert_eq!(
            session.source(),
            Some("x = decimal(\"2\") # keep\ny = x * 3")
        );
        let restored = project(&session).unwrap().rows.remove(0);
        assert_eq!(restored.settings.label, "Amount");
        assert_eq!(restored.literal.as_ref().unwrap().value, "2");
    }

    #[test]
    fn receipts_reject_stale_source_and_remove_only_the_selected_identity() {
        let (_directory, mut session) = session();
        session.replace_source("x = 2\ny = 3").unwrap();
        let choice = project(&session).unwrap().choices.remove(0);
        select(&mut session, &choice.receipt, true).unwrap();
        let selected = project(&session).unwrap().rows.remove(0);

        session.replace_source("x = 4\ny = 3").unwrap();
        assert_eq!(
            remove(&mut session, &selected.receipt),
            Err(EditableInputError::StaleSource)
        );

        let current = project(&session).unwrap();
        assert_eq!(current.rows.len(), 1);
        remove(&mut session, &current.rows[0].receipt).unwrap();
        assert!(project(&session).unwrap().rows.is_empty());
    }

    #[test]
    fn unavailable_selection_stays_sticky_across_undo_and_reselection_resets_config() {
        let (_directory, mut session) = session();
        session.replace_source("x = 2 # keep\ny = x * 3").unwrap();
        let choice = project(&session).unwrap().choices.remove(0);
        select(&mut session, &choice.receipt, true).unwrap();
        let row = project(&session).unwrap().rows.remove(0);
        configure(
            &mut session,
            &row.receipt,
            EditableInputSettings {
                label: "Amount".into(),
                description: String::new(),
                suffix: "units".into(),
                minimum: Some("0".into()),
                maximum: Some("10".into()),
                step: Some("1".into()),
                control: EditableInputControl::Slider,
            },
        )
        .unwrap();

        let line = session.line_id(0).unwrap();
        session.replace_line(line, "z = 2 # keep").unwrap();
        let unavailable = project(&session).unwrap().rows.remove(0);
        assert_eq!(unavailable.line, None);
        assert!(unavailable.literal.is_none());
        assert_eq!(unavailable.settings.label, "Amount");
        assert!(session.view_metadata().unwrap().inputs[0].unavailable);

        assert!(session.undo());
        let restored = project(&session).unwrap();
        assert_eq!(restored.rows[0].line, Some(0));
        assert!(restored.rows[0].literal.is_none());
        assert_eq!(restored.rows[0].settings.label, "Amount");
        assert!(session.is_dirty());

        let chooser = restored
            .choices
            .iter()
            .find(|choice| choice.name == "x")
            .unwrap();
        assert!(!chooser.selected);
        select(&mut session, &chooser.receipt, true).unwrap();
        let reselected = project(&session).unwrap().rows.remove(0);
        assert_eq!(reselected.settings.label, "");
        assert_eq!(reselected.settings.suffix, "");
        assert_eq!(reselected.settings.control, EditableInputControl::Field);

        assert!(session.redo());
        assert!(session.view_metadata().unwrap().inputs[0].unavailable);
        assert!(session.undo());
        assert!(session.view_metadata().unwrap().inputs[0].unavailable);
        assert!(project(&session).unwrap().rows[0].literal.is_none());
    }

    #[test]
    fn exact_input_apply_keeps_duplicate_line_identity_available_through_undo() {
        let (_directory, mut session) = session();
        session.replace_source("x = 2\nx = 2").unwrap();
        let choice = project(&session).unwrap().choices.remove(1);
        select(&mut session, &choice.receipt, true).unwrap();
        let selected = project(&session).unwrap().rows.remove(0);

        assert!(apply(&mut session, &selected.receipt, "4").unwrap());
        assert!(!session.view_metadata().unwrap().inputs[0].unavailable);
        assert!(session.undo());
        assert!(!session.view_metadata().unwrap().inputs[0].unavailable);
        assert!(project(&session).unwrap().rows[0].literal.is_some());
    }

    #[test]
    fn literal_projection_cache_is_reused_only_for_the_current_basis() {
        let (_directory, mut session) = session();
        session.replace_source("x = 2").unwrap();
        let first = session.editable_input_literals().unwrap();
        let reused = session.editable_input_literals().unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &reused));

        session.replace_source("x = 3").unwrap();
        let refreshed = session.editable_input_literals().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&first, &refreshed));
        assert_eq!(refreshed[0].value, "3");
    }
}
