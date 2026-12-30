//! Retained Quick Notes menus keep their actions separate from Jump focus.
use super::*;
use gpui_kit::component::{Icon, IconName};
use std::cell::Cell;

#[derive(Clone)]
enum PopupItem {
    Browse(BrowseNoteAction),
    Timestamp,
    Meta,
    Separator,
    Label,
}

#[derive(Clone)]
struct PopupSpec {
    name: String,
    label: String,
    item: PopupItem,
}

impl PopupSpec {
    fn new(name: impl Into<String>, label: impl Into<String>, item: PopupItem) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            item,
        }
    }

    fn actionable(&self) -> bool {
        !matches!(self.item, PopupItem::Separator | PopupItem::Label)
    }
}

fn browse_specs(
    aliases: bool,
    templates: bool,
    todos: impl IntoIterator<Item = TodoEntry>,
) -> Vec<PopupSpec> {
    let mut items = vec![
        PopupSpec::new("open", "Open", PopupItem::Browse(BrowseNoteAction::Open)),
        PopupSpec::new("edit", "Edit", PopupItem::Browse(BrowseNoteAction::Edit)),
        PopupSpec::new(
            "external",
            "Open externally",
            PopupItem::Browse(BrowseNoteAction::OpenExternally),
        ),
        PopupSpec::new(
            "copy-link",
            "Copy link",
            PopupItem::Browse(BrowseNoteAction::CopyLink),
        ),
        PopupSpec::new(
            "copy-slug",
            "Copy slug",
            PopupItem::Browse(BrowseNoteAction::CopySlug),
        ),
    ];
    for (label, action) in browse_menu_optional_actions(aliases, templates) {
        let name = match action {
            BrowseNoteAction::ManageAliases => "aliases",
            BrowseNoteAction::CreateNoteFromTemplate => "template",
            _ => continue,
        };
        items.push(PopupSpec::new(name, label, PopupItem::Browse(action)));
    }
    items.push(PopupSpec::new("meta", "Meta", PopupItem::Meta));
    items.push(PopupSpec::new(
        "remove",
        "Remove Note",
        PopupItem::Browse(BrowseNoteAction::Remove),
    ));
    items.push(PopupSpec::new("", "", PopupItem::Separator));
    items.push(PopupSpec::new("", "Link to todo", PopupItem::Label));
    for todo in todos.into_iter().take(8) {
        items.push(PopupSpec::new(
            format!("todo/{}", todo.note_reference_id()),
            browse_todo_menu_label(&todo),
            PopupItem::Browse(BrowseNoteAction::LinkTodo(todo)),
        ));
    }
    items
}

fn meta_spec() -> PopupSpec {
    PopupSpec::new(
        "meta/wrap-links",
        "Wrap links in note",
        PopupItem::Browse(BrowseNoteAction::WrapLinks),
    )
}

struct PopupRow {
    spec: PopupSpec,
    focus: FocusHandle,
}

impl PopupRow {
    fn new(spec: PopupSpec, cx: &mut Context<QuickNotesView>) -> Self {
        Self {
            spec,
            focus: cx.focus_handle(),
        }
    }

    fn target_name(&self) -> String {
        format!("popup/{}", self.spec.name)
    }
}

pub(super) struct PopupRows {
    items: Vec<PopupRow>,
    meta: Option<PopupRow>,
    meta_open: bool,
    scroll: ScrollHandle,
    meta_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    submenu_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl PopupRows {
    pub(super) fn focus_handles(&self) -> Vec<FocusHandle> {
        self.items
            .iter()
            .filter(|row| row.spec.actionable())
            .map(|row| row.focus.clone())
            .chain(self.meta.iter().map(|row| row.focus.clone()))
            .collect()
    }

    pub(super) fn browse(
        aliases: bool,
        templates: bool,
        todos: impl IntoIterator<Item = TodoEntry>,
        cx: &mut Context<QuickNotesView>,
    ) -> Self {
        Self {
            items: browse_specs(aliases, templates, todos)
                .into_iter()
                .map(|spec| PopupRow::new(spec, cx))
                .collect(),
            meta: Some(PopupRow::new(meta_spec(), cx)),
            meta_open: false,
            scroll: ScrollHandle::new(),
            meta_bounds: Default::default(),
            submenu_bounds: Default::default(),
        }
    }

    pub(super) fn draft(cx: &mut Context<QuickNotesView>) -> Self {
        Self {
            items: vec![PopupRow::new(
                PopupSpec::new("timestamp", "Insert timestamp", PopupItem::Timestamp),
                cx,
            )],
            meta: None,
            meta_open: false,
            scroll: ScrollHandle::new(),
            meta_bounds: Default::default(),
            submenu_bounds: Default::default(),
        }
    }

    fn active(&self) -> &[PopupRow] {
        if self.meta_open {
            self.meta.as_slice()
        } else {
            &self.items
        }
    }

    fn row(&self, pick: PopupPick) -> Option<&PopupRow> {
        match pick {
            PopupPick::Root(index) => self.items.get(index),
            PopupPick::Meta => self.meta.as_ref(),
        }
    }

    fn selected(&self, window: &Window) -> Option<PopupPick> {
        if self.meta_open
            && self
                .meta
                .as_ref()
                .is_some_and(|row| row.focus.is_focused(window))
        {
            return Some(PopupPick::Meta);
        }
        self.items
            .iter()
            .position(|row| row.spec.actionable() && row.focus.is_focused(window))
            .map(PopupPick::Root)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupPick {
    Root(usize),
    Meta,
}

pub(super) enum PopupSelection {
    Browse(Rc<RefCell<Option<BrowseNoteAction>>>),
    Draft(Rc<RefCell<bool>>),
}

impl PopupSelection {
    fn choose(&self, item: &PopupItem) -> bool {
        match (self, item) {
            (Self::Browse(selected), PopupItem::Browse(action)) => {
                *selected.borrow_mut() = Some(action.clone());
                true
            }
            (Self::Draft(selected), PopupItem::Timestamp) => {
                *selected.borrow_mut() = true;
                true
            }
            _ => false,
        }
    }
}

pub(super) fn watch_focus(
    menu: &Entity<PopupMenu>,
    rows: &PopupRows,
    window: &mut Window,
    cx: &mut Context<QuickNotesView>,
) -> Vec<Subscription> {
    let id = menu.entity_id();
    let handles = std::iter::once(menu.focus_handle(cx))
        .chain(
            rows.items
                .iter()
                .filter(|row| row.spec.actionable())
                .map(|row| row.focus.clone()),
        )
        .chain(rows.meta.iter().map(|row| row.focus.clone()));
    handles
        .map(|focus| {
            cx.on_focus_out(&focus, window, move |_, _, window, cx| {
                let owner = cx.weak_entity();
                window.defer(cx, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if !view.popup_owns_focus(window, cx)
                            && let Some(menu) = view
                                .context_menu
                                .as_ref()
                                .filter(|menu| menu.menu.entity_id() == id)
                        {
                            menu.menu.update(cx, |_, cx| cx.emit(DismissEvent));
                        }
                    });
                });
            })
        })
        .collect()
}

impl QuickNotesView {
    pub(super) fn popup_owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.context_menu.as_ref().is_some_and(|menu| {
            menu.menu.focus_handle(cx).is_focused(window)
                || menu
                    .rows
                    .items
                    .iter()
                    .any(|row| row.spec.actionable() && row.focus.is_focused(window))
                || (menu.rows.meta_open
                    && menu
                        .rows
                        .meta
                        .as_ref()
                        .is_some_and(|row| row.focus.is_focused(window)))
        })
    }

    fn popup_scope(&self) -> Option<(EntityId, bool)> {
        let menu = self.context_menu.as_ref()?;
        (self.open
            && self.mount.is_current()
            && !self.pending
            && !self.rehosting
            && !self.transition_pending
            && !self.admission.is_fenced()
            && menu.in_draft == self.draft.is_some()
            && menu.generation == self.projection_generation.load(Ordering::Acquire))
        .then(|| (menu.menu.entity_id(), menu.rows.meta_open))
    }

    fn popup_key_current(&self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.popup_scope().is_some_and(|(current, _)| current == id)
            && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .quick_notes_view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == cx.entity_id())
            })
            && self.current_with_popup(window, cx, true)
    }

    pub(super) fn handle_popup_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.popup_scope().map(|(id, _)| id) else {
            return false;
        };
        if !self.popup_key_current(id, window, cx) {
            return false;
        }
        // Closing restores the issuing control before any later Tab traversal.
        self.dismiss_jump_popup(id, window, cx);
        true
    }

    pub(super) fn retire_popup(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.context_menu.as_ref() {
            menu.menu.update(cx, |_, cx| cx.emit(DismissEvent));
        }
    }

    fn dismiss_jump_popup(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup_key_current(id, window, cx)
            && let Some(menu) = &self.context_menu
        {
            menu.menu.update(cx, |_, cx| cx.emit(DismissEvent));
        }
    }

    fn activate_jump_popup(
        &mut self,
        id: EntityId,
        pick: PopupPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.popup_key_current(id, window, cx) {
            return;
        }
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        let Some(row) = menu.rows.row(pick) else {
            return;
        };
        if matches!(row.spec.item, PopupItem::Meta) {
            let Some(focus) = menu.rows.meta.as_ref().map(|row| row.focus.clone()) else {
                return;
            };
            menu.rows.meta_open = true;
            menu.rows.submenu_bounds.set(None);
            self.jump.invalidate();
            focus.focus(window, cx);
            cx.notify();
        } else if menu.selection.choose(&row.spec.item) {
            self.dismiss_jump_popup(id, window, cx);
        }
    }

    fn hover_jump_popup(
        &mut self,
        id: EntityId,
        pick: PopupPick,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !hovered || window.last_input_was_keyboard() || !self.popup_key_current(id, window, cx) {
            return;
        }
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        let Some(row) = menu.rows.row(pick).filter(|row| row.spec.actionable()) else {
            return;
        };
        let focus = row.focus.clone();
        let open = match pick {
            PopupPick::Root(_) => matches!(row.spec.item, PopupItem::Meta),
            PopupPick::Meta if menu.rows.meta_open => true,
            PopupPick::Meta => return,
        };
        if menu.rows.meta_open != open {
            menu.rows.meta_open = open;
            menu.rows.submenu_bounds.set(None);
            self.jump.invalidate();
        }
        focus.focus(window, cx);
        cx.notify();
    }

    fn close_jump_submenu(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.popup_key_current(id, window, cx) {
            return false;
        }
        let Some(menu) = self
            .context_menu
            .as_mut()
            .filter(|menu| menu.rows.meta_open)
        else {
            return false;
        };
        let focus = menu
            .rows
            .items
            .iter()
            .find(|row| matches!(row.spec.item, PopupItem::Meta))
            .map(|row| row.focus.clone());
        if let Some(index) = menu
            .rows
            .items
            .iter()
            .position(|row| matches!(row.spec.item, PopupItem::Meta))
        {
            menu.rows.scroll.scroll_to_item(index);
        }
        menu.rows.meta_open = false;
        menu.rows.submenu_bounds.set(None);
        self.jump.invalidate();
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        cx.notify();
        true
    }

    fn move_jump_popup(
        &mut self,
        id: EntityId,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.popup_key_current(id, window, cx) {
            return;
        }
        let Some(menu) = self.context_menu.as_ref() else {
            return;
        };
        let rows: Vec<_> = menu
            .rows
            .active()
            .iter()
            .filter(|row| row.spec.actionable())
            .collect();
        if rows.is_empty() {
            return;
        }
        let current = rows.iter().position(|row| row.focus.is_focused(window));
        let next = match (current, forward) {
            (Some(index), true) => (index + 1) % rows.len(),
            (Some(index), false) => (index + rows.len() - 1) % rows.len(),
            (None, true) => 0,
            (None, false) => rows.len() - 1,
        };
        if !menu.rows.meta_open
            && let Some(index) = menu
                .rows
                .items
                .iter()
                .position(|row| row.focus == rows[next].focus)
        {
            menu.rows.scroll.scroll_to_item(index);
        }
        rows[next].focus.focus(window, cx);
        cx.notify();
    }

    fn popup_target(&self, target: &TargetId, frame: &JumpGeometryFrame) -> Option<FocusHandle> {
        if frame.generation != self.jump.core.generation || !frame.has_target(target) {
            return None;
        }
        self.context_menu
            .as_ref()?
            .rows
            .active()
            .iter()
            .find_map(|row| {
                (row.spec.actionable() && self.jump.core.id(row.target_name()) == *target)
                    .then(|| row.focus.clone())
            })
    }

    pub(super) fn handle_popup_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.popup_scope().is_none()
            || self.jump.popup_scope != self.popup_scope()
            || window.has_active_prompt()
            || !self.current_with_popup(window, cx, true)
            || !scoped_jump::host_matches(
                self.native,
                self.host.window_id() == window.window_handle().window_id(),
                self.popout || self.visibility.visible.load(Ordering::Acquire),
                window.is_window_active(),
                receipt,
            )
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
        {
            return true;
        }
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let slot = self.jump.core.frame.clone();
        let frame = slot.borrow();
        let retired = self.jump.core.controller.reconcile_frame(frame.as_ref());
        let outcome = self.jump.core.controller.process_key_down(
            receipt,
            frame.as_ref(),
            self.jump.core.generation,
        );
        let focus = outcome
            .selected_target
            .as_ref()
            .and_then(|id| self.popup_target(id, frame.as_ref()?));
        drop(frame);
        // A hint only focuses its row. Enter or a click invokes the action.
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }

    fn render_popup_row(
        &self,
        row: &PopupRow,
        pick: PopupPick,
        id: EntityId,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        order: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = appearance::current(cx).palette;
        if matches!(row.spec.item, PopupItem::Separator) {
            return div()
                .h(px(1.))
                .my(px(3.))
                .bg(appearance::to_hsla(palette.control_border))
                .into_any_element();
        }
        if !row.spec.actionable() {
            return div()
                .px(px(7.))
                .py(px(3.))
                .text_color(appearance::to_hsla(palette.primary_text))
                .child(row.spec.label.clone())
                .into_any_element();
        }
        let meta = matches!(row.spec.item, PopupItem::Meta);
        let meta_open = self
            .context_menu
            .as_ref()
            .is_some_and(|menu| menu.rows.meta_open);
        let bounds = self
            .context_menu
            .as_ref()
            .map(|menu| menu.rows.meta_bounds.clone())
            .unwrap_or_default();
        let label = row.spec.label.clone();
        let element = div()
            .id(("quick-notes-popup-row", order as usize))
            .relative()
            .flex()
            .items_center()
            .gap_x(px(6.))
            .flex_shrink_0()
            .min_h(px(27.))
            .px(px(7.))
            .py(px(3.))
            .rounded(px(3.))
            .border_1()
            .border_color(gpui::transparent_black())
            .role(gpui_kit::accesskit::Role::MenuItem)
            .aria_label(label.clone())
            .when(meta, |row| {
                row.aria_expanded(meta_open).child(
                    canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
            })
            .track_focus(&row.focus)
            .focus(|row| {
                row.border_color(appearance::to_hsla(palette.focus))
                    .bg(appearance::to_hsla(palette.selection_fill))
            })
            .hover(|row| row.bg(appearance::to_hsla(palette.control_hover_fill)))
            .child(div().flex_1().min_w_0().whitespace_normal().child(label))
            .when(meta, |row| {
                row.child(Icon::new(IconName::ChevronRight).xsmall())
            })
            .on_hover(cx.listener(move |view, hovered: &bool, window, cx| {
                view.hover_jump_popup(id, pick, *hovered, window, cx);
            }))
            .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                view.activate_jump_popup(id, pick, window, cx);
            }));
        self.jump.core.wrap(
            element,
            row.target_name(),
            &row.spec.label,
            multi_launcher::launcher::jump_mode::TargetKind::Action,
            order,
            draft,
            cx,
        )
    }

    #[inline(never)]
    pub(super) fn render_jump_popup(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui_kit::base::actions::{
            Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp,
        };
        let scope = self.popup_scope();
        if self.jump.popup_scope != scope {
            self.jump.invalidate();
            self.jump.popup_scope = scope;
        }
        let Some(menu) = self.context_menu.as_ref() else {
            return Empty.into_any_element();
        };
        let id = menu.menu.entity_id();
        let focus = menu.menu.focus_handle(cx);
        let meta_open = menu.rows.meta_open;
        let meta_bounds = menu.rows.meta_bounds.get();
        let submenu_bounds = menu.rows.submenu_bounds.clone();
        let draft = self.jump.core.begin();
        let publisher = draft.as_ref().map(|draft| {
            let slot = self.jump.core.frame.clone();
            let mount = self.mount.clone();
            self.jump.core.publish(
                draft.clone(),
                cx,
                move |view, frame, window, cx, changed| {
                    if !mount.is_current()
                        || !mount.matches(&view.mount)
                        || !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.host.window_id() != window.window_handle().window_id()
                        || view.popup_scope() != scope
                    {
                        return;
                    }
                    if !window.is_window_active() || !view.popup_owns_focus(window, cx) {
                        if view.jump.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                },
            )
        });
        let Some(menu) = self.context_menu.as_ref() else {
            return Empty.into_any_element();
        };
        let max_height = (window.viewport_size().height - px(16.)).max(px(40.));
        let mut rows = div()
            .id("quick-notes-popup-scroll")
            .flex()
            .flex_col()
            .gap_y(px(2.))
            .p(px(4.))
            .overflow_y_scroll()
            .max_h(max_height)
            .track_scroll(&menu.rows.scroll);
        for (index, row) in menu.rows.items.iter().enumerate() {
            rows = rows.child(self.render_popup_row(
                row,
                PopupPick::Root(index),
                id,
                (!meta_open).then(|| draft.clone()).flatten(),
                index as u64,
                cx,
            ));
        }
        let theme = appearance::current(cx).palette;
        let width = px(270.).min(super::super::note_editor::context_menu_width_limit(window));
        let mut submenu = None;
        let mut publisher = publisher;
        if meta_open
            && let Some(bounds) = meta_bounds
            && let Some(row) = menu.rows.meta.as_ref()
        {
            let child_bounds = submenu_bounds.clone();
            let child = div()
                .id("quick-notes-meta-submenu")
                .relative()
                .key_context("PopupMenu")
                .role(gpui_kit::accesskit::Role::Menu)
                .w(width)
                .bg(appearance::to_hsla(theme.panel_surface))
                .border_1()
                .border_color(appearance::to_hsla(theme.control_border))
                .rounded(px(5.))
                .child(
                    canvas(
                        move |rect, _, _| child_bounds.set(Some(rect)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .p(px(4.))
                        .child(self.render_popup_row(
                            row,
                            PopupPick::Meta,
                            id,
                            draft.clone(),
                            0,
                            cx,
                        )),
                )
                .children(publisher.take());
            submenu = Some(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .attach(bounds, Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(child),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY + 1),
            );
        }
        div()
            .id("quick-notes-popup")
            .relative()
            .key_context("PopupMenu")
            .role(gpui_kit::accesskit::Role::Menu)
            .track_focus(&focus)
            .bg(appearance::to_hsla(theme.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(theme.control_border))
            .rounded(px(5.))
            .w(width)
            .max_h(max_height)
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if view.popup_key_current(id, window, cx) {
                    cx.stop_propagation();
                    view.move_jump_popup(id, false, window, cx);
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if view.popup_key_current(id, window, cx) {
                    cx.stop_propagation();
                    view.move_jump_popup(id, true, window, cx);
                }
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if view.popup_key_current(id, window, cx) {
                    cx.stop_propagation();
                    if let Some(pick) = view
                        .context_menu
                        .as_ref()
                        .and_then(|menu| menu.rows.selected(window))
                    {
                        view.activate_jump_popup(id, pick, window, cx);
                    }
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectRight, window, cx| {
                if view.popup_key_current(id, window, cx)
                    && let Some(pick @ PopupPick::Root(_)) = view
                        .context_menu
                        .as_ref()
                        .and_then(|menu| menu.rows.selected(window))
                    && view
                        .context_menu
                        .as_ref()
                        .and_then(|menu| menu.rows.row(pick))
                        .is_some_and(|row| matches!(row.spec.item, PopupItem::Meta))
                {
                    cx.stop_propagation();
                    view.activate_jump_popup(id, pick, window, cx);
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectLeft, window, cx| {
                if view.close_jump_submenu(id, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                if view.popup_key_current(id, window, cx) {
                    cx.stop_propagation();
                    if !view.close_jump_submenu(id, window, cx) {
                        view.dismiss_jump_popup(id, window, cx);
                    }
                }
            }))
            .on_mouse_down_out(
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if !submenu_bounds
                        .get()
                        .is_some_and(|bounds| bounds.contains(&event.position))
                    {
                        view.dismiss_jump_popup(id, window, cx);
                    }
                }),
            )
            .child(rows)
            .children(submenu)
            .children(publisher)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn todo(index: usize) -> TodoEntry {
        TodoEntry {
            id: format!("id-{index}"),
            text: format!("Task {index} π"),
            done: false,
            priority: 0,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn browse_popup_preserves_stock_order_options_and_eight_todo_limit() {
        let names = |aliases, templates| {
            browse_specs(aliases, templates, (0..12).map(todo))
                .into_iter()
                .filter(PopupSpec::actionable)
                .map(|spec| spec.name)
                .collect::<Vec<_>>()
        };
        let names = names(true, true);
        assert_eq!(
            &names[..9],
            [
                "open",
                "edit",
                "external",
                "copy-link",
                "copy-slug",
                "aliases",
                "template",
                "meta",
                "remove"
            ]
        );
        assert_eq!(names.len(), 17);
        assert_eq!(names.last().map(String::as_str), Some("todo/id-7"));
        let minimal = browse_specs(false, false, std::iter::empty());
        assert_eq!(minimal.iter().filter(|spec| spec.actionable()).count(), 7);
        assert!(
            minimal
                .iter()
                .any(|spec| matches!(spec.item, PopupItem::Label))
        );
        assert_eq!(meta_spec().name, "meta/wrap-links");
    }

    #[::core::prelude::v1::test]
    fn jump_to_meta_only_focuses_and_explicit_selection_chooses_the_child() {
        let selected = Rc::new(RefCell::new(None));
        let selection = PopupSelection::Browse(selected.clone());
        let mut core = scoped_jump::ScopedJump::new(
            "quick-notes",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let specs = browse_specs(true, true, [todo(0)]);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(360.), px(600.)));
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let mut draft = JumpGeometryDraft::new(core.generation);
        for (index, spec) in specs.iter().filter(|spec| spec.actionable()).enumerate() {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 30.)),
                size(px(180.), px(27.)),
            );
            let metadata = TargetMetadata::new(
                core.id(format!("popup/{}", spec.name)),
                &spec.label,
                TargetKind::Action,
                index as u64,
            );
            draft
                .targets
                .push(clipped_jump_geometry(metadata, bounds, viewport).unwrap());
        }
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(core.controller.start(&frame));
        let hint = core.controller.hint_for(&core.id("popup/meta")).unwrap();
        assert_eq!(hint.as_str().len(), 1);
        let virtual_key = hint.as_str().as_bytes()[0].into();
        let key = PhysicalKeydown {
            hwnd: 42,
            virtual_key,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let outcome = core
            .controller
            .process_key_down(key, Some(&frame), core.generation);
        assert_eq!(outcome.selected_target, Some(core.id("popup/meta")));
        assert!(selected.borrow().is_none());
        assert!(!selection.choose(&PopupItem::Meta));
        assert!(selection.choose(&meta_spec().item));
        assert!(matches!(
            *selected.borrow(),
            Some(BrowseNoteAction::WrapLinks)
        ));

        // A root frame cannot be used to select a child after the submenu opens.
        assert!(core.controller.start(&frame));
        let mut child = JumpGeometryDraft::new(core.generation);
        let metadata = TargetMetadata::new(
            core.id("popup/meta/wrap-links"),
            "Wrap links in note",
            TargetKind::Action,
            0,
        );
        child.targets.push(
            clipped_jump_geometry(
                metadata,
                Bounds::new(point(px(0.), px(0.)), size(px(180.), px(27.))),
                viewport,
            )
            .unwrap(),
        );
        let child = child.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(core.controller.reconcile_frame(Some(&child)));
        assert!(!child.has_target(&core.id("popup/meta")));
    }

    #[::core::prelude::v1::test]
    fn draft_selection_rejects_browse_actions() {
        let selected = Rc::new(RefCell::new(false));
        let selection = PopupSelection::Draft(selected.clone());
        assert!(!selection.choose(&PopupItem::Browse(BrowseNoteAction::Open)));
        assert!(!*selected.borrow());
        assert!(selection.choose(&PopupItem::Timestamp));
        assert!(*selected.borrow());
    }
}
