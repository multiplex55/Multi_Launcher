//! Presentation host for the retained Calendar editor or occurrence details.
use super::super::*;
use super::super::utility_host::HostedUtility;
use super::super::utility_mount::MountReceipt;
use super::CalendarView;
use floating_workspace::MountIdentity;

pub(in crate::gpui_frontend) const KEY: floating_workspace::FloatingWindowKey = floating_workspace::FloatingWindowKey::CalendarChild;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 560., height: 540. };
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 360., height: 300. };
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize { width: 1800., height: 1400. };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind { Editor, Details }

pub(super) fn transfer_allowed(expected: Kind, actual: Option<Kind>, busy: bool, prefill: bool,
    mutation: bool, composing: bool, confirming: bool) -> bool {
    actual == Some(expected) && !busy && !prefill && !mutation && !composing && !confirming
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct Host {
    pub(in crate::gpui_frontend) view: Option<Entity<CalendarChild>>,
    pub(in crate::gpui_frontend) popup: Option<utility_mount::UtilityPopup>,
    pub(in crate::gpui_frontend) retiring: Vec<RetiringHashWindow>,
}
impl Host {
    pub(super) fn blocks_membership(&self, cx: &App) -> bool {
        self.popup.is_some() || self.blocks_close(cx)
            || self.view.as_ref().is_some_and(|view| view.read(cx).open)
    }
    pub(in crate::gpui_frontend) fn blocks_close(&self, cx: &App) -> bool {
        self.retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
            || self.view.as_ref().is_some_and(|v| v.read(cx).rehosting)
    }
    pub(super) fn can_admit(&self, cx: &App, kind: Kind, transition: bool) -> bool {
        if self.blocks_close(cx) { return false; }
        match &self.view {
            Some(view) if view.read(cx).open => transition && view.read(cx).kind == Kind::Details && kind == Kind::Editor,
            Some(_) => false,
            None => self.popup.is_none() && !transition,
        }
    }
}

pub(in crate::gpui_frontend) struct CalendarChild {
    root: WeakEntity<RootWindow>,
    parent: WeakEntity<CalendarView>,
    _parent_observer: Option<Subscription>,
    owner: utility_mount::MountOwner,
    mount: MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    kind: Kind,
    open: bool,
    popout: bool,
    rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    error: Option<String>,
    focus: FocusHandle,
    pub(in crate::gpui_frontend) resize_focus: FocusHandle,
}

impl CalendarChild {
    pub(super) fn new(root: WeakEntity<RootWindow>, parent: WeakEntity<CalendarView>, kind: Kind,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let parent_observer = parent.upgrade().map(|parent| cx.observe(&parent, |_, _, cx| cx.notify()));
        Self { root, parent, _parent_observer: parent_observer, owner, mount, host: window.window_handle(),
            native: checked_native_window(window).ok().flatten(), kind, open: true, popout: false,
            rehosting: false, transfer_source: None, error: None, focus: cx.focus_handle(), resize_focus: cx.focus_handle() }
    }
    pub(in crate::gpui_frontend) fn identity(&self) -> MountIdentity {
        MountIdentity { generation: self.mount.generation(), session_epoch: self.mount.owner_identity() }
    }
    pub(super) fn receipt_for_parent(&self) -> MountReceipt { self.mount.clone() }
    pub(super) fn kind(&self) -> Kind { self.kind }
    pub(in crate::gpui_frontend) fn accepts_dock(&self, receipt: &MountReceipt, id: WindowId) -> bool {
        self.mounted(id, false) && receipt.matches(&self.mount) && receipt.is_current()
    }
    pub(in crate::gpui_frontend) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
    }
    fn ready(&self, cx: &App) -> bool {
        self.open && self.mount.is_current() && !self.rehosting
            && self.parent.upgrade().is_some_and(|p| p.read(cx).child_transfer_ready(cx, self.kind))
    }
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App, kind: Kind) -> bool {
        self.open && !self.rehosting && self.kind == kind && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id() && window.is_window_active()
            && !window.has_active_prompt() && !root.restart_admission.is_fenced() && root.action_sheet.is_none()
            && self.native.is_some_and(|n| checked_native_window(window).ok().flatten() == Some(n)
                && current_foreground_identity() == Some(n.identity)
                && json_utility::native_host_current(&root.root_visibility,
                    root.root_visibility.request_revision.load(Ordering::Acquire), Some(n), self.popout || self.parent_popup(root)))
            && if self.popout {
                root.calendar_child_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id() && p.native == self.native)
            } else if self.parent_popup(root) {
                root.calendar_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id() && p.native == self.native)
            } else { root.floating_workspace.is_mounted(KEY, self.identity()) && root.native_window == self.native }
    }
    fn parent_popup(&self, root: &RootWindow) -> bool {
        !self.popout && root.calendar_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id())
    }
    pub(in crate::gpui_frontend) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let r = root.read(cx);
        if !self.ready(cx) || !self.current(r, window, cx, self.kind) { return; }
        let Some(native) = self.native else { return; };
        let gesture = hash_dock::Gesture { source: native, foreground_authorized: true,
            visibility_revision: r.root_visibility.request_revision.load(Ordering::Acquire) };
        let source = self.mount.clone();
        let target = !self.popout;
        self.rehosting = true;
        self.transfer_source = Some((self.host.window_id(), gesture, self.popout || self.parent_popup(r)));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<CalendarChild>(target, Some(gesture), source, None, None, cx));
        }).detach();
        cx.notify();
    }
    pub(super) fn switch_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        self.mount = self.owner.attach();
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        let _ = window;
        cx.notify();
    }
    pub(super) fn is_attached_root(&self, root: &RootWindow) -> bool {
        self.open && !self.popout && !self.parent_popup(root)
            && root.root_window.is_some_and(|w| w.window_id() == self.host.window_id())
    }
    pub(super) fn is_inline_in(&self, id: WindowId) -> bool {
        self.open && !self.popout && self.mount.is_current() && self.host.window_id() == id
    }
    pub(super) fn close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.parent.upgrade() else { return; };
        if parent.read(cx).child_close_blocked() { return; }
        let lease = parent.read(cx).child_close_lease().cloned();
        self.close_request_for(lease, window, cx);
    }

    fn close_request_for(&mut self, lease: Option<Arc<AtomicBool>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        if !self.current(root.read(cx), window, cx, self.kind) { return; }
        let parent = self.parent.clone();
        let mount = self.mount.clone();
        window.defer(cx, move |window, app| {
            if mount.is_current() {
                let _ = parent.update(app, |parent, cx| {
                    if parent.child_close_lease_current(lease.as_ref()) { parent.close_child(window, cx); }
                });
            }
        });
    }
}

// An attached frame raises on the bubbling mouse-down, after the field has
// taken focus. Focusing the frame first would make the editor reselect Title.
fn focus_child_frame(frame: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    if !frame.is_focused(window) && frame.contains_focused(window, cx) {
        return false;
    }
    frame.focus(window, cx);
    true
}

impl HostedUtility for CalendarChild {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::CalendarChild;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "calendar-event-editor";
    const TITLE: &'static str = "Calendar Event";
    const INITIAL: (f32, f32) = (560., 540.);
    const MINIMUM: (f32, f32) = (360., 300.);
    fn tool_key(&self) -> &'static str {
        match self.kind { Kind::Editor => "calendar-event-editor", Kind::Details => "calendar-event-details" }
    }
    fn popup_title(&self) -> SharedString {
        match self.kind { Kind::Editor => "Calendar Event", Kind::Details => "Calendar Details" }.into()
    }
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.calendar_child_host.view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.calendar_child_host.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.calendar_child_host.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.calendar_child_host.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.calendar_view.clone() { view.update(cx, |view, cx| { view.feedback = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(KEY); }
        else { root.sync_calendar_child_mount(cx); }
        // The child kind owns its presentation preference.
        let key = root.calendar_child_host.view.as_ref().map(|view| view.read(cx).kind);
        if let Some(kind) = key { root.remember_host_presentation(match kind {
            Kind::Editor => "calendar-event-editor", Kind::Details => "calendar-event-details",
        }, mode, cx); }
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.calendar_child_host.view.as_ref().is_some_and(|v| destination.matches(&v.read(cx).mount))
            && root.sync_calendar_child_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_calendar_child_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.calendar_child_host.view.take() { view.update(cx, |view, cx| view.shutdown(cx)); }
        if let Some(popup) = root.calendar_child_host.popup.take() {
            root.calendar_child_host.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout_activation_source(&self, _: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        Some((self.host, self.popout || self.transfer_source.is_some_and(|(_, _, popup)| popup)))
    }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, _: &App, modal: bool) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popup)| !modal && !window.has_active_prompt()
            && host == window.window_handle().window_id() && checked_native_window(window).ok().flatten() == Some(gesture.source)
            && current_foreground_identity() == Some(gesture.source.identity) && !root.restart_admission.is_fenced()
            && root.root_visibility.request_revision.load(Ordering::Acquire) == gesture.visibility_revision
            && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popup))
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.open && self.popout && self.rehosting && self.mount.is_current()
            && root.calendar_child_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host.window_id() && p.native == self.native)
            && self.native.is_some_and(|n| native_window_is_valid(n) && current_foreground_identity() == Some(n.identity))
    }
    fn close_blocked(&self, cx: &App) -> bool {
        self.rehosting || self.parent.upgrade().is_none_or(|p| p.read(cx).child_close_blocked())
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.calendar_child_host.view.as_ref().is_some_and(|v| { let v = v.read(cx); v.open && v.popout && v.host.window_id() == id && v.mount.is_current() })
            && root.calendar_child_host.popup.as_ref().is_some_and(|p| p.window.window_id() == id && p.native == native)
    }
    fn allow_native_close_in_window(&mut self, _: WindowId, _: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_request(window, cx);
        false
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.root.upgrade().is_none() }
    fn receipt(&self) -> MountReceipt { self.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.mount = self.owner.attach(); self.host = host; self.native = native;
        self.focus = cx.focus_handle(); self.resize_focus = cx.focus_handle();
        if let Some(parent) = self.parent.upgrade() { parent.update(cx, |parent, cx| parent.rebind_child(window, cx)); }
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value; if !value { self.transfer_source = None; } cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !focus_child_frame(&self.focus, window, cx) { return; }
        if let Some(parent) = self.parent.upgrade() { parent.update(cx, |parent, cx| parent.focus_child_content(window, cx)); }
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) { self.open = false; self.owner.retire(); cx.notify(); }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn handle_calendar_child_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        let Some(view) = self.calendar_child_host.view.clone() else { return false; };
        let child = view.read(cx);
        if !child.current(self, window, cx, child.kind)
            || !(child.owns_focus(window, cx) || child.parent.upgrade().is_some_and(|parent| {
                let parent = parent.read(cx);
                parent.child_owns_focus(window, cx) || (child.parent_popup(self) && parent.owns_focus(window, cx))
            }))
            || context_stack_has_primary(&window.context_stack(), "PopupMenu") { return false; }
        if !held {
            self.pane_escape_latched = true;
            if child.close_blocked(cx) { return true; }
            let mount = child.mount.clone();
            let lease = child.parent.upgrade().and_then(|parent| parent.read(cx).child_close_lease().cloned());
            let view = view.downgrade();
            window.defer(cx, move |window, app| {
                let _ = view.update(app, |view, cx| { if mount.is_current() && mount.matches(&view.mount) {
                    view.close_request_for(lease, window, cx);
                } });
            });
        }
        true
    }
    pub(in crate::gpui_frontend) fn open_calendar_child(&mut self, parent: WeakEntity<CalendarView>, kind: Kind,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || !self.calendar_child_host.can_admit(cx, kind, self.calendar_child_host.view.is_some()) { return; }
        if let Some(view) = self.calendar_child_host.view.clone() {
            if view.read(cx).open {
                self.drain_host_geometry::<CalendarChild>(cx, true);
                view.update(cx, |view, cx| view.switch_kind(kind, window, cx));
                self.reattach_host_geometry::<CalendarChild>(cx);
                self.restore_calendar_child_presentation(&view, kind, window, cx);
                cx.notify();
                return;
            }
        }
        if self.calendar_child_host.popup.is_some() || self.calendar_child_host.blocks_close(cx) { return; }
        let root = cx.weak_entity();
        let view = cx.new(|cx| CalendarChild::new(root, parent, kind, window, cx));
        self.calendar_child_host.view = Some(view.clone());
        self.sync_calendar_child_mount(cx);
        self.restore_calendar_child_presentation(&view, kind, window, cx);
        cx.notify();
    }
    fn restore_calendar_child_presentation(&self, view: &Entity<CalendarChild>, kind: Kind,
        window: &mut Window, cx: &mut Context<Self>) {
        let key = match kind { Kind::Editor => "calendar-event-editor", Kind::Details => "calendar-event-details" };
        let preferred = UtilityToolKey::parse(key).ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if !preferred || view.read(cx).popout { return; }
        let mount = view.read(cx).mount.clone();
        let view = view.downgrade();
        window.defer(cx, move |window, app| {
            let _ = view.update(app, |view, cx| {
                if mount.is_current() && mount.matches(&view.mount) { view.request_rehost(window, cx); }
            });
        });
    }
    pub(in crate::gpui_frontend) fn sync_calendar_child_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let child = self.calendar_child_host.view.as_ref()?.read(cx);
        if !child.is_attached_root(self) { return None; }
        let mount = child.identity();
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((48., 48.)));
        }
        Some(mount)
    }
    pub(in crate::gpui_frontend) fn focus_calendar_child(&self, resize: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.calendar_child_host.view {
            view.update(cx, |view, cx| {
                if resize { view.resize_focus.focus(window, cx); } else { view.focus(window, cx); }
            });
        }
    }
    pub(in crate::gpui_frontend) fn retire_calendar_child(&mut self, cx: &mut Context<Self>) {
        self.drain_host_geometry::<CalendarChild>(cx, true);
        if let Some(view) = self.calendar_child_host.view.clone() { view.update(cx, |view, cx| view.shutdown(cx)); }
        if self.calendar_child_host.popup.is_none() { self.calendar_child_host.view = None; }
        self.floating_workspace.unmount(KEY);
        cx.notify();
    }
}

pub(in crate::gpui_frontend) fn render_frame(root: &mut RootWindow, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette) -> Option<AnyElement> {
    let mount = root.sync_calendar_child_mount(cx)?;
    Some(AttachedFrame { root: cx.weak_entity(), mount, metrics, palette }.into_any_element())
}
#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>, mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette,
}
impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.update(app, |root, cx| {
            if !root.floating_workspace_mount_is_current(KEY, self.mount, cx) { return None; }
            let view = root.calendar_child_host.view.clone()?;
            let resize_focus = view.read(cx).resize_focus.clone();
            let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
            let workspace = &mut root.floating_workspace;
            let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
            let movement = workspace.reserve_capture(KEY, self.mount, floating_workspace::PointerKind::Move)?;
            let resize = workspace.reserve_capture(KEY, self.mount, floating_workspace::PointerKind::Resize)?;
            let drag = div().id("calendar-child-title").flex().flex_1().h_full().items_center().justify_center()
                .child(Label::new("Calendar Event").text_size(px(self.metrics.heading_text_size)));
            let title = div().flex().flex_shrink_0().h(px(36.)).items_center().px_2()
                .child(floating_workspace::pointer_region(drag, movement, fitted, cx))
                .child(Button::new("calendar-child-close").label("×").accessibility_label("Close Calendar Event").tab_stop(false)
                    .on_click({ let weak = view.downgrade(); let mount = view.read(cx).mount.clone(); move |_, window, app| {
                        let _ = weak.update(app, |view, cx| { if mount.is_current() && mount.matches(&view.mount) { view.close_request(window, cx); } });
                    }}));
            let mount = self.mount;
            let grip = div().id("calendar-child-resize").absolute().bottom_0().right_0().size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight).role(Role::Button).aria_label("Resize Calendar Event")
                .track_focus(&resize_focus).tab_index(0)
                .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers == Modifiers::default()
                        && root.resize_floating_workspace_by_key(KEY, mount, event.keystroke.key.as_str(), window, cx) { cx.stop_propagation(); }
                })).child(Label::new("↘"));
            let body = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.)).child(view)
                .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
            Some(floating_workspace::floating_frame("calendar-child-frame".into(), "Calendar Event", fitted,
                appearance::to_hsla(self.palette.panel_surface), appearance::to_hsla(self.palette.control_border),
                self.metrics.corner_radius, title, body)
                .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx|
                    root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx)))
                .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(KEY, &payload, event.event.position, cx);
                })).into_any_element())
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Render for CalendarChild {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || !self.mount.is_current() { return Empty.into_any_element(); }
        let mut panel = div().id("calendar-child").track_focus(&self.focus).flex().flex_col().flex_1().min_h(px(0.));
        if let Some(error) = &self.error { panel = panel.child(Label::new(error.clone())); }
        if let Some(parent) = self.parent.upgrade() {
            let body = parent.update(cx, |parent, cx| {
                // The child is borrowed for render. Pass its presentation instead of reading it again.
                parent.child_jump.host_control = Some((self.popout, self.rehosting));
                let body = parent.render_child_panel(window, cx, self.mount.clone());
                parent.child_jump.host_control = None;
                body
            });
            panel = panel.child(body);
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, transfer_allowed};
    use super::super::utility_mount::MountOwner;

    #[::core::prelude::v1::test]
    fn calendar_child_raise_preserves_the_clicked_field_and_enters_from_outside() {
        use super::*;

        struct Form {
            frame: FocusHandle,
            title: FocusHandle,
            count: FocusHandle,
            outside: FocusHandle,
        }
        impl Render for Form {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full()
                    .child(div().size(px(100.)).track_focus(&self.frame)
                        .child(div().size(px(40.)).track_focus(&self.title))
                        .child(div().size(px(40.)).track_focus(&self.count)))
                    .child(div().size(px(40.)).track_focus(&self.outside))
            }
        }

        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, form) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Form {
                    frame: cx.focus_handle(),
                    title: cx.focus_handle(),
                    count: cx.focus_handle(),
                    outside: cx.focus_handle(),
                })
            }).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let frame = form.read(cx).frame.clone();
            let title = form.read(cx).title.clone();
            let count = form.read(cx).count.clone();
            let outside = form.read(cx).outside.clone();
            outside.focus(window, cx);
            assert!(focus_child_frame(&frame, window, cx));
            assert!(frame.is_focused(window));
            title.focus(window, cx);
            count.focus(window, cx);
            assert!(!focus_child_frame(&frame, window, cx));
            assert!(count.is_focused(window));
        });
    }

    #[::core::prelude::v1::test]
    fn transfer_requires_exact_kind_and_idle_child() {
        for kind in [Kind::Editor, Kind::Details] {
            assert!(transfer_allowed(kind, Some(kind), false, false, false, false, false));
            assert!(!transfer_allowed(kind, None, false, false, false, false, false));
            let other = if kind == Kind::Editor { Kind::Details } else { Kind::Editor };
            assert!(!transfer_allowed(kind, Some(other), false, false, false, false, false));
            for blocked in 0..5 {
                let mut flags = [false; 5];
                flags[blocked] = true;
                assert!(!transfer_allowed(kind, Some(kind), flags[0], flags[1], flags[2], flags[3], flags[4]));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn transfer_and_rollback_revoke_previous_child_receipts() {
        let owner = MountOwner::default();
        let attached = owner.attach();
        let popup = owner.attach();
        let restored = owner.attach();
        assert!(!attached.is_current());
        assert!(!popup.is_current());
        assert!(restored.is_current());
        owner.retire();
        assert!(!restored.is_current());
    }
}
