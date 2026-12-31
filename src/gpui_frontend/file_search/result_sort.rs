//! Stock sort preferences and finalized File Search projection.
use super::*;
use multi_launcher::file_search::{
    settings::{FileSearchContentSort as ContentSort, FileSearchFilenameSort as FilenameSort},
    sorting::sort_and_dedup_results,
};

const FILENAME: [(FilenameSort, &str); 8] = [
    (FilenameSort::Relevance, "Relevance"),
    (FilenameSort::FilenameAscending, "Filename \u{2191}"),
    (FilenameSort::FilenameDescending, "Filename \u{2193}"),
    (FilenameSort::FullPathAscending, "Path \u{2191}"),
    (FilenameSort::ModifiedNewest, "Modified newest"),
    (FilenameSort::ModifiedOldest, "Modified oldest"),
    (FilenameSort::SizeLargest, "Size largest"),
    (FilenameSort::SizeSmallest, "Size smallest"),
];
const CONTENT: [(ContentSort, &str); 6] = [
    (ContentSort::DiscoveryOrder, "Discovery"),
    (ContentSort::PathThenLine, "Path then line"),
    (ContentSort::MatchCountDescending, "Match count"),
    (ContentSort::ModifiedNewest, "Modified newest"),
    (ContentSort::FilenameRelevance, "Filename relevance"),
    (ContentSort::LineNumber, "Line number"),
];

/// Sort keys for one streamed content group. Match text is owned by the
/// flattened rows until finalization and moved back into its group for sorting.
pub(super) struct ContentGroup {
    pub(super) file: ContentFileResult,
    pub(super) count: usize,
}

fn content_results(
    groups: Vec<ContentGroup>,
    rows: Vec<ContentRow>,
) -> impl Iterator<Item = SearchResult> {
    let mut matches = rows.into_iter().map(|row| row.found);
    groups
        .into_iter()
        .map(move |ContentGroup { mut file, count }| {
            file.matches = matches.by_ref().take(count).collect();
            debug_assert_eq!(file.matches.len(), count);
            SearchResult::ContentFile(file)
        })
}

pub(super) fn active_sort_changed(
    previous: &request_filters::Criteria,
    current: &request_filters::Criteria,
    kind: SearchKind,
) -> bool {
    match kind {
        SearchKind::Filename => previous.filename_sort != current.filename_sort,
        SearchKind::Content => previous.content_sort != current.content_sort,
    }
}

struct SortIdentity {
    key: FileSearchResultKey,
    content: Option<(PathBuf, ContentMatch)>,
}

impl SortIdentity {
    fn content(row: &ContentRow) -> Self {
        Self {
            key: row.key.clone(),
            content: Some((row.path.clone(), row.found.clone())),
        }
    }

    fn resolve(
        &self,
        indices: &HashMap<FileSearchResultKey, usize>,
        rows: &[ContentRow],
    ) -> Option<usize> {
        let keyed = indices.get(&self.key).copied();
        let Some((path, found)) = &self.content else {
            return keyed;
        };
        let exact = |row: &ContentRow| row.path.as_os_str() == path.as_os_str() && &row.found == found;
        if keyed.and_then(|index| rows.get(index)).is_some_and(exact) {
            return keyed;
        }
        // Deduplication can renumber occurrences. Only accept a unique full
        // match snapshot, never a different line that inherited its old key.
        let mut matching = rows.iter().enumerate().filter(|(_, row)| exact(row));
        let (index, _) = matching.next()?;
        matching.next().is_none().then_some(index)
    }
}

impl FileSearchView {
    fn sort_key(&self, index: usize) -> Option<FileSearchResultKey> {
        match self.kind {
            SearchKind::Filename => {
                self.results
                    .get(index)
                    .map(|result| FileSearchResultKey::Filename {
                        path: PathIdentity::from_path(&result.path),
                    })
            }
            SearchKind::Content => self.content_rows.get(index).map(|row| row.key.clone()),
        }
    }

    fn sort_identity(&self, index: usize) -> Option<SortIdentity> {
        match self.kind {
            SearchKind::Filename => self
                .sort_key(index)
                .map(|key| SortIdentity { key, content: None }),
            SearchKind::Content => self.content_rows.get(index).map(SortIdentity::content),
        }
    }

    pub(super) fn resort_completed_results(&mut self, cx: &mut Context<Self>) {
        if self.active.is_some() && self.coordinator.active_status() == SearchStatus::Completed {
            self.finalize_sorted_results(cx);
        }
    }

    pub(super) fn finalize_sorted_results(&mut self, cx: &mut Context<Self>) {
        self.invalidate_export_projection();
        let selected = self.selected.and_then(|index| self.sort_identity(index));
        let restored = self
            .refinement
            .prior_selection()
            .and_then(|index| self.sort_identity(index));
        let filename_focus: Vec<_> = std::mem::take(&mut self.filename_focus)
            .into_iter()
            .filter_map(|(index, focus)| self.sort_key(index).map(|key| (key, focus)))
            .collect();
        let preview = self.preview_source.as_ref().and_then(|source| {
            let row = self.content_rows.get(source.index)?;
            (source.content_key.as_ref() == Some(&row.key) && source.path.as_os_str() == row.path.as_os_str())
                .then(|| SortIdentity::content(row))
        });
        let group_focus: Vec<_> = std::mem::take(&mut self.content_group_focus)
            .into_iter()
            .filter_map(|(index, focus)| self.content_rows.get(index).map(|row| (SortIdentity::content(row), focus)))
            .collect();
        let mut content_focus = std::mem::take(&mut self.content_focus);
        let content_focus: Vec<_> = self
            .content_rows
            .iter()
            .filter_map(|row| {
                content_focus
                    .remove(&row.key)
                    .map(|focus| (SortIdentity::content(row), focus))
            })
            .collect();
        let mut results: Vec<_> = std::mem::take(&mut self.results)
            .into_iter()
            .map(SearchResult::Filename)
            .collect();
        results.extend(content_results(
            std::mem::take(&mut self.content_groups),
            std::mem::take(&mut self.content_rows),
        ));
        self.content_occurrences.clear();

        let criteria = &self.request_filters.draft;
        for result in sort_and_dedup_results(
            results,
            criteria.filename_sort.into(),
            criteria.content_sort.into(),
        ) {
            match result {
                SearchResult::Filename(row) => self.results.push(row),
                SearchResult::ContentFile(file) => self.content_groups.push(append_content_rows(
                    &mut self.content_rows,
                    &mut self.content_occurrences,
                    file,
                )),
            }
        }
        if self.kind == SearchKind::Content {
            self.content_files = self.content_groups.len();
            self.content_total_matches = self.content_groups.iter().fold(0usize, |count, group| {
                count.saturating_add(group.file.total_matches)
            });
        }
        let indices: HashMap<_, _> = (0..self.row_count())
            .filter_map(|index| self.sort_key(index).map(|key| (key, index)))
            .collect();
        self.filename_focus = filename_focus
            .into_iter()
            .filter_map(|(key, focus)| indices.get(&key).map(|index| (*index, focus)))
            .collect();
        self.content_focus = content_focus
            .into_iter()
            .filter_map(|(identity, focus)| {
                identity
                    .resolve(&indices, &self.content_rows)
                    .and_then(|index| self.content_rows.get(index))
                    .map(|row| (row.key.clone(), focus))
            })
            .collect();
        self.refinement.reorder_results(
            restored.and_then(|identity| identity.resolve(&indices, &self.content_rows)),
            self.kind,
            &self.results,
            &self.content_rows,
        );
        self.retire_explorer();
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.selected = selected
            .and_then(|identity| identity.resolve(&indices, &self.content_rows))
            .filter(|index| self.refinement.position(*index).is_some());
        let visible = self.refinement.count(self.row_count());
        let position = self
            .selected
            .and_then(|index| self.refinement.position(index));
        self.page = position.map_or_else(
            || self.page.min(visible.saturating_sub(1) / MOUNTED_ROWS),
            |position| position / MOUNTED_ROWS,
        );
        if let Some(position) = position {
            let header = usize::from(self.kind == SearchKind::Filename);
            self.results_scroll
                .scroll_to_item(position % MOUNTED_ROWS + header);
        }
        self.content_group_focus = group_focus.into_iter().filter_map(|(identity, focus)| {
            let index = identity.resolve(&indices, &self.content_rows)?;
            Some((self.visible_file_group_heading(index)?, focus))
        }).collect();
        let preview = preview.and_then(|identity| identity.resolve(&indices, &self.content_rows));
        self.remap_sorted_preview(preview, cx);
        if matches!(self.preview_return_role, PreviewReturnRole::FileGroup(_)) {
            if let Some(index) = self.preview_source.as_ref().filter(|source| source.is_file_group())
                .and_then(|source| self.visible_file_group_heading(source.index))
            {
                self.preview_return_role = PreviewReturnRole::FileGroup(index);
            } else {
                self.preview_return_role = PreviewReturnRole::Other;
                if let Some(preview) = self.preview.as_ref() {
                    let focus = self.term.focus_handle(cx);
                    preview.update(cx, |preview, _| preview.retarget_return(focus));
                }
            }
        }
        cx.notify();
    }

    fn remap_sorted_preview(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(previous) = self.preview_source.clone() else {
            if self.preview_host_pending {
                self.retire_preview(cx);
            }
            return;
        };
        let current = index.and_then(|index| {
            let found = self.content_rows.get(index)?.found.clone();
            Some((self.raw_menu_row_receipt(previous.owner, index, previous.is_file_group())?, found))
        });
        if !self.preview_host_pending
            && let Some(child) = self.preview.clone()
            && let Some((current, found)) = current
            && child.update(cx, |child, cx| {
                let remapped = child.remap_sorted_source(&previous, current.clone(), &found);
                if remapped {
                    cx.notify();
                }
                remapped
            })
        {
            self.preview_source = Some(current);
        } else {
            self.retire_preview(cx);
        }
    }

    pub(super) fn change_filename_sort(
        &mut self,
        mount: &utility_mount::MountReceipt,
        painted: FilenameSort,
        desired: FilenameSort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kind != SearchKind::Filename
            || self.request_filters.draft.filename_sort != painted
            || !self.request_filters.loaded
            || !self.form_gesture_current(mount, window, cx)
            || !self.settle_request_filter_inputs(cx)
        {
            return;
        }
        let mut updated = self.request_filters.draft.clone();
        updated.filename_sort = desired;
        self.author_request_filters(updated, cx);
    }

    #[inline(never)]
    pub(super) fn render_result_sort_choices(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = self.rehosting || self.form.picker_pending || !self.request_filters.loaded;
        let mount = self.mount_receipt.clone();
        let controls = match self.kind {
            SearchKind::Filename => {
                let painted = self.request_filters.draft.filename_sort;
                self.radio_options(
                    "file-search-filename-sort", "Filename sort", Axis::Horizontal,
                    &FILENAME, painted, disabled, None, cx,
                    move |view, desired, window, cx| {
                        if view.mode_preferences.filters_expanded() {
                            view.change_filename_sort(&mount, painted, desired, window, cx);
                        }
                    },
                )
            }
            SearchKind::Content => {
                let painted = self.request_filters.draft.content_sort;
                self.radio_options(
                    "file-search-content-sort", "Content sort", Axis::Horizontal,
                    &CONTENT, painted, disabled, None, cx,
                    move |view, desired, window, cx| {
                        if view.mode_preferences.filters_expanded()
                            && view.kind == SearchKind::Content
                            && view.request_filters.draft.content_sort == painted
                            && view.request_filters.loaded
                            && view.form_gesture_current(&mount, window, cx)
                            && view.settle_request_filter_inputs(cx)
                        {
                            let mut updated = view.request_filters.draft.clone();
                            updated.content_sort = desired;
                            view.author_request_filters(updated, cx);
                        }
                    },
                )
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(Label::new("Sort"))
            .child(controls)
            .into_any_element()
    }


}

#[cfg(test)]
mod tests {
    use super::{
        ContentRow, ContentSort, FileSearchResultKey, SearchResult, append_content_rows,
        content_results, sort_and_dedup_results,
    };
    use multi_launcher::file_search::model::{ContentFileResult, ContentMatch};
    use std::{collections::HashMap, path::PathBuf};

    fn group(name: &str, arrivals: usize, total_matches: usize, line: usize) -> ContentFileResult {
        ContentFileResult {
            path: PathBuf::from(name),
            file_name: name.into(),
            modified: None,
            filename_relevance: None,
            arrival_index: arrivals,
            total_matches,
            matches: vec![ContentMatch::new(line, "needle".into(), 0, 6)],
            truncated: false,
        }
    }

    #[test]
    fn file_search_sort_remap_checks_payload_when_dedup_reassigns_occurrences() {
        let mut rows = Vec::new();
        let mut counts = HashMap::new();
        let first = group("overlap.txt", 1, 1, 5);
        let duplicate = first.clone();
        let mut different = group("overlap.txt", 3, 1, 5);
        different.matches[0].line = "other!".into();
        let groups = vec![
            append_content_rows(&mut rows, &mut counts, first),
            append_content_rows(&mut rows, &mut counts, duplicate),
            append_content_rows(&mut rows, &mut counts, different),
        ];
        let old_duplicate = super::SortIdentity::content(&rows[1]);
        let old_different = super::SortIdentity::content(&rows[2]);
        let sorted = sort_and_dedup_results(
            content_results(groups, std::mem::take(&mut rows)).collect(),
            super::FilenameSort::Relevance.into(),
            ContentSort::DiscoveryOrder.into(),
        );
        counts.clear();
        for result in sorted {
            let SearchResult::ContentFile(file) = result else {
                panic!("expected content");
            };
            append_content_rows(&mut rows, &mut counts, file);
        }
        let indices: HashMap<FileSearchResultKey, usize> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.key.clone(), index))
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(indices.get(&old_duplicate.key), Some(&1));
        assert_eq!(old_duplicate.resolve(&indices, &rows), Some(0));
        assert_eq!(old_different.resolve(&indices, &rows), Some(1));
        let mut obsolete = old_different;
        obsolete.content.as_mut().unwrap().1.line = "obsolete".into();
        assert_eq!(obsolete.resolve(&indices, &rows), None);
    }

    #[test]
    fn file_search_sort_keeps_content_occurrence_and_can_restore_discovery_order() {
        let mut rows: Vec<ContentRow> = Vec::new();
        let mut counts = HashMap::new();
        let groups = vec![
            append_content_rows(&mut rows, &mut counts, group("z.txt", 1, 2, 5)),
            append_content_rows(&mut rows, &mut counts, group("a.txt", 2, 4, 7)),
        ];
        let selected: FileSearchResultKey = rows[0].key.clone();
        assert!(groups.iter().all(|group| group.file.matches.is_empty()));
        let mut groups = sort_and_dedup_results(
            content_results(groups, std::mem::take(&mut rows)).collect(),
            super::FilenameSort::Relevance.into(),
            ContentSort::MatchCountDescending.into(),
        );
        counts.clear();
        let rebuilt: Vec<_> = groups
            .drain(..)
            .map(|result| match result {
                SearchResult::ContentFile(file) => {
                    append_content_rows(&mut rows, &mut counts, file)
                }
                _ => panic!("expected a Content result"),
            })
            .collect();
        assert_eq!(rows[0].path, PathBuf::from("a.txt"));
        assert_eq!(rows.iter().position(|row| row.key == selected), Some(1));
        let discovery = sort_and_dedup_results(
            content_results(rebuilt, rows).collect(),
            super::FilenameSort::Relevance.into(),
            ContentSort::DiscoveryOrder.into(),
        );
        assert!(
            matches!(&discovery[0], SearchResult::ContentFile(file) if file.path == PathBuf::from("z.txt"))
        );
    }
}
