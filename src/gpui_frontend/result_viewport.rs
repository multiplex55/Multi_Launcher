//! Retained variable-height viewport for Search. Kit requests visual rows;
//! activation, context menus and Jump keep absolute result identities.
use super::*;
use multi_launcher::gui::theme::{SemanticPalette, ThemeMetrics};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LauncherScales {
    query: f32,
    list: f32,
}

impl LauncherScales {
    pub(super) fn new(query: Option<f32>, list: Option<f32>) -> Self {
        Self { query: 1.0, list: 1.0 }.updated(query, list)
    }

    fn updated(self, query: Option<f32>, list: Option<f32>) -> Self {
        let valid = |scale: &f32| (0.5..=5.0).contains(scale);
        Self {
            query: query.filter(valid).unwrap_or(self.query),
            list: list.filter(valid).unwrap_or(self.list),
        }
    }

    fn scaled(mut metrics: ThemeMetrics, factor: f32) -> ThemeMetrics {
        // Mirror egui's scoped scale_ui: font sizes, interaction height and
        // item spacing change, while panel padding and border widths stay put.
        metrics.body_text_size *= factor;
        metrics.small_text_size *= factor;
        metrics.heading_text_size *= factor;
        metrics.line_height *= factor;
        metrics.row_min_height *= factor;
        metrics.item_spacing_x *= factor;
        metrics.item_spacing_y *= factor;
        metrics
    }

    pub(super) fn query_metrics(self, base: ThemeMetrics) -> ThemeMetrics {
        let mut metrics = Self::scaled(base, self.query);
        if self.query != 1.0 {
            // The compact 28-point field includes four fixed frame points.
            metrics.row_min_height = 4.0 + (base.row_min_height - 4.0) * self.query;
            metrics.button_padding_x = (base.button_padding_x * self.query).round();
        }
        metrics
    }

    pub(super) fn query_inset(self, metrics: ThemeMetrics, field_width: f32) -> f32 {
        let margin = if self.query == 1.0 { metrics.button_padding_x } else {
            metrics.button_padding_x.min((field_width.max(0.0) * 0.2).round())
        };
        (margin - metrics.stroke_width).max(0.0)
    }
}

pub(super) const GRID_MIN_HEIGHT: f32 = 44.0;

#[derive(Clone, Copy, PartialEq)]
struct Frame {
    generation: u64,
    layout: ResolvedQueryResultsLayout,
    count: usize,
    width: f32,
    height: Pixels,
    scale: f32,
    list_scale: f32,
    metrics: ThemeMetrics,
    full_folder_path: bool,
}

impl Frame {
    fn rows(self) -> usize { self.layout.row_count(self.count) }

    fn scaled_grid(self) -> bool { self.layout.grid && self.list_scale != 1.0 }

    // Stock ensure_grid sets these gaps independently of scaled text spacing.
    fn column_gap(self) -> f32 { if self.scaled_grid() { 8.0 } else { self.metrics.item_spacing_x } }
    fn row_gap(self) -> f32 { if self.scaled_grid() { 6.0 } else { self.metrics.item_spacing_y } }

    fn height_cap(self) -> Pixels {
        let metrics = self.metrics;
        if self.scaled_grid() {
            let text = 2.0 * (metrics.line_height + metrics.panel_padding) + metrics.item_spacing_y;
            return self.height.max(px(text.max(GRID_MIN_HEIGHT).max(metrics.row_min_height) + self.row_gap()));
        }
        let cell = if self.layout.grid {
            // One label, one description and the Grid cell's vertical padding.
            2.0 * (metrics.line_height + metrics.panel_padding)
        } else {
            metrics.row_min_height
        };
        // Grid separates its two lines. A compact List starts with a gap.
        let gap = if self.layout.grid { self.row_gap() } else { metrics.item_spacing_y / self.list_scale };
        self.height.max(px(cell + gap))
    }

    fn indices(self, row: usize) -> std::ops::Range<usize> {
        let columns = if self.layout.grid { self.layout.columns.max(1) } else { 1 };
        let first = row.saturating_mul(columns);
        first..first.saturating_add(columns).min(self.count)
    }
}

#[derive(Default)]
pub(super) struct ResultViewport {
    current: Option<(Frame, ListState)>,
    restore: Option<ListOffset>,
    reveal: Option<usize>,
    measured_height: Option<Pixels>,
}

fn available_height(root: Bounds<Pixels>, offset: Pixels, list_top: Pixels) -> Pixels {
    // Measure in unscrolled root coordinates. Scrolling the outer panels must
    // not grow the inner viewport or change the point where the wheel hands off.
    let preceding = (list_top - offset - root.top()).max(px(0.0));
    (root.size.height - preceding).max(px(0.0))
}

fn outer_reveal_offset(root: Bounds<Pixels>, offset: Pixels, list: Bounds<Pixels>, maximum: Pixels) -> Pixels {
    // Anchor only the minimum result region beneath the pinned header. If the
    // root is even shorter than that region, keep the row's label visible.
    let unscrolled_top = list.top() - offset;
    let visible_height = list.size.height.min(root.size.height);
    (root.bottom() - unscrolled_top - visible_height).clamp(-maximum, px(0.0))
}

impl RootWindow {
    pub(super) fn apply_launcher_scales(&mut self, query: Option<f32>, list: Option<f32>, cx: &mut Context<Self>) {
        let updated = self.launcher_scales.updated(query, list);
        if updated == self.launcher_scales { return; }
        self.launcher_scales = updated;
        self.fresh_search_enter = None;
        self.retire_search_jump_mode();
        self.retire_dashboard_pinned_jump();
        // A publisher retained by the old layout must not publish its bounds
        // into the replacement frame, even though the result generation stays.
        self.search_jump_geometry_frame = Rc::default();
        if let Some(row) = self.launcher_results.selected_scroll_child() {
            self.launcher_results_scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    pub(super) fn reveal_search_result(&mut self, row: usize) {
        if !self.launcher_results_scroll.needs_outer_scroll() {
            self.root_scroll.scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM);
        }
        self.launcher_results_scroll.scroll_to_item(row);
    }
}

impl ResultViewport {
    pub(super) fn needs_outer_scroll(&self) -> bool {
        self.current.as_ref().is_some_and(|(frame, _)| frame.height < frame.height_cap())
    }

    pub(super) fn scroll_to_item(&mut self, row: usize) {
        // Navigation can arrive before the new generation's first layout.
        self.reveal = Some(row);
    }

    pub(super) fn position(&self) -> Option<ListOffset> {
        self.current.as_ref().map(|(_, state)| state.logical_scroll_top()).or(self.restore)
    }

    pub(super) fn restore(&mut self, position: Option<ListOffset>) {
        self.restore = position;
    }

    fn prepare(&mut self, frame: Frame) -> ListState {
        let same_results = self.current.as_ref().is_some_and(|(prior, _)| {
            prior.generation == frame.generation && prior.layout == frame.layout && prior.count == frame.count
        });
        let state = match &self.current {
            Some((prior, state)) if same_results && prior.height == frame.height => {
                if *prior != frame { state.remeasure(); }
                state.clone()
            }
            _ => {
                // Infer sizes the initial frame from overdraw plus the same
                // distance again. Bound that work by one window, regardless of
                // the number of rows or the outer scroller's available space.
                let state = ListState::new(frame.rows(), ListAlignment::Top, frame.height_cap() * 0.5);
                if same_results && let Some(offset) = self.position() { state.scroll_to(offset); }
                state
            }
        };
        if let Some(mut offset) = self.restore.take() {
            offset.item_ix = offset.item_ix.min(frame.rows().saturating_sub(1));
            state.scroll_to(offset);
        }
        if let Some(row) = self.reveal.take().filter(|&row| row < frame.rows()) {
            // Unmeasured rows contribute zero height to Kit's pixel lookup.
            // A logical anchor jumps over them without walking from row zero.
            let viewport = state.viewport_bounds();
            if let Some(bounds) = state.bounds_for_item(row)
                && bounds.size.height <= viewport.size.height
            {
                if bounds.top() < viewport.top() || bounds.bottom() > viewport.bottom() {
                    state.scroll_to_reveal_item(row);
                }
            } else {
                state.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.0) });
            }
        }
        self.current = Some((frame, state.clone()));
        state
    }

    pub(super) fn element(
        &mut self,
        generation: u64,
        layout: ResolvedQueryResultsLayout,
        count: usize,
        width: f32,
        full_folder_path: bool,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        geometry: Rc<RefCell<Option<JumpGeometryFrame>>>,
        badge_metrics: ThemeMetrics,
        scales: LauncherScales,
        palette: SemanticPalette,
        root_scroll: &ScrollHandle,
        window: &Window,
        cx: &mut Context<RootWindow>,
    ) -> AnyElement {
        let metrics = LauncherScales::scaled(badge_metrics, scales.list);
        let scale = window.scale_factor();
        let root_scroll = root_scroll.clone();
        let root_height = root_scroll.bounds().size.height;
        let height = self.measured_height.unwrap_or_else(|| {
            if root_height > px(0.0) { root_height } else { window.viewport_size().height }
        });
        let frame = Frame { generation, layout, count, width, height, scale, list_scale: scales.list, metrics, full_folder_path };
        let reveal = self.reveal;
        let owner = cx.weak_entity();
        let state = self.prepare(frame);
        let columns = layout.columns.max(1);
        let inset_width = (width - 2.0 * launcher_snapped_length(metrics.panel_padding, scale)).max(0.0);
        let (gap, cell_width) = launcher_result_grid_geometry(inset_width, columns, frame.column_gap(), scale);
        let padding_width = if layout.grid { cell_width } else { inset_width };
        let padding = metrics.panel_padding.min((padding_width * scale / 2.0).floor() / scale);
        let row_width = if layout.grid { inset_width } else { width };
        let wheel = state.clone();
        let calls = tracing::enabled!(target: "launcher_results", tracing::Level::TRACE)
            .then(|| Rc::new(Cell::new(0usize)));
        let counter = calls.clone();
        let render = cx.processor(move |root, row: usize, window, cx| {
            if let Some(counter) = &counter { counter.set(counter.get() + 1); }
            let results = &root.launcher_results;
            if results.generation != generation || results.layout != layout || results.actions.len() != count {
                return div().h(px(metrics.row_min_height)).into_any_element();
            }
            let range = frame.indices(row);
            let cell = |index: usize, cx: &mut Context<RootWindow>| {
                let result = &results.actions[index];
                let folder = matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "folders");
                let target = search_jump_result_target_id(generation, index);
                render_launcher_result_cell(
                    result, result.label(), result.hide_description, layout.grid && folder, !layout.grid,
                    !layout.grid && full_folder_path && folder, padding, width, window, generation, index,
                    results.selected == Some(index), root.search_jump_mode.hint_for(&target),
                    draft.clone(), geometry.clone(), palette, badge_metrics, metrics, frame.scaled_grid(), cx,
                )
            };
            let content = if layout.grid {
                let mut grid = div().id(launcher_result_grid_row_id(generation, range.start))
                    .flex().flex_row().flex_shrink_0().gap_x(px(gap)).w_full().min_w(px(0.0));
                let missing = columns.saturating_sub(range.len());
                for index in range {
                    grid = grid.child(div().flex_1().min_w(px(0.0)).child(cell(index, cx)));
                }
                if missing > 0 {
                    grid = grid.child(div().flex_1().flex_grow(missing as f32)
                        .flex_basis(px(gap * (missing - 1) as f32)).min_w(px(0.0)));
                }
                grid.into_any_element()
            } else {
                cell(range.start, cx)
            };
            let scroll = wheel.clone();
            // Include spacing in each measured row, outside its button hitbox.
            // A definite width also keeps Infer's first measure consistent with prepaint.
            div().w(px(row_width)).min_w(px(0.0))
                .when(row + 1 < frame.rows(), |item| item.pb(px(frame.row_gap())))
                .on_scroll(cx.listener(move |_, event: &ScrollEvent, _, cx| {
                    let pixels = event.delta.pixel_delta(px(metrics.line_height));
                    let delta = if pixels.y.is_zero() { pixels.x } else { pixels.y }.as_f32();
                    let offset = scroll.scroll_px_offset_for_scrollbar().y.as_f32();
                    let maximum = scroll.max_offset_for_scrollbar().y.as_f32();
                    if inner_results_consumed_scroll(offset, maximum, delta) {
                        scroll.set_offset_from_scrollbar(point(px(0.0), px((offset + delta).clamp(-maximum, 0.0))));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(content).into_any_element()
        });
        let list = gpui_kit::list(state.clone(), render)
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .w_full().min_h(px(0.0)).max_h(frame.height_cap());
        div().id("launcher-search-results").flex().flex_col().w_full()
            .when(!layout.grid, |viewport| viewport.w(px(width)).ml(px(-metrics.panel_padding)))
            .when(self.needs_outer_scroll(), |viewport| viewport.flex_shrink_0())
            .min_h(px(0.0)).max_h(frame.height_cap()).overflow_hidden()
            .child(list)
            .child(canvas(move |_, window, app| {
                // The list has now been laid out below the actual completion
                // and status rows. Its natural height can be shorter than the
                // space available, so only use its origin to calculate the cap.
                let bounds = state.viewport_bounds();
                let available = available_height(root_scroll.bounds(), root_scroll.offset().y, bounds.top());
                if let Some(calls) = &calls {
                    tracing::trace!(target: "launcher_results", generation, grid = layout.grid,
                        results = count, rows = frame.rows(), built = calls.get(),
                        height = bounds.size.height.as_f32(), available = available.as_f32(),
                        top = state.logical_scroll_top().item_ix, "Search viewport");
                }
                // Only an explicit selection reveal can move the outer root.
                // Wait for the minimum-height layout to settle so that its
                // actual bounds and the root's scroll range agree.
                let offset = root_scroll.offset();
                let reveal_y = (reveal.is_some() && available == frame.height && available < frame.height_cap())
                    .then(|| outer_reveal_offset(root_scroll.bounds(), offset.y, bounds, root_scroll.max_offset().y))
                    .filter(|&y| y != offset.y);
                if available != frame.height || reveal_y.is_some() {
                    let owner = owner.clone();
                    window.defer(app, move |_, app| {
                        let _ = owner.update(app, |root, cx| {
                            let viewport = &mut root.launcher_results_scroll;
                            if !viewport.current.as_ref().is_some_and(|(current, _)| *current == frame) { return; }
                            if let Some(y) = reveal_y {
                                if root.launcher_results.generation == generation
                                    && root.launcher_results.selected_scroll_child() == reveal
                                    && root.root_scroll.offset() == offset
                                {
                                    root.root_scroll.set_offset(point(offset.x, y));
                                    cx.notify();
                                }
                            } else if viewport.measured_height != Some(available) {
                                viewport.measured_height = Some(available);
                                if viewport.reveal.is_none() { viewport.reveal = reveal; }
                                cx.notify();
                            }
                        });
                    });
                }
            }, |_, _, _, _| {}).absolute().size(px(0.0)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, LauncherScales, ResultViewport};
    use gpui_kit::{ListOffset, px};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};

    #[test]
    fn launcher_scales_keep_defaults_and_apply_only_valid_acknowledged_fields() {
        let base = frame(false, 1).metrics;
        let default = LauncherScales::new(None, None);
        assert_eq!(default.query_metrics(base), base);
        assert_eq!(LauncherScales::scaled(base, default.list), base);
        assert_eq!(LauncherScales::new(Some(f32::NAN), Some(f32::INFINITY)), default);
        let query = default.updated(Some(0.5), None);
        assert_eq!(query.query_metrics(base).line_height, base.line_height * 0.5);
        assert_eq!(query.list, 1.0);
        let both = query.updated(None, Some(5.0));
        assert_eq!(both.query_metrics(base), query.query_metrics(base));
        assert_eq!(both.list, 5.0);
        assert_eq!(both.updated(Some(0.49), Some(5.01)), both);
        assert_eq!(both.updated(Some(1.0), Some(1.0)), default);
    }

    #[test]
    fn launcher_scales_compact_query_keeps_fixed_frame_and_bounds_scaled_inset() {
        let mut base = frame(false, 1).metrics;
        base.row_min_height = 28.0;
        base.stroke_width = 1.0;
        base.button_padding_x = 8.0;
        for (factor, height) in [(0.5, 16.0), (1.0, 28.0), (1.5, 40.0), (5.0, 124.0)] {
            let scales = LauncherScales::new(Some(factor), None);
            let metrics = scales.query_metrics(base);
            assert_eq!(metrics.row_min_height, height);
            assert_eq!(scales.query_inset(metrics, 400.0) + metrics.stroke_width, 8.0 * factor);
            if factor == 5.0 {
                assert_eq!(scales.query_inset(metrics, 100.0), 19.0);
            }
        }
    }

    #[test]
    fn launcher_scales_compact_grid_has_a_fixed_floor_and_list_keeps_its_leading_gap() {
        let mut grid = frame(true, 30);
        grid.height = px(0.0);
        grid.list_scale = 0.5;
        grid.metrics = LauncherScales::scaled(grid.metrics, grid.list_scale);
        assert_eq!(grid.column_gap(), 8.0);
        assert_eq!(grid.row_gap(), 6.0);
        assert_eq!(grid.height_cap(), px(50.0));
        for (scale, pitch) in [(2.0, 64.0), (5.0, 160.0)] {
            let mut list = frame(false, 30);
            list.height = px(0.0);
            list.list_scale = scale;
            list.metrics.row_min_height = 28.0 * scale;
            list.metrics.item_spacing_y = 4.0 * scale;
            assert_eq!(list.metrics.row_min_height + list.row_gap(), pitch);
            assert_eq!(list.height_cap(), px(list.metrics.row_min_height + 4.0));
        }
    }

    #[test]
    fn launcher_scales_remeasure_list_and_grid_without_changing_dpi_or_selection_identity() {
        for grid in [true, false] {
            let mut before = frame(grid, 190);
            before.scale = 1.5;
            before.height = px(0.0);
            let mut after = before;
            after.list_scale = 2.0;
            after.metrics = LauncherScales::scaled(before.metrics, after.list_scale);
            assert_eq!(after.metrics.body_text_size, before.metrics.body_text_size * 2.0);
            assert_eq!(after.metrics.small_text_size, before.metrics.small_text_size * 2.0);
            assert_eq!(after.metrics.item_spacing_x, before.metrics.item_spacing_x * 2.0);
            assert_eq!(after.metrics.panel_padding, before.metrics.panel_padding);
            assert_eq!(after.metrics.stroke_width, before.metrics.stroke_width);
            assert!(after.height_cap() > before.height_cap());
            let mut viewport = ResultViewport::default();
            viewport.prepare(before);
            viewport.scroll_to_item(49);
            let state = viewport.prepare(after);
            assert_eq!(state.logical_scroll_top().item_ix, 49);
            assert_eq!(after.indices(49), before.indices(49));
            assert_eq!(after.scale, before.scale);
        }
    }

    #[test]
    fn search_viewport_excludes_header_and_completion_independently_of_outer_scroll() {
        let root = gpui_kit::Bounds::new(gpui_kit::point(px(0.0), px(114.0)),
            gpui_kit::size(px(660.0), px(128.0)));
        assert_eq!(super::available_height(root, px(0.0), px(141.0)), px(101.0));
        assert_eq!(super::available_height(root, px(-38.0), px(103.0)), px(101.0));
        assert_eq!(super::available_height(root, px(0.0), px(114.0)), px(128.0));
        assert_eq!(super::available_height(root, px(0.0), px(260.0)), px(0.0));
    }

    fn frame(grid: bool, count: usize) -> Frame {
        Frame {
            generation: 1,
            layout: super::ResolvedQueryResultsLayout::new(grid, 3),
            count, width: 630.0, height: px(250.0), scale: 1.0, list_scale: 1.0,
            metrics: resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            full_folder_path: false,
        }
    }

    #[test]
    fn search_viewport_reveals_only_the_minimum_row_below_a_tall_completion_strip() {
        use gpui_kit::{Bounds, point, size};
        let root = Bounds::new(point(px(0.0), px(114.0)), size(px(660.0), px(38.0)));
        let list = |top, height| Bounds::new(point(px(0.0), px(top)), size(px(660.0), px(height)));
        let reveal = |offset, top, height, maximum| super::outer_reveal_offset(
            root, px(offset), list(top, height), px(maximum),
        );
        // The row ends 90px below the viewport. Extra panels below it must
        // not make the reveal scroll any further.
        assert_eq!(reveal(0.0, 210.0, 32.0, 280.0), px(-90.0));
        assert_eq!(reveal(-90.0, 120.0, 32.0, 280.0), px(-90.0));
        assert_eq!(reveal(-150.0, 60.0, 32.0, 280.0), px(-90.0));
        assert_eq!(reveal(0.0, 210.0, 52.0, 280.0), px(-96.0));
        assert_eq!(reveal(0.0, 210.0, 32.0, 85.0), px(-85.0));
        assert_eq!(reveal(0.0, 114.0, 32.0, 280.0), px(0.0));
    }

    #[test]
    fn search_viewport_keeps_one_reachable_row_when_completions_fill_the_root() {
        for grid in [false, true] {
            let mut frame = frame(grid, 240);
            let mut viewport = ResultViewport::default();
            frame.height = px(0.0);
            viewport.prepare(frame);
            assert!(viewport.needs_outer_scroll());
            let metrics = frame.metrics;
            let cell = if grid { 2.0 * metrics.line_height + 2.0 * metrics.panel_padding }
                else { metrics.row_min_height };
            assert_eq!(frame.height_cap(), px(cell + metrics.item_spacing_y));
            frame.height = px(101.0);
            viewport.prepare(frame);
            assert!(!viewport.needs_outer_scroll());
            assert_eq!(frame.height_cap(), frame.height);
        }
    }

    #[test]
    fn search_viewport_reveals_unmeasured_late_rows_and_preserves_absolute_indices() {
        for grid in [false, true] {
            let frame = frame(grid, 241);
            let mut viewport = ResultViewport::default();
            let row = frame.layout.scroll_child_for(206);
            viewport.scroll_to_item(row);
            let state = viewport.prepare(frame);
            assert_eq!(state.item_count(), if grid { 81 } else { 241 });
            assert_eq!(state.logical_scroll_top().item_ix, row);
            assert_eq!(frame.indices(row), if grid { 204..207 } else { 206..207 });
            assert_eq!(frame.indices(frame.rows() - 1), 240..241);
            viewport.scroll_to_item(frame.rows());
            assert_eq!(viewport.prepare(frame).logical_scroll_top().item_ix, row);
            viewport.scroll_to_item(0);
            assert_eq!(viewport.prepare(frame).logical_scroll_top(), ListOffset::default());
        }
    }

    #[test]
    fn search_viewport_remeasures_same_results_and_resets_replacements() {
        let mut frame = frame(false, 240);
        let mut viewport = ResultViewport::default();
        let anchor = ListOffset { item_ix: 206, offset_in_item: px(5.0) };
        viewport.prepare(frame).scroll_to(anchor);
        assert_eq!(viewport.prepare(frame).logical_scroll_top(), anchor);
        frame.width -= 100.0;
        frame.metrics.line_height += 3.0;
        assert_eq!(viewport.prepare(frame).logical_scroll_top().item_ix, anchor.item_ix);
        frame.height += px(60.0);
        assert_eq!(viewport.prepare(frame).logical_scroll_top().item_ix, anchor.item_ix);
        let saved = viewport.position();
        frame.generation += 1;
        assert_eq!(viewport.prepare(frame).logical_scroll_top(), ListOffset::default());
        // A passive Network refresh can explicitly restore its position.
        viewport.restore(saved);
        assert_eq!(viewport.prepare(frame).logical_scroll_top().item_ix, anchor.item_ix);
        frame.layout = super::ResolvedQueryResultsLayout::new(true, 1);
        assert_eq!(viewport.prepare(frame).logical_scroll_top(), ListOffset::default());
    }
}
