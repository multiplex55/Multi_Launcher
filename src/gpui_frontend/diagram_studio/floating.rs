use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::DiagramStudio;
pub(in crate::gpui_frontend) const VIEWER_KEY: FloatingWindowKey = FloatingWindowKey::DiagramViewer;
pub(in crate::gpui_frontend) const VIEWER_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 920.0,
    height: 700.0,
};

fn size_key(window: FloatingWindowKey) -> &'static str {
    if window == VIEWER_KEY {
        "diagram-viewer"
    } else {
        "diagram-studio"
    }
}
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1180.0,
    height: 760.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 360.0,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.0,
    height: 1600.0,
};

fn identity(receipt: &utility_mount::MountReceipt) -> MountIdentity {
    MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

impl DiagramStudio {
    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.mounted(self.host.window_id(), false) && identity(&self.mount) == mount
    }

    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn focus_floating(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns_focus(window, cx) {
            self.focus_host(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn focus_floating_pointer(
        &mut self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus_floating(window, cx),
            PointerKind::Resize => self.resize_focus.focus(window, cx),
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_diagram_studio_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let mount = self.root_window.and_then(|host| {
            let view = self.diagram_studio.as_ref()?.read(cx);
            view.mounted(host.window_id(), false)
                .then(|| identity(&view.mount))
        });
        let Some(mount) = mount else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        self.mount_diagram_frame(KEY, mount);
        Some(mount)
    }

    pub(super) fn mount_diagram_frame(&mut self, window: FloatingWindowKey, mount: MountIdentity) {
        if !self.floating_workspace.is_mounted(window, mount) {
            self.floating_workspace
                .mount_preserving_focus(window, mount);
            if let Ok(key) = multi_launcher::settings::UtilityToolKey::parse(size_key(window)) {
                let preference = self
                    .utility_size_store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .preference(key);
                if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preference
                {
                    self.floating_workspace.seed_preferred_size(window, size);
                }
            }
        }
    }

    pub(in crate::gpui_frontend) fn raise_diagram_studio_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_diagram_studio_workspace_mount(cx) {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn save_diagram_attached_size(
        &mut self,
        window: FloatingWindowKey,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = multi_launcher::settings::UtilityToolKey::parse(size_key(window)) else {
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
                if let Some(view) = &self.diagram_studio {
                    view.update(cx, |view, cx| {
                        view.geometry_error = Some(format!(
                            "Could not save {} attached size: {error}",
                            size_key(window)
                        ));
                        cx.notify();
                    });
                }
            }
        }
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    key: FloatingWindowKey,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = if key == VIEWER_KEY {
        let Some(mount) = root.rendered_diagram_viewer_mount(cx)
        else {
            root.floating_workspace.unmount(VIEWER_KEY);
            return None;
        };
        root.mount_diagram_frame(key, mount);
        mount
    } else {
        root.sync_diagram_studio_workspace_mount(cx)?
    };
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            key,
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    key: FloatingWindowKey,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(self.key, self.mount, cx) {
                    build_frame(root, self.key, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    key: FloatingWindowKey,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.diagram_studio.clone()?;
    let (label, size, resize_focus, content, receipt) = if key == VIEWER_KEY {
        let child = root.diagram_viewer(cx)?;
        let viewer = child.read(cx);
        (
            "Diagram Viewer",
            VIEWER_SIZE,
            viewer.resize_focus.clone(),
            child.clone().into_any_element(),
            Some(viewer.receipt()),
        )
    } else {
        (
            "Diagram Studio",
            DEFAULT_SIZE,
            view.read(cx).resize_focus.clone(),
            view.clone().into_any_element(),
            None,
        )
    };
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(key, size, available)?;
    if key == KEY {
        view.update(cx, |studio, _| studio.attached_width = fitted.fitted.width);
    }
    let workspace = &mut root.floating_workspace;
    let movement = workspace.reserve_capture(key, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(key, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("diagram-studio-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new(label).text_size(px(metrics.heading_text_size)));
    let close = view.downgrade();
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("diagram-studio-title-close")
                .label("×")
                .accessibility_label(format!("Close {label}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !root.floating_workspace_host_is_current()
                        || !root.floating_workspace_mount_is_current(key, mount, cx)
                        || window.has_active_prompt()
                        || window.has_active_dialog(cx)
                        || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                    {
                        return;
                    }
                    root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
                    if let Some(receipt) = &receipt {
                        root.close_diagram_viewer(receipt, window, cx);
                        return;
                    }
                    let close = close.clone();
                    window.defer(cx, move |window, app| {
                        let _ = close.update(app, |view, cx| {
                            if view.floating_mount_is_current(mount)
                                && view.input_owner_current(window, cx)
                            {
                                view.close(window, cx);
                            }
                        });
                    });
                })),
        );
    let grip = div()
        .id("diagram-studio-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {label}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context(if key == VIEWER_KEY { "DiagramViewerPane" } else { "DiagramStudioPane" })
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default() {
                window.prevent_default();
                cx.stop_propagation();
                if root.floating_workspace.focused_window() == Some(key)
                    && root.floating_workspace_mount_is_current(key, mount, cx)
                    && root.floating_workspace_host_is_current()
                    && !window.has_active_prompt() && !window.has_active_dialog(cx)
                {
                    if key == VIEWER_KEY {
                        if let Some(viewer) = root.diagram_viewer(cx) {
                            viewer.update(cx, |viewer, cx| viewer.focus(window, cx));
                        }
                    } else if let Some(studio) = &root.diagram_studio {
                        studio.update(cx, |studio, cx| studio.focus_host(window, cx));
                    }
                }
                return;
            }
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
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
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(content)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            size_key(key).into(),
            label,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}
