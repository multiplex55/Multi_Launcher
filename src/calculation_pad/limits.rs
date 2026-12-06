//! Source capacity is separate from evaluation work limits and serialized envelopes.
use super::persistence::DocumentProfile;

pub const STANDARD_BYTES: usize = 64 * 1024;
pub const STANDARD_LINES: usize = 256;
pub const EXTENDED_BYTES: usize = 128 * 1024;
pub const EXTENDED_LINES: usize = 1024;
pub const ABSOLUTE_BYTES: usize = 256 * 1024;
pub const ABSOLUTE_LINES: usize = 2048;
pub const SERIALIZED_ENVELOPE_BYTES: usize = 4 * 1024 * 1024;
// Physical row indices are always below this boundary; runtime bindings follow it.
pub(super) const SLOT_BASE: usize = ABSOLUTE_LINES;

/// Canonical source size limits for a Calculation Pad document profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceLimits {
    pub bytes: usize,
    pub lines: usize,
}

/// Canonical limits shown in the Calculation Pad's Document Usage details.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalculationPadUsageLimitDetails {
    pub max_work_units: usize,
    pub max_vector_component_work: usize,
    pub max_loop_iterations: usize,
    pub absolute_source_bytes: usize,
    pub absolute_source_rows: usize,
    pub saved_document_envelope_bytes: usize,
    pub saved_recovery_envelope_bytes: usize,
    pub undo_history_bytes: usize,
    pub undo_history_entries: usize,
    pub ordinary_expression_bytes: usize,
    pub vector_literal_expression_bytes: usize,
    pub expression_nesting: usize,
    pub identifiers_per_document: usize,
    pub identifiers_per_expression: usize,
    pub identifier_name_bytes: usize,
    pub range_sequence_elements: usize,
    pub vector_components: usize,
    pub vector_parse_work: usize,
    pub loop_nesting: usize,
    pub control_block_nesting: usize,
    pub exact_number_bits: u64,
    pub exact_number_decimal_places: u32,
    pub function_definitions: usize,
    pub function_parameters_per_definition: usize,
    pub function_call_depth: usize,
}

pub(crate) fn usage_limit_details(
    undo_history_bytes: usize,
    undo_history_entries: usize,
) -> CalculationPadUsageLimitDetails {
    CalculationPadUsageLimitDetails {
        max_work_units: super::document::MAX_WORK,
        max_vector_component_work: super::document::MAX_VECTOR_COMPONENT_WORK,
        max_loop_iterations: super::document::MAX_LOOP_ITERATIONS,
        absolute_source_bytes: ABSOLUTE_BYTES,
        absolute_source_rows: ABSOLUTE_LINES,
        saved_document_envelope_bytes: super::persistence::MAX_STORED_DOCUMENT_BYTES,
        saved_recovery_envelope_bytes: super::persistence::MAX_STORED_RECOVERY_BYTES,
        undo_history_bytes,
        undo_history_entries,
        ordinary_expression_bytes: super::document::MAX_EXPRESSION_BYTES,
        vector_literal_expression_bytes: super::document::MAX_VECTOR_EXPRESSION_BYTES,
        expression_nesting: super::document::MAX_EXPRESSION_NESTING,
        identifiers_per_document: super::document::MAX_DEPENDENCIES,
        identifiers_per_expression: super::document::MAX_DEPENDENCIES_PER_LINE,
        identifier_name_bytes: super::document::MAX_NAME_BYTES,
        range_sequence_elements: super::document::MAX_SEQUENCE_ELEMENTS,
        vector_components: super::vector::MAX_VECTOR_COMPONENTS,
        vector_parse_work: super::vector::MAX_VECTOR_PARSE_WORK,
        loop_nesting: super::document::MAX_LOOP_DEPTH,
        control_block_nesting: super::document::MAX_BLOCK_DEPTH,
        exact_number_bits: super::exact::MAX_BITS,
        exact_number_decimal_places: super::exact::MAX_SCALE,
        function_definitions: super::document::script::MAX_USER_FUNCTION_DEFINITIONS,
        function_parameters_per_definition:
            super::document::script::MAX_USER_FUNCTION_PARAMETERS,
        function_call_depth: super::document::script::MAX_USER_FUNCTION_CALL_DEPTH,
    }
}

/// Return the canonical byte and physical-line limits for a document profile.
pub fn profile_limits(profile: DocumentProfile) -> SourceLimits {
    match profile {
        DocumentProfile::Standard => SourceLimits { bytes: STANDARD_BYTES, lines: STANDARD_LINES },
        DocumentProfile::Extended => SourceLimits { bytes: EXTENDED_BYTES, lines: EXTENDED_LINES },
    }
}

pub(crate) fn physical_rows(source: &str) -> usize {
    source.bytes().filter(|byte| *byte == b'\n').count() + 1
}

pub(crate) fn source_admitted(source: &str) -> bool {
    source.len() <= ABSOLUTE_BYTES && physical_rows(source) <= ABSOLUTE_LINES
}
