//! Attached Bind Action child retained by the exact gesture manager session.
use super::*;
use gpui_kit::base::FocusTrapElement;
use multi_launcher::mouse_gestures::db::GestureEntry;

const DEFAULT_WIDTH: f32 = 560.0;
const DEFAULT_HEIGHT: f32 = 600.0;
const MIN_WIDTH: f32 = 320.0;
const MIN_HEIGHT: f32 = 240.0;

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    Resize,
}

#[derive(Clone, Copy)]
struct Drag {
    kind: DragKind,
    origin: Point<Pixels>,
    rect: floating_workspace::FloatingRect,
}

pub(super) struct BindAction {
    manager: WeakEntity<GestureEditor>,
    pub(super) mount: utility_mount::MountReceipt,
    index: usize,
    expected: GestureEntry,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
    pub(super) label: Entity<InputState>,
    query: Entity<InputState>,
    kind: Entity<BindingKind>,
    enabled: Entity<bool>,
    picker: query_picker::QueryPicker,
    requested: floating_workspace::FloatingRect,
    drag: Option<Drag>,
    validation: Option<&'static str>,
}

impl BindAction {
    fn move_pointer(&mut self, position: Point<Pixels>, available: AppliedWindowSize, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return; };
        let delta = position - drag.origin;
        let mut next = drag.rect;
        match drag.kind {
            DragKind::Move => {
                next.x += delta.x.as_f32();
                next.y += delta.y.as_f32();
            }
            DragKind::Resize => {
                let max_width = (available.width - next.x).max(1.0);
                let max_height = (available.height - next.y).max(1.0);
                next.width = (next.width + delta.x.as_f32()).clamp(MIN_WIDTH.min(max_width), max_width);
                next.height = (next.height + delta.y.as_f32()).clamp(MIN_HEIGHT.min(max_height), max_height);
            }
        }
        self.requested = floating_workspace::fit_rect(next, available);
        cx.notify();
    }

    fn pointer_capture(&self, available: AppliedWindowSize, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let movement_owner = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture {
                        let _ = movement_owner.update(app, |child, cx| {
                            if window.is_window_active() && event.pressed_button == Some(MouseButton::Left) {
                                child.move_pointer(event.position, available, cx);
                            } else {
                                child.drag = None;
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = owner.update(app, |child, cx| {
                            if window.is_window_active() {
                                child.move_pointer(event.position, available, cx);
                            }
                            child.drag = None;
                        });
                    }
                });
            },
        )
        .absolute()
        .size(px(0.0))
    }

    pub(super) fn new(
        manager: WeakEntity<GestureEditor>,
        root: WeakEntity<RootWindow>,
        mount: utility_mount::MountReceipt,
        index: usize,
        expected: GestureEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = Self {
            manager,
            mount,
            index,
            expected,
            focus: cx.focus_handle(),
            restore: window.focused(cx),
            label: cx.new(|cx| InputState::new(window, cx).placeholder("Binding name")),
            query: cx.new(|cx| InputState::new(window, cx).placeholder("Search query")),
            kind: cx.new(|_| BindingKind::SetQuery),
            enabled: cx.new(|_| true),
            picker: query_picker::QueryPicker::new(root, window, cx),
            requested: floating_workspace::FloatingRect {
                x: 18.0,
                y: 336.0,
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
            },
            drag: None,
            validation: None,
        };
        cx.observe(&view.kind, |_, _, cx| cx.notify()).detach();
        cx.observe(&view.enabled, |_, _, cx| cx.notify()).detach();
        cx.observe(&view.label, |_, _, cx| cx.notify()).detach();
        cx.observe(&view.query, |_, _, cx| cx.notify()).detach();
        view.picker.observe(cx);
        view
    }

    fn escape(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.contains_focused(window, cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(manager) = self.manager.upgrade() {
            let child = cx.entity().entity_id();
            manager.update(cx, |manager, cx| {
                if !manager.busy && manager.binding_child_current(child, &self.mount, window, cx) {
                    manager.dismiss_binding_child(child, self.restore.clone(), window, cx);
                }
            });
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.label.read(cx).value().to_string();
        if label.trim().is_empty() {
            self.validation = Some("Enter a binding name.");
            cx.notify();
            return;
        }
        let selected = *self.kind.read(cx);
        let enabled = *self.enabled.read(cx);
        let index = self.index;
        let expected = self.expected.clone();
        let edit = match selected {
            BindingKind::ToggleLauncher => GestureEdit::AddToggleLauncher { index, expected, label, enabled },
            BindingKind::SetQuery | BindingKind::SetQueryAndShow => {
                let query = self.query.read(cx).value().to_string();
                if query.trim().is_empty() || query.contains(['\r', '\n']) {
                    self.validation = Some("Enter a nonempty, single-line query.");
                    cx.notify();
                    return;
                }
                let target = if selected == BindingKind::SetQueryAndShow {
                    QueryBindingTarget::CreateAndShow { enabled }
                } else {
                    QueryBindingTarget::Create { enabled }
                };
                GestureEdit::SetQuery { index, expected, target, label, query }
            }
            _ => return,
        };
        if let Some(manager) = self.manager.upgrade() {
            let child = cx.entity().entity_id();
            self.validation = None;
            manager.update(cx, |manager, cx| {
                if manager.binding_child_current(child, &self.mount, window, cx)
                    && manager.selected == Some(index) && manager.selected_basis.as_ref() == Some(&self.expected)
                    && !manager.dirty(cx) && !manager.busy
                {
                    manager.run_checked(Some(edit), Some((child, self.restore.clone())), window, cx);
                }
            });
        }
        cx.notify();
    }
}

impl Render for BindAction {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let available = AppliedWindowSize { width: viewport.width.as_f32(), height: viewport.height.as_f32() };
        let fitted = floating_workspace::fit_rect(self.requested, available);
        let rect = floating_workspace::FittedFloatingRect { requested: self.requested, fitted };
        let palette = appearance::current(cx).palette;
        let disabled = self.manager.upgrade().is_none_or(|manager| manager.read(cx).busy);
        let status = self.validation.map(str::to_owned).or_else(|| {
            self.manager.upgrade().and_then(|manager| manager.read(cx).status.clone())
        });
        let selected = *self.kind.read(cx);
        let enabled = *self.enabled.read(cx);
        let kind = self.kind.clone();
        let enabled_control = self.enabled.clone();
        let types = [
            (BindingKind::SetQuery, "Set query"),
            (BindingKind::SetQueryAndShow, "Set query + show"),
            (BindingKind::ToggleLauncher, "Toggle launcher"),
        ];
        let title = div().flex().items_center().px_2().py_1()
            .child(div().flex_1().child(Label::new("Bind action"))
                .on_mouse_down(MouseButton::Left, cx.listener(move |child, event: &MouseDownEvent, _, cx| {
                    if !disabled {
                        child.drag = Some(Drag { kind: DragKind::Move, origin: event.position, rect: fitted });
                        cx.stop_propagation();
                    }
                })))
            .child(Button::new("gesture-binding-child-close").label("Close").small().disabled(disabled)
                .on_click(cx.listener(|child, _, window, cx| child.close(window, cx))));
        let mut form = div().flex().flex_col().flex_shrink_0().gap_2().p_2()
            .child(Label::new(format!("Gesture: {}", self.expected.label)))
            .child(Label::new("Binding details"))
            .child(div().flex().items_center().gap_2()
                .child(div().w(px(48.0)).flex_shrink_0().child(Label::new("Label")))
                .child(div().flex_1().min_w(px(0.0))
                    .child(Input::new(&self.label).readonly(disabled).aria_label("Binding name"))))
            .child(div().flex().items_center().gap_2()
                .child(div().w(px(48.0)).flex_shrink_0().child(Label::new("Type")))
                .child(RadioGroup::horizontal("gesture-binding-type").min_w(px(0.0))
                    .children(types.iter().map(|(_, label)| *label))
                    .selected_index(types.iter().position(|(kind, _)| *kind == selected))
                    .disabled(disabled)
                    .on_change(move |index, _, app| {
                        if let Some((selected, _)) = types.get(*index) {
                            kind.update(app, |kind, cx| {
                                *kind = *selected;
                                cx.notify();
                            });
                        }
                    })))
            .when(selected != BindingKind::ToggleLauncher, |form| {
                form.child(div().flex().items_center().gap_2()
                    .child(div().w(px(48.0)).flex_shrink_0().child(Label::new("Query")))
                    .child(div().flex_1().min_w(px(0.0))
                        .child(Input::new(&self.query).readonly(disabled).aria_label("Search query"))))
            })
            .child(Checkbox::new("gesture-binding-draft-enabled").checked(enabled).disabled(disabled)
                .accessibility_label("Enabled")
                .child(binding_enabled_content("Enabled", enabled, palette))
                .on_change(move |state, _, _, app| {
                    enabled_control.update(app, |enabled, cx| {
                        *enabled = state == CheckboxState::Checked;
                        cx.notify();
                    });
                }));
        if selected != BindingKind::ToggleLauncher {
            let manager = self.manager.clone();
            let child = cx.entity().entity_id();
            let mount = self.mount.clone();
            let index = self.index;
            let expected = self.expected.clone();
            form = form.child(self.picker.render(
                query_picker::QueryFields {
                    label: self.label.clone(),
                    query: self.query.clone(),
                    kind: self.kind.clone(),
                    enabled: self.enabled.clone(),
                },
                disabled,
                move |window, app| manager.upgrade().is_some_and(|manager| {
                    let editor = manager.read(app);
                    editor.binding_child_current(child, &mount, window, app)
                        && editor.selected == Some(index) && editor.selected_basis.as_ref() == Some(&expected)
                        && !editor.busy && !editor.dirty(app)
                }),
                cx,
            ));
        }
        let footer = div().relative().flex().flex_shrink_0().items_center().gap_2().p_2()
            .child(Button::new("gesture-binding-child-save").label("Save").disabled(disabled)
                .on_click(cx.listener(|child, _, window, cx| child.save(window, cx))))
            .child(Button::new("gesture-binding-child-cancel").label("Cancel").disabled(disabled)
                .on_click(cx.listener(|child, _, window, cx| child.close(window, cx))))
            .child(div().id("gesture-binding-child-resize").absolute().right_0().bottom_0()
                .size(px(26.0)).flex().items_center().justify_center()
                .role(Role::Button).aria_label("Resize Bind action")
                .bg(appearance::to_hsla(palette.panel_surface))
                .text_color(appearance::to_hsla(palette.accent))
                .when(!disabled, |handle| handle.cursor(CursorStyle::ResizeUpLeftDownRight))
                .child(Label::new("↘"))
                .on_mouse_down(MouseButton::Left, cx.listener(move |child, event: &MouseDownEvent, _, cx| {
                    if !disabled {
                        child.drag = Some(Drag { kind: DragKind::Resize, origin: event.position, rect: fitted });
                        cx.stop_propagation();
                    }
                })));
        let body = div().flex().flex_col().flex_1().min_h(px(0.0))
            .child(div().id("gesture-binding-child-scroll").flex().flex_col()
                .flex_1().min_h(px(0.0)).overflow_y_scroll().child(form))
            .when_some(status, |body, status| body.child(Label::new(status)))
            .child(footer);
        div().id("gesture-binding-child-layer").w(viewport.width).h(viewport.height).relative().occlude()
            .key_context("Dialog").tab_group()
            .capture_action(cx.listener(|child, _: &gpui_kit::base::input::Escape, window, cx| {
                child.escape(window, cx);
            }))
            .on_action(cx.listener(|child, _: &gpui_kit::base::actions::Cancel, window, cx| {
                child.escape(window, cx);
            }))
            .child(self.pointer_capture(available, cx))
            .child(floating_workspace::floating_frame(
                "gesture-binding-child".into(), "Bind action", rect,
                appearance::to_hsla(palette.panel_surface), appearance::to_hsla(palette.focus),
                appearance::current(cx).metrics.corner_radius, title, body,
            ))
            .focus_trap("gesture-binding-child-focus", &self.focus)
    }
}
