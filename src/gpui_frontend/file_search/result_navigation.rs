use super::*;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    FocusSearch,
    FocusRoot,
    Editor,
    Reveal,
    CopyPath,
    CopyLine,
}

fn shortcut(key: &str, modifiers: Modifiers) -> Option<Shortcut> {
    let control = Modifiers { control: true, ..Modifiers::default() };
    let control_shift = Modifiers { control: true, shift: true, ..Modifiers::default() };
    let alt = Modifiers { alt: true, ..Modifiers::default() };
    match (key, modifiers) {
        ("f", m) if m == control => Some(Shortcut::FocusSearch),
        ("l", m) if m == control => Some(Shortcut::FocusRoot),
        ("enter", m) if m == control => Some(Shortcut::Editor),
        ("enter", m) if m == alt => Some(Shortcut::Reveal),
        ("c", m) if m == control => Some(Shortcut::CopyPath),
        ("c", m) if m == control_shift => Some(Shortcut::CopyLine),
        _ => None,
    }
}

fn shortcut_allowed(
    shortcut: Shortcut,
    text_focused: bool,
    focused_row: Option<usize>,
    selected_row: Option<usize>,
) -> bool {
    match shortcut {
        Shortcut::FocusSearch | Shortcut::FocusRoot => true,
        Shortcut::Editor | Shortcut::Reveal => {
            !text_focused && focused_row.is_some() && focused_row == selected_row
        }
        Shortcut::CopyPath | Shortcut::CopyLine => !text_focused,
    }
}

fn arrow_owner(
    selected_row_focused: bool,
    query: (bool, bool),
    directory: (bool, bool),
    refinement: (bool, bool),
) -> bool {
    let fields = [query, directory, refinement];
    !fields.iter().any(|&(_, composing)| composing)
        && (selected_row_focused || fields.iter().any(|&(focused, _)| focused))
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

pub(super) fn vertical_reveal_delta(clip: Bounds<Pixels>, top: Pixels, bottom: Pixels) -> Pixels {
    if top < clip.top() || bottom - top > clip.size.height {
        clip.top() - top
    } else if bottom > clip.bottom() {
        clip.bottom() - bottom
    } else {
        px(0.0)
    }
}

impl FileSearchView {
    fn result_keyboard_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus.contains_focused(window, cx)
            && !self.row_menu.is_open()
            && !window.has_active_prompt()
            && self.form_gesture_current(&self.mount_receipt, window, cx)
            && self.root.upgrade().is_some_and(|root| {
                !root.read(cx).root_menu_or_dialog_open(&window.context_stack())
            })
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
    }

    fn focused_result_index(&self, window: &Window) -> Option<usize> {
        self.visible_rows().map(|position| self.refinement.original_index(position))
            .find(|&index| self.result_row_focus(index).is_some_and(|focus| focus.is_focused(window)))
    }

    pub(super) fn handle_result_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(shortcut) = shortcut(&event.keystroke.key, event.keystroke.modifiers) else { return false; };
        if !self.result_keyboard_current(window, cx) {
            return false;
        }
        let (root_focused, root_composing) = self.directory_input_state(window, cx);
        let (filter_focused, filter_composing) = self.request_filter_input_state(window, cx);
        let text_focused = root_focused || filter_focused || self.term.focus_handle(cx).is_focused(window)
            || self.filter.focus_handle(cx).is_focused(window);
        if root_composing || filter_composing || self.term.read(cx).has_active_composition()
            || self.filter.read(cx).has_active_composition()
        {
            return false;
        }
        let row = self.focused_result_index(window);
        if !shortcut_allowed(shortcut, text_focused, row, self.selected) {
            return false;
        }
        if event.is_held { return true; }
        match shortcut {
            Shortcut::FocusSearch => self.term.focus_handle(cx).focus(window, cx),
            Shortcut::FocusRoot => self.focus_directory_field(window, cx),
            Shortcut::Editor | Shortcut::Reveal | Shortcut::CopyPath | Shortcut::CopyLine => {
                let Some(focus) = window.focused(cx) else { return false; };
                return self.run_keyboard_row_shortcut(shortcut, focus, window, cx);
            }
        }
        true
    }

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
        if self.active.is_none() || !self.result_keyboard_current(window, cx) {
            return false;
        }

        let selected_position = self.selected.and_then(|index| self.refinement.position(index));
        let exact_row = self.selected.zip(selected_position).is_some_and(|(index, position)| {
            self.visible_rows().contains(&position)
                && self.result_row_focus(index).is_some_and(|focus| focus.is_focused(window))
        });
        if !arrow_owner(
            exact_row,
            (self.term.focus_handle(cx).is_focused(window), self.term.read(cx).has_active_composition()),
            self.directory_input_state(window, cx),
            (self.filter.focus_handle(cx).is_focused(window), self.filter.read(cx).has_active_composition()),
        ) {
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

    pub(super) fn result_row_focus(&self, index: usize) -> Option<&FocusHandle> {
        match self.kind {
            SearchKind::Filename => self.filename_focus.get(&index),
            SearchKind::Content => self.content_rows.get(index)
                .and_then(|row| self.content_focus.get(&row.key)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, Modifiers, Shortcut, adjacent_position, arrow_owner, shortcut, shortcut_allowed, vertical_reveal_delta};
    use super::gpui::{Bounds, point, px, size};

    #[test]
    fn file_search_arrow_ownership_includes_root_and_refinement_but_preserves_ime() {
        let idle = (false, false);
        let focused = (true, false);
        let composing = (true, true);
        assert!(arrow_owner(true, idle, idle, idle));
        assert!(arrow_owner(false, focused, idle, idle));
        assert!(arrow_owner(false, idle, focused, idle));
        assert!(arrow_owner(false, idle, idle, focused));
        assert!(!arrow_owner(false, idle, idle, idle));
        assert!(!arrow_owner(false, composing, idle, idle));
        assert!(!arrow_owner(false, idle, composing, idle));
        assert!(!arrow_owner(false, idle, idle, composing));
    }

    #[test]
    fn file_search_result_shortcuts_respect_modifiers_and_text_focus() {
        let control = Modifiers { control: true, ..Modifiers::default() };
        let shifted = Modifiers { shift: true, ..control };
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        assert_eq!(shortcut("f", control), Some(Shortcut::FocusSearch));
        assert_eq!(shortcut("l", control), Some(Shortcut::FocusRoot));
        assert_eq!(shortcut("enter", control), Some(Shortcut::Editor));
        assert_eq!(shortcut("enter", alt), Some(Shortcut::Reveal));
        assert_eq!(shortcut("c", control), Some(Shortcut::CopyPath));
        assert_eq!(shortcut("c", shifted), Some(Shortcut::CopyLine));
        assert_eq!(shortcut("c", Modifiers { alt: true, ..control }), None);
        assert_eq!(shortcut("enter", Modifiers::default()), None);
        for command in [Shortcut::CopyPath, Shortcut::CopyLine, Shortcut::Editor, Shortcut::Reveal] {
            assert!(!shortcut_allowed(command, true, None, Some(1)));
        }
        assert!(shortcut_allowed(Shortcut::FocusSearch, true, None, None));
        assert!(shortcut_allowed(Shortcut::FocusRoot, true, None, None));
        assert!(!shortcut_allowed(Shortcut::Editor, false, None, None));
        assert!(!shortcut_allowed(Shortcut::Reveal, false, None, None));
        assert!(shortcut_allowed(Shortcut::Editor, false, Some(1), Some(1)));
        assert!(shortcut_allowed(Shortcut::CopyPath, false, None, Some(1)));
    }

    #[test]
    fn file_search_shortcuts_preserve_selection_when_another_row_has_focus() {
        for command in [Shortcut::Editor, Shortcut::Reveal] {
            assert!(!shortcut_allowed(command, false, Some(2), Some(1)));
        }
        for command in [Shortcut::CopyPath, Shortcut::CopyLine] {
            assert!(shortcut_allowed(command, false, Some(2), Some(1)));
        }
    }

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
