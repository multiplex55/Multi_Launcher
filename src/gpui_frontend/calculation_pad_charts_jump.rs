//! Chart Jump measures live controls and only transfers focus.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind, TargetMetadata};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};
use gpui_kit::accesskit::Toggled;
use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use gpui_kit::base::Popover;
use crate::gpui_frontend::scoped_jump::badge_slot;

pub(super) struct Selector {
    pub(super) kind: SelectorKind,
    mount: utility_mount::MountReceipt,
    runtime: Runtime,
    pub(super) expected: ChartSource,
    rows: Vec<SelectorRow>,
    focus: Vec<FocusHandle>,
    scroll: ScrollHandle,
    core: scoped_jump::ScopedJump,
}

fn selector_target_row(
    core: &scoped_jump::ScopedJump,
    rows: &[SelectorRow],
    source: &ChartSource,
    frame: &JumpGeometryFrame,
    target: &TargetId,
) -> Option<usize> {
    if frame.generation != core.generation || !frame.has_target(target) {
        return None;
    }
    rows.iter().enumerate().find_map(|(index, row)| {
        (selector_row_visible(row, source) && core.id(format!("row/{index}")) == *target).then_some(index)
    })
}

impl Selector {
    pub(super) fn runtime_current(&self, runtime: &Runtime) -> bool {
        self.runtime.identity == runtime.identity && self.runtime.data.basis == runtime.data.basis
            && same_result(&self.runtime.data.evaluation, &runtime.data.evaluation)
            && same_result(&self.runtime.data.table, &runtime.data.table)
    }

    fn target(&self, index: usize) -> TargetId {
        self.core.id(format!("row/{index}"))
    }

    fn target_row(&self, frame: &JumpGeometryFrame, target: &TargetId) -> Option<usize> {
        selector_target_row(&self.core, &self.rows, &self.expected, frame, target)
    }

    fn focus_row(&self, index: usize, window: &mut Window, cx: &mut Context<ChartsView>) {
        if !self.rows.get(index).is_some_and(|row| selector_row_visible(row, &self.expected)) { return; }
        let visible = self.rows[..index].iter().filter(|row| selector_row_visible(row, &self.expected)).count();
        self.scroll.scroll_to_item(visible);
        self.focus[index].focus(window, cx);
        cx.notify();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scope {
    owner: u64,
    mount: u64,
    revision: u64,
    edits: u64,
    native: bool,
    visibility: u64,
}

type Bindings = HashMap<String, FocusHandle>;
pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    previous: RefCell<Bindings>,
    bindings: RefCell<Bindings>,
    _guards: Vec<Subscription>,
}

pub(super) fn button(
    panel: Option<&Panel>,
    element: Button,
    id: &str,
    index: usize,
    label: &str,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("{id}/{index}");
    let focus = panel
        .previous
        .borrow_mut()
        .remove(&name)
        .unwrap_or_else(|| cx.focus_handle());
    let order = panel.bindings.borrow().len() as u64;
    let element = panel
        .core
        .reserve_button_hint(element.track_focus(&focus), 128, order, cx);
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        label,
        TargetKind::Button,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

pub(super) fn field(
    panel: Option<&Panel>,
    element: impl IntoElement,
    index: usize,
    focus: FocusHandle,
    label: &str,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("input/{index}");
    let order = panel.bindings.borrow().len() as u64;
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        label,
        TargetKind::TextEntry,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

pub(super) fn summary(
    panel: Option<&Panel>,
    element: impl IntoElement,
    focus: FocusHandle,
    index: usize,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("summary/{index}");
    let order = panel.bindings.borrow().len() as u64;
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        "Distribution summary row",
        TargetKind::Selectable,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

fn same_result<T>(left: &Option<Arc<T>>, right: &Option<Arc<T>>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl ChartsView {
    fn selector_catalog(&self, kind: SelectorKind) -> Vec<SelectorRow> {
        let data = &self.runtime.data;
        let vectors = data.evaluation.as_ref().filter(|e| Some(e.basis) == data.basis)
            .map_or_else(Vec::new, |e| chart_adapter::vector_choices(e));
        let outputs = data.table.as_ref().map_or(&[][..], |t| t.basis.definition.outputs.as_slice());
        selector_rows(kind, &self.definition().source, &vectors, outputs)
    }

    fn selector_current(&self, opening: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(selector) = &self.selector else { return false; };
        selector.core.generation == opening && selector.mount.is_current() && selector.mount.matches(&self.mount)
            && selector.runtime_current(&self.runtime) && selector.expected == self.definition().source
            && self.selector_focus.contains_focused(window, cx)
            && self.jump_scope(cx).is_some() && self.jump_unobstructed(window, cx)
            && self.owns(&Ticket { mount: self.mount.clone(), revision: self.revision }, window, cx)
    }

    pub(super) fn chart_selector(
        &self, kind: SelectorKind, panel: Option<&Panel>, definition: &ChartDefinition,
        vectors: &[(ChartVectorReference, String)], content: Option<AnyElement>, cx: &Context<Self>,
    ) -> AnyElement {
        let opening = self.selector.as_ref().filter(|s| s.kind == kind).map(|s| s.core.generation);
        let label = if kind == SelectorKind::X {
            let selected = match &definition.source {
                ChartSource::Vectors { x: Some(reference), .. } => vectors.iter().find(|(v, _)| v == reference)
                    .map_or_else(|| format!("{} (unavailable)", chart_adapter::reference_label(reference)), |(_, label)| label.clone()),
                _ => "Indexes 0…N−1".into(),
            };
            format!("X: {selected} ▾")
        } else { format!("{} ▾", kind.label()) };
        let focus = self.selector_anchors[kind.index()].clone();
        let mut trigger = Button::new(kind.key()).small().label(label).accessibility_label(kind.label())
            .track_focus(&focus).selected(opening.is_some());
        let trigger = if let Some(panel) = panel {
            let name = format!("{}/0", kind.key());
            let order = panel.bindings.borrow().len() as u64;
            trigger = panel.core.reserve_button_hint(trigger, 128, order, cx);
            panel.bindings.borrow_mut().insert(name.clone(), focus);
            panel.core.wrap(trigger, name, kind.label(), TargetKind::ComboBox, order, Some(panel.draft.clone()), cx)
        } else { trigger.into_any_element() };
        let content = content.filter(|_| opening.is_some());
        let owner = cx.weak_entity();
        let ticket = Ticket { mount: self.mount.clone(), revision: self.revision };
        let popup_focus = self.selector_focus.clone();
        let popover = Popover::new(SharedString::from(format!("{}-{}", kind.key(), self.mount.generation())))
            .trigger_with(move |_, _, _| trigger)
            .track_focus(&popup_focus).open(opening.is_some())
            .on_open_change(move |open, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if *open {
                        if !view.owns(&ticket, window, cx) || !view.jump_unobstructed(window, cx)
                            || view.jump_scope(cx).is_none() { cx.notify(); return; }
                        let rows = view.selector_catalog(kind);
                        let Some(root) = view.root.upgrade() else { cx.notify(); return; };
                        let core = scoped_jump::ScopedJump::new("calculation-chart-selector", root.read(cx).search_jump_mode.fresh());
                        let generation = core.generation;
                        let expected = view.definition().source;
                        let first = rows.iter().position(|row| row.choice.checked(&expected)).unwrap_or(0);
                        let focus = rows.iter().map(|_| cx.focus_handle()).collect();
                        view.selector = Some(Selector { kind, mount: view.mount.clone(), runtime: view.runtime.clone(),
                            expected, rows, focus, scroll: ScrollHandle::new(), core });
                        if let Some(panel) = &mut view.jump { panel.core.controller.retire(); }
                        let owner = cx.weak_entity();
                        window.defer(cx, move |window, app| {
                            let _ = owner.update(app, |view, cx| {
                                if view.selector_current(generation, window, cx)
                                    && let Some(selector) = &view.selector { selector.focus_row(first, window, cx); }
                            });
                        });
                    } else if view.selector.as_ref().is_some_and(|s| s.kind == kind && Some(s.core.generation) == opening) {
                        view.selector = None;
                        if view.selector_focus.contains_focused(window, cx) {
                            view.selector_anchors[kind.index()].focus(window, cx);
                        }
                    }
                    cx.notify();
                });
            });
        if let Some(content) = content {
            popover.content(move |_, _, _| content).into_any_element()
        } else {
            popover.into_any_element()
        }
    }

    pub(super) fn selector_menu(&self, selector: &Selector, cx: &mut Context<Self>) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let opening = selector.core.generation;
        let draft = selector.core.begin();
        let mut list = div()
            .id("chart-selector-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&selector.scroll);
        let mut badges = Vec::new();
        for (index, row) in selector.rows.iter().enumerate() {
            if !selector_row_visible(row, &selector.expected) {
                continue;
            }
            let checked = row.choice.checked(&selector.expected);
            let focus = selector.focus[index].clone();
            let element = div()
                .id(("chart-selector-row", index))
                .role(if selector.kind == SelectorKind::X { Role::MenuItem } else { Role::CheckBox })
                .aria_label(row.label.clone())
                .aria_toggled(if checked { Toggled::True } else { Toggled::False })
                .track_focus(&selector.focus[index])
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(32.))
                .px(px(6.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(checked, |row| row.bg(appearance::to_hsla(palette.selection_fill)))
                .hover(|row| row.bg(appearance::to_hsla(palette.control_hover_fill)))
                .focus(|row| row.border_color(appearance::to_hsla(palette.focus)))
                .child(Label::new(row.label.clone()).id(("chart-selector-label", index)).text_sm())
                .when(checked, |row| row.child("✓"))
                .capture_any_mouse_down(move |event, window, cx| {
                    if event.button == MouseButton::Left {
                        focus.focus(window, cx);
                    }
                })
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.choose_selector(opening, index, window, cx);
                }));
            let Some(draft) = draft.clone() else {
                list = list.child(element);
                continue;
            };
            let id = selector.target(index);
            if let Some(badge) = jump_hint_badge(
                selector.core.controller.hint_for(&id),
                &id,
                opening,
                selector.core.frame.clone(),
                palette,
                theme.metrics,
            ) {
                badges.push(div().id(("chart-selector-hint", index)).absolute().inset_0().child(badge));
            }
            let metadata = TargetMetadata::new(
                id, row.label.clone(),
                if selector.kind == SelectorKind::X { TargetKind::Selectable } else { TargetKind::Checkbox },
                index as u64,
            );
            let height = px(jump_mode::jump_badge_height(theme.metrics));
            let inset = px(jump_mode::jump_badge_width(4, theme.metrics) + 2.);
            list = list.child(JumpGeometryElement::observe(element, metadata, move |target, window, _| {
                let Some(mut target) = target else { return; };
                let viewport = window.content_mask().bounds;
                let Some(slot) = badge_slot(target.visible_bounds, viewport, height, inset, window.scale_factor()) else {
                    return;
                };
                target.bounds = viewport;
                target.visible_bounds = slot;
                draft.borrow_mut().targets.push(target);
            }));
        }
        let publisher = draft.map(|draft| selector.core.publish(draft, cx, move |view, frame, window, cx, changed| {
            let Some(menu) = view.selector.as_mut().filter(|menu|
                menu.core.generation == opening && menu.mount.is_current() && menu.mount.matches(&view.mount)
            ) else { return; };
            let controller = &mut menu.core.controller;
            if !window.is_window_active() || !view.selector_focus.contains_focused(window, cx) {
                if controller.retire() { cx.notify(); }
            } else if controller.reconcile_frame(Some(frame))
                || (changed && controller.is_active() && frame.matches_active_session)
            {
                cx.notify();
            }
        }));
        div()
            .id("chart-selector-menu")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(selector.kind.label())
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                cx.stop_propagation();
                view.move_selector_focus(opening, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                cx.stop_propagation();
                view.move_selector_focus(opening, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                cx.stop_propagation();
                view.confirm_selector(opening, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                cx.stop_propagation();
                view.close_selector(opening, window, cx);
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "space" && event.keystroke.modifiers == Modifiers::default() {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held { view.confirm_selector(opening, window, cx); }
                }
            }))
            .w(px(320.))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("chart-selector-viewport")
                    .key_context("CalculationChartSelector")
                    .track_focus(&self.selector_focus)
                    .relative()
                    .w_full()
                    .h(px(240.))
                    .child(list)
                    .children(badges)
                    .children(publisher),
            )
            .into_any_element()
    }

    fn move_selector_focus(&self, opening: u64, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selector_current(opening, window, cx) { return; }
        let Some(menu) = &self.selector else { return; };
        let visible: Vec<_> = menu.rows.iter().enumerate()
            .filter_map(|(index, row)| selector_row_visible(row, &menu.expected).then_some(index)).collect();
        if visible.is_empty() { return; }
        let focused = visible.iter().position(|&index| menu.focus[index].is_focused(window));
        let next = match (focused, down) {
            (Some(index), true) => (index + 1) % visible.len(),
            (Some(index), false) => (index + visible.len() - 1) % visible.len(),
            (None, true) => 0,
            (None, false) => visible.len() - 1,
        };
        menu.focus_row(visible[next], window, cx);
    }

    fn confirm_selector(&mut self, opening: u64, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.selector.as_ref().and_then(|menu|
            menu.focus.iter().position(|focus| focus.is_focused(window))
        );
        if let Some(index) = index {
            self.choose_selector(opening, index, window, cx);
        }
    }

    fn close_selector(&mut self, opening: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selector_current(opening, window, cx) { return; }
        if let Some(menu) = self.selector.take() {
            self.selector_anchors[menu.kind.index()].focus(window, cx);
            cx.notify();
        }
    }

    fn choose_selector(&mut self, opening: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selector_current(opening, window, cx) { return; }
        let Some(menu) = self.selector.as_mut() else { return; };
        let Some(row) = menu.rows.get(index).filter(|row| selector_row_visible(row, &menu.expected)) else { return; };
        let choice = row.choice.clone();
        let kind = menu.kind;
        let mut next = menu.expected.clone();
        let changed = choice.apply(&mut next);
        if changed {
            menu.expected = next;
            let ticket = Ticket { mount: self.mount.clone(), revision: self.revision };
            self.apply(ChartAction::Select(choice), &ticket, window, cx);
        }
        if kind == SelectorKind::X || self.error.is_some() {
            self.selector = None;
            self.selector_anchors[kind.index()].focus(window, cx);
        } else if let Some(menu) = &self.selector
            && !selector_row_visible(&menu.rows[index], &menu.expected)
        {
            if let Some(next) = menu.rows.iter().position(|row| selector_row_visible(row, &menu.expected)) {
                menu.focus_row(next, window, cx);
            } else {
                self.selector = None;
                self.selector_anchors[kind.index()].focus(window, cx);
            }
        }
        cx.notify();
    }

    fn handle_selector_jump(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(opening) = self.selector.as_ref().map(|menu| menu.core.generation) else { return false; };
        if !self.selector_current(opening, window, cx)
            || !scoped_jump::host_matches(self.identity, true, true, window.is_window_active(), receipt)
        {
            return false;
        }
        let Some(menu) = self.selector.as_mut() else { return false; };
        if menu.core.controller.should_process_key_down(receipt) {
            let slot = menu.core.frame.clone();
            let frame = slot.borrow();
            let retired = menu.core.controller.reconcile_frame(frame.as_ref());
            let result = menu.core.controller.process_key_down(receipt, frame.as_ref(), opening);
            let selection = result.selected_target.as_ref().and_then(|id| menu.target_row(frame.as_ref()?, id));
            drop(frame);
            if let Some(index) = selection { menu.focus_row(index, window, cx); }
            let _ = self.root.update(cx, |root, _| {
                root.search_jump_mode.held_owned_vkeys.extend(menu.core.controller.held_owned_vkeys.drain());
            });
            if retired || result.repaint { cx.notify(); window.refresh(); }
            return result.consumed;
        }
        if receipt.modifiers != Modifiers::default() { return false; }
        match receipt.virtual_key {
            0x0d | 0x20 | 0x1b => {
                // Preserve ownership of repeats after a selection closes the popup.
                menu.core.controller.held_owned_vkeys.insert(receipt.virtual_key);
                let _ = self.root.update(cx, |root, _| {
                    root.search_jump_mode.held_owned_vkeys.extend(menu.core.controller.held_owned_vkeys.drain());
                });
                if !receipt.held {
                    if receipt.virtual_key == 0x1b { self.close_selector(opening, window, cx); }
                    else { self.confirm_selector(opening, window, cx); }
                }
                true
            }
            _ => false,
        }
    }

    fn jump_unobstructed(&self, window: &Window, cx: &App) -> bool {
        !window.has_active_prompt()
            && (self.native
                || self.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    !root.root_menu_or_dialog_open(&[])
                        && root.floating_workspace.active_capture().is_none()
                }))
    }

    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.pending.is_some()
            || (!self.native && self.attached_collapsed)
            || self.runtime.identity.is_none()
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let pad = self.pad.upgrade()?;
        if root.calculation_pad_view.as_ref() != Some(&pad) || root.restart_admission.is_fenced() {
            return None;
        }
        let pad = pad.read(cx);
        let live = Runtime::read(pad);
        if pad.admission.is_fenced()
            || !self.runtime.host.as_ref()?.matches_view(pad)
            || live.identity != self.runtime.identity
            || live.revision != self.runtime.revision
            || live.definition != self.runtime.definition
            || live.data.basis != self.runtime.data.basis
            || !same_result(&live.data.evaluation, &self.runtime.data.evaluation)
            || !same_result(&live.data.table, &self.runtime.data.table)
        {
            return None;
        }
        Some(Scope {
            owner: self.mount.owner_identity(),
            mount: self.mount.generation(),
            revision: self.revision,
            edits: self.edit_revision,
            native: self.native,
            visibility: root
                .root_visibility
                .request_revision
                .load(std::sync::atomic::Ordering::Acquire),
        })
    }

    pub(super) fn prepare_charts_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.selector.is_some() {
            if let Some(panel) = self.jump.take() {
                let mut panel = panel;
                panel.core.controller.retire();
            }
            return None;
        }
        let previous = self.jump.take();
        if self.host != window.window_handle()
            || window.has_active_dialog(cx)
            || !self.jump_unobstructed(window, cx)
        {
            return None;
        }
        let scope = self.jump_scope(cx)?;
        let (mut core, old, guards) = match previous {
            Some(panel) if panel.scope == scope => {
                (panel.core, panel.bindings.into_inner(), panel._guards)
            }
            other => {
                let root = self.root.upgrade()?;
                let core = scoped_jump::ScopedJump::new(
                    "calculation-charts",
                    root.read(cx).search_jump_mode.fresh(),
                );
                let old = other
                    .filter(|panel| {
                        panel.scope.mount == scope.mount && panel.scope.owner == scope.owner
                    })
                    .map(|panel| panel.bindings.into_inner())
                    .unwrap_or_default();
                let generation = core.generation;
                let mut guards = vec![
                    cx.on_focus_out(&self.focus, window, move |view, _, _, cx| {
                        view.retire_jump(generation, cx);
                    }),
                    cx.observe_window_activation(window, move |view, window, cx| {
                        if !window.is_window_active() {
                            view.retire_jump(generation, cx);
                        }
                    }),
                ];
                guards.extend(self.inputs.iter().map(|input| {
                    cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            view.edit_revision = view.edit_revision.wrapping_add(1);
                            cx.notify();
                        }
                    })
                }));
                (core, old, guards)
            }
        };
        core.controller.sync_configuration();
        let draft = core.begin()?;
        let generation = core.generation;
        let publisher = core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let current = view.jump_scope(cx) == Some(scope)
                    && view.host == window.window_handle()
                    && window.is_window_active()
                    && view.jump_unobstructed(window, cx)
                    && view.focus.contains_focused(window, cx)
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu");
                let Some(panel) = view
                    .jump
                    .as_mut()
                    .filter(|panel| panel.core.generation == generation)
                else {
                    return;
                };
                let controller = &mut panel.core.controller;
                let repaint = if current {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                } else {
                    controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        );

        self.jump = Some(Panel {
            scope,
            core,
            draft,
            previous: RefCell::new(old),
            bindings: RefCell::default(),
            _guards: guards,
        });
        Some(publisher)
    }
    fn retire_jump(&mut self, generation: u64, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.jump
            && panel.core.generation == generation
            && panel.core.controller.retire()
        {
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend) fn handle_charts_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selector.is_some() {
            return self.handle_selector_jump(receipt, window, cx);
        }
        let Some(panel) = &self.jump else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .bindings
                .borrow()
                .iter()
                .any(|(name, focus)| name.starts_with("chart-") && focus.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }

        let current = self.jump_scope(cx) == Some(panel.scope)
            && self.jump_unobstructed(window, cx)
            && !window.has_active_dialog(cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && self.owns(
                &Ticket {
                    mount: self.mount.clone(),
                    revision: panel.scope.revision,
                },
                window,
                cx,
            )
            && self.focus.contains_focused(window, cx)
            && self.dragging.is_none()
            && !self
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
            && scoped_jump::host_matches(
                self.identity,
                true,
                true,
                window.is_window_active(),
                receipt,
            );
        let Some(Panel { core, bindings, .. }) = &mut self.jump else {
            return false;
        };
        if !current {
            if core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if held {
            return true;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain());
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == core.generation && f.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(focus) = bindings.borrow().get(name.as_str()).cloned()
        {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn selector_jump_rejects_other_scopes_clipped_rows_and_removed_missing_rows() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-chart-selector",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let root = scoped_jump::ScopedJump::new(
            "calculation-charts",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let named = |name: &str| ChartVectorReference::Named { name: name.into() };
        let mut source = ChartSource::Vectors { x: None, y: vec![named("missing")] };
        let rows = selector_rows(
            SelectorKind::Y,
            &source,
            &[(named("available"), "Available".into())],
            &[],
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |height| {
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(height)));
            for (index, row) in rows.iter().enumerate() {
                let bounds = Bounds::new(point(px(0.), px(index as f32 * 32.)), size(px(320.), px(32.)));
                let metadata = TargetMetadata::new(
                    core.id(format!("row/{index}")), row.label.clone(), TargetKind::Checkbox, index as u64,
                );
                if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(64.);
        let clipped = measure(32.);
        let available = core.id("row/0");
        let missing = core.id("row/1");
        assert_eq!(selector_target_row(&core, &rows, &source, &full, &available), Some(0));
        assert_eq!(selector_target_row(&core, &rows, &source, &full, &missing), Some(1));
        assert_eq!(selector_target_row(&core, &rows, &source, &clipped, &missing), None);
        assert_eq!(selector_target_row(&core, &rows, &source, &full, &root.id("row/0")), None);
        assert!(rows[1].choice.apply(&mut source));
        assert_eq!(selector_target_row(&core, &rows, &source, &full, &missing), None);
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
    }
    #[::core::prelude::v1::test]
    fn charts_jump_rejects_replaced_worker_draft_document_revision_and_host() {
        let worker = Some(Arc::new(42));
        assert!(same_result(&worker, &worker.clone()));
        assert!(!same_result(&worker, &Some(Arc::new(42))));
        assert!(!same_result(&worker, &None));
        let scope = Scope {
            owner: 1,
            mount: 2,
            revision: 3,
            edits: 4,
            native: false,
            visibility: 5,
        };
        for next in [
            Scope {
                revision: 6,
                ..scope
            },
            Scope { edits: 6, ..scope },
            Scope { mount: 6, ..scope },
            Scope { owner: 6, ..scope },
            Scope {
                native: true,
                ..scope
            },
            Scope {
                visibility: 6,
                ..scope
            },
        ] {
            assert_ne!(scope, next);
        }
    }
    #[::core::prelude::v1::test]
    fn charts_jump_retires_clipped_controls_and_old_mounts() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-charts",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |generation, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(height)));
            for (order, name) in ["chart-copy/0", "chart-save/0"].into_iter().enumerate() {
                let bounds = Bounds::new(
                    point(px(0.), px(order as f32 * 40.)),
                    size(px(110.), px(30.)),
                );
                let target = scoped_jump::target_id("calculation-charts", generation, name);
                let metadata = TargetMetadata::new(target, name, TargetKind::Button, order as u64);
                if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(core.generation, 80.);
        let clipped = measure(core.generation, 40.);
        assert!(full.has_target(&core.id("chart-save/0")));
        assert!(!clipped.has_target(&core.id("chart-save/0")));
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation + 1, 80.)))
        );
    }
}
