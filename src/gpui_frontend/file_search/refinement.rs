use super::*;
use multi_launcher::file_search::matching::ResultRefinement;

#[derive(Default)]
pub(super) struct Refinement {
    query: ResultRefinement,
    filtered: Vec<usize>,
    restore_selection: Option<usize>,
    revision: u64,
}

impl Refinement {
    pub(super) fn prior_selection(&self) -> Option<usize> {
        self.restore_selection
    }

    pub(super) fn reorder_results(
        &mut self, restored_selection: Option<usize>, kind: SearchKind,
        filename: &[FilenameResult], content: &[ContentRow],
    ) {
        self.revision = self.revision.wrapping_add(1);
        self.restore_selection = restored_selection;
        self.filtered.clear();
        self.append(0, kind, filename, content);
    }

    pub(super) fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn count(&self, count: usize) -> usize {
        if self.active() {
            self.filtered.len()
        } else {
            count
        }
    }

    pub(super) fn position(&self, index: usize) -> Option<usize> {
        if self.active() {
            self.filtered.binary_search(&index).ok()
        } else {
            Some(index)
        }
    }

    pub(super) fn original_index(&self, position: usize) -> usize {
        if self.active() {
            self.filtered[position]
        } else {
            position
        }
    }

    pub(super) fn rendered_index_matches(
        &self,
        revision: u64,
        position: usize,
        index: usize,
    ) -> bool {
        self.revision == revision && self.position(index) == Some(position)
    }

    pub(super) fn reset_results(&mut self) {
        self.restore_selection = None;
        self.filtered.clear();
    }

    fn set_query(&mut self, query: ResultRefinement, selected: Option<usize>) -> bool {
        if self.query == query {
            return false;
        }
        if !self.active() && !query.is_empty() {
            self.restore_selection = selected;
        }
        self.query = query;
        self.revision = self.revision.wrapping_add(1);
        self.filtered.clear();
        true
    }

    fn apply_selection(&mut self, selected: Option<usize>) -> Option<usize> {
        if self.active() {
            selected.filter(|index| self.position(*index).is_some())
        } else {
            self.restore_selection.take().or(selected)
        }
    }

    pub(super) fn append(
        &mut self,
        start: usize,
        kind: SearchKind,
        filename: &[FilenameResult],
        content: &[ContentRow],
    ) {
        if self.active() {
            match kind {
                SearchKind::Filename => {
                    self.filtered
                        .extend(filename.iter().enumerate().skip(start).filter_map(
                            |(index, row)| {
                                let parent = row
                                    .parent_directory
                                    .as_ref()
                                    .map(|parent| parent.display().to_string())
                                    .unwrap_or_default();
                                self.query
                                    .filename_matches(
                                        &row.file_name,
                                        &parent,
                                        &row.path,
                                        row.kind,
                                        row.match_quality,
                                    )
                                    .then_some(index)
                            },
                        ))
                }
                SearchKind::Content => {
                    self.filtered
                        .extend(content.iter().enumerate().skip(start).filter_map(
                            |(index, row)| {
                                self.query
                                    .content_matches(&row.path, &row.found)
                                    .then_some(index)
                            },
                        ))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContentMatch, ContentRow, FileSearchResultKey, MOUNTED_ROWS, PathBuf, PathIdentity,
        Refinement, ResultRefinement, SearchKind,
    };

    fn content_row(index: usize, line: String) -> ContentRow {
        let path = PathBuf::from("test corpus/fixture.txt");
        let found = ContentMatch::new(index + 1, line, 0, 1);
        ContentRow {
            key: FileSearchResultKey::Content {
                path: PathIdentity::from_path(&path),
                line_number: found.line_number,
                byte_start: found.byte_start,
                byte_end: found.byte_end,
                occurrence: 0,
            },
            path,
            found,
            heading: "fixture.txt".into(),
            group_start: 0,
        }
    }

    #[test]
    fn refinement_projects_original_indices_before_paging_and_appends_streamed_matches() {
        let mut rows: Vec<_> = (0..4 * MOUNTED_ROWS)
            .map(|index| content_row(index, if index % 2 == 0 { "keep" } else { "drop" }.into()))
            .collect();
        let mut refinement = Refinement::default();
        assert!(refinement.set_query(ResultRefinement::new("  KEEP "), None));
        refinement.append(0, SearchKind::Content, &[], &rows);
        assert_eq!(refinement.count(rows.len()), 2 * MOUNTED_ROWS);
        assert_eq!(refinement.original_index(MOUNTED_ROWS), 2 * MOUNTED_ROWS);
        let old_count = rows.len();
        rows.push(content_row(old_count, format!("{}keep", "x".repeat(400))));
        refinement.append(old_count, SearchKind::Content, &[], &rows);
        assert_eq!(refinement.original_index(2 * MOUNTED_ROWS), old_count);
        assert_eq!(rows.len(), 4 * MOUNTED_ROWS + 1);
    }

    #[test]
    fn refinement_clear_restores_exact_selection_without_reviving_rendered_rows() {
        let rows = [
            content_row(0, "Alpha".into()),
            content_row(1, "Beta".into()),
        ];
        let mut refinement = Refinement::default();
        let old_revision = refinement.revision();
        assert!(refinement.rendered_index_matches(old_revision, 0, 0));
        assert!(refinement.set_query(ResultRefinement::new("beta"), Some(0)));
        refinement.append(0, SearchKind::Content, &[], &rows);
        assert_eq!(refinement.apply_selection(Some(0)), None);
        assert_eq!(refinement.apply_selection(Some(1)), Some(1));
        assert!(refinement.rendered_index_matches(refinement.revision(), 0, 1));
        assert!(!refinement.rendered_index_matches(old_revision, 0, 0));
        assert!(refinement.set_query(ResultRefinement::default(), Some(1)));
        assert_eq!(refinement.apply_selection(Some(1)), Some(0));
        assert!(!refinement.rendered_index_matches(old_revision, 0, 0));

        assert!(refinement.set_query(ResultRefinement::new("beta"), None));
        refinement.append(0, SearchKind::Content, &[], &rows);
        assert!(refinement.set_query(ResultRefinement::default(), Some(1)));
        assert_eq!(refinement.apply_selection(Some(1)), Some(1));
    }
}

pub(super) fn input(window: &mut Window, cx: &mut Context<FileSearchView>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("Filter current results"))
}

impl FileSearchView {
    pub(super) fn replace_refinement_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.filter.clone();
        let value = previous.read(cx).value().to_string();
        let next = input(window, cx);
        next.update(cx, |input, cx| input.set_value(value, window, cx));
        let source = previous.read(cx);
        let destination = next.read(cx);
        let transfer = source
            .preflight_transfer_to(destination)
            .and_then(|receipt| source.validate_transfer_to(destination, receipt));
        let transferred = transfer.and_then(|receipt| {
            previous.update(cx, |source, cx| {
                next.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, receipt, cx)
                })
            })
        });
        if let Err(error) = transferred {
            tracing::warn!(
                ?error,
                "File Search result filter could not transfer native editing history"
            );
        }
        if self.rehosting {
            next.update(cx, |input, cx| input.set_readonly(true, cx));
        }
        self.filter = next;
    }

    pub(super) fn subscribe_refinement(&self, cx: &mut Context<Self>) -> Subscription {
        let mount = self.mount_receipt.clone();
        cx.subscribe(&self.filter, move |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && mount.is_current()
                && view.open
                && !view.rehosting
                && !view.form.picker_pending
                && !view.validating
            {
                let query = ResultRefinement::new(input.read(cx).value().as_str());
                view.apply_refinement(query, cx);
                cx.notify();
            }
        })
    }

    pub(super) fn reset_refinement_before_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.apply_refinement(ResultRefinement::default(), cx);
    }

    fn apply_refinement(&mut self, query: ResultRefinement, cx: &mut Context<Self>) {
        if !self.refinement.set_query(query, self.selected) {
            return;
        }
        // The same selected row can survive a change to its mounted projection.
        self.retire_explorer();
        self.invalidate_export_projection();
        self.refinement
            .append(0, self.kind, &self.results, &self.content_rows);
        let selected = self.refinement.apply_selection(self.selected);
        let page = selected
            .and_then(|index| self.refinement.position(index))
            .map_or(0, |index| index / MOUNTED_ROWS);
        self.set_refined_selection(selected, cx);
        self.page = page;
        self.results_scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn render_result_refinement(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let disabled = self.rehosting || self.form.picker_pending || self.validating;
        let can_clear = !self.filter.read(cx).value().is_empty();
        div()
            .flex()
            .gap_2()
            .items_center()
            .child(Label::new("Filter"))
            .child(
                div().min_w(px(0.0)).w(px(280.0)).child(
                    self.jump_input(Input::new(&self.filter)
                        .aria_label("Filter current results")
                        .readonly(disabled), "filter", "Filter current results", &self.filter, !disabled, cx),
                ),
            )
            .child(
                self.jump_button(Button::new("file-search-clear-refinement")
                    .label("Clear")
                    .tab_stop(true)
                    .disabled(disabled || !can_clear)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.form_gesture_current(&mount, window, cx) && !view.validating {
                            view.reset_refinement_before_search(window, cx);
                        }
                    })), "clear-filter", "Clear filter", !disabled && can_clear, cx),
            )
            .into_any_element()
    }
}
