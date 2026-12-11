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
        self.results_scroll.scroll_to_item(
            position % MOUNTED_ROWS + usize::from(self.kind == SearchKind::Filename),
        );
        focus.focus(window, cx);
        true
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
    use super::{Direction, adjacent_position};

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
