use super::*;

impl RootWindow {
    pub(super) fn attached_mkmacro_annotation(
        &self,
        cx: &App,
    ) -> Option<(Entity<Pane>, MountIdentity)> {
        let host = self.root_window?;
        let manager = self.mkmacro.as_ref()?;
        let owner = manager.read(cx);
        if !owner.open || !owner.mount.is_current() {
            return None;
        }
        let pane = owner.recording_controls.annotation.as_ref()?.pane.clone();
        let view = pane.read(cx);
        if view.native
            || view.transitioning
            || !view.window_mount.is_current()
            || view.host.window_id() != host.window_id()
            || !view
                .manager
                .upgrade()
                .is_some_and(|owner| owner.entity_id() == manager.entity_id())
        {
            return None;
        }
        let mount = MountIdentity {
            generation: view.window_mount.generation(),
            session_epoch: view.window_mount.owner_identity(),
        };
        Some((pane, mount))
    }

    pub(in crate::gpui_frontend) fn mkmacro_annotation_mount_current(
        &self,
        mount: MountIdentity,
        cx: &App,
    ) -> bool {
        self.attached_mkmacro_annotation(cx)
            .is_some_and(|(_, current)| current == mount)
    }

    pub(in crate::gpui_frontend) fn focus_mkmacro_annotation(
        &self,
        pointer: Option<PointerKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((pane, _)) = self.attached_mkmacro_annotation(cx) {
            pane.update(cx, |view, cx| {
                if view.host.window_id() != window.window_handle().window_id() {
                    return;
                }
                match pointer {
                    Some(PointerKind::Resize) if !view.collapsed => {
                        view.resize_focus.focus(window, cx)
                    }
                    _ if view.collapsed || pointer.is_some() => view.title_focus.focus(window, cx),
                    _ if !view.focus.contains_focused(window, cx)
                        && !view.title_focus.contains_focused(window, cx)
                        && !view.resize_focus.is_focused(window) =>
                    {
                        view.input.focus_handle(cx).focus(window, cx)
                    }
                    _ => {}
                }
            });
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_annotation_resize_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.attached_mkmacro_annotation(cx)
            .is_some_and(|(pane, _)| {
                let view = pane.read(cx);
                !view.collapsed && view.resize_focus.is_focused(window)
            })
    }

    pub(in crate::gpui_frontend) fn mkmacro_annotation_resize_sizes(
        &self,
    ) -> (
        PreferredWindowSize,
        PreferredWindowSize,
        PreferredWindowSize,
    ) {
        (
            MIN_SIZE,
            MAX_SIZE,
            self.floating_workspace.preferred_size(KEY, DEFAULT_SIZE),
        )
    }

    pub(in crate::gpui_frontend) fn render_mkmacro_annotation(
        &mut self,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let Some((pane, mount)) = self.attached_mkmacro_annotation(cx) else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        let origin = self.root_scroll.bounds().origin;
        let workspace = &mut self.floating_workspace;
        if !workspace.is_mounted(KEY, mount) {
            workspace.mount(KEY, mount);
        }
        let view = pane.read(cx);
        let collapsed = view.collapsed;
        let title_focus = view.title_focus.clone();
        let resize_focus = view.resize_focus.clone();
        let preferred = workspace.preferred_size(KEY, DEFAULT_SIZE);
        let fitted = workspace.fit_client_window_with_compact_title(
            KEY,
            preferred,
            collapsed.then_some(PreferredWindowSize {
                width: 270.,
                height: TITLE_HEIGHT,
            }),
        )?;
        let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
        let resizing = (!collapsed)
            .then(|| workspace.reserve_capture(KEY, mount, PointerKind::Resize))
            .flatten();
        let title_pane = pane.downgrade();
        let close_pane = title_pane.clone();
        let escape_pane = title_pane.clone();
        let title = div()
            .id("mkmacro-annotation-title-text")
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new("Recording annotation")
                    .id("mkmacro-annotation-title")
                    .text_size(px(metrics.heading_text_size)),
            );
        let title = floating_workspace::pointer_region(
            title,
            movement,
            if collapsed {
                fitted.drag_visible_size()
            } else {
                fitted
            },
            cx,
        );
        let title = div()
            .id("mkmacro-annotation-floating-title")
            .track_focus(&title_focus)
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(px(TITLE_HEIGHT))
            .px_1()
            .bg(appearance::to_hsla(palette.control_active_fill))
            .child(
                Button::new("mkmacro-annotation-collapse")
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(if collapsed {
                        "Expand Recording annotation"
                    } else {
                        "Collapse Recording annotation"
                    })
                    .ghost()
                    .small()
                    .w(px(28.))
                    .tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if !root.mkmacro_annotation_mount_current(mount, cx) {
                            return;
                        }
                        let _ = title_pane.update(cx, |view, cx| {
                            if view.host.window_id() != window.window_handle().window_id()
                                || view.collapsed != collapsed
                            {
                                return;
                            }
                            view.collapsed = !collapsed;
                            view.focus_input = collapsed;
                            if !collapsed {
                                view.title_focus.focus(window, cx);
                            }
                            cx.notify();
                        });
                        cx.notify();
                    })),
            )
            .child(title)
            .child(
                Button::new("mkmacro-annotation-title-close")
                    .label("×")
                    .accessibility_label("Close Recording annotation")
                    .ghost()
                    .small()
                    .w(px(28.))
                    .tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if root.mkmacro_annotation_mount_current(mount, cx) {
                            let _ = close_pane.update(cx, |view, cx| view.close(window, cx));
                        }
                    })),
            );
        let body = if let Some(resize) = resizing {
            let grip = div()
                .id("mkmacro-annotation-resize")
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .role(Role::Button)
                .aria_label("Resize Recording annotation")
                .track_focus(&resize_focus)
                .tab_index(0)
                .child(Label::new("↘"))
                .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers == Modifiers::default()
                        && root.resize_floating_workspace_by_key(
                            KEY,
                            mount,
                            &event.keystroke.key,
                            window,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                    }
                }));
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.))
                .child(pane)
                .child(floating_workspace::pointer_region(grip, resize, fitted, cx))
                .into_any_element()
        } else {
            Empty.into_any_element()
        };
        Some(
            floating_workspace::floating_frame(
                "mkmacro-recording-annotation-attached".into(),
                "Recording annotation",
                fitted.relative_to(origin),
                appearance::to_hsla(palette.window_surface),
                appearance::to_hsla(palette.control_border),
                metrics.corner_radius,
                title,
                body,
            )
            .key_context("MkMacroRecordingAnnotation")
            .capture_action(cx.listener(|_, _: &MkMacroJump, _, cx| cx.stop_propagation()))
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
                if event.keystroke.key == "escape"
                    && !event.is_held
                    && event.keystroke.modifiers == Modifiers::default()
                    && root.mkmacro_annotation_mount_current(mount, cx)
                    && escape_pane
                        .update(cx, |view, cx| {
                            if !(view.title_focus.contains_focused(window, cx)
                                || view.resize_focus.is_focused(window))
                                || !window_clear(window, cx)
                            {
                                return false;
                            }
                            view.close(window, cx);
                            true
                        })
                        .unwrap_or(false)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .into_any_element(),
        )
    }
}
