//! Category choices have their own Jump scope while the popover is open.
use super::*;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;

pub(in crate::gpui_frontend::gesture_editor) struct CategoryPopup {
    core: ScopedJump,
    kind: BindingKind,
    revision: u64,
    values: Vec<String>,
    selected: Option<String>,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
}

fn adjacent_category(current: usize, count: usize, down: bool) -> Option<usize> {
    if current >= count { return None; }
    Some(if down { (current + 1) % count } else { (current + count - 1) % count })
}

impl CategoryPopup {
    fn name(index: usize) -> String { format!("category/option/{index}") }

    fn target(&self, frame: &JumpGeometryFrame, id: &TargetId) -> Option<usize> {
        if frame.generation != self.core.generation || !frame.has_target(id) { return None; }
        (0..self.values.len()).find(|&index| self.core.id(Self::name(index)) == *id)
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|focus| focus.is_focused(window))
    }

    fn initial(&self) -> Option<usize> {
        self.selected.as_ref().and_then(|selected| self.values.iter().position(|value| value == selected))
            .or_else(|| (!self.values.is_empty()).then_some(0))
    }

    fn focus_row(&self, index: usize, window: &mut Window, cx: &mut Context<BindAction>) {
        if let Some(focus) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            focus.focus(window, cx);
            cx.notify();
        }
    }
}

impl BindAction {
    fn binding_window_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        let Some(manager) = self.manager.upgrade() else { return false; };
        let manager = manager.read(cx);
        let native = self.native.as_ref().map(|host| host.native).or(manager.host_native);
        let host = self.native.as_ref().map_or(self.parent.window_id(), |host| host.window.window_id());
        self.mount.is_current() && self.pending.is_none() && !manager.busy
            && manager.binding_parent_current(cx.entity_id(), &self.mount, cx)
            && (self.native.is_some() || manager.host.window_id() == self.parent.window_id())
            && self.native.as_ref().is_none_or(|host| host.lease.load(Ordering::Acquire) && checked_hash_popup_visible(host.native))
            && window.is_window_active() && host == window.window_handle().window_id()
            && native.is_some_and(|native| native_window_is_valid(native)
                && checked_native_window(window).ok().flatten() == Some(native)
                && current_foreground_identity() == Some(native.identity))
    }

    fn category_source_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        let Some(popup) = self.category_popup.as_ref() else { return false; };
        let draft = self.kind.read(cx);
        let execute = draft.kind == BindingKind::Execute;
        draft.kind != BindingKind::ToggleLauncher && draft.kind == popup.kind && draft.revision == popup.revision
            && self.binding_window_current(window, cx) && !window.has_active_prompt()
            && self.picker.category_values(execute) == popup.values
            && self.picker.category_selected(execute, cx) == popup.selected
    }

    fn category_current(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.category_source_current(window, cx)
            && (self.category_focus.contains_focused(window, cx)
                || self.category_popup.as_ref().is_some_and(|popup| popup.focused(window).is_some()))
    }

    pub(in crate::gpui_frontend::gesture_editor::bind_action) fn category_popover(
        &self, execute: bool, disabled: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.picker.category_selected(execute, cx);
        let trigger = Button::new("gesture-binding-category-trigger")
            .label(selected.unwrap_or_else(|| "Select".into()))
            .accessibility_label("Category").track_focus(&self.category_trigger).disabled(disabled);
        let owner = cx.weak_entity();
        let content = self.category_popup.as_ref().map(|popup| self.category_rows(popup, cx));
        let popover = Popover::new("gesture-binding-category-popover").appearance(false)
            .trigger(trigger).track_focus(&self.category_focus)
            .open(self.category_popup.is_some() && !disabled)
            .on_open_change(move |open, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !*open {
                        view.category_popup = None;
                        cx.notify();
                        return;
                    }
                    let draft = view.kind.read(cx);
                    if disabled || draft.kind == BindingKind::ToggleLauncher
                        || (draft.kind == BindingKind::Execute) != execute
                        || !view.binding_window_current(window, cx)
                    { return; }
                    let Some(jump) = view.jump.as_mut() else { return; };
                    let core = ScopedJump::new("gesture-binding-category", jump.core.controller.fresh());
                    let values = view.picker.category_values(execute);
                    let rows = values.iter().map(|_| cx.focus_handle().tab_stop(true)).collect();
                    let popup = CategoryPopup {
                        core, kind: draft.kind, revision: draft.revision, values,
                        selected: view.picker.category_selected(execute, cx), rows, scroll: ScrollHandle::new(),
                    };
                    let opening = popup.core.generation;
                    jump.invalidate();
                    view.category_popup = Some(popup);
                    cx.notify();
                    let owner = cx.weak_entity();
                    window.on_next_frame(move |window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if view.category_focus.is_focused(window)
                                && view.category_source_current(window, cx)
                                && let Some(popup) = view.category_popup.as_ref().filter(|popup| popup.core.generation == opening)
                                && let Some(index) = popup.initial()
                            {
                                popup.focus_row(index, window, cx);
                            }
                        });
                    });
                });
            })
            .children(content);
        if let Some(jump) = self.jump.as_ref().filter(|_| !disabled) {
            jump.wrap("binding/category", "Action category", TargetKind::ComboBox, &self.category_trigger, popover, cx)
        } else {
            popover.into_any_element()
        }
    }

    fn category_select(&mut self, opening: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.category_current(window, cx) { return; }
        let Some(popup) = self.category_popup.as_ref().filter(|popup| popup.core.generation == opening) else { return; };
        let Some(value) = popup.values.get(index).cloned() else { return; };
        let category = if popup.kind == BindingKind::Execute { &self.picker.saved_category } else { &self.picker.category };
        category.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
        self.category_popup = None;
        self.category_trigger.focus(window, cx);
        cx.notify();
    }

    fn category_arrow(&mut self, opening: u64, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.category_current(window, cx) { return; }
        let Some(popup) = self.category_popup.as_ref().filter(|popup| popup.core.generation == opening) else { return; };
        let current = popup.focused(window).or_else(|| popup.initial()).unwrap_or(0);
        if let Some(next) = adjacent_category(current, popup.rows.len(), down) {
            popup.focus_row(next, window, cx);
        }
    }

    fn category_confirm(&mut self, opening: u64, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.category_popup.as_ref().filter(|popup| popup.core.generation == opening)
            .and_then(|popup| popup.focused(window)
                .or_else(|| self.category_focus.is_focused(window).then(|| popup.initial()).flatten()));
        if let Some(index) = index { self.category_select(opening, index, window, cx); }
    }

    fn category_dismiss(&mut self, opening: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.category_current(window, cx)
            || !self.category_popup.as_ref().is_some_and(|popup| popup.core.generation == opening)
        { return; }
        self.category_popup = None;
        self.category_trigger.focus(window, cx);
        cx.notify();
    }

    #[inline(never)]
    fn category_rows(&self, popup: &CategoryPopup, cx: &mut Context<Self>) -> AnyElement {
        let opening = popup.core.generation;
        let draft = popup.core.begin();
        let mut rows = div().id("gesture-binding-category-rows").flex().flex_col().gap_1()
            .max_h(px(200.)).overflow_y_scroll().track_scroll(&popup.scroll);
        for (index, value) in popup.values.iter().enumerate() {
            let selected = popup.selected.as_ref() == Some(value);
            let button = Button::new(("gesture-binding-category-row", index))
                .label(if selected { format!("✓ {value}") } else { value.clone() })
                .track_focus(&popup.rows[index]).w_full()
                .on_click(cx.listener(move |view, _, window, cx| view.category_select(opening, index, window, cx)));
            let button = if draft.is_some() {
                popup.core.wrap(button, CategoryPopup::name(index), "Category option", TargetKind::Selectable,
                    index as u64, draft.clone(), cx)
            } else { button.into_any_element() };
            rows = rows.child(button);
        }
        let publisher = draft.map(|draft| popup.core.publish(draft, cx, move |view, frame, window, cx, changed| {
            let Some(popup) = view.category_popup.as_mut().filter(|popup| popup.core.generation == opening) else { return; };
            if !window.is_window_active() || !view.category_focus.contains_focused(window, cx) {
                if popup.core.controller.retire() { cx.notify(); }
            } else if popup.core.controller.reconcile_frame(Some(frame))
                || (changed && popup.core.controller.is_active() && frame.matches_active_session)
            { cx.notify(); }
        }));
        div().id("gesture-binding-category-menu").key_context("PopupMenu")
            .role(Role::Menu).aria_label("Action category")
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                cx.stop_propagation();
                view.category_arrow(opening, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                cx.stop_propagation();
                view.category_arrow(opening, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                cx.stop_propagation();
                view.category_confirm(opening, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                cx.stop_propagation();
                view.category_dismiss(opening, window, cx);
            }))
            // Popover's tracked handle is used to enter the popup. Keep it in the
            // rendered dispatch tree so keyboard events reach the menu and Jump.
            .child(div().id("gesture-binding-category-viewport").key_context("GestureBindingCategory")
                .track_focus(&self.category_focus).flex().flex_col().w(px(240.)).p_2()
                .bg(appearance::to_hsla(appearance::current(cx).palette.panel_surface))
                .border_1().border_color(appearance::to_hsla(appearance::current(cx).palette.control_border))
                .rounded_sm().child(rows).children(publisher)
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "space" && event.keystroke.modifiers == Modifiers::default() {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held { view.category_confirm(opening, window, cx); }
                    }
                })))
            .into_any_element()
    }

    pub(super) fn handle_category_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let contexts = window.context_stack();
        let held = receipt.held && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self.category_popup.as_ref().is_some_and(|popup| popup.focused(window).is_some());
        if !context_stack_has_primary(&contexts, "GestureBindingCategory")
            || !self.category_current(window, cx) || window.has_active_dialog(cx)
            || !self.category_popup.as_ref().is_some_and(|popup| {
                let native = self.native.as_ref().map(|host| host.native)
                    .or_else(|| self.manager.upgrade().and_then(|manager| manager.read(cx).host_native));
                scoped_jump::host_matches(native, true, true, window.is_window_active(), receipt)
                    && (held || popup.core.controller.should_process_key_down(receipt))
            })
        { return false; }
        if held { return true; }
        let popup = self.category_popup.as_mut().unwrap();
        let slot = popup.core.frame.clone();
        let frame = slot.borrow();
        let retired = popup.core.controller.reconcile_frame(frame.as_ref());
        let result = popup.core.controller.process_key_down(receipt, frame.as_ref(), popup.core.generation);
        let index = result.selected_target.as_ref().and_then(|id| popup.target(frame.as_ref()?, id));
        drop(frame);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut popup.core.controller, &mut root.search_jump_mode);
        });
        if let Some(index) = index { popup.focus_row(index, window, cx); }
        if retired || result.repaint { cx.notify(); }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn category_navigation_wraps_and_rejects_missing_rows() {
        assert_eq!(adjacent_category(0, 0, true), None);
        assert_eq!(adjacent_category(3, 3, false), None);
        assert_eq!(adjacent_category(0, 3, false), Some(2));
        assert_eq!(adjacent_category(2, 3, true), Some(0));
        assert_eq!(adjacent_category(1, 3, true), Some(2));
    }

    #[::core::prelude::v1::test]
    fn category_jump_rejects_foreign_and_clipped_targets() {
        let core = ScopedJump::new("gesture-binding-category",
            JumpModeController::new(true, Default::default(), Default::default()));
        let other = ScopedJump::new("gesture-binding-category",
            JumpModeController::new(true, Default::default(), Default::default()));
        let metrics = multi_launcher::gui::theme::resolve_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark,
        ).metrics;
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(180.), px(32.)));
        let clipped = Bounds::new(point(px(0.), px(0.)), size(px(180.), px(1.)));
        let mut draft = JumpGeometryDraft::new(core.generation);
        for index in 0..2 {
            let meta = TargetMetadata::new(core.id(CategoryPopup::name(index)), "Category option",
                TargetKind::Selectable, index as u64);
            draft.targets.push(clipped_jump_geometry(meta, bounds, if index == 0 { bounds } else { clipped }).unwrap());
        }
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        let popup = CategoryPopup {
            core, kind: BindingKind::SetQuery, revision: 1, values: vec!["one".into(), "two".into()],
            selected: Some("one".into()), rows: Vec::new(), scroll: ScrollHandle::new(),
        };
        assert_eq!(popup.target(&frame, &popup.core.id(CategoryPopup::name(0))), Some(0));
        assert_eq!(popup.target(&frame, &popup.core.id(CategoryPopup::name(1))), None);
        assert_eq!(popup.target(&frame, &other.id(CategoryPopup::name(0))), None);
    }
}
