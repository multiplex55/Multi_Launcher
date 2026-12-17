use super::*;
use gpui_kit::base::text::{TaskRowStyle, TaskToggleEvent};
use multi_launcher::notes_markdown::task_list::{parse_task_items, task_label_source_range};
use std::{collections::BTreeMap, ops::Range};

struct TaskMarker {
    original: Range<usize>,
    projected: Range<usize>,
    checked: bool,
    line: usize,
    text: Range<usize>,
    indent: usize,
}

#[derive(Default)]
pub(super) struct TaskMarkers(BTreeMap<usize, TaskMarker>);

impl TaskMarkers {
    pub(super) fn new(source: &str, projected: &str, map: &image_upload::PreviewSourceMap) -> Self {
        Self(parse_task_items(source).into_iter().filter_map(|task| {
            let text = task_label_source_range(source, &task)?;
            let original = task.marker_byte_range;
            let marker = map.project(original.clone())?;
            let source_marker = source.get(original.clone())?;
            if marker.len() != 3 || projected.get(marker.clone())? != source_marker { return None; }
            Some((marker.start, TaskMarker {
                original, projected: marker, checked: task.checked, line: task.line_index,
                text, indent: task.indent,
            }))
        }).collect())
    }

    fn checked_target(&self, marker: Range<usize>, item: Range<usize>, desired: bool) -> Option<&TaskMarker> {
        let target = self.0.get(&marker.start)?;
        (target.projected == marker && item.start <= marker.start && marker.end <= item.end
            && target.checked != desired).then_some(target)
    }

    fn target(&self, event: &TaskToggleEvent) -> Option<&TaskMarker> {
        self.checked_target(event.marker_range(), event.item_range(), event.checked())
    }

    fn row_style(&self, marker: Range<usize>) -> Option<TaskRowStyle> {
        let task = self.0.get(&marker.start)?;
        (task.projected == marker).then_some(TaskRowStyle {
            indent: px(task.indent as f32 * 8.), checkbox_size: px(14.), checkbox_gap: px(4.),
        })
    }

    /// Joins the renderer-resolved marker for `projected` to the exact source
    /// task. The renderer owns task boundaries; the physical label range stays
    /// the compatibility check for single-line label matches.
    pub(super) fn marker_for_visible_match(
        &self,
        source: &Range<usize>,
        projected: &Range<usize>,
        parsed_marker: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        if source.is_empty() || projected.is_empty() { return None; }
        let marker = parsed_marker?;
        let (_, nearest) = self.0.range(..=projected.start).next_back()?;
        let task = self.0.get(&marker.start)?;
        let source_is_label = nearest.text.start <= source.start && source.end <= nearest.text.end;
        (task.projected == marker && marker.end <= projected.start
            && (!source_is_label || nearest.projected == marker))
            .then_some(marker)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Receipt {
    window: WindowId,
    presentation: u64,
    link: u64,
    parse: usize,
    fold: u64,
}

impl NoteEditor {
    fn task_preview_receipt(&self, cx: &App) -> Receipt {
        Receipt {
            window: self.host.window_id(),
            presentation: self.presentation_epoch,
            link: self.link_revision.load(Ordering::Acquire),
            parse: self.preview.read(cx).committed_parse_revision(),
            fold: self.section_projection_revision(),
        }
    }

    pub(super) fn with_preview_tasks(&self, text: TextView, cx: &mut Context<Self>) -> TextView {
        if !self.settings.task_lists_enabled || !self.preview_ready || self.preview_tasks.0.is_empty()
        { return text; }
        let row_marks = self.preview_tasks.clone();
        let text = text.task_row_style(move |marker| row_marks.row_style(marker));
        if !self.settings.can_render_interactive_tasks()
            || self.transition_pending || self.pending || self.decision.is_some()
        { return text; }
        let receipt = self.task_preview_receipt(cx);
        let marks = self.preview_tasks.clone();
        let owner = cx.entity().downgrade();
        let mount = self.mount.clone();
        text.on_eligible_task_toggle(
            move |event| marks.target(event).map(|target| format!("Task on line {}", target.line + 1).into()),
            move |event, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.apply_preview_task(receipt, event, window, cx);
                    }
                });
            },
        )
    }

    fn apply_preview_task(&mut self, receipt: Receipt, event: &TaskToggleEvent, window: &mut Window, cx: &mut Context<Self>) {
        if receipt != self.task_preview_receipt(cx) || receipt.window != window.window_handle().window_id()
            || !self.settings.can_render_interactive_tasks() || self.mode == NoteViewMode::Edit
            || !self.preview_ready || self.pending || self.decision.is_some() || !self.current(window, cx)
            || self.preview.read(cx).rendered_text().source() != self.preview_projection.as_ref()
        { return; }
        let Some(target) = self.preview_tasks.target(event) else { return; };
        let range = target.original.clone();
        let (checked, replacement) = if event.checked() { (false, "[x]") } else { (true, "[ ]") };
        self.body.update(cx, |body, cx| {
            let source = body.value();
            if source != self.preview_source { return; }
            let current = match source.get(range.clone()) {
                Some("[ ]") => false,
                Some("[x]" | "[X]") => true,
                _ => return,
            };
            if current == checked {
                body.replace_ascii_range_preserving_selection(range, replacement, window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::TaskMarkers;
    use crate::gpui_frontend::note_editor::image_upload::project_note_preview_with_source_map;

    #[test]
    fn projected_task_markers_keep_exact_duplicate_unicode_crlf_occurrences() {
        let source = "[[別のノート]] ![写真](assets/a.png)\r\n\r\n- [ ] 同じ\r\n* [X] 同じ\r\n+ [ ] 同じ\r\n1. [x] 同じ\r\n\r\n```\r\n- [ ] code\r\n```";
        let (projected, map) = project_note_preview_with_source_map(source, "current", true);
        let marks = TaskMarkers::new(source, &projected, &map);
        assert_eq!(marks.0.len(), 2);
        let check = |item: &str, marker: &str, desired| {
            let item_start = projected.find(item).unwrap();
            let marker_start = item_start + item.find(marker).unwrap();
            let task = marks.checked_target(marker_start..marker_start + 3, item_start..item_start + item.len(), desired).unwrap();
            assert_eq!(&source[task.original.clone()], marker);
            assert_eq!(task.original.start, source.find(item).unwrap() + item.find(marker).unwrap());
            assert!(marks.checked_target(marker_start..marker_start + 3, item_start..item_start + item.len(), !desired).is_none());
            assert!(marks.checked_target(marker_start..marker_start + 2, item_start..item_start + item.len(), desired).is_none());
            assert!(marks.checked_target(marker_start..marker_start + 3, item_start..item_start + 1, desired).is_none());
        };
        check("- [ ] 同じ", "[ ]", true);
        check("* [X] 同じ", "[X]", false);
    }

    #[test]
    fn task_marker_projection_rejects_cap_tail_and_stale_same_state_requests() {
        let source = format!("- [x] visible\n\n{}\n\n- [ ] beyond cap", "é".repeat(80_000));
        let (projected, map) = project_note_preview_with_source_map(&source, "current", false);
        let marks = TaskMarkers::new(&source, &projected, &map);
        assert_eq!(marks.0.len(), 1);
        assert!(marks.checked_target(2..5, 0..13, true).is_none());
        assert!(marks.checked_target(2..5, 0..13, false).is_some());
    }

    #[test]
    fn checked_task_row_metadata_targets_exact_text_of_repeated_labels() {
        let source = "[[Other]]\r\n\r\n- [ ] 同じ\r\n  * [x] 同じ\r\n\r\n同じ outside";
        let (projected, map) = project_note_preview_with_source_map(source, "current", false);
        let marks = TaskMarkers::new(source, &projected, &map);
        let targets: Vec<_> = source.match_indices("同じ").filter_map(|(start, word)| {
            let authored = start..start + word.len();
            let projected_match = map.project(authored.clone()).unwrap();
            let parsed_marker = marks.0.values().find(|task| {
                task.text.start <= authored.start && authored.end <= task.text.end
            }).map(|task| task.projected.clone());
            marks.marker_for_visible_match(&authored, &projected_match, parsed_marker)
        }).collect();
        assert_eq!(targets.len(), 2);
        assert_ne!(targets[0], targets[1]);
        assert_eq!(&projected[targets[0].clone()], "[ ]");
        assert_eq!(&projected[targets[1].clone()], "[x]");
        assert_eq!(marks.row_style(targets[0].clone()).unwrap().indent, gpui_kit::px(0.));
        assert_eq!(marks.row_style(targets[1].clone()).unwrap().indent, gpui_kit::px(16.));
        let marker = source.find("[x]").unwrap();
        assert_eq!(marks.marker_for_visible_match(&(marker..marker + 3), &targets[1], None), None);
        assert!(marks.row_style(targets[1].start..targets[1].end - 1).is_none());
    }

    #[test]
    fn task_softbreak_find_mapping_uses_only_the_renderer_supported_row() {
        let source = "- [ ] First\n  soft α\n\n  later α\n- [x] Second\n  soft β\n\n  later β\n\noutside";
        let (projected, map) = project_note_preview_with_source_map(source, "current", false);
        let marks = TaskMarkers::new(source, &projected, &map);
        let marker = |needle: &str| {
            let start = projected.find(needle).unwrap();
            start..start + 3
        };
        let map_match = |needle: &str| {
            let start = source.find(needle).unwrap();
            let authored = start..start + needle.len();
            let visible = map.project(authored.clone()).unwrap();
            (authored, visible)
        };

        let (first_source, first_visible) = map_match("soft α");
        let first_marker = marker("[ ]");
        assert_eq!(
            marks.marker_for_visible_match(&first_source, &first_visible, Some(first_marker.clone())),
            Some(first_marker.clone()),
        );
        let (second_source, second_visible) = map_match("soft β");
        let second_marker = marker("[x]");
        assert_eq!(
            marks.marker_for_visible_match(&second_source, &second_visible, Some(second_marker.clone())),
            Some(second_marker.clone()),
        );
        assert_ne!(first_marker, second_marker);

        let (later_first_source, later_first_visible) = map_match("later α");
        assert_eq!(
            marks.marker_for_visible_match(&later_first_source, &later_first_visible, None),
            None,
            "later task paragraphs must retain the whole-block fallback",
        );
        let (later_second_source, later_second_visible) = map_match("later β");
        assert_eq!(
            marks.marker_for_visible_match(&later_second_source, &later_second_visible, None),
            None,
        );

        let (outside_source, outside_visible) = map_match("outside");
        assert_eq!(
            marks.marker_for_visible_match(&outside_source, &outside_visible, None),
            None,
            "an ordinary paragraph must keep the whole-block Find fallback",
        );
    }
}
