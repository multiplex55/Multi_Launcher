//! Attached floating presentation shared by the temporary-file forms.
use super::*;

#[derive(IntoElement)]
pub(super) struct AttachedForm {
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) key: floating_workspace::FloatingWindowKey,
    pub(super) metrics: multi_launcher::gui::theme::ThemeMetrics,
    pub(super) palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedForm {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.update(app, |root, cx| match self.key {
            floating_workspace::FloatingWindowKey::TempfileCreate =>
                tempfile_view::render_current_floating_frame(root, window, cx, self.metrics, self.palette),
            floating_workspace::FloatingWindowKey::TempfileAlias =>
                tempfile_alias::render_current_floating_frame(root, window, cx, self.metrics, self.palette),
            _ => None,
        }).ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

pub(super) const CREATE_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.0,
    height: 150.0,
};
pub(super) const ALIAS_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 240.0,
};
pub(super) const ALIAS_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.0,
    height: 150.0,
};
const TITLE_HEIGHT: f32 = 36.0;

pub(super) fn fit_collapsed_rect(
    mut fitted: floating_workspace::FittedFloatingRect,
    available: AppliedWindowSize,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed {
        fitted.fitted = floating_workspace::fit_rect(
            floating_workspace::FloatingRect {
                x: fitted.requested.x,
                y: fitted.requested.y,
                width: fitted.requested.width,
                height: TITLE_HEIGHT,
            },
            available,
        );
    }
    fitted
}

pub(super) fn title_drag_geometry(
    mut fitted: floating_workspace::FittedFloatingRect,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed {
        fitted.requested.width = fitted.fitted.width;
        fitted.requested.height = fitted.fitted.height;
    }
    fitted
}

pub(super) fn frame<T: Render + 'static>(
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    title: &'static str,
    pane_focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    collapsed: bool,
    pending: bool,
    focused: bool,
    content: Entity<T>,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let title_geometry = title_drag_geometry(fitted, collapsed);
    let title_payload = FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: title_geometry,
    };
    let title_mouse = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse = resize_payload.clone();
    let resize_drag = resize_payload;
    let close_id = match key {
        floating_workspace::FloatingWindowKey::TempfileCreate => "create-tempfile-close",
        floating_workspace::FloatingWindowKey::TempfileAlias => "tempfile-alias-close",
        _ => "tempfile-invalid-close",
    };
    let collapse_id = match key {
        floating_workspace::FloatingWindowKey::TempfileCreate => "create-tempfile-collapse",
        floating_workspace::FloatingWindowKey::TempfileAlias => "tempfile-alias-collapse",
        _ => "tempfile-invalid-collapse",
    };
    let collapse_label = if collapsed { "▢" } else { "—" };
    let close_button = Button::new((close_id, mount.generation))
        .label("Close")
        .disabled(pending)
        .on_click(cx.listener(move |root, _, window, cx| {
            root.close_tempfile_floating_form(key, mount, false, window, cx);
        }));
    let collapse_button = Button::new((collapse_id, mount.generation))
        .label(collapse_label)
        .disabled(pending)
        .on_click(cx.listener(move |root, _, _, cx| {
            root.toggle_tempfile_floating_collapse(key, mount, cx);
        }));
    let title_bar = div()
        .id(("tempfile-floating-titlebar", mount.generation))
        .role(Role::Group)
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.primary_text))
        .track_focus(&title_focus)
        .child(
            div()
                .id(("tempfile-floating-drag", mount.generation))
                .role(Role::Group)
                .aria_label(SharedString::from(format!("{title} title bar drag region")))
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new(title).text_size(px(metrics.heading_text_size))),
        )
        .child(collapse_button)
        .child(close_button);
    let resize_handle = (!collapsed && !pending).then(|| {
        div()
            .id(("tempfile-floating-resize", mount.generation))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Resize {title} window")))
            .key_context("TempfileWindow")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &resize_mouse,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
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
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)))
    });
    let body = div()
        .id(("tempfile-floating-content", mount.generation))
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden();
    let body = if collapsed {
        body
    } else {
        body.child(
            div()
                .id(("tempfile-floating-scroll", mount.generation))
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_y_scroll()
                .track_scroll(&body_scroll)
                .child(content),
        )
    };
    let body = if let Some(resize_handle) = resize_handle {
        body.child(resize_handle)
    } else {
        body
    };
    let frame_id = match key {
        floating_workspace::FloatingWindowKey::TempfileCreate => "create-tempfile-floating-frame",
        floating_workspace::FloatingWindowKey::TempfileAlias => "tempfile-alias-floating-frame",
        _ => "tempfile-invalid-floating-frame",
    };
    floating_workspace::floating_frame(
        SharedString::from(frame_id),
        SharedString::from(format!("{title} floating window")),
        fitted,
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        body,
    )
    .capture_action(cx.listener(move |root, _: &gpui_kit::base::input::Escape, window, cx| {
        if root.close_tempfile_floating_form(key, mount, true, window, cx) {
            cx.stop_propagation();
        }
    }))
    .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !root.tempfile_floating_form_owns_focus(key, mount, window, cx)
            || !quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !event.is_held {
            root.close_tempfile_floating_form(key, mount, true, window, cx);
        }
    }))
    .track_focus(&pane_focus)
    .key_context("TempfileWindow")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(key, &payload, event.event.position, cx);
        },
    ))
    .into_any_element()
}

impl RootWindow {
    pub(super) fn tempfile_floating_form_owns_focus(
        &self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &Window,
        cx: &App,
    ) -> bool {
        if !self.floating_workspace_mount_is_current(key, mount, cx) {
            return false;
        }
        match key {
            floating_workspace::FloatingWindowKey::TempfileCreate => self
                .tempfile_view
                .as_ref()
                .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
            floating_workspace::FloatingWindowKey::TempfileAlias => self
                .tempfile_alias
                .as_ref()
                .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx)),
            _ => false,
        }
    }

    pub(super) fn close_tempfile_floating_form(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        escape: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.floating_workspace_mount_is_current(key, mount, cx)
            || !self.floating_workspace_host_is_current()
            || (escape
                && (!self.tempfile_floating_form_owns_focus(key, mount, window, cx)
                    || !quick_help_escape_capture_should_close(
                        &window.context_stack(),
                        true,
                    )))
        {
            return false;
        }
        let retired_focus = match key {
            floating_workspace::FloatingWindowKey::TempfileCreate => self
                .tempfile_view
                .as_ref()
                .and_then(|view| view.update(cx, |view, cx| view.close_for_workspace(mount, window, cx))),
            floating_workspace::FloatingWindowKey::TempfileAlias => self
                .tempfile_alias
                .as_ref()
                .and_then(|view| view.update(cx, |view, cx| view.close_for_workspace(mount, window, cx))),
            _ => None,
        };
        let Some(owns_focus) = retired_focus else {
            return false;
        };
        self.floating_workspace.unmount(key);
        if escape {
            self.pane_escape_latched = true;
        }
        if owns_focus
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native_window.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
            })
        {
            self.query.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn toggle_tempfile_floating_collapse(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(key, mount, cx) {
            return;
        }
        match key {
            floating_workspace::FloatingWindowKey::TempfileCreate => {
                if let Some(view) = &self.tempfile_view {
                    view.update(cx, |view, _| view.toggle_collapsed(mount));
                }
            }
            floating_workspace::FloatingWindowKey::TempfileAlias => {
                if let Some(view) = &self.tempfile_alias {
                    view.update(cx, |view, _| view.toggle_collapsed(mount));
                }
            }
            _ => return,
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_collapsed_rect, title_drag_geometry};
    use crate::gpui_frontend::{
        AppliedWindowSize,
        floating_workspace::{FittedFloatingRect, FloatingRect, FloatingWindowKey, FloatingWorkspace, MountIdentity, PointerKind},
    };

    #[test]
    fn collapsed_frame_clamps_title_without_changing_expanded_geometry() {
        let expanded = FittedFloatingRect {
            requested: FloatingRect { x: 30.0, y: 650.0, width: 360.0, height: 240.0 },
            fitted: FloatingRect { x: 30.0, y: 460.0, width: 360.0, height: 240.0 },
        };
        let collapsed = fit_collapsed_rect(expanded, AppliedWindowSize { width: 800.0, height: 700.0 }, true);
        assert_eq!(collapsed.requested, expanded.requested);
        assert_eq!(collapsed.fitted.height, 36.0);
        assert!(collapsed.fitted.y + collapsed.fitted.height <= 700.0);
        assert_eq!(fit_collapsed_rect(expanded, AppliedWindowSize { width: 800.0, height: 700.0 }, false), expanded);
    }

    #[test]
    fn collapsed_title_drag_keeps_its_title_only_clamp_near_viewport_bottom() {
        let key = FloatingWindowKey::TempfileCreate;
        let mount = MountIdentity { generation: 1, session_epoch: 2 };
        let viewport = AppliedWindowSize { width: 800.0, height: 700.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(key, mount);
        let initial = fit_collapsed_rect(
            workspace.fitted_rect(key, super::CREATE_MIN_SIZE, viewport).unwrap(),
            viewport,
            true,
        );
        let capture = workspace.reserve_capture(key, mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(capture, initial.fitted.x, initial.fitted.y, title_drag_geometry(initial, true)));
        assert!(workspace.update_move(capture, initial.fitted.x, 640.0, viewport));
        assert!(workspace.finish_capture(capture));

        let expanded = workspace.fitted_rect(key, super::CREATE_MIN_SIZE, viewport).unwrap();
        let collapsed = fit_collapsed_rect(expanded, viewport, true);
        let next_capture = workspace.reserve_capture(key, mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(next_capture, collapsed.fitted.x, collapsed.fitted.y, title_drag_geometry(collapsed, true)));
        assert!(workspace.update_move(next_capture, collapsed.fitted.x, collapsed.fitted.y + 8.0, viewport));
        let moved = workspace.fitted_rect(key, super::CREATE_MIN_SIZE, viewport).unwrap();
        assert_eq!(moved.requested.y, collapsed.fitted.y + 8.0);
        assert!(workspace.finish_capture(next_capture));
    }
}
