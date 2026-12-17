use super::*;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Previous,
    Next,
}

fn adjacent_position(direction: Direction, selected: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let selected = selected.filter(|&position| position <= last);
    Some(match (direction, selected) {
        (Direction::Previous, None) => last,
        (Direction::Next, None) => 0,
        (Direction::Previous, Some(position)) => position.saturating_sub(1),
        (Direction::Next, Some(position)) => position.saturating_add(1).min(last),
    })
}

fn vertical_reveal_delta(clip: Bounds<Pixels>, top: Pixels, bottom: Pixels) -> Pixels {
    if top < clip.top() || bottom - top > clip.size.height {
        clip.top() - top
    } else if bottom > clip.bottom() {
        clip.bottom() - bottom
    } else {
        px(0.0)
    }
}

impl FileSearchView {
    pub(super) fn handle_result_arrow(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.modifiers != Modifiers::default() {
            return false;
        }
        let direction = match event.keystroke.key.as_str() {
            "up" => Direction::Previous,
            "down" => Direction::Next,
            _ => return false,
        };
        self.handle_result_direction(direction, window, cx)
    }

    pub(super) fn handle_result_direction(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active.is_none() || self.row_menu.is_open() {
            return false;
        }

        let selected_position = self.selected.and_then(|index| self.refinement.position(index));
        let query = self.term.focus_handle(cx).is_focused(window);
        let exact_row = self.selected.zip(selected_position).is_some_and(|(index, position)| {
            self.visible_rows().contains(&position)
                && self.result_row_focus(index).is_some_and(|focus| focus.is_focused(window))
        });
        if !(query || exact_row) || (query && self.term.read(cx).has_active_composition()) {
            return false;
        }
        if !self.form_gesture_current(&self.mount_receipt, window, cx) {
            return false;
        }

        let count = self.refinement.count(self.row_count());
        let Some(position) = adjacent_position(direction, selected_position, count) else {
            return false;
        };
        let index = self.refinement.original_index(position);
        let page = position / MOUNTED_ROWS;
        if self.page != page {
            self.set_page(page, cx);
        }
        let focus = match self.kind {
            SearchKind::Filename => self.filename_focus.entry(index).or_insert_with(|| cx.focus_handle()).clone(),
            SearchKind::Content => self.content_focus.entry(self.content_rows[index].key.clone())
                .or_insert_with(|| cx.focus_handle()).clone(),
        };
        self.select_row(index, cx);
        let item = position % MOUNTED_ROWS + usize::from(self.kind == SearchKind::Filename);
        self.results_scroll.scroll_to_item(item);
        self.arrow_reveal = (!self.popout).then_some((self.selection_revision, item));
        focus.focus(window, cx);
        true
    }

    pub(super) fn attach_arrow_outer_reveal(&self, viewport: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        let Some(request @ (selection_revision, item)) = self.arrow_reveal else {
            return viewport;
        };
        let mount = self.mount_receipt.clone();
        let page = self.page_revision();
        let weak = cx.entity().downgrade();
        viewport.on_children_prepainted(move |_, window, app| {
            // Both scroll handles now describe this frame. The inner ScrollHandle
            // stores child bounds before applying its own current scroll offset.
            let mount = mount.clone();
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                let _ = weak.update(app, |view, cx| {
                    if view.arrow_reveal != Some(request) {
                        return;
                    }
                    view.arrow_reveal = None;
                    if view.popout || view.page_revision() != page
                        || view.selection_revision != selection_revision
                        || !view.selected.and_then(|index| view.result_row_focus(index))
                            .is_some_and(|focus| focus.is_focused(window))
                        || !view.form_gesture_current(&mount, window, cx)
                    {
                        return;
                    }
                    let Some(row) = view.results_scroll.bounds_for_item(item) else {
                        return;
                    };
                    let inner_y = view.results_scroll.offset().y;
                    let clip = view.outer_scroll.bounds();
                    let offset = view.outer_scroll.offset();
                    let row_top = row.top() + inner_y;
                    let row_bottom = row.bottom() + inner_y;
                    let delta = vertical_reveal_delta(clip, row_top, row_bottom);
                    let y = (offset.y + delta).clamp(-view.outer_scroll.max_offset().y, px(0.0));
                    if y != offset.y {
                        view.outer_scroll.set_offset(point(offset.x, y));
                        window.refresh();
                    }
                });
            });
        })
    }

    fn result_row_focus(&self, index: usize) -> Option<&FocusHandle> {
        match self.kind {
            SearchKind::Filename => self.filename_focus.get(&index),
            SearchKind::Content => self.content_rows.get(index)
                .and_then(|row| self.content_focus.get(&row.key)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, adjacent_position, vertical_reveal_delta};
    use super::gpui::{Bounds, point, px, size};

    #[test]
    fn file_search_arrow_outer_reveal_only_moves_clipped_rows() {
        let clip = Bounds::new(point(px(0.0), px(100.0)), size(px(760.0), px(500.0)));
        assert_eq!(vertical_reveal_delta(clip, px(540.0), px(570.0)), px(0.0));
        assert_eq!(vertical_reveal_delta(clip, px(580.0), px(612.0)), px(-12.0));
        assert_eq!(vertical_reveal_delta(clip, px(85.0), px(117.0)), px(15.0));
    }

    #[test]
    fn file_search_arrow_navigation_selects_edges_and_steps_across_mounted_pages() {
        assert_eq!(adjacent_position(Direction::Next, None, 0), None);
        assert_eq!(adjacent_position(Direction::Next, None, 103), Some(0));
        assert_eq!(adjacent_position(Direction::Previous, None, 103), Some(102));
        assert_eq!(adjacent_position(Direction::Next, Some(99), 103), Some(100));
        assert_eq!(adjacent_position(Direction::Previous, Some(100), 103), Some(99));
        assert_eq!(adjacent_position(Direction::Next, Some(102), 103), Some(102));
        assert_eq!(adjacent_position(Direction::Previous, Some(0), 103), Some(0));
    }
}
