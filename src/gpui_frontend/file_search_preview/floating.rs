use super::*;
use floating_workspace::{
    FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload, PointerKind,
};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::FilePreview;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 860.0,
    height: 620.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.0,
    height: 240.0,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.0,
    height: 1600.0,
};

impl FileSearchPreview {
    pub(in crate::gpui_frontend) fn attached_identity(
        &self,
        host: WindowId,
    ) -> Option<MountIdentity> {
        (preview_attached_projection(self.popup, self.host(), host)
            && self.host_mount.is_current()
            && self.mount.is_current()
            && self.parent_mount.is_current())
        .then(|| MountIdentity {
            generation: self.host_mount.generation(),
            session_epoch: self.host_mount.owner_identity(),
        })
    }

    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool {
        !self.collapsed && self.resize_focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn focus_floating(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns_focus(window, cx) {
            if self.collapsed {
                self.title_focus.focus(window, cx);
            } else {
                self.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn focus_floating_pointer(
        &self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus_floating(window, cx),
            PointerKind::Resize if !self.collapsed => self.resize_focus.focus(window, cx),
            PointerKind::Resize => {}
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn attached_file_preview(
        &self,
        cx: &App,
    ) -> Option<(Entity<FileSearchPreview>, MountIdentity)> {
        let host = self.root_window?.window_id();
        let preview = self.file_search.as_ref()?.read(cx).preview_entity(cx)?;
        let mount = preview.read(cx).attached_identity(host)?;
        Some((preview, mount))
    }

    pub(in crate::gpui_frontend) fn sync_file_preview_workspace(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<FileSearchPreview>, MountIdentity)> {
        let Some((view, mount)) = self.attached_file_preview(cx) else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            if let Ok(key) = UtilityToolKey::parse("file-preview") {
                let preference = self
                    .utility_size_store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .preference(key);
                if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preference
                {
                    self.floating_workspace.seed_preferred_size(KEY, size);
                }
            }
        }
        Some((view, mount))
    }

    pub(in crate::gpui_frontend) fn save_file_preview_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("file-preview") else {
            return;
        };
        let result = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(key, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => {
                if let Some(parent) = self.file_search.clone() {
                    parent.update(cx, |parent, cx| {
                        parent.set_preview_geometry_error(Some(error.to_string()), cx);
                    });
                }
            }
        }
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let (view, mount) = root.sync_file_preview_workspace(cx)?;
    let collapsed = view.read(cx).collapsed;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let mut fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    if collapsed {
        fitted.fitted = floating_workspace::fit_rect(
            floating_workspace::FloatingRect {
                width: 176.0,
                height: 36.0,
                ..fitted.requested
            },
            available,
        );
    }
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = (!collapsed)
        .then(|| workspace.reserve_capture(KEY, mount, PointerKind::Resize))
        .flatten();
    Some(
        PreviewFrame {
            root: cx.weak_entity(),
            view,
            mount,
            fitted,
            movement,
            resize,
            collapsed,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct PreviewFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<FileSearchPreview>,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    resize: Option<PointerCapturePayload>,
    collapsed: bool,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for PreviewFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(KEY, self.mount, cx)
                    .then(|| self.frame(cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl PreviewFrame {
    #[inline(never)]
    fn title(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let (focus, parent, action) = {
            let view = self.view.read(cx);
            (
                view.title_focus.clone(),
                view.parent.clone(),
                view.action_receipt(),
            )
        };
        let weak = self.view.downgrade();
        let id = self.view.entity_id();
        let mount = self.mount;
        let collapse = Button::new("file-preview-collapse")
            .label(if self.collapsed { "▸" } else { "▾" })
            .accessibility_label(if self.collapsed {
                "Expand File Preview"
            } else {
                "Collapse File Preview"
            })
            .tab_stop(true)
            .on_click(cx.listener(move |root, _, window, cx| {
                if root.floating_workspace_mount_is_current(KEY, mount, cx) {
                    let _ = weak.update(cx, |view, cx| {
                        if !view.scope_current() {
                            return;
                        }
                        view.collapsed = !view.collapsed;
                        if view.collapsed {
                            view.title_focus.focus(window, cx);
                        } else {
                            view.focus(window, cx);
                        }
                        cx.notify();
                    });
                }
            }));
        let close = Button::new("file-preview-title-close")
            .label("×")
            .accessibility_label("Close File Preview")
            .tab_stop(true)
            .on_click(cx.listener(move |root, _, window, cx| {
                if !root.floating_workspace_mount_is_current(KEY, mount, cx) {
                    return;
                }
                let parent = parent.clone();
                let action = action.clone();
                window.defer(cx, move |window, app| {
                    let _ = parent.update(app, |view, cx| {
                        view.close_preview_if_action(id, &action, false, window, cx)
                    });
                });
            }));
        let title = div()
            .id("file-preview-title-drag")
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(Label::new("File preview").text_size(px(self.metrics.heading_text_size)));
        let drag = if self.collapsed {
            self.fitted.drag_visible_size()
        } else {
            self.fitted
        };
        let title = floating_workspace::pointer_region(title, self.movement, drag, cx);
        div()
            .id("file-preview-title")
            .role(Role::Group)
            .aria_label("File Preview title")
            .track_focus(&focus)
            .flex()
            .flex_shrink_0()
            .h(px(36.0))
            .items_center()
            .px_2()
            .child(collapse)
            .child(title)
            .child(close)
            .into_any_element()
    }

    #[inline(never)]
    fn body(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let Some(resize) = self.resize else {
            return Empty.into_any_element();
        };
        let mount = self.mount;
        let (focus, scroll) = {
            let view = self.view.read(cx);
            (view.resize_focus.clone(), view.outer_scroll.clone())
        };
        let grip = div()
            .id("file-preview-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize File Preview")
            .track_focus(&focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        KEY,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘"));
        let grip = floating_workspace::pointer_region(grip, resize, self.fitted, cx);
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .child(
                div()
                    .id("file-preview-attached-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(self.view.clone()),
            )
            .child(grip)
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let id = self.view.entity_id();
        let (parent, action) = {
            let view = self.view.read(cx);
            (view.parent.clone(), view.action_receipt())
        };
        floating_workspace::floating_frame(
            "file-preview-floating-frame".into(),
            "File Preview",
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            self.title(cx),
            self.body(cx),
        )
        .key_context("FileSearchPreviewPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key != "escape"
                || event.keystroke.modifiers != Modifiers::default()
                || window.has_active_dialog(cx)
                || !root.floating_workspace_mount_is_current(KEY, mount, cx)
            {
                return;
            }
            let frame_focus = root.attached_file_preview(cx).is_some_and(|(view, _)| {
                let view = view.read(cx);
                view.title_focus.contains_focused(window, cx)
                    || view.resize_focus.is_focused(window)
            });
            if !frame_focus {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held {
                let parent = parent.clone();
                let action = action.clone();
                window.defer(cx, move |window, app| {
                    let _ = parent.update(app, |view, cx| {
                        view.close_preview_if_action(id, &action, true, window, cx)
                    });
                });
            }
        }))
        .into_any_element()
    }
}
