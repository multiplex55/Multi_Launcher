//! Virtualized, read-only preview rows with a separately scrollable horizontal viewport.
use super::*;

fn visible_lines(offset: Pixels, height: Pixels, count: usize) -> (usize, usize) {
    let height = f32::from(height);
    let height = if height > 0.0 { height } else { PREVIEW_HEIGHT };
    let page = ((height / PREVIEW_ROW_HEIGHT).floor() as usize).max(1);
    let first = ((-f32::from(offset) / PREVIEW_ROW_HEIGHT).floor().max(0.0) as usize)
        .min(count.saturating_sub(1));
    (first, page)
}

fn last_visible_line(offset: Pixels, height: Pixels, count: usize) -> usize {
    let height = f32::from(height);
    let height = if height > 0.0 { height } else { PREVIEW_HEIGHT };
    let bottom = (-f32::from(offset)).max(0.0) + height;
    ((bottom / PREVIEW_ROW_HEIGHT).ceil() as usize).min(count).saturating_sub(1)
}

fn preview_text_width(window: &Window, text: &str) -> f32 {
    if text.is_empty() { return 0.0; }
    let run = TextRun {
        len: text.len(),
        font: gpui_kit::font("Consolas"),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text.to_owned().into(), px(PREVIEW_TEXT_SIZE), &[run], None).width.as_f32()
}

fn measured_line_width(line: &PreviewLine, column: usize, measure: impl Fn(&str) -> f32) -> f32 {
    line_segments(line, column).iter().map(|(text, _)| measure(text)).sum()
}

impl FileSearchPreview {
    pub(super) fn measure_preview_width(&mut self, window: &Window) {
        let PreviewLoadingState::Loaded { request_id, preview } = &self.state.state else { return; };
        let Some(last_line) = preview.lines.last() else { return; };
        let (first, _) = self.visible_lines(preview.lines.len());
        let last = {
            let state = self.lines_scroll.0.borrow();
            last_visible_line(state.base_handle.offset().y, state.base_handle.bounds().size.height, preview.lines.len())
        };
        let measurement = (*request_id, self.column_offset, first, last);
        if self.width_measurement == Some(measurement) { return; }
        let gutter = preview_text_width(window, &last_line.line_number.to_string()) + 8.0;
        // Measure the same text runs that the visible rows render, including
        // fallback glyphs and expanded tabs. Keep the widest observed row as
        // the user scrolls, until the column or preview changes.
        let width = preview.lines.iter().skip(first.saturating_sub(2))
            .take(last.saturating_add(3).saturating_sub(first.saturating_sub(2)))
            .map(|line| measured_line_width(line, self.column_offset, |text| preview_text_width(window, text)))
            .fold(0.0_f32, f32::max);
        self.gutter_width = gutter;
        self.measured_width = self.measured_width.max(gutter + width + 4.0);
        self.width_measurement = Some(measurement);
    }

    pub(super) fn visible_lines(&self, count: usize) -> (usize, usize) {
        let state = self.lines_scroll.0.borrow();
        visible_lines(state.base_handle.offset().y, state.base_handle.bounds().size.height, count)
    }

    #[inline(never)]
    pub(super) fn render_lines(&self, line_count: usize, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let width = self.measured_width.max(self.gutter_width);
        let gutter = self.gutter_width;
        let height = (line_count as f32 * PREVIEW_ROW_HEIGHT).min(PREVIEW_HEIGHT);
        let rows = gpui_kit::uniform_list("file-search-preview-rows", line_count, move |range, _, app| {
            let Some(owner) = owner.upgrade() else { return Vec::new(); };
            let view = owner.read(app);
            let PreviewLoadingState::Loaded { preview, .. } = &view.state.state else { return Vec::new(); };
            range.filter_map(|index| {
                let line = preview.lines.get(index)?;
                let mut row = div().id(("file-search-preview-line", index))
                    .h(px(PREVIEW_ROW_HEIGHT)).w_full().flex().items_center()
                    .font_family("Consolas").text_size(px(PREVIEW_TEXT_SIZE)).whitespace_nowrap()
                    .child(div().w(px(gutter)).flex_shrink_0().child(line.line_number.to_string()));
                for (text, matched) in line_segments(line, view.column_offset) {
                    row = row.child(div().flex_shrink_0().when(matched, |segment| segment.bg(rgb(0x8d6b13))).child(text));
                }
                Some(row.into_any_element())
            }).collect::<Vec<_>>()
        }).track_scroll(&self.lines_scroll).w_full().min_w(px(width)).h(px(height));
        let receipt = self.action_receipt();
        let (first, _) = self.visible_lines(line_count);
        let last = {
            let state = self.lines_scroll.0.borrow();
            last_visible_line(state.base_handle.offset().y, state.base_handle.bounds().size.height, line_count)
        };
        let range = match &self.state.state {
            PreviewLoadingState::Loaded { preview, .. } => {
                let start = preview.lines.get(first).map_or(0, |line| line.line_number);
                let end = preview.lines.get(last)
                    .map_or(start, |line| line.line_number);
                format!("Lines {start}–{end} · {line_count} loaded · Column {}", self.column_offset + 1)
            }
            _ => String::new(),
        };
        let scrollbar = gpui_kit::component::scroll::Scrollbar::vertical(&self.lines_scroll).viewport_from_layout();
        div().id("file-search-preview-lines")
            .flex().flex_col().min_w_0()
            .child(Label::new(range).id("file-search-preview-visible-range"))
            .child(div().id("file-search-preview-viewport-shell").relative().w_full().min_w_0()
                .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                .on_mouse_up(MouseButton::Left, cx.listener(|_, _, _, cx| cx.notify()))
                .child(div().id("file-search-preview-viewport").w_full().min_w_0().overflow_x_scroll()
                .track_scroll(&self.scroll)
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| {
                    if view.scope_current() && view.action_is_current(&receipt)
                        && view.host() == window.window_handle().window_id() && !window.has_active_dialog(cx)
                    {
                        view.focus(window, cx);
                    }
                }))
                .child(rows)
                .horizontal_scrollbar(&self.scroll))
                .child(div().absolute().inset_0().child(scrollbar)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{last_visible_line, measured_line_width, visible_lines};
    use gpui_kit::px;
    use multi_launcher::file_search::preview::{PreviewLine, PreviewMatchRange};

    #[test]
    fn viewport_tracks_wheel_offset_and_handles_short_or_empty_documents() {
        assert_eq!(visible_lines(px(0.0), px(0.0), 0), (0, 16));
        assert_eq!(visible_lines(px(-440.0), px(360.0), 100), (20, 16));
        assert_eq!(visible_lines(px(-451.0), px(220.0), 100), (20, 10));
        assert_eq!(visible_lines(px(-440.0), px(220.0), 3), (2, 10));
        assert_eq!(last_visible_line(px(-440.0), px(220.0), 100), 29);
        assert_eq!(last_visible_line(px(-451.0), px(220.0), 100), 30);
        assert_eq!(last_visible_line(px(-461.0), px(360.0), 100), 37);
        assert_eq!(last_visible_line(px(0.0), px(360.0), 7), 6);
    }

    #[test]
    fn measured_width_uses_rendered_glyphs_and_expanded_tabs_at_the_tail() {
        let line = PreviewLine {
            line_number: 1,
            text: format!("{}a\t界\tz", "x".repeat(240)),
            match_ranges: vec![PreviewMatchRange { start_column: 242, end_column: 243 }],
        };
        let segments = super::line_segments(&line, 240);
        assert_eq!(segments, vec![("…".into(), false), ("a".into(), false),
            ("   ".into(), true), ("界 z".into(), false)]);
        let width = measured_line_width(&line, 240, |text| {
            text.chars().map(|ch| if ch == '界' { 20.0 } else { 7.0 }).sum()
        });
        assert_eq!(width, 7.0 + 7.0 + 21.0 + 20.0 + 7.0 + 7.0);
    }
}
