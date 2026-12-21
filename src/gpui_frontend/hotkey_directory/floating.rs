use super::*;
use floating_workspace::{FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload, PointerKind};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::HotkeyDirectory;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 760., height: 600. };
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 480., height: 320. };
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize { width: 2400., height: 1600. };

impl DirectoryView {
    fn floating_mount(&self) -> Option<MountIdentity> {
        (self.open && !self.popout && self.mount.is_current()).then(|| MountIdentity {
            generation: self.mount.generation(), session_epoch: self.mount.owner_identity(),
        })
    }

    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.floating_mount() == Some(mount)
    }

    pub(in crate::gpui_frontend) fn focus_floating(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.focus_handle(cx).is_focused(window) { self.focus(window, cx); }
    }

    pub(in crate::gpui_frontend) fn focus_floating_pointer(&self, kind: PointerKind, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            PointerKind::Move => self.title_focus.focus(window, cx),
            PointerKind::Resize => self.resize_focus.focus(window, cx),
        }
    }

    pub(in crate::gpui_frontend) fn focus_dock_frame(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mounted(window.window_handle().window_id(), false) { return false; }
        self.title_focus.focus(window, cx);
        self.title_focus.is_focused(window)
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_hotkey_directory_workspace_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let current = self.root_window.and_then(|host| {
            let view = self.hotkey_directory.as_ref()?.read(cx);
            (view.host.window_id() == host.window_id()).then(|| view.floating_mount()).flatten()
        });
        let Some(mount) = current else { self.floating_workspace.unmount(KEY); return None; };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            if let Ok(key) = UtilityToolKey::parse("hotkey-directory") {
                let preference = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).preference(key);
                if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preference {
                    self.floating_workspace.seed_preferred_size(KEY, size);
                }
            }
        }
        Some(mount)
    }

    pub(in crate::gpui_frontend) fn save_hotkey_directory_attached_size(&mut self, size: PreferredWindowSize, cx: &mut Context<Self>) {
        let Ok(key) = UtilityToolKey::parse("hotkey-directory") else { return; };
        let result = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set_preferred_size(key, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => if let Some(view) = self.hotkey_directory.clone() {
                view.update(cx, |view, cx| { view.geometry_error = Some(error.to_string()); cx.notify(); });
            },
        }
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow, cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics, palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_hotkey_directory_workspace_mount(cx)?;
    let view = root.hotkey_directory.clone()?;
    let available = root.root_body_viewport.unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let fitted = root.floating_workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = root.floating_workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = root.floating_workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    Some(AttachedFrame { root: cx.weak_entity(), view, mount, fitted, movement, resize, metrics, palette }.into_any_element())
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<DirectoryView>,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    resize: PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone().update(app, |root, cx| {
            root.floating_workspace_mount_is_current(KEY, self.mount, cx).then(|| self.frame(cx))
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let close_view = self.view.downgrade();
        let title = div().id("directory-title-drag").flex().flex_1().h_full().items_center().justify_center()
            .child(Label::new("Hotkey Directory").text_size(px(self.metrics.heading_text_size)));
        let title = floating_workspace::pointer_region(title, self.movement, self.fitted, cx);
        let title = div().id("directory-title").role(Role::Group).aria_label("Hotkey Directory title")
            .track_focus(&self.view.read(cx).title_focus).flex().h(px(36.)).items_center().px_2()
            .child(title).child(Button::new("directory-close").label("×").accessibility_label("Close Hotkey Directory")
                .on_click(cx.listener(move |_, _, window, cx| {
                    let view = close_view.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = view.update(cx, |view, cx| {
                            if view.floating_mount_is_current(mount) { view.close(window, cx); }
                        });
                    });
                })));
        let resize = div().id("directory-resize").absolute().bottom_0().right_0().size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight).role(Role::Button).aria_label("Resize Hotkey Directory")
            .track_focus(&self.view.read(cx).resize_focus).tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(KEY, mount, event.keystroke.key.as_str(), window, cx)
                { cx.stop_propagation(); }
            })).child(Label::new("↘"));
        let resize = floating_workspace::pointer_region(resize, self.resize, self.fitted, cx);
        let body = div().relative().flex().flex_1().min_h(px(0.)).min_w(px(0.)).child(self.view).child(resize);
        floating_workspace::floating_frame(
            "directory-floating-frame".into(), "Hotkey Directory", self.fitted,
            appearance::to_hsla(self.palette.panel_surface), appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius, title, body,
        ).key_context("HotkeyDirectoryPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
        }))
        .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(KEY, &payload, event.event.position, cx);
        })).into_any_element()
    }
}
