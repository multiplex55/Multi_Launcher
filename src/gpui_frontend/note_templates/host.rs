//! Independent docked and native hosts for the template editor.
use super::*;
use super::super::floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use super::super::utility_host::{ColdUtilityOrigin, HostedUtility};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::NoteTemplates;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize =
    PreferredWindowSize { width: 520., height: 360. };
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize =
    PreferredWindowSize { width: 320., height: 220. };
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize =
    PreferredWindowSize { width: 2400., height: 1600. };

#[derive(Clone)]
pub(super) struct ParentOrigin {
    host: AnyWindowHandle,
    native: NativeWindow,
    focus: FocusHandle,
    mount: utility_mount::MountReceipt,
}

pub(super) struct Transfer {
    id: u64,
    source: utility_mount::MountReceipt,
    prepared: Option<Prepared>,
}

fn transfer_matches(transfer: &Transfer, ticket: Option<u64>, source: &utility_mount::MountReceipt) -> bool {
    Some(transfer.id) == ticket && transfer.source.matches(source)
}

struct Prepared {
    destination: utility_mount::MountReceipt,
    window: WindowId,
    popout: bool,
    name: Entity<InputState>,
    content: Entity<TextareaState>,
    name_receipt: Option<InputTransferReceipt>,
    content_receipt: Option<TextareaTransferReceipt>,
}

fn subscriptions(
    name: &Entity<InputState>, content: &Entity<TextareaState>,
    window: &mut Window, cx: &mut Context<Templates>,
) -> ([Subscription; 2], [Subscription; 2]) {
    let changes = [
        cx.subscribe(name, |view: &mut Templates, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { view.jump.invalidate(); cx.notify(); }
        }),
        cx.subscribe(content, |view: &mut Templates, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { view.jump.invalidate(); cx.notify(); }
        }),
    ];
    let name_focus = name.focus_handle(cx);
    let content_focus = content.focus_handle(cx);
    let focus = [
        cx.on_focus(&name_focus, window, |view, _, _| {
            if !view.rehosting { view.last_editor = Role::Name; }
        }),
        cx.on_focus(&content_focus, window, |view, _, _| {
            if !view.rehosting { view.last_editor = Role::Content; }
        }),
    ];
    (changes, focus)
}

fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish the active template composition before changing windows.".into(),
        TextareaTransferError::NonPlainTextContent => "Template content cannot move between windows.".into(),
        TextareaTransferError::TextMismatch => "Template content changed while preparing the new window.".into(),
        TextareaTransferError::StaleReceipt => "Template content changed while preparing the new window.".into(),
    }
}

impl ParentOrigin {
    fn retained(&self, root: &RootWindow) -> bool {
        self.mount.is_current()
            && !root.restart_admission.is_fenced()
            && root.quick_notes_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id()
                    && popup.native == Some(self.native)
            })
            && checked_hash_popup_visible(self.native)
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn open_note_templates(
        &mut self,
        native: NativeWindow,
        return_focus: FocusHandle,
        return_mount: Option<utility_mount::MountReceipt>,
        from_popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !window.is_window_active() || window.has_active_dialog(cx)
            || self.restart_admission.is_fenced()
            || return_mount.as_ref().is_some_and(|mount| !mount.is_current())
            || current_foreground_identity() != Some(native.identity)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), from_popout)
        {
            return;
        }
        let host = window.window_handle();
        let parent = if from_popout {
            let Some(mount) = return_mount.clone() else { return; };
            let parent = ParentOrigin { host, native, focus: return_focus.clone(), mount };
            if !parent.retained(self) { return; }
            Some(parent)
        } else {
            if self.root_window.is_none_or(|root| root.window_id() != host.window_id())
                || self.native_window != Some(native) { return; }
            None
        };
        return_focus.focus(window, cx);
        if let Some(view) = self.note_templates.clone() {
            if view.read(cx).close_blocked(cx) { return; }
            if view.read(cx).origin.popout {
                if from_popout {
                    if let Some(popup) = self.note_templates_popup.as_ref()
                        && let Some(destination) = popup.native
                        && view.read(cx).mounted(popup.window.window_id(), true)
                        && checked_hash_popup_visible(destination)
                    {
                        let _ = activate_native_window(destination);
                    }
                } else {
                    self.reveal_note_templates_popup(window, cx);
                }
            } else if let Some(mount) = view.read(cx).mount() {
                if let Some(parent) = parent {
                    view.update(cx, |view, cx| view.start_parent_popout(parent, cx));
                } else {
                    self.raise_floating_workspace_window(KEY, mount, window, cx);
                }
            }
            return;
        }
        let (Some(root_host), Some(root_native)) = (self.root_window, self.native_window) else { return; };
        let prefers_popout = UtilityToolKey::parse("note-templates").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        let cold = parent.is_none() && prefers_popout;
        let origin = cold.then(|| ColdUtilityOrigin {
            host, native, focus: return_focus.clone(), revision,
        });
        let root = cx.weak_entity();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let notes_wake = self.search_catalog.providers.notes_wake.clone();
        let controller = self.search_jump_mode.fresh();
        let return_host = host.window_id();
        let view = cx.new(|cx| {
            let owner = utility_mount::MountOwner::default();
            let mount = owner.attach();
            let name = cx.new(|cx| InputState::new(window, cx));
            let content = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 6));
            let jump = jump::Jump::new(controller, window, cx);
            let focus = jump.focus.clone();
            let (changes, editor_focus) = subscriptions(&name, &content, window, cx);
            Templates {
                jump,
                _draft_changes: changes, _editor_focus: editor_focus,
                name, content, names: Vec::new(), loaded: false, selected: None, pending: false,
                review: None, error: None, focus_after: Some(Role::Name), escape_latched: false,
                origin: Origin { native: Some(root_native), visibility, mount, admission,
                    popout: false, notes_wake },
                root, host: root_host, owner, focus, resize_focus: cx.focus_handle(),
                return_focus, return_host, return_mount, parent: parent.clone(), rehosting: cold || parent.is_some(),
                transfer: None, transfer_sequence: 0, last_editor: Role::Name, attached_width: None,
                presentation_error: None, geometry_error: None,
            }
        });
        let Some(mount) = view.read(cx).mount() else { return; };
        self.note_templates = Some(view.clone());
        if let Some(parent) = parent {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            view.update(cx, |view, cx| view.start_parent_popout(parent, cx));
        } else if let Some(origin) = origin {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            let source = view.read(cx).origin.mount.clone();
            let root = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.start_note_templates_cold_rehost(source, origin, cx));
            }).detach();
        } else {
            self.floating_workspace.mount(KEY, mount);
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
        if !cold && !from_popout { view.update(cx, |view, cx| view.refresh(window, cx)); }
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn close_note_templates(
        &mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || self.note_templates.as_ref().is_none_or(|view| view.read(cx).close_blocked(cx))
        { return; }
        let Some(view) = self.note_templates.take() else { return; };
        let view = view.read(cx);
        view.owner.retire();
        if view.return_mount.as_ref().is_none_or(utility_mount::MountReceipt::is_current)
            && view.return_host == window.window_handle().window_id()
        {
            let return_focus = view.return_focus.clone();
            return_focus.focus(window, cx);
        } else {
            self.query.focus_handle(cx).focus(window, cx);
        }
        self.floating_workspace.unmount(KEY);
        cx.notify();
    }
}

impl Templates {
    fn capture_editor_focus(&mut self, window: &Window, cx: &App) {
        if self.name.focus_handle(cx).is_focused(window) {
            self.last_editor = Role::Name;
        } else if self.content.focus_handle(cx).is_focused(window) {
            self.last_editor = Role::Content;
        }
    }

    pub(in crate::gpui_frontend) fn mount(&self) -> Option<MountIdentity> {
        (!self.origin.popout && self.origin.mount.is_current()).then(|| MountIdentity {
            generation: self.origin.mount.generation(), session_epoch: self.origin.mount.owner_identity(),
        })
    }

    pub(in crate::gpui_frontend) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.origin.mount.is_current() && self.host.window_id() == id && self.origin.popout == popout
    }

    pub(in crate::gpui_frontend) fn destination_current(&self, id: WindowId, receipt: &utility_mount::MountReceipt) -> bool {
        self.mounted(id, false) && self.origin.mount.matches(receipt)
    }

    pub(in crate::gpui_frontend) fn close_blocked(&self, cx: &App) -> bool {
        self.pending || self.rehosting || self.review.is_some()
            || self.name.read(cx).has_active_composition() || self.content.read(cx).has_active_composition()
    }

    pub(in crate::gpui_frontend) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool { self.resize_focus.is_focused(window) }

    fn dock_anchor_ready(&self, window: &Window) -> bool {
        let id = window.window_handle().window_id();
        self.rehosting && !window.has_active_prompt()
            && self.transfer.as_ref().and_then(|transfer| transfer.prepared.as_ref())
                .is_some_and(|prepared| !prepared.popout && prepared.window == id
                    && self.destination_current(id, &prepared.destination))
    }

    fn focus_dock_anchor(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dock_anchor_ready(window) || window.has_active_dialog(cx) { return false; }
        // The source editors remain installed until the launcher acknowledges
        // Dock. The destination frame can take focus before its first paint.
        self.focus.focus(window, cx);
        self.dock_anchor_is_focused(window)
    }

    pub(in crate::gpui_frontend) fn dock_anchor_is_focused(&self, window: &Window) -> bool {
        self.dock_anchor_ready(window) && self.focus.is_focused(window)
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = if self.last_editor == Role::Content { self.content.focus_handle(cx) }
            else { self.name.focus_handle(cx) };
        focus.focus(window, cx);
    }

    pub(in crate::gpui_frontend) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_focus(window, cx) {
            self.focus_editor(window, cx);
        }
        let revision = self.origin.visibility.request_revision.load(Ordering::Acquire);
        if !self.loaded && !self.pending && !self.rehosting && self.origin.current(revision) {
            self.refresh(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn focus_pointer(&mut self, kind: PointerKind, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(kind, PointerKind::Resize) { self.resize_focus.focus(window, cx); }
        else { self.focus(window, cx); }
    }

    fn start_parent_popout(&mut self, parent: ParentOrigin, cx: &mut Context<Self>) {
        let gesture = hash_dock::Gesture {
            source: parent.native, foreground_authorized: true,
            visibility_revision: self.origin.visibility.request_revision.load(Ordering::Acquire),
        };
        self.parent = Some(parent);
        self.rehosting = true;
        let root = self.root.clone();
        let source = self.origin.mount.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_note_templates_rehost(true, gesture, source, cx));
        }).detach();
        cx.notify();
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_blocked(cx) || !window.is_window_active() || window.has_active_dialog(cx)
            || !self.mounted(window.window_handle().window_id(), self.origin.popout) { return; }
        let revision = self.origin.visibility.request_revision.load(Ordering::Acquire);
        if !self.origin.current(revision) { return; }
        let Some(native) = self.origin.native else { return; };
        self.capture_editor_focus(window, cx);
        let gesture = hash_dock::Gesture { source: native, foreground_authorized: true, visibility_revision: revision };
        self.rehosting = true;
        self.presentation_error = None;
        self.jump.invalidate();
        let popout = !self.origin.popout;
        let source = self.origin.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_note_templates_rehost(popout, gesture, source, cx));
        }).detach();
        cx.notify();
    }

    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_blocked(cx) || !window.is_window_active() || window.has_active_dialog(cx) { return; }
        let weak = cx.weak_entity();
        let receipt = self.origin.mount.clone();
        let id = window.window_handle().window_id();
        window.defer(cx, move |window, app| {
            let Some((root, mount, popout)) = weak.update(app, |view, cx| {
                if !receipt.is_current() || !receipt.matches(&view.origin.mount)
                    || !view.mounted(id, view.origin.popout) || view.close_blocked(cx)
                    || !window.is_window_active() || window.has_active_dialog(cx) { return None; }
                Some((view.root.clone(), view.mount(), view.origin.popout))
            }).ok().flatten() else { return; };
            if popout { window.remove_window(); }
            else if let Some(mount) = mount {
                let _ = root.update(app, |root, cx| root.close_note_templates(mount, window, cx));
            }
        });
    }
}

pub(super) fn presentation_button(view: &Templates, cx: &mut Context<Templates>) -> Button {
    let target = cx.entity().downgrade();
    Button::new("note-templates-presentation")
        .label(if view.origin.popout { "Dock" } else { "Pop Out" })
        .small().disabled(view.close_blocked(cx))
        .on_click(move |_, window, app| {
            let _ = target.update(app, |view, cx| view.request_rehost(window, cx));
        })
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.update(app, |root, cx| {
            if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                build_frame(root, self.mount, window, cx, self.metrics, self.palette)
            } else { None }
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

pub(in crate::gpui_frontend) fn render_frame(
    root: &mut RootWindow, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.note_templates.as_ref()?.read(cx).mount()?;
    if !root.floating_workspace.is_mounted(KEY, mount) {
        root.floating_workspace.mount_preserving_focus(KEY, mount);
    }
    Some(AttachedFrame { root: cx.weak_entity(), mount, metrics, palette }.into_any_element())
}

fn build_frame(
    root: &mut RootWindow, mount: MountIdentity, _window: &mut Window, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.note_templates.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    view.update(cx, |view, _| view.attached_width = Some(fitted.fitted.width));
    let title = div().id("note-templates-title-drag").flex().flex_1().h_full()
        .items_center().justify_center().child(Label::new("Note Templates").text_size(px(metrics.heading_text_size)));
    let title = div().flex().flex_shrink_0().h(px(36.)).items_center().px_2()
        .child(floating_workspace::pointer_region(title, movement, fitted, cx))
        .child(Button::new("note-templates-close").label("×").accessibility_label("Close Note Templates")
            .tab_stop(false).disabled(view.read(cx).close_blocked(cx))
            .on_click(cx.listener(move |root, _, window, cx| root.close_note_templates(mount, window, cx))));
    let grip = div().id("note-templates-resize").absolute().bottom_0().right_0().size(px(20.))
        .cursor(CursorStyle::ResizeUpLeftDownRight).role(gpui_kit::Role::Button).aria_label("Resize Note Templates")
        .track_focus(&resize_focus).tab_index(0)
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(KEY, mount, event.keystroke.key.as_str(), window, cx)
            { cx.stop_propagation(); }
        })).child(Label::new("↘"));
    let body = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.))
        .child(view).child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(floating_workspace::floating_frame("note-templates-floating-frame".into(), "Note Templates", fitted,
        appearance::to_hsla(palette.panel_surface), appearance::to_hsla(palette.control_border),
        metrics.corner_radius, title, body)
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx|
            root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx)))
        .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(KEY, &payload, event.event.position, cx);
        })).into_any_element())
}

pub(in crate::gpui_frontend) fn focus_dock_destination(
    root: &mut RootWindow, view: &Entity<Templates>, window: &mut Window, cx: &mut Context<RootWindow>,
) -> bool {
    let Some(mount) = view.read(cx).mount() else { return false; };
    if !root.floating_workspace.is_mounted(KEY, mount) || !root.floating_workspace.raise(KEY) { return false; }
    let focused = view.update(cx, |view, cx| view.focus_dock_anchor(window, cx))
        && root.floating_workspace.is_mounted(KEY, mount)
        && root.floating_workspace.focused_window() == Some(KEY);
    cx.notify();
    focused
}

impl HostedUtility for Templates {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::NoteTemplates;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "note-templates";
    const TITLE: &'static str = "Note Templates";
    const INITIAL: (f32, f32) = (520., 360.);
    const MINIMUM: (f32, f32) = (320., 220.);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.note_templates.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.note_templates_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.note_templates_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.note_templates_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_note_templates_geometry(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_note_templates_geometry(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.note_templates.clone() {
            view.update(cx, |view, cx| { view.geometry_error = message; cx.notify(); });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout { root.floating_workspace.unmount(KEY); }
        else { root.floating_workspace.raise(KEY); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &utility_mount::MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        let Some(host) = root.root_window else { return false; };
        let Some(view) = root.note_templates.as_ref() else { return false; };
        if !view.read(cx).destination_current(host.window_id(), destination) { return false; }
        let Some(mount) = view.read(cx).mount() else { return false; };
        root.floating_workspace.mount_preserving_focus(KEY, mount);
        true
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY); cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(mount) = root.note_templates.as_ref().and_then(|view| view.read(cx).mount()) {
            root.floating_workspace.mount_preserving_focus(KEY, mount); cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.note_templates.take() { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.note_templates_popup.as_ref().is_some_and(|popup|
            popup.window.window_id() == id && popup.native == native)
            && root.note_templates.as_ref().is_some_and(|view| view.read(cx).mounted(id, true))
    }
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.origin.mount.is_current() }
    fn rehosting(&self) -> bool { self.rehosting }
    fn popout_activation_source(&self, root: &RootWindow) -> Option<(AnyWindowHandle, bool)> {
        if let Some(parent) = &self.parent {
            parent.retained(root).then_some((parent.host, true))
        } else { Some((root.root_window?, false)) }
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.parent.as_ref().is_none_or(|parent| !modal && parent.retained(root)
            && parent.host.window_id() == window.window_handle().window_id()
            && window.focused(cx).as_ref() == Some(&parent.focus))
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.parent.as_ref().is_none_or(|parent| parent.retained(root))
    }
    fn transfer_requires_activation(&self) -> bool { self.parent.is_some() }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.pending && self.review.is_none() && !self.origin.admission.is_fenced()
            && !self.name.read(cx).has_active_composition() && !self.content.read(cx).has_active_composition()
    }
    fn begin_editor_transfer(
        &mut self, source: &utility_mount::MountReceipt, _: bool, cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        if !self.rehosting || self.transfer.is_some() || !source.is_current()
            || !source.matches(&self.origin.mount) || !self.editor_rehost_ready(cx)
        { return Err("Finish editing or saving the template before changing windows.".into()); }
        self.transfer_sequence = self.transfer_sequence.wrapping_add(1).max(1);
        let id = self.transfer_sequence;
        self.transfer = Some(Transfer { id, source: source.clone(), prepared: None });
        self.jump.invalidate();
        Ok(Some(id))
    }
    fn prepare_editor_transfer(
        &mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt, popout: bool, _: Option<NativeWindow>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.rehosting || !self.editor_rehost_ready(cx) || !destination.is_current()
            || !destination.matches(&self.origin.mount) || self.host.window_id() != window.window_handle().window_id()
            || self.transfer.as_ref().is_none_or(|t| !transfer_matches(t, ticket, source))
        { return Err("The template window changed while preparing its editors.".into()); }
        let name_text = self.name.read(cx).value().to_string();
        let content_text = self.content.read(cx).value().to_string();
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name_text));
        let content = cx.new(|cx| TextareaState::new(window, cx).default_value(content_text).auto_grow(6, 6));
        let name_receipt = self.name.read(cx).preflight_transfer_to(&name.read(cx)).map_err(transfer_error_feedback)?;
        let content_receipt = self.content.read(cx).preflight_transfer_to(&content.read(cx)).map_err(transfer_error_feedback)?;
        if let Some(transfer) = self.transfer.as_mut() {
            transfer.prepared = Some(Prepared { destination: destination.clone(), window: window.window_handle().window_id(),
                popout, name, content, name_receipt: Some(name_receipt), content_receipt: Some(content_receipt) });
        }
        Ok(())
    }
    fn commit_editor_transfer(
        &mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt, popout: bool, _: Option<NativeWindow>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.rehosting || !self.editor_rehost_ready(cx) || !destination.is_current()
            || !destination.matches(&self.origin.mount) || self.origin.popout != popout
            || self.host.window_id() != window.window_handle().window_id()
            || self.transfer.as_ref().is_none_or(|t| !transfer_matches(t, ticket, source))
            || self.transfer.as_ref().and_then(|t| t.prepared.as_ref()).is_none_or(|p|
                !p.destination.matches(destination) || p.window != window.window_handle().window_id() || p.popout != popout)
        { return Err("The template transfer was superseded.".into()); }
        let prepared = self.transfer.as_mut().and_then(|t| t.prepared.as_mut())
            .ok_or_else(|| "The destination template editors are unavailable.".to_owned())?;
        let name_receipt = prepared.name_receipt.take().ok_or_else(|| "The template name receipt is missing.".to_owned())?;
        let content_receipt = prepared.content_receipt.take().ok_or_else(|| "The template content receipt is missing.".to_owned())?;
        let name = prepared.name.clone();
        let content = prepared.content.clone();
        let name_transfer = self.name.read(cx).validate_transfer_to(&name.read(cx), name_receipt).map_err(transfer_error_feedback)?;
        let content_transfer = self.content.read(cx).validate_transfer_to(&content.read(cx), content_receipt).map_err(transfer_error_feedback)?;
        self.name.update(cx, |old, cx| name.update(cx, |new, cx| new.apply_prevalidated_transfer_from(old, name_transfer, cx)))
            .map_err(transfer_error_feedback)?;
        self.content.update(cx, |old, cx| content.update(cx, |new, cx| new.apply_prevalidated_transfer_from(old, content_transfer, cx)))
            .map_err(transfer_error_feedback)?;
        let (changes, focus) = subscriptions(&name, &content, window, cx);
        self.name = name;
        self.content = content;
        self._draft_changes = changes;
        self._editor_focus = focus;
        self.transfer = None;
        self.focus_after = Some(self.last_editor);
        cx.notify();
        Ok(())
    }
    fn restore_editor_transfer(
        &mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let popout = self.origin.popout;
        self.prepare_editor_transfer(ticket, source, restored, popout, self.origin.native, window, cx)?;
        self.commit_editor_transfer(ticket, source, restored, popout, self.origin.native, window, cx)
    }
    fn recover_lost_source_editor_transfer(
        &mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt, _: bool, _: Option<NativeWindow>, _: Option<NativeWindow>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.restore_editor_transfer(ticket, source, restored, window, cx)?;
        Ok(true)
    }
    fn cancel_editor_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt) {
        if self.transfer.as_ref().is_some_and(|t| transfer_matches(t, ticket, source)) {
            self.transfer = None;
        }
    }
    fn close_blocked(&self, cx: &App) -> bool { Templates::close_blocked(self, cx) }
    fn popout(&self) -> bool { self.origin.popout }
    fn fenced(&self) -> bool { self.origin.admission.is_fenced() }
    fn receipt(&self) -> utility_mount::MountReceipt { self.origin.mount.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { Templates::mounted(self, id, popout) }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.origin.mount = self.owner.attach();
        self.origin.native = native;
        self.host = host;
        self.resize_focus = cx.focus_handle();
        self.jump = jump::Jump::new(self.jump.fresh_controller(), window, cx);
        self.focus = self.jump.focus.clone();
        self.attached_width = None;
        self.focus_after = None;
    }
    fn set_popout(&mut self, value: bool) { self.origin.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.parent = None; }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.presentation_error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.geometry_error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Do not let deferred editor focus override a newer user selection
        // while the old popup was retiring.
        self.focus_after = None;
        if self.mounted(window.window_handle().window_id(), false)
            && self.focus.is_focused(window) && !window.has_active_prompt() && !window.has_active_dialog(cx)
        {
            self.focus_editor(window, cx);
        }
        if !self.loaded { self.refresh(window, cx); }
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        if !self.loaded { self.refresh(window, cx); }
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { Templates::focus(self, window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.owner.retire();
        self.jump.invalidate();
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::AppContext as _;

    #[::core::prelude::v1::test]
    fn transfer_requires_the_original_mount_and_ticket() {
        let owner = utility_mount::MountOwner::default();
        let source = owner.attach();
        let other = utility_mount::MountOwner::default().attach();
        let transfer = Transfer { id: 7, source: source.clone(), prepared: None };
        assert!(transfer_matches(&transfer, Some(7), &source));
        assert!(!transfer_matches(&transfer, None, &source));
        assert!(!transfer_matches(&transfer, Some(8), &source));
        assert!(!transfer_matches(&transfer, Some(7), &other));
        let replacement = owner.attach();
        assert!(!transfer_matches(&transfer, Some(7), &replacement));
    }

    #[::core::prelude::v1::test]
    fn template_editors_keep_text_selection_and_focus_across_hosts_and_rollback() {
        check_template_transfer(Role::Name);
    }

    #[::core::prelude::v1::test]
    fn note_templates_dock_after_content_edit_uses_frame_before_first_paint() {
        check_template_transfer(Role::Content);
    }

    fn check_template_transfer(dock_editor: Role) {
        let dock_content = if dock_editor == Role::Content { "first\nsecond edited" } else { "first\nsecond" };
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (dock, view) = app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let owner = utility_mount::MountOwner::default();
                    let mount = owner.attach();
                    let name = cx.new(|cx| InputState::new(window, cx));
                    let content = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 6));
                    let jump = jump::Jump::new(
                        JumpModeController::new(false, Default::default(), Default::default()), window, cx,
                    );
                    let focus = jump.focus.clone();
                    let (changes, editor_focus) = subscriptions(&name, &content, window, cx);
                    Templates {
                        jump, _draft_changes: changes, _editor_focus: editor_focus,
                        name, content, names: Vec::new(), loaded: true, selected: None, pending: false,
                        review: None, error: None, focus_after: None, escape_latched: false,
                        origin: Origin { native: None, visibility: RootVisibility::new(), mount,
                            admission: Arc::new(RestartAdmission::default()), popout: false,
                            notes_wake: Arc::new(HashWakeSignal::default()) },
                        root: WeakEntity::new_invalid(), host: window.window_handle(), owner, focus,
                        resize_focus: cx.focus_handle(), return_focus: cx.focus_handle(),
                        return_host: window.window_handle().window_id(), return_mount: None, parent: None,
                        rehosting: false, transfer: None, transfer_sequence: 0, last_editor: Role::Name,
                        attached_width: None, presentation_error: None, geometry_error: None,
                    }
                })
            }).unwrap()
        });
        let (popup, _) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, _| view.clone()).unwrap()
        });
        let mut attached = gpui_test::VisualTestContext::from_window(dock, &app);
        let mut detached = gpui_test::VisualTestContext::from_window(popup, &app);

        attached.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                view.name.update(cx, |field, cx| {
                    field.set_value("Meeting", window, cx);
                    field.set_selected_range_with_direction(1..4, true, cx);
                });
                view.content.update(cx, |field, cx| {
                    field.set_value("first\nsecond", window, cx);
                    field.set_selected_range_with_direction(6..12, false, cx);
                    field.focus_handle(cx).focus(window, cx);
                });
            });
        });
        let (source, ticket) = attached.update(|window, cx| {
            view.update(cx, |view, cx| {
                assert!(view.content.read(cx).focus_handle(cx).is_focused(window));
                // Focus notifications run on a draw. Rehosting must also capture
                // the live editor when a focus change has not yet been drawn.
                view.capture_editor_focus(window, cx);
                assert_eq!(view.last_editor, Role::Content);
                let source = view.origin.mount.clone();
                view.set_rehosting(true, cx);
                let ticket = view.begin_editor_transfer(&source, true, cx).unwrap();
                (source, ticket)
            })
        });
        let popped = detached.update(|window, cx| {
            window.activate_window();
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(true);
                let destination = view.origin.mount.clone();
                assert!(view.prepare_editor_transfer(ticket, &source, &source, true, None, window, cx).is_err());
                view.prepare_editor_transfer(ticket, &source, &destination, true, None, window, cx).unwrap();
                view.commit_editor_transfer(ticket, &source, &destination, true, None, window, cx).unwrap();
                view.set_rehosting(false, cx);
                destination
            })
        });
        let ticket = detached.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                view.focus(window, cx);
                assert!(view.content.read(cx).focus_handle(cx).is_focused(window));
                assert_eq!(view.name.read(cx).value().as_str(), "Meeting");
                assert_eq!(view.name.read(cx).selected_range(), 1..4);
                assert!(view.name.read(cx).is_selection_reversed());
                assert_eq!(view.content.read(cx).value().as_str(), "first\nsecond");
                assert_eq!(view.content.read(cx).selected_range(), 6..12);
                if dock_editor == Role::Content {
                    view.content.update(cx, |field, cx| {
                        field.set_value(dock_content, window, cx);
                        field.set_selected_range_with_direction(6..12, false, cx);
                        field.focus_handle(cx).focus(window, cx);
                    });
                } else {
                    view.name.read(cx).focus_handle(cx).focus(window, cx);
                }
            });
            view.update(cx, |view, cx| {
                view.capture_editor_focus(window, cx);
                assert_eq!(view.last_editor, dock_editor);
                view.set_rehosting(true, cx);
                view.begin_editor_transfer(&popped, false, cx).unwrap()
            })
        });
        let docked = attached.update(|window, cx| {
            window.activate_window();
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(false);
                let destination = view.origin.mount.clone();
                assert!(!view.focus_dock_anchor(window, cx));
                view.prepare_editor_transfer(ticket, &popped, &destination, false, None, window, cx).unwrap();
                assert!(view.focus_dock_anchor(window, cx));
                assert!(view.dock_anchor_is_focused(window));
                assert!(!view.content.focus_handle(cx).is_focused(window));
                assert!(!view.name.focus_handle(cx).is_focused(window));
                view.commit_editor_transfer(ticket, &popped, &destination, false, None, window, cx).unwrap();
                assert!(!view.dock_anchor_is_focused(window));
                view.set_rehosting(false, cx);
                view.after_dock(window, cx);
                assert_eq!(view.content.focus_handle(cx).is_focused(window), dock_editor == Role::Content);
                assert_eq!(view.name.focus_handle(cx).is_focused(window), dock_editor == Role::Name);
                destination
            })
        });
        let ticket = attached.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                assert_eq!(view.name.focus_handle(cx).is_focused(window), dock_editor == Role::Name);
                assert_eq!(view.content.focus_handle(cx).is_focused(window), dock_editor == Role::Content);
                assert_eq!(view.content.read(cx).value().as_str(), dock_content);
                assert_eq!(view.name.read(cx).selected_range(), 1..4);
                assert_eq!(view.content.read(cx).selected_range(), 6..12);
                view.set_rehosting(true, cx);
                view.begin_editor_transfer(&docked, true, cx).unwrap()
            })
        });
        detached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(true);
                let candidate = view.origin.mount.clone();
                view.prepare_editor_transfer(ticket, &docked, &candidate, true, None, window, cx).unwrap();
            });
        });
        attached.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.replace(window.window_handle(), None, window, cx);
                view.set_popout(false);
                let restored = view.origin.mount.clone();
                view.restore_editor_transfer(ticket, &docked, &restored, window, cx).unwrap();
                view.set_rehosting(false, cx);
                assert_eq!(view.name.read(cx).value().as_str(), "Meeting");
                assert_eq!(view.name.read(cx).selected_range(), 1..4);
                assert_eq!(view.content.read(cx).value().as_str(), dock_content);
                assert_eq!(view.content.read(cx).selected_range(), 6..12);
            });
        });
    }
}
