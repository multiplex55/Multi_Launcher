//! Attached Bind Action child retained by the exact gesture manager session.
use super::*;
use gpui_kit::base::FocusTrapElement;
use multi_launcher::mouse_gestures::db::GestureEntry;
mod native;
use native::{NativeHost, PendingHost, Retirement};

#[derive(Clone)]
pub(super) struct SaveAuthority {
    pub(super) id: EntityId,
    pub(super) mount: utility_mount::MountReceipt,
    window: WindowId,
    pub(super) native: Option<NativeWindow>,
    pub(super) lease: Option<Arc<AtomicBool>>,
    pub(super) basis: Option<BindingEditBasis>,
    converted: bool,
    focus: FocusHandle,
}

impl SaveAuthority {
    pub(super) fn window_current(&self, window: &Window, cx: &App) -> bool {
        self.window == window.window_handle().window_id() && window.is_window_active()
            && self.focus.contains_focused(window, cx)
            && self.native.is_none_or(|native| {
                self.lease.as_ref().is_some_and(|lease| lease.load(Ordering::Acquire))
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && checked_hash_popup_visible(native)
                    && current_foreground_identity() == Some(native.identity)
            })
    }
}

const DEFAULT_WIDTH: f32 = 560.0;
const DEFAULT_HEIGHT: f32 = 600.0;
const MIN_WIDTH: f32 = 320.0;
const MIN_HEIGHT: f32 = 240.0;

pub(super) fn copy_input(source: &Entity<InputState>, placeholder: &'static str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let value = source.read(cx).value();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
}

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    Resize,
}

pub(super) struct DraftType {
    pub(super) kind: BindingKind,
    pub(super) revision: u64,
}

fn action_placeholder(kind: BindingKind) -> &'static str {
    if kind == BindingKind::Execute { "Absolute executable path" } else { "Search query" }
}

#[derive(Clone, Copy)]
struct Drag {
    kind: DragKind,
    origin: Point<Pixels>,
    rect: floating_workspace::FloatingRect,
}

pub(super) struct BindAction {
    manager: WeakEntity<GestureEditor>,
    root: WeakEntity<RootWindow>,
    pub(super) mount: utility_mount::MountReceipt,
    index: usize,
    expected: GestureEntry,
    basis: Option<BindingEditBasis>,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
    parent: AnyWindowHandle,
    native: Option<NativeHost>,
    pending: Option<PendingHost>,
    host_error: Option<String>,
    scroll: ScrollHandle,
    inherit_native: bool,
    pub(super) label: Entity<InputState>,
    action: Entity<InputState>,
    execute_args: Entity<InputState>,
    kind: Entity<DraftType>,
    enabled: Entity<bool>,
    picker: query_picker::QueryPicker,
    requested: floating_workspace::FloatingRect,
    drag: Option<Drag>,
    validation: Option<&'static str>,
}

impl BindAction {
    pub(super) fn native_reset_receipt(
        &self, child: EntityId, parent_mount: &utility_mount::MountReceipt,
        parent_window: WindowId, parent_native: NativeWindow,
    ) -> Option<utility_host::GestureChildResetReceipt> {
        let host = self.native.as_ref()?;
        let geometry = host.geometry.as_ref()?;
        if self.pending.is_some() || !self.mount.is_current() || !self.mount.matches(parent_mount)
            || self.parent.window_id() != parent_window || host.window.window_id() == parent_window
            || host.native == parent_native || geometry.native != host.native
            || !geometry.receipt.matches(&self.mount) || !host.lease.load(Ordering::Acquire)
            || !native_window_is_valid(host.native)
        { return None; }
        Some(utility_host::GestureChildResetReceipt::binding(
            self.mount.clone(), host.window, host.native, child, host.lease.clone(),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT), (MIN_WIDTH, MIN_HEIGHT),
        ))
    }

    pub(super) fn with_native_reset_geometry<R>(&mut self, f: impl FnOnce(&mut utility_host::ShellGeometry) -> R) -> Option<R> {
        self.native.as_mut()?.geometry.as_mut().map(f)
    }

    pub(super) fn drain_native_geometry(&mut self, detach: bool) -> Option<utility_host::GestureChildGeometryDrain> {
        utility_host::drain_gesture_child_geometry(&mut self.native.as_mut()?.geometry, (DEFAULT_WIDTH, DEFAULT_HEIGHT), detach)
    }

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
        basis: Option<BindingEditBasis>,
        beside: Option<floating_workspace::FloatingRect>,
        inherit_native: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = basis.as_ref().map_or(BindingKind::Execute, |basis| basis.entry.kind);
        let enabled = basis.as_ref().is_none_or(|basis| basis.entry.enabled);
        let label = basis.as_ref().map_or("", |basis| basis.entry.label.as_str());
        let action = basis.as_ref().map_or("", |basis| basis.entry.action.as_str());
        let args = basis.as_ref().and_then(|basis| basis.entry.args.as_deref()).unwrap_or_default();
        let requested = if basis.is_some() {
            let width = window.viewport_size().width.as_f32();
            let fallback = (width - DEFAULT_WIDTH - 18.0).max(0.0);
            let x = beside.map_or(fallback, |parent| {
                let right = parent.x + parent.width + 16.0;
                let left = parent.x - DEFAULT_WIDTH - 16.0;
                if right + DEFAULT_WIDTH <= width { right } else if left >= 0.0 { left } else { fallback }
            });
            floating_workspace::FloatingRect {
                x, y: beside.map_or(16.0, |parent| parent.y), width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT,
            }
        } else {
            floating_workspace::FloatingRect {
                x: 18.0, y: 336.0, width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT,
            }
        };
        let view = Self {
            manager,
            root: root.clone(),
            mount,
            index,
            expected,
            focus: cx.focus_handle(),
            restore: window.focused(cx),
            parent: window.window_handle(),
            native: None,
            pending: None,
            host_error: None,
            scroll: ScrollHandle::new(),
            inherit_native,
            label: cx.new(|cx| InputState::new(window, cx).placeholder("Binding name").default_value(label.to_owned())),
            action: cx.new(|cx| InputState::new(window, cx).placeholder(action_placeholder(kind)).default_value(action.to_owned())),
            execute_args: cx.new(|cx| InputState::new(window, cx).placeholder("Arguments").default_value(if kind == BindingKind::Execute { args.to_owned() } else { String::new() })),
            kind: cx.new(|_| DraftType { kind, revision: 0 }),
            enabled: cx.new(|_| enabled),
            picker: query_picker::QueryPicker::new(root, window, cx),
            basis,
            requested,
            drag: None,
            validation: None,
        };
        cx.observe(&view.kind, |_, _, cx| cx.notify()).detach();
        cx.observe(&view.enabled, |_, _, cx| cx.notify()).detach();
        view.observe_fields(cx);
        view
    }

    fn observe_fields(&self, cx: &mut Context<Self>) {
        cx.observe(&self.label, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.action, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.execute_args, |_, _, cx| cx.notify()).detach();
        self.picker.observe(cx);
    }

    pub(super) fn attached(&self) -> bool {
        self.native.is_none()
    }

    pub(super) fn discard_host(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.retire_native(Retirement::ParentLost, cx);
    }

    fn authority(&self, cx: &Context<Self>) -> SaveAuthority {
        SaveAuthority {
            id: cx.entity_id(), mount: self.mount.clone(),
            window: self.native.as_ref().map_or(self.parent.window_id(), |host| host.window.window_id()),
            native: self.native.as_ref().map(|host| host.native),
            lease: self.native.as_ref().map(|host| host.lease.clone()),
            basis: self.basis.clone(),
            converted: self.basis.as_ref().is_some_and(|basis| basis.entry.kind != self.kind.read(cx).kind),
            focus: self.focus.clone(),
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.contains_focused(window, cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() { return; }
        let authority = self.authority(cx);
        if !authority.window_current(window, cx) { return; }
        if let Some(manager) = self.manager.upgrade() {
            let child = cx.entity().entity_id();
            let current = manager.read(cx);
            if current.busy || !current.binding_parent_current(child, &self.mount, cx) { return; }
            if self.native.is_some() {
                self.retire_native(Retirement::Close, cx);
                self.dismiss_parent(cx);
            } else {
                manager.update(cx, |manager, cx| {
                    if manager.binding_child_current(child, &self.mount, window, cx) {
                        manager.dismiss_binding_child(child, self.restore.clone(), window, cx);
                    }
                });
            }
        }
    }

    fn dismiss_parent(&self, cx: &mut Context<Self>) {
        self.dismiss_parent_with_focus(self.restore.clone(), cx);
    }

    fn dismiss_parent_with_focus(&self, restore: Option<FocusHandle>, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.upgrade() else { return; };
        let id = cx.entity_id();
        let parent = self.parent;
        cx.defer(move |app| {
            let _ = update_kit_window_content(parent, &manager, app, |manager, window, cx| {
                manager.dismiss_binding_child(id, restore, window, cx);
            });
        });
    }

    pub(super) fn finish_save(&mut self, authority: SaveAuthority, cx: &mut Context<Self>) {
        if cx.entity_id() != authority.id || !self.matches_save(&authority) { return; }
        let restore = if authority.converted { None } else { self.restore.clone() };
        self.retire_native(Retirement::Close, cx);
        self.dismiss_parent_with_focus(restore, cx);
    }

    pub(super) fn matches_save(&self, authority: &SaveAuthority) -> bool {
        self.mount.is_current() && self.mount.matches(&authority.mount) && self.basis == authority.basis
            && match &self.native {
                Some(host) => host.window.window_id() == authority.window && Some(host.native) == authority.native
                    && authority.lease.as_ref().is_some_and(|lease| Arc::ptr_eq(&host.lease, lease)),
                None => self.parent.window_id() == authority.window && authority.native.is_none(),
            }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() { return; }
        let label = self.label.read(cx).value().to_string();
        if label.trim().is_empty() {
            self.validation = Some("Enter a binding name.");
            cx.notify();
            return;
        }
        let selected = self.kind.read(cx).kind;
        let enabled = *self.enabled.read(cx);
        let index = self.index;
        let expected = self.expected.clone();
        let edit = if let Some(basis) = &self.basis {
            let payload = match selected {
                BindingKind::Execute => {
                    let target = self.action.read(cx).value();
                    let args = self.execute_args.read(cx).value();
                    let original = (basis.entry.kind == BindingKind::Execute).then_some(basis.entry.args.as_deref()).flatten();
                    let args = if args.as_str() == original.unwrap_or_default() {
                        original.map(str::to_owned)
                    } else {
                        let trimmed = args.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_owned())
                    };
                    BindingEditPayload::Execute { target: target.trim().to_owned(), args }
                }
                BindingKind::ToggleLauncher => BindingEditPayload::Toggle,
                kind => BindingEditPayload::Query { kind, query: self.action.read(cx).value().to_string() },
            };
            GestureEdit::EditBinding { index, expected, basis: basis.clone(), label, payload, enabled }
        } else { match selected {
            BindingKind::ToggleLauncher => GestureEdit::AddToggleLauncher { index, expected, label, enabled },
            BindingKind::Execute => {
                let target = self.action.read(cx).value();
                let args = self.execute_args.read(cx).value();
                let args = args.trim();
                let args = (!args.is_empty()).then(|| args.to_owned());
                GestureEdit::Execute {
                    index, expected, binding: ExecuteBindingTarget::Create { enabled },
                    label: label.trim().to_owned(), target: target.trim().to_owned(), args,
                }
            }
            _ => {
                let target = match selected {
                    BindingKind::SetQuery => QueryBindingTarget::Create { enabled },
                    BindingKind::SetQueryAndShow => QueryBindingTarget::CreateAndShow { enabled },
                    BindingKind::SetQueryAndExecute => QueryBindingTarget::CreateAndExecute { enabled },
                    _ => return,
                };
                let query = self.action.read(cx).value().to_string();
                if query.trim().is_empty() || query.contains(['\r', '\n']) {
                    self.validation = Some("Enter a nonempty, single-line query.");
                    cx.notify();
                    return;
                }
                GestureEdit::SetQuery { index, expected, target, label, query }
            }
        }};
        if let Some(manager) = self.manager.upgrade() {
            let authority = self.authority(cx);
            self.validation = None;
            let stale = manager.update(cx, |manager, cx| {
                if manager.binding_parent_current(authority.id, &self.mount, cx) && authority.window_current(window, cx)
                    && !manager.dirty(cx) && !manager.busy
                {
                    let row_current = manager.selected == Some(index) && manager.selected_basis.as_ref() == Some(&self.expected);
                    if let Some(basis) = &self.basis
                        && (!row_current || !manager.existing_binding_current(index, &self.expected, basis))
                    {
                        return true;
                    }
                    if row_current {
                        manager.run_checked(Some(edit), Some(authority), window, cx);
                    }
                }
                false
            });
            if stale {
                self.host_error = None;
                self.validation = Some("This binding changed. Close this editor and reload Mouse Gestures.");
            }
        }
        cx.notify();
    }
}

impl Render for BindAction {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.native.is_some();
        if self.authority(cx).window != window.window_handle().window_id() {
            return Empty.into_any_element();
        }
        if self.inherit_native {
            self.inherit_native = false;
            let weak = cx.weak_entity();
            window.defer(cx, move |window, app| {
                let _ = weak.update(app, |child, cx| child.request_rehost(window, cx));
            });
        }
        let viewport = window.viewport_size();
        let available = AppliedWindowSize { width: viewport.width.as_f32(), height: viewport.height.as_f32() };
        let fitted = if native {
            floating_workspace::FloatingRect { x: 0.0, y: 0.0, width: available.width, height: available.height }
        } else { floating_workspace::fit_rect(self.requested, available) };
        let rect = floating_workspace::FittedFloatingRect { requested: self.requested, fitted };
        let palette = appearance::current(cx).palette;
        let disabled = self.pending.is_some() || self.manager.upgrade().is_none_or(|manager| manager.read(cx).busy);
        let status = self.host_error.clone().or_else(|| self.validation.map(str::to_owned)).or_else(|| {
            self.manager.upgrade().and_then(|manager| manager.read(cx).status.clone())
        });
        let selected = self.kind.read(cx).kind;
        let enabled = *self.enabled.read(cx);
        let enabled_control = self.enabled.clone();
        let types = [
            (BindingKind::Execute, "Execute"),
            (BindingKind::SetQuery, "Set query"),
            (BindingKind::SetQueryAndShow, "Set query + show"),
            (BindingKind::SetQueryAndExecute, "Set query + execute"),
            (BindingKind::ToggleLauncher, "Toggle launcher"),
        ];
        let title = div().flex().items_center().px_2().py_1()
            .child(div().flex_1().child(Label::new("Bind action"))
                .on_mouse_down(MouseButton::Left, cx.listener(move |child, event: &MouseDownEvent, _, cx| {
                    if !disabled && !native {
                        child.drag = Some(Drag { kind: DragKind::Move, origin: event.position, rect: fitted });
                        cx.stop_propagation();
                    }
                })))
            .child(Button::new("gesture-binding-child-rehost").label(if native { "Dock" } else { "Pop Out" })
                .small().disabled(disabled)
                .on_click(cx.listener(|child, _, window, cx| child.request_rehost(window, cx))))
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
                    .on_change(cx.listener(move |child, index, window, cx| {
                        if let Some((selected, _)) = types.get(*index)
                            && child.kind.read(cx).kind != *selected
                            && child.pending.is_none()
                            && child.authority(cx).window_current(window, cx)
                            && child.manager.upgrade().is_some_and(|manager| {
                                let manager = manager.read(cx);
                                !manager.busy && manager.binding_parent_current(cx.entity_id(), &child.mount, cx)
                            })
                        {
                            let previous = child.kind.read(cx).kind;
                            let hiding_picker = *selected == BindingKind::ToggleLauncher;
                            let leaving_execute = previous == BindingKind::Execute;
                            let changing_category = leaving_execute != (*selected == BindingKind::Execute);
                            let category = if leaving_execute { &child.picker.saved_category } else { &child.picker.category };
                            let focus_will_unmount = (hiding_picker
                                && [&child.action, &child.picker.filter, &child.picker.args].iter().any(|input| {
                                    input.focus_handle(cx).contains_focused(window, cx)
                                }))
                                || (leaving_execute && *selected != BindingKind::Execute
                                    && child.execute_args.focus_handle(cx).contains_focused(window, cx))
                                || ((hiding_picker || changing_category)
                                    && category.focus_handle(cx).contains_focused(window, cx));
                            if focus_will_unmount {
                                child.label.focus_handle(cx).focus(window, cx);
                            }
                            child.kind.update(cx, |draft, cx| {
                                draft.kind = *selected;
                                draft.revision = draft.revision.wrapping_add(1);
                                cx.notify();
                            });
                            child.action.update(cx, |input, cx| input.set_placeholder(action_placeholder(*selected), window, cx));
                        }
                    }))))
            .when(selected.uses_query(), |form| {
                form.child(div().flex().items_center().gap_2()
                    .child(div().w(px(48.0)).flex_shrink_0().child(Label::new("Query")))
                    .child(div().flex_1().min_w(px(0.0))
                        .child(Input::new(&self.action).readonly(disabled).aria_label("Search query"))))
            })
            .when(selected == BindingKind::Execute, |form| {
                form.children([
                    ("gesture-binding-action-label", "Action", "Executable path", &self.action),
                    ("gesture-binding-args-label", "Args", "Binding arguments", &self.execute_args),
                ].into_iter().map(|(label_id, label, aria_label, input)| {
                    div().flex().items_center().gap_2()
                        .child(div().w(px(48.0)).flex_shrink_0().child(Label::new(label).id(label_id)))
                        .child(div().flex_1().min_w(px(0.0))
                            .child(Input::new(input).readonly(disabled).aria_label(aria_label)))
                }))
            })
            .when(selected == BindingKind::ToggleLauncher, |form| {
                form.child(Label::new("No action details required for toggling the launcher."))
            })
            .child(Checkbox::new("gesture-binding-draft-enabled").checked(enabled).disabled(disabled)
                .accessibility_label("Enabled")
                .child(binding_enabled_content("Enabled", enabled, palette))
                .on_change(move |state, _, _, app| {
                    enabled_control.update(app, |enabled, cx| {
                        *enabled = state == CheckboxState::Checked;
                        cx.notify();
                    });
                }))
            .when(selected == BindingKind::SetQueryAndExecute, |form| {
                form.child(Label::new(QUERY_EXECUTE_SCOPE))
            });
        if selected != BindingKind::ToggleLauncher {
            let manager = self.manager.clone();
            let authority = self.authority(cx);
            let index = self.index;
            let expected = self.expected.clone();
            form = form.child(self.picker.render(
                query_picker::QueryFields {
                    label: self.label.clone(),
                    action: self.action.clone(),
                    execute_args: self.execute_args.clone(),
                    kind: self.kind.clone(),
                    enabled: self.enabled.clone(),
                },
                disabled,
                move |window, app| manager.upgrade().is_some_and(|manager| {
                    let editor = manager.read(app);
                    editor.binding_parent_current(authority.id, &authority.mount, app) && authority.window_current(window, app)
                        && editor.selected == Some(index) && editor.selected_basis.as_ref() == Some(&expected)
                        && authority.basis.as_ref().is_none_or(|basis| editor.existing_binding_current(index, &expected, basis))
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
            .when(!native, |footer| footer.child(div().id("gesture-binding-child-resize").absolute().right_0().bottom_0()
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
                }))));
        let body = div().flex().flex_col().flex_1().min_h(px(0.0))
            .child(div().id("gesture-binding-child-scroll").flex().flex_col()
                .flex_1().min_h(px(0.0)).overflow_y_scroll().track_scroll(&self.scroll).child(form))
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
            .into_any_element()
    }
}
