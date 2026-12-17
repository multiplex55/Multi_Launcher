//! Reconcile selected editable-input identities after source changes.

use super::LineId;

/// Return whether each selected editable input still resolves after an edit.
///
/// The current source and line IDs must come from the canonical session. This
/// helper does not assign identities or mutate persisted view metadata. The
/// session calls it at accepted source-edit and history boundaries; UI callers
/// should not reconcile independently. The `exact_input_edit` flag preserves a
/// targeted input commit even when equal source rows would otherwise make
/// positional identity ambiguous. A `true` result means the selection still
/// resolves; a `false` result marks sticky unavailability.
pub(crate) fn input_selection_validity_after_edit<'a>(
    old_source: Option<&str>,
    old_ids: Option<&[LineId]>,
    current_source: &str,
    current_ids: &[LineId],
    selected: impl IntoIterator<Item = (LineId, &'a str)>,
    exact_input_edit: bool,
) -> Vec<bool> {
    let inputs = super::literal_inputs(current_source);
    input_selection_validity_after_edit_from_inputs(
        old_source,
        old_ids,
        current_source,
        current_ids,
        &inputs,
        selected,
        exact_input_edit,
    )
}

/// Cached-input variant used by the session transaction path.
pub(crate) fn input_selection_validity_after_edit_from_inputs<'a>(
    old_source: Option<&str>,
    old_ids: Option<&[LineId]>,
    current_source: &str,
    current_ids: &[LineId],
    inputs: &[super::LiteralInput],
    selected: impl IntoIterator<Item = (LineId, &'a str)>,
    exact_input_edit: bool,
) -> Vec<bool> {
    selected
        .into_iter()
        .map(|(selected_id, selected_name)| {
            let ambiguous = !exact_input_edit
                && old_source
                    .zip(old_ids)
                    .is_some_and(|(old_source, old_ids)| {
                        let Some(index) = old_ids.iter().position(|id| *id == selected_id) else {
                            return false;
                        };
                        let Some(line) = old_source.lines().nth(index) else {
                            return false;
                        };
                        let previous: Vec<_> = old_source
                            .lines()
                            .enumerate()
                            .filter_map(|(index, candidate)| (candidate == line).then_some(index))
                            .collect();
                        let current: Vec<_> = current_source
                            .lines()
                            .enumerate()
                            .filter_map(|(index, candidate)| (candidate == line).then_some(index))
                            .collect();
                        previous.len() > 1 && previous != current
                    });
            !ambiguous
                && inputs.iter().any(|input| {
                    current_ids.get(input.line) == Some(&selected_id) && input.name == selected_name
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::input_selection_validity_after_edit;
    use crate::calculation_pad::LineId;

    #[test]
    fn duplicate_source_reordering_and_deletion_make_selection_unavailable() {
        let first = LineId(1);
        let second = LineId(2);
        let third = LineId(3);
        let old = "x = 2\nx = 2\ny = 1";
        let ids = [first, second, third];

        // The current session's canonical line IDs still resolve the first x,
        // but the duplicate source text no longer identifies its old position.
        assert_eq!(
            input_selection_validity_after_edit(
                Some(old),
                Some(&ids),
                "x = 2\ny = 1\nx = 2",
                &[first, third, LineId(4)],
                [(first, "x")],
                false,
            ),
            vec![false]
        );
        assert_eq!(
            input_selection_validity_after_edit(
                Some("x = 2\nx = 2"),
                Some(&ids[..2]),
                "x = 2",
                &[first],
                [(first, "x")],
                false,
            ),
            vec![false]
        );
    }

    #[test]
    fn exact_input_apply_and_undo_keep_the_same_selected_line_id() {
        let first = LineId(1);
        let selected = LineId(2);
        let ids = [first, selected];
        let before = "x = 1\nx = 1";
        let applied = "x = 1\nx = 2";

        assert_eq!(
            input_selection_validity_after_edit(
                Some(before),
                Some(&ids),
                applied,
                &ids,
                [(selected, "x")],
                true,
            ),
            vec![true]
        );
        assert_eq!(
            input_selection_validity_after_edit(
                Some(applied),
                Some(&ids),
                before,
                &ids,
                [(selected, "x")],
                false,
            ),
            vec![true]
        );
    }
}
