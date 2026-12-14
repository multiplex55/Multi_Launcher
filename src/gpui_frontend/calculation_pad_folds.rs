//! Calculation Pad fold state shared by attached and native presentations.

use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::base::input::FoldRange;
use multi_launcher::calculation_pad::{
    CalculationPadSession, DocumentIncarnation, EvaluationBasis, LineId, fold_regions,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct FoldSource {
    incarnation: DocumentIncarnation,
    revision: u64,
}

pub(super) struct FoldRow {
    pub(super) id: LineId,
    pub(super) label: String,
    hidden: Range<usize>,
    display_range: FoldRange,
}

#[derive(Clone, Copy)]
pub(super) struct FoldRequest {
    pub(super) basis: EvaluationBasis,
    pub(super) id: LineId,
    pub(super) collapsed: bool,
}

#[derive(Clone, Copy)]
pub(super) enum BoundaryEdit {
    Enter,
    Backspace,
    Delete,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum EditPreparation {
    Unchanged,
    Expanded,
    ProtectedSelection,
}

#[derive(Default)]
pub(super) struct PadFolds {
    source: Option<FoldSource>,
    rows: Vec<FoldRow>,
    collapsed: HashSet<LineId>,
}

impl PadFolds {
    /// Refresh from the retained session. A loaned session is not a document change.
    pub(super) fn refresh(&mut self, session: &CalculationPadSession) -> bool {
        let (Some(incarnation), Some(revision), Some(source), Some(ids)) = (
            session.document_incarnation(),
            session.revision(),
            session.source(),
            session.line_ids(),
        ) else {
            return false;
        };
        let key = FoldSource {
            incarnation,
            revision,
        };
        if self.source == Some(key) {
            return false;
        }
        if self
            .source
            .is_some_and(|previous| previous.incarnation != incarnation)
        {
            self.collapsed.clear();
        }

        let mut line_starts = vec![0];
        line_starts.extend(source.match_indices('\n').map(|(byte, _)| byte + 1));
        self.rows.clear();
        for region in fold_regions(source) {
            let Some(&id) = ids.get(region.header) else {
                continue;
            };
            let end_line = match line_starts.binary_search(&region.hidden.end) {
                Ok(line) => line,
                Err(_) if region.hidden.end == source.len() => line_starts.len(),
                Err(_) => continue,
            };
            if let Some(previous) = self.rows.last_mut().filter(|row| row.id == id) {
                // Stock keys all regions on the same header by one line ID.
                previous.hidden.end = region.hidden.end;
                previous.display_range.end_line = end_line;
                continue;
            }
            let Some(header) = source.get(line_starts[region.header]..region.hidden.start) else {
                continue;
            };
            self.rows.push(FoldRow {
                id,
                label: format!("Fold line {}: {}", region.header + 1, header.trim()),
                hidden: region.hidden,
                display_range: FoldRange::new(region.header, end_line),
            });
        }
        if !self.collapsed.is_empty() {
            let current: HashSet<_> = self.rows.iter().map(|row| row.id).collect();
            self.collapsed.retain(|id| current.contains(id));
        }
        self.source = Some(key);
        true
    }

    pub(super) fn rows(&self) -> &[FoldRow] {
        &self.rows
    }

    pub(super) fn is_collapsed(&self, id: LineId) -> bool {
        self.collapsed.contains(&id)
    }

    pub(super) fn apply(
        &mut self,
        session: &CalculationPadSession,
        request: FoldRequest,
        selection: Range<usize>,
    ) -> bool {
        if session.evaluation_basis() != Some(request.basis) {
            return false;
        }
        self.refresh(session);
        let Some(row) = self.rows.iter().find(|row| row.id == request.id) else {
            return false;
        };
        if !request.collapsed {
            return self.collapsed.remove(&request.id);
        }
        let Some(source) = session.source() else {
            return false;
        };
        let start = selection.start.min(selection.end);
        let end = selection.start.max(selection.end);
        if !source.is_char_boundary(start)
            || !source.is_char_boundary(end)
            || (start < row.hidden.end && end >= row.hidden.start)
        {
            return false;
        }
        self.collapsed.insert(request.id)
    }

    /// Expand every collapsed region intersecting a canonical source selection.
    pub(super) fn reveal(
        &mut self,
        session: &CalculationPadSession,
        selection: Range<usize>,
    ) -> bool {
        if !session
            .source()
            .is_some_and(|source| {
                source.is_char_boundary(selection.start) && source.is_char_boundary(selection.end)
            })
        {
            return false;
        }
        self.refresh(session);
        let before = self.collapsed.len();
        let start = selection.start.min(selection.end);
        let end = selection.start.max(selection.end);
        for row in self
            .rows
            .iter()
            .filter(|row| start < row.hidden.end && end >= row.hidden.start)
        {
            self.collapsed.remove(&row.id);
        }
        self.collapsed.len() != before
    }

    pub(super) fn clear_collapsed(&mut self) -> bool {
        let had_folds = !self.collapsed.is_empty();
        self.collapsed.clear();
        had_folds
    }

    pub(super) fn hides_selection(&self, selection: &Range<usize>) -> bool {
        self.rows.iter().any(|row| {
            self.collapsed.contains(&row.id)
                && if selection.is_empty() {
                    row.hidden.contains(&selection.start)
                } else {
                    selection.start < row.hidden.end && row.hidden.start < selection.end
                }
        })
    }

    pub(super) fn has_collapsed(&self) -> bool {
        !self.collapsed.is_empty()
    }

    pub(super) fn prepare_boundary_edit(
        &mut self,
        source: &str,
        selection: Range<usize>,
        edit: BoundaryEdit,
    ) -> EditPreparation {
        if self.collapsed.is_empty() {
            return EditPreparation::Unchanged;
        }
        let Some(selected) = source.get(selection.clone()) else {
            return EditPreparation::Unchanged;
        };
        let overlaps_hidden = selection.start < selection.end
            && self.rows.iter().any(|row| {
                self.collapsed.contains(&row.id)
                    && selection.start < row.hidden.end
                    && selection.end > row.hidden.start
            });
        if overlaps_hidden {
            // Keep the fold closed until the user explicitly exposes the
            // selection. Queued repeats must encounter the same protection.
            return EditPreparation::ProtectedSelection;
        }
        let changes_lines = selected.contains('\n')
            || match edit {
                BoundaryEdit::Enter => true,
                BoundaryEdit::Backspace => source[..selection.start].ends_with('\n'),
                BoundaryEdit::Delete => source[selection.end..].starts_with(['\r', '\n']),
            };
        if changes_lines {
            self.clear_collapsed();
        } else {
            let before = self.collapsed.len();
            for row in self.rows.iter().filter(|row| {
                selection.start <= row.hidden.end && selection.end >= row.hidden.start
            }) {
                self.collapsed.remove(&row.id);
            }
            if self.collapsed.len() == before {
                return EditPreparation::Unchanged;
            }
        }
        EditPreparation::Expanded
    }

    /// Pass the physical projection to the Textarea without replacing its canonical text.
    pub(super) fn projection(&self) -> (Vec<FoldRange>, Vec<usize>) {
        let mut candidates = Vec::with_capacity(self.rows.len());
        let mut collapsed_starts = Vec::with_capacity(self.collapsed.len());
        for row in &self.rows {
            candidates.push(row.display_range);
            if self.is_collapsed(row.id) {
                collapsed_starts.push(row.display_range.start_line);
            }
        }
        (candidates, collapsed_starts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::platform::app_data::AppDataRoot;

    #[test]
    fn pad_folds_keep_physical_rows_and_reveal_nested_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let source = "# region outer\r\n# region inner\r\nα = 1\r\n# endregion\r\n# endregion\r\nx = 2";
        session.replace_source(source).unwrap();
        let mut folds = PadFolds::default();
        assert!(folds.refresh(&session));
        let basis = session.evaluation_basis().unwrap();
        let outer = folds.rows()[0].id;
        let inner = folds.rows()[1].id;
        let request = |id| FoldRequest {
            basis,
            id,
            collapsed: true,
        };
        assert_eq!(folds.rows()[1].label, "Fold line 2: # region inner");
        let hidden = source.find('α').unwrap();
        assert!(!folds.apply(&session, request(inner), hidden + 1..hidden + 1));
        assert!(!folds.apply(&session, request(inner), hidden..hidden));
        assert!(folds.apply(&session, request(inner), 0..0));
        assert!(folds.apply(&session, request(outer), 0..0));
        assert!(folds.hides_selection(&(hidden..hidden)));
        assert!(folds.hides_selection(&(0..hidden + 'α'.len_utf8())));
        assert!(!folds.hides_selection(&(0..0)));
        assert_eq!(
            folds.projection(),
            (vec![FoldRange::new(0, 5), FoldRange::new(1, 4)], vec![0, 1])
        );
        assert!(folds.reveal(&session, hidden..hidden));
        assert!(folds.projection().1.is_empty());
        assert_eq!(session.source(), Some(source));
    }

    #[test]
    fn pad_folds_accept_eof_and_reject_a_menu_from_an_old_revision() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("# region tail\nx = 1\n# endregion").unwrap();
        let mut folds = PadFolds::default();
        assert!(folds.refresh(&session));
        let request = FoldRequest {
            basis: session.evaluation_basis().unwrap(),
            id: folds.rows()[0].id,
            collapsed: true,
        };
        assert!(folds.apply(&session, request, 0..0));
        assert_eq!(folds.projection(), (vec![FoldRange::new(0, 3)], vec![0]));
        session.replace_source("# region tail\nx = 2\n# endregion").unwrap();
        assert!(!folds.apply(&session, request, 0..0));
        assert!(folds.refresh(&session));
        assert!(folds.is_collapsed(request.id));
    }

    #[test]
    fn pad_folds_expand_line_edits_and_protect_an_unseen_selection() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let source = "# region tail\r\nx = 1\r\n# endregion\r\ny = 2";
        session.replace_source(source).unwrap();
        let mut folds = PadFolds::default();
        assert!(folds.refresh(&session));
        let request = FoldRequest {
            basis: session.evaluation_basis().unwrap(),
            id: folds.rows()[0].id,
            collapsed: true,
        };
        assert!(folds.apply(&session, request, 0..0));
        assert_eq!(
            folds.prepare_boundary_edit(source, 2..2, BoundaryEdit::Backspace),
            EditPreparation::Unchanged,
        );
        let header_end = source.find('\r').unwrap();
        assert_eq!(
            folds.prepare_boundary_edit(source, header_end..header_end, BoundaryEdit::Delete),
            EditPreparation::Expanded,
        );
        assert!(folds.apply(&session, request, 0..0));
        let successor = source.find("y =").unwrap();
        assert_eq!(
            folds.prepare_boundary_edit(source, successor..successor, BoundaryEdit::Backspace),
            EditPreparation::Expanded,
        );
        assert!(folds.apply(&session, request, 0..0));
        for _ in 0..2 {
            assert_eq!(
                folds.prepare_boundary_edit(source, header_end..successor, BoundaryEdit::Enter),
                EditPreparation::ProtectedSelection,
            );
            assert!(folds.is_collapsed(request.id));
        }
        assert!(folds.clear_collapsed());
        assert_eq!(
            folds.prepare_boundary_edit(source, header_end..successor, BoundaryEdit::Enter),
            EditPreparation::Unchanged,
        );
        assert_eq!(session.source(), Some(source));
    }
}
