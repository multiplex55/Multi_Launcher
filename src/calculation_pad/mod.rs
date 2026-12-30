//! Pure bounded evaluation with explicit app-owned editing sessions and document storage.
//!
//! The expression grammar and evaluation limits are documented in this module's
//! `README.md`.

mod bit_labels;
mod calendar;
mod chart;
pub mod chart_adapter;
pub use chart::{ChartDefinition, ChartSource};
mod comparison;
mod completions;
mod copy;
pub use copy::copy_all_results;
mod dependencies;
mod editable_input_selection;
pub mod editable_inputs;
mod delimiter_edit;
mod document;
mod exact;
mod find_replace;
pub use find_replace::FindReplace;
mod folding;
pub use folding::{FoldRegion, fold_regions};
mod examples;
mod inspector;
mod input;
mod integer;
mod limits;
mod operators;
mod parameter_hints;
mod persistence;
mod programmer;
pub mod result_format;
mod quantity;
pub mod reference;
mod session;
mod sensitivity;
mod source_highlighting;
pub use source_highlighting::{SyntaxKind, SyntaxSpan, syntax_spans};
pub use parameter_hints::{CalculationPadParameterHint, parameter_hint_at};
mod statistics;
mod vector;
mod worker;
pub use worker::EvaluationBasis;
pub use document::line_content_range;
pub use limits::{ABSOLUTE_BYTES as MAX_ADMITTED_DOCUMENT_BYTES, ABSOLUTE_LINES as MAX_ADMITTED_SOURCE_LINES};
pub use limits::{profile_limits, CalculationPadUsageLimitDetails, SourceLimits};
pub(crate) use document::{MAX_WORK, MAX_SEQUENCE_ELEMENTS, MAX_LOOP_ITERATIONS, MAX_LOOP_DEPTH, MAX_BLOCK_DEPTH, MAX_VECTOR_COMPONENT_WORK, MAX_VECTOR_EXPRESSION_BYTES};
pub(crate) use vector::{MAX_VECTOR_COMPONENTS, MAX_VECTOR_PARSE_WORK};
pub(crate) use exact::{MAX_BITS as MAX_EXACT_BITS, MAX_SCALE as MAX_EXACT_SCALE};
pub(crate) use session::{MAX_UNDO_BYTES, MAX_UNDO_ENTRIES};
pub use session::RenamePreview;
/// Whether an editor source fits the Pad's absolute document limits.
pub fn source_admitted(source: &str) -> bool {
    limits::source_admitted(source)
}
pub use calendar::CalendarValue;

pub(crate) use document::syntax::{ProtectedKind, SourceAnalysis};

pub use bit_labels::{read_bit_labels, write_bit_labels};
pub use comparison::{
    ComparisonContext, ComparisonRelation, ComparisonRequest, ComparisonResult,
    ComparisonResultRef, ComparisonRow, ComparisonSide, ComparisonSlot,
};
pub use completions::{CalculationPadSuggestion, completion_suggestions};
pub use delimiter_edit::{DelimiterEdit, smart_delimiter_edit};
pub use dependencies::{DependencyLocation, DependencyRow, DependencySnapshot};
pub use document::{
    CalculationDocument, CalculationEvaluation, CalculationLineResult, CalculationValue, EvaluationUsage,
    Diagnostic, DiagnosticKind, DocumentDiagnostic, EditError, LineOutcome, MAX_DEPENDENCIES,
    MAX_DEPENDENCIES_PER_LINE, MAX_DOCUMENT_BYTES, MAX_EXPRESSION_BYTES, MAX_EXPRESSION_NESTING,
    MAX_NAME_BYTES, MAX_SOURCE_LINES,
};
pub use examples::{CalculationExample, CalculationExampleGroup, EXAMPLE_GROUPS};
pub use inspector::{
    DocumentIncarnation, InspectorAnnotation, InspectorError, InspectorFormatOptions,
    InspectorInsertRequest, InspectorSourceOrigin, InspectorSourceSnapshot, ProgrammerInspector,
};
pub use integer::{IntegerError, IntegerMode, IntegerSignedness, IntegerWidth, TypedInteger};
pub use programmer::ProgrammerError;
pub use quantity::{CalculatedQuantity, QuantityError};
pub use vector::CalculationVector;
pub use document::CalculationSequence;
pub use document::{literal_inputs, LiteralInput, watch_name};
pub(crate) use document::{editor_bindings, editor_control_keyword, editor_function_scope, editor_callback_ranges, function_signature_help, is_vector_callback, FUNCTIONS};

/// Whether the editor line starts a block that receives an extra indent on Enter.
pub fn editor_loop_header(source: &str) -> bool {
    document::editor_loop_header(source)
}

/// Find the paired delimiter under the caret or immediately before it.
/// Protected text and malformed delimiters follow the canonical source analysis.
pub fn matching_delimiters(source: &str, caret: usize) -> Option<(usize, usize)> {
    if !source.is_char_boundary(caret) {
        return None;
    }
    let candidate = source
        .get(caret..)?
        .chars()
        .next()
        .filter(|character| matches!(character, '(' | ')' | '[' | ']'))
        .map(|_| caret)
        .or_else(|| {
            source[..caret]
                .char_indices()
                .next_back()
                .filter(|(_, character)| matches!(character, '(' | ')' | '[' | ']'))
                .map(|(byte, _)| byte)
        })?;
    SourceAnalysis::new(source)
        .pairs
        .into_iter()
        .find(|(left, right)| *left == candidate || *right == candidate)
}
pub use document::rename::RenameScope;
pub(crate) use document::rename::RenamePlan;

pub use persistence::{PadViewMetadata, PadInputReference, SensitivitySettings};
pub(crate) use input::{InputConfig, InputControl, InputKind, SampleNumber};
pub use sensitivity::{Sampling, SensitivityBasis, SensitivityDefinition, SensitivityRow, SensitivityStatus, SensitivityTable};
pub use chart::{ChartDataset, ChartHit, ChartKind, ChartPoint, ChartScene, ChartSeries, ChartVectorReference, ChartView, ResolvedReferenceLine, ScenePrimitive};
pub use chart::scalar_reference_coordinate;
pub use chart::default_series_color;
pub use chart::distribution::{DistributionBins, DistributionData, DistributionDefinition, DistributionScale};
pub use chart::options::ReferenceValue as ChartReferenceValue;
pub use chart::options::{AxisBounds as ChartAxisBounds, AxisOptions as ChartAxisOptions, AxisScale as ChartAxisScale, AxisTicks as ChartAxisTicks, ChartOptions, LegendPlacement as ChartLegendPlacement, ReferenceAxis as ChartReferenceAxis, ReferenceLine as ChartReferenceLine, SeriesKey as ChartSeriesKey, SeriesStyle as ChartSeriesStyle, LineStyle as ChartLineStyle, MarkerStyle as ChartMarkerStyle};
pub use chart::options::FiniteValue as ChartFiniteValue;
pub use sensitivity::{TableExport, export_table, table_header, table_row};
pub(crate) use input::{step_value, slider_values, exact_grid, exact_grid_value, project as project_input};
pub use persistence::{
    CURRENT_DOCUMENT_FORMAT_VERSION, CURRENT_RECOVERY_FORMAT_VERSION, CalculationPolicy, DocumentOptions, DocumentProfile, DocumentId, LineId,
    MAX_SAVED_DOCUMENTS, MAX_STORED_DOCUMENT_BYTES, MAX_STORED_RECOVERY_BYTES, PadDocumentStore,
    PadDocumentSummary, PadRecoverySnapshot, PadRecoveryStore, PadRecoveryWriteFailure,
    PadRecoveryWriter, PadStoreError,
};
pub use session::{
    CalculationPadSession, CalculationPadUsageSnapshot, EvaluationCounterAvailability,
    EvaluationStatus, InspectorInsertError, PendingTransition, SessionError, SessionEvaluation,
    SessionLineResult, OutputWatchCopyError, OutputWatchEditError, OutputWatchId,
    OutputWatchMove, OutputWatchRow, OutputWatchSnapshot, TransitionDecision, TransitionOutcome,
};
