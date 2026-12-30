//! Keyboard, selection, overview and splitter interactions for text comparisons.
use super::*;
use multi_launcher::diff::text_compare::{AlignedDiffRow, FindScope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceKey {
    SaveActive,
    SaveAll,
    Side(DiffSide),
    Move(isize, bool),
}

fn surface_key(key: &str, modifiers: Modifiers) -> Option<SurfaceKey> {
    let plain = Modifiers::default();
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    let ctrl_shift = Modifiers {
        control: true,
        shift: true,
        ..Default::default()
    };
    match (key, modifiers) {
        ("s", m) if m == ctrl => Some(SurfaceKey::SaveActive),
        ("s", m) if m == ctrl_shift => Some(SurfaceKey::SaveAll),
        ("1", m) if m == ctrl => Some(SurfaceKey::Side(DiffSide::Left)),
        ("2", m) if m == ctrl => Some(SurfaceKey::Side(DiffSide::Right)),
        ("up", m) if m == plain || m == shift => Some(SurfaceKey::Move(-1, m == shift)),
        ("down", m) if m == plain || m == shift => Some(SurfaceKey::Move(1, m == shift)),
        _ => None,
    }
}

fn source_row(
    rows: &[AlignedDiffRow],
    side: DiffSide,
    line: usize,
    hint: Option<usize>,
) -> Option<usize> {
    let source = |row: &AlignedDiffRow| match side {
        DiffSide::Left => row.left,
        DiffSide::Right => row.right,
    };
    let matches = |row: &AlignedDiffRow| match side {
        DiffSide::Left => row.left == Some(line),
        DiffSide::Right => row.right == Some(line),
    };
    if let Some(hint) = hint.filter(|&i| i < rows.len())
        && let Some(current) = source(&rows[hint])
    {
        return if line < current {
            rows[..hint].iter().rposition(matches)
        } else {
            rows[hint..].iter().position(matches).map(|i| hint + i)
        };
    }
    rows.iter().position(matches)
}

fn overview_bucket(count: usize, buckets: usize, bucket: usize) -> Option<Range<usize>> {
    if buckets == 0 || bucket >= buckets || count == 0 {
        return None;
    }
    let start = (count as u128 * bucket as u128 / buckets as u128) as usize;
    let end = (count as u128 * (bucket + 1) as u128 / buckets as u128) as usize;
    (start < end).then_some(start..end)
}

impl DiffView {
    pub(super) fn handle_text_surface_key(
        &mut self,
        mount: MountIdentity,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = surface_key(&event.keystroke.key, event.keystroke.modifiers) else {
            return false;
        };
        // Text inputs retain their own editing and navigation shortcuts.
        if self
            .inputs
            .iter()
            .any(|i| i.focus_handle(cx).contains_focused(window, cx))
            || self
                .paths
                .iter()
                .any(|i| i.focus_handle(cx).contains_focused(window, cx))
            || self
                .find
                .input
                .focus_handle(cx)
                .contains_focused(window, cx)
            || !self.callback_current(mount, window, cx)
            || self.composing(cx)
        {
            return false;
        }
        let Some(target) = self.text_control_target() else {
            return false;
        };
        if matches!(key, SurfaceKey::Move(..)) && !self.focus.is_focused(window) {
            return false;
        }
        if event.is_held && !matches!(key, SurfaceKey::Move(..)) {
            return true;
        }
        let Some(comparison) = self.comparisons.get_mut(&target.id) else {
            return false;
        };
        match key {
            SurfaceKey::SaveActive | SurfaceKey::SaveAll => {
                let side =
                    matches!(key, SurfaceKey::SaveActive).then_some(comparison.model.active_side);
                self.save_active_text(side, window, cx);
                return true;
            }
            SurfaceKey::Side(side) => {
                if comparison.model.active_side != side {
                    comparison.model.active_side = side;
                    comparison.model.scroll.set_driver(side);
                    if comparison.model.find_scope == FindScope::CurrentSide {
                        comparison.model.refresh_find();
                    }
                }
            }
            SurfaceKey::Move(delta, extend) => {
                let model = &mut comparison.model;
                let side = model.active_side;
                if model.move_source_selection(side, delta, extend) {
                    let line = model.source_line_selection.map(|s| s.focus_line);
                    let row = line.and_then(|line| {
                        source_row(
                            &model.comparison.as_ref()?.rows,
                            side,
                            line,
                            model.current_row,
                        )
                    });
                    if let Some(row) = row {
                        model.set_current_row(Some(row));
                        comparison.reveal_requested_row();
                    }
                }
            }
        }
        cx.notify();
        true
    }

    pub(super) fn select_text_line(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        row: usize,
        side: DiffSide,
        line: usize,
        extend: bool,
        begin_drag: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx)
            || self.composing(cx)
            || self.text_control_target() != Some(target)
        {
            return;
        }
        let Some(comparison) = self.comparisons.get_mut(&target.id) else {
            return;
        };
        if !begin_drag && comparison.drag_selection != Some((target, side)) {
            return;
        }
        let side_index = match side {
            DiffSide::Left => 0,
            DiffSide::Right => 1,
        };
        if !begin_drag
            && comparison.model.source_line_selection.is_some_and(|s| {
                s.side == side
                    && s.focus_line == line
                    && s.source_id == target.sources[side_index]
                    && s.revision == target.revisions[side_index]
            })
        {
            return;
        }
        let valid_row = comparison.model.comparison.as_ref().and_then(|r| r.rows.get(row))
            .is_some_and(|r| match side { DiffSide::Left => r.left, DiffSide::Right => r.right } == Some(line));
        if !valid_row {
            return;
        }
        let previous_side = comparison.model.active_side;
        if comparison.model.select_source_line(side, line, extend) {
            comparison.drag_selection = Some((target, side));
            comparison.model.scroll.set_driver(side);
            comparison.model.set_current_row(Some(row));
            comparison.model.pending_scroll_row = None;
            if previous_side != side && comparison.model.find_scope == FindScope::CurrentSide {
                comparison.model.refresh_find();
            }
            if begin_drag {
                self.focus.focus(window, cx);
                self.observe_text_drag(mount, target.id, window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn begin_text_split(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.callback_current(mount, window, cx)
            && !self.composing(cx)
            && self.text_control_target() == Some(target)
            && let Some(comparison) = self.comparisons.get_mut(&target.id)
        {
            comparison.split_drag = Some(target);
            comparison.drag_selection = None;
            self.observe_text_drag(mount, target.id, window, cx);
            window.prevent_default();
            cx.notify();
        }
    }

    fn observe_text_drag(
        &mut self,
        mount: MountIdentity,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_activation = Some(cx.observe_window_activation(
            window,
            move |view, window, cx| {
                if !window.is_window_active() {
                    view.end_text_drag(mount, id, cx);
                }
            },
        ));
    }

    pub(super) fn move_text_split(
        &mut self,
        mount: MountIdentity,
        id: u64,
        bounds: gpui::Bounds<Pixels>,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.comparisons.get(&id).and_then(|c| c.split_drag) else {
            return;
        };
        if !self.callback_current(mount, window, cx)
            || self.composing(cx)
            || self.text_control_target() != Some(target)
        {
            self.end_text_drag(mount, id, cx);
            return;
        }
        let width = bounds.size.width.as_f32() - 6.;
        if width <= 0. {
            return;
        }
        let ratio = ((position.x - bounds.origin.x).as_f32() - 3.) / width;
        let ratio = multi_launcher::diff::model::validated_splitter(ratio.clamp(0.15, 0.85));
        if let Some(comparison) = self.comparisons.get_mut(&id)
            && (comparison.model.splitter - ratio).abs() > f32::EPSILON
        {
            comparison.model.splitter = ratio;
            cx.notify();
        }
    }

    pub(super) fn end_text_drag(&mut self, mount: MountIdentity, id: u64, cx: &mut Context<Self>) {
        if self.mount != mount || !self.receipt.is_current() {
            return;
        }
        self.drag_activation = None;
        if let Some(comparison) = self.comparisons.get_mut(&id) {
            let changed =
                comparison.drag_selection.take().is_some() | comparison.split_drag.take().is_some();
            if changed {
                cx.notify();
            }
        }
    }

    pub(super) fn render_text_surface_status(
        &self,
        id: u64,
        _: &Context<Self>,
    ) -> Option<AnyElement> {
        let model = &self.comparisons.get(&id)?.model;
        let mut parts = Vec::new();
        for (index, (label, doc, error)) in [
            ("Left", &model.left, &model.left_error),
            ("Right", &model.right, &model.right_error),
        ]
        .into_iter()
        .enumerate()
        {
            let mut state = Vec::new();
            if doc.read_only || !model.large_file_tier.editable() {
                state.push("read only");
            }
            if doc.is_dirty() {
                state.push("modified");
            }
            if model.external_conflict[index] {
                state.push("changed on disk");
            }
            if !state.is_empty() {
                parts.push(format!("{label} ({})", state.join(", ")));
            }
            if let Some(error) = error {
                parts.push(format!("{label} {error}"));
            }
        }
        if let Some(selection) = model.source_line_selection {
            let doc = match selection.side {
                DiffSide::Left => &model.left,
                DiffSide::Right => &model.right,
            };
            if selection.source_id == doc.source_id() && selection.revision == doc.revision {
                let side = match selection.side {
                    DiffSide::Left => "Left",
                    DiffSide::Right => "Right",
                };
                parts.push(if selection.end == selection.start + 1 {
                    format!("{side} line {} selected", selection.start + 1)
                } else {
                    format!(
                        "{side} lines {}–{} selected",
                        selection.start + 1,
                        selection.end
                    )
                });
            }
        }
        if !model.large_file_tier.syntax_enabled() {
            parts.push(model.large_file_tier.explanation().into());
        }
        (!parts.is_empty()).then(|| Label::new(parts.join("  •  ")).into_any_element())
    }

    pub(super) fn render_text_overview(&self, id: u64, cx: &Context<Self>) -> Option<AnyElement> {
        let target = self.text_control_target()?;
        if target.id != id {
            return None;
        }
        let model = &self.comparisons.get(&id)?.model;
        let result = model.comparison.as_ref()?;
        let count = result.rows.len();
        if count == 0 {
            return None;
        }
        let rules = result.rules_revision;
        let annotations = result.annotation_revision;
        let mount = self.mount;
        let buckets = count.min(48);
        let segments = (0..buckets).filter_map(|i| {
            let range = overview_bucket(count, buckets, i)?;
            let differences = &result.navigation.all_difference_rows;
            let first = differences.partition_point(|&row| row < range.start);
            let difference = differences
                .get(first)
                .copied()
                .filter(|r| range.contains(r));
            let row = difference.unwrap_or(range.start + (range.end - range.start) / 2);
            let color = match difference.and_then(|r| result.rows.get(r)).map(|r| r.kind) {
                Some(DiffRowKind::Deleted) => 0xc65a59,
                Some(DiffRowKind::Inserted) => 0x4c9c69,
                Some(DiffRowKind::Modified) => 0xc89b43,
                Some(DiffRowKind::Ignored) => 0x647c9c,
                _ => 0x777777,
            };
            let current = model.current_row.is_some_and(|r| range.contains(&r));
            Some(
                div()
                    .id(("diff-overview-segment", i))
                    .flex_1()
                    .h(px(10.))
                    .min_w(px(0.))
                    .bg(gpui::rgb(if current { 0xffffff } else { color }))
                    .role(Role::Button)
                    .aria_label(format!("Overview rows {}–{}", range.start + 1, range.end))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.callback_current(mount, window, cx)
                            || view.composing(cx)
                            || view.text_control_target() != Some(target)
                        {
                            return;
                        }
                        let Some(comparison) = view.comparisons.get_mut(&id) else {
                            return;
                        };
                        if !comparison.model.comparison.as_ref().is_some_and(|r| {
                            r.rules_revision == rules && r.annotation_revision == annotations
                        }) {
                            return;
                        }
                        comparison.model.request_scroll_row(Some(row));
                        comparison.reveal_requested_row();
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        });
        Some(
            div()
                .id("diff-text-overview")
                .flex()
                .w_full()
                .gap_1()
                .children(segments)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn surface_shortcuts_preserve_modifier_boundaries() {
        assert_eq!(
            surface_key(
                "s",
                Modifiers {
                    control: true,
                    ..Default::default()
                }
            ),
            Some(SurfaceKey::SaveActive)
        );
        assert_eq!(
            surface_key(
                "s",
                Modifiers {
                    control: true,
                    shift: true,
                    ..Default::default()
                }
            ),
            Some(SurfaceKey::SaveAll)
        );
        assert_eq!(
            surface_key(
                "2",
                Modifiers {
                    control: true,
                    ..Default::default()
                }
            ),
            Some(SurfaceKey::Side(DiffSide::Right))
        );
        assert_eq!(
            surface_key(
                "up",
                Modifiers {
                    shift: true,
                    ..Default::default()
                }
            ),
            Some(SurfaceKey::Move(-1, true))
        );
        assert_eq!(
            surface_key(
                "up",
                Modifiers {
                    control: true,
                    ..Default::default()
                }
            ),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn overview_partitions_all_rows_without_overlap() {
        let ranges: Vec<_> = (0..48)
            .filter_map(|i| overview_bucket(103, 48, i))
            .collect();
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, 103);
        assert!(ranges.windows(2).all(|w| w[0].end == w[1].start));
        assert!(overview_bucket(0, 1, 0).is_none());
        assert!(overview_bucket(5, 2, 2).is_none());
    }
}
