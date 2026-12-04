use super::*;
use gpui_kit::base::text::TaskToggleEvent;
use multi_launcher::notes_markdown::task_list::parse_task_items;
use std::{collections::BTreeMap, ops::Range};

struct TaskMarker {
    original: Range<usize>,
    projected: Range<usize>,
    checked: bool,
    line: usize,
}

#[derive(Default)]
pub(super) struct TaskMarkers(BTreeMap<usize, TaskMarker>);

impl TaskMarkers {
    pub(super) fn new(source: &str, projected: &str, map: &image_upload::PreviewSourceMap) -> Self {
        Self(parse_task_items(source).into_iter().filter_map(|task| {
            let original = task.marker_byte_range;
            let marker = map.project(original.clone())?;
            let source_marker = source.get(original.clone())?;
            if marker.len() != 3 || projected.get(marker.clone())? != source_marker { return None; }
            Some((marker.start, TaskMarker { original, projected: marker, checked: task.checked, line: task.line_index }))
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

    pub(super) fn with_preview_task_activation(&self, text: TextView, cx: &mut Context<Self>) -> TextView {
        if !self.settings.can_render_interactive_tasks() || !self.preview_ready
            || self.transition_pending || self.pending || self.decision.is_some()
            || self.preview_tasks.0.is_empty()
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
}
