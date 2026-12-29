//! Attached movable frame for the retained Timer and Alarm form.
use super::*;

const TITLE_HEIGHT: f32 = 43.0;

fn title_drag_geometry(
    mut fitted: floating_workspace::FittedFloatingRect,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed {
        fitted.requested.width = fitted.fitted.width;
        fitted.requested.height = fitted.fitted.height;
    }
    fitted
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.timer_view.as_ref()?.clone();
    if !view.read(cx).open {
        return None;
    }
    let key = FLOATING_KEY;
    let mount = view.read(cx).floating_mount_identity();
    if !view
        .read(cx)
        .frame_should_render(window.window_handle().window_id())
        || !root.floating_workspace_mount_is_current(key, mount, cx)
    {
        return None;
    }
    let preferred = root.floating_workspace.preferred_size(key, FLOATING_DEFAULT_SIZE);
    let collapsed = view.read(cx).collapsed();
    let fitted = root.floating_workspace.fit_client_window(
        key, preferred, collapsed.then_some(TITLE_HEIGHT),
    )?;
    let title_capture = root.floating_workspace.reserve_capture(
        key,
        mount,
        floating_workspace::PointerKind::Move,
    )?;
    let resize_capture = root.floating_workspace.reserve_capture(
        key,
        mount,
        floating_workspace::PointerKind::Resize,
    )?;
    let title = view.read(cx).form_title();
    let local_origin = root.root_scroll.bounds().origin;
    let pane_focus = view.read(cx).frame_focus.clone();
    let title_focus = view.read(cx).title_focus.clone();
    let resize_focus = view.read(cx).resize_focus.clone();
    let body_scroll = view.read(cx).body_scroll_handle();
    let busy = view.read(cx).busy.load(Ordering::Acquire);
    let focused = view.read(cx).owns_floating_focus(window, cx);
    Some(
        FloatingFrame {
            root: cx.weak_entity(),
            mount,
            fitted,
            local_origin,
            title_capture,
            resize_capture,
            title,
            pane_focus,
            title_focus,
            resize_focus,
            body_scroll,
            collapsed,
            busy,
            focused,
            content: view,
            palette,
            metrics,
        }
        .into_any_element(),
    )
}

// Build the frame after the launcher render has released its stack frame.
#[derive(IntoElement)]
struct FloatingFrame {
    root: WeakEntity<RootWindow>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    local_origin: Point<Pixels>,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    title: &'static str,
    pane_focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    collapsed: bool,
    busy: bool,
    focused: bool,
    content: Entity<TimerView>,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for FloatingFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
                    .then(|| frame(self, cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn frame(frame: FloatingFrame, cx: &mut Context<RootWindow>) -> AnyElement {
    let FloatingFrame {
        mount,
        fitted,
        local_origin,
        title_capture,
        resize_capture,
        title,
        pane_focus,
        title_focus,
        resize_focus,
        body_scroll,
        collapsed,
        busy,
        focused,
        content,
        palette,
        metrics,
        ..
    } = frame;
    let key = FLOATING_KEY;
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
    let title_bar = div()
        .id(("timer-floating-titlebar", mount.generation))
        .role(Role::Group)
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(if focused { palette.control_active_fill } else { palette.panel_surface }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .track_focus(&title_focus)
        .child(
            Button::new(("timer-floating-collapse", mount.generation)).small().ghost()
                .w(px(28.0)).h(px(28.0)).px_0()
                .label(if collapsed { "▸" } else { "▾" })
                .accessibility_label(if collapsed { "Expand Timer form" } else { "Collapse Timer form" })
                .disabled(busy)
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.toggle_timer_floating_collapse(key, mount, cx);
                })),
        )
        .child(
            div()
                .id(("timer-floating-drag", mount.generation))
                .role(Role::Group)
                .aria_label(SharedString::from(format!("{title} title bar drag region")))
                .flex()
                .flex_1()
                .h_full()
                .items_center().justify_center()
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
        .child(
            Button::new(("timer-floating-close", mount.generation)).small().ghost()
                .w(px(28.0)).h(px(28.0)).px_0()
                .accessibility_label("Close")
                .child(Label::new("×").id("timer-title-close-glyph").text_size(px(20.0)))
                .disabled(busy)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_timer_floating_form(key, mount, window, cx);
                })),
        );
    let resize_handle = (!collapsed && !busy).then(|| {
        div()
            .id(("timer-floating-resize", mount.generation))
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Resize {title} window")))
            .key_context("TimerWindow")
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
        .id(("timer-floating-content", mount.generation))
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
                .id(("timer-floating-scroll", mount.generation))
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
    floating_workspace::floating_frame(
        SharedString::from("timer-floating-frame"),
        SharedString::from(format!("{title} floating window")),
        fitted.relative_to(local_origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(palette.control_border),
        metrics.corner_radius,
        title_bar,
        body,
    )
    .capture_action(cx.listener(move |root, _: &gpui_kit::base::input::Escape, window, cx| {
        if !root.timer_floating_form_owns_focus(key, mount, window, cx)
            || window.has_active_dialog(cx)
            || !quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            return;
        }
        if !root.pane_escape_latched {
            root.pane_escape_latched = true;
            root.close_timer_floating_form(key, mount, window, cx);
        }
        cx.stop_propagation();
    }))
    .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key == "w"
            && !window.default_prevented()
            && !window.has_active_prompt()
            && window.is_window_active()
            && root.timer_floating_form_owns_focus(key, mount, window, cx)
            && quick_help_escape_capture_should_close(&window.context_stack(), true)
            && !window.has_active_dialog(cx)
            && root.timer_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                timer_close_chord(&event.keystroke.key, event.keystroke.modifiers,
                    view.jump.chooser.is_some(), view.jump.core.controller.is_active())
            })
        {
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held {
                root.close_timer_floating_form(key, mount, window, cx);
            }
            return;
        }
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !root.timer_floating_form_owns_focus(key, mount, window, cx)
            || window.has_active_dialog(cx)
            || !quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !root.pane_escape_latched && !event.is_held {
            root.pane_escape_latched = true;
            root.close_timer_floating_form(key, mount, window, cx);
        }
    }))
    .track_focus(&pane_focus)
    .key_context("TimerWindow")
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
    pub(super) fn timer_floating_form_owns_focus(
        &self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &Window,
        cx: &App,
    ) -> bool {
        key == FLOATING_KEY
            && self.floating_workspace_mount_is_current(key, mount, cx)
            && self
                .timer_view
                .as_ref()
                .is_some_and(|view| view.read(cx).owns_floating_focus(window, cx))
    }

    pub(super) fn close_timer_floating_form(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key != FLOATING_KEY
            || !self.floating_workspace_mount_is_current(key, mount, cx)
            || !self.floating_workspace_host_is_current()
            || self.action_sheet.is_some()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let retired_focus = self
            .timer_view
            .as_ref()
            .and_then(|view| view.update(cx, |view, cx| view.close_for_workspace(mount, window, cx)));
        let Some(owns_focus) = retired_focus else {
            return false;
        };
        self.floating_workspace.unmount(key);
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

    pub(super) fn toggle_timer_floating_collapse(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) {
        if key != FLOATING_KEY || !self.floating_workspace_mount_is_current(key, mount, cx) {
            return;
        }
        if let Some(view) = &self.timer_view {
            view.update(cx, |view, _| view.toggle_collapsed(mount));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{FLOATING_DEFAULT_SIZE, FLOATING_MIN_SIZE, TITLE_HEIGHT, title_drag_geometry};
    use crate::gpui_frontend::{
        AppliedWindowSize,
        floating_workspace::{FloatingWindowKey, FloatingWorkspace, MountIdentity, PointerKind},
    };

    #[test]
    fn timer_frame_uses_stock_outer_size_and_a_bounded_resize_floor() {
        assert_eq!(FLOATING_DEFAULT_SIZE.width, 480.0);
        assert_eq!(FLOATING_DEFAULT_SIZE.height, 320.0);
        assert_eq!(FLOATING_MIN_SIZE.width, 300.0);
        assert_eq!(FLOATING_MIN_SIZE.height, 220.0);
    }

    #[test]
    fn collapsed_timer_title_drag_keeps_title_height_for_bottom_clamping() {
        let key = FloatingWindowKey::Timer;
        let mount = MountIdentity { generation: 1, session_epoch: 2 };
        let viewport = AppliedWindowSize { width: 900.0, height: 700.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount(key, mount);
        let expanded = workspace.fit_client_window(key, FLOATING_DEFAULT_SIZE, None).unwrap();
        assert_eq!((expanded.fitted.x, expanded.fitted.y), (16.0, 16.0));
        let collapsed = workspace.fit_client_window(key, FLOATING_DEFAULT_SIZE, Some(TITLE_HEIGHT)).unwrap();
        assert_eq!(collapsed.fitted.height, 43.0);
        let first = workspace.reserve_capture(key, mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(first, 10.0, 10.0, title_drag_geometry(collapsed, true)));
        assert!(workspace.update_move(first, 10.0, 695.0, viewport));
        assert!(workspace.finish_capture(first));

        let collapsed = workspace.fit_client_window(key, FLOATING_DEFAULT_SIZE, Some(TITLE_HEIGHT)).unwrap();
        assert_eq!(collapsed.fitted.y, viewport.height - TITLE_HEIGHT);
        let second = workspace.reserve_capture(key, mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(
            second,
            collapsed.fitted.x,
            collapsed.fitted.y,
            title_drag_geometry(collapsed, true),
        ));
        assert!(workspace.update_move(second, collapsed.fitted.x, collapsed.fitted.y - 8.0, viewport));
        assert_eq!(
            workspace.fitted_rect(key, FLOATING_DEFAULT_SIZE, viewport).unwrap().requested.y,
            viewport.height - TITLE_HEIGHT - 8.0,
        );
        assert!(workspace.finish_capture(second));

        // Title-only drag capture does not replace the remembered full size.
        assert_eq!(
            workspace.preferred_size(key, FLOATING_DEFAULT_SIZE).height,
            FLOATING_DEFAULT_SIZE.height,
        );
    }
}
