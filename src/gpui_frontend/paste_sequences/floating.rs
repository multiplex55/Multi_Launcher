use super::*;
use floating_workspace::{
    FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload, PointerKind,
};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::PasteSequences;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.0,
    height: 640.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.0,
    height: 420.0,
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

impl PasteSequencesView {
    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.floating_mount_identity() == Some(mount)
    }

    fn floating_mount_identity(&self) -> Option<MountIdentity> {
        (self.open && !self.popout && self.mount.is_current()).then(|| identity(&self.mount))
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
                self.draft.name.focus_handle(cx).focus(window, cx);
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

    fn toggle_collapsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if !self.collapsed {
            self.restore_focus = self.last_editor_focus.clone();
        }
        self.collapsed = !self.collapsed;
        if self.collapsed {
            self.title_focus.focus(window, cx);
        } else {
            self.restore_focus
                .take()
                .unwrap_or_else(|| self.draft.name.focus_handle(cx).clone())
                .focus(window, cx);
        }
        cx.notify();
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_paste_sequences_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let current = self.root_window.and_then(|host| {
            let view = self.paste_sequences.as_ref()?.read(cx);
            (view.host.window_id() == host.window_id())
                .then(|| view.floating_mount_identity())
                .flatten()
        });
        let Some(mount) = current else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            if let Ok(key) = UtilityToolKey::parse("paste-sequences") {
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
        Some(mount)
    }

    pub(in crate::gpui_frontend) fn raise_paste_sequences_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_paste_sequences_workspace_mount(cx) {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn save_paste_sequences_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("paste-sequences") else {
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
                if let Some(view) = self.paste_sequences.as_ref() {
                    view.update(cx, |view, cx| {
                        view.geometry_error = Some(error.to_string());
                        cx.notify();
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
    let mount = root.sync_paste_sequences_workspace_mount(cx)?;
    let view = root.paste_sequences.clone()?;
    let collapsed = view.read(cx).collapsed;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let fitted = if collapsed {
        FittedFloatingRect {
            fitted: floating_workspace::fit_rect(
                floating_workspace::FloatingRect {
                    width: 224.0,
                    height: 36.0,
                    ..fitted.requested
                },
                available,
            ),
            ..fitted
        }
    } else {
        fitted
    };
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = if collapsed {
        None
    } else {
        workspace.reserve_capture(KEY, mount, PointerKind::Resize)
    };
    Some(
        AttachedFrame {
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
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<PasteSequencesView>,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    resize: Option<PointerCapturePayload>,
    collapsed: bool,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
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

impl AttachedFrame {
    #[inline(never)]
    fn title(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let view = self.view.downgrade();
        let mount = self.mount;
        let collapse = Button::new("paste-sequences-collapse")
            .label(if self.collapsed { "▸" } else { "▾" })
            .accessibility_label(if self.collapsed {
                "Expand Paste Sequences"
            } else {
                "Collapse Paste Sequences"
            })
            .tab_stop(true)
            .on_click({
                let view = view.clone();
                cx.listener(move |_, _, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        if view.floating_mount_is_current(mount) && !view.rehosting {
                            view.toggle_collapsed(window, cx);
                        }
                    });
                })
            });
        let close = Button::new("paste-sequences-title-close")
            .label("×")
            .accessibility_label("Close Paste Sequences")
            .tab_stop(true)
            .on_click(cx.listener(move |_, _, window, cx| {
                let view = view.clone();
                window.defer(cx, move |window, app| {
                    let _ = view.update(app, |view, cx| {
                        if view.floating_mount_is_current(mount) {
                            view.close(window, cx);
                        }
                    });
                });
            }));
        let title = div()
            .id("paste-sequences-title-drag")
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(Label::new("Paste Sequences").text_size(px(self.metrics.heading_text_size)));
        let title = floating_workspace::pointer_region(
            title,
            self.movement,
            if self.collapsed {
                self.fitted.drag_visible_size()
            } else {
                self.fitted
            },
            cx,
        );
        div()
            .id("paste-sequences-title")
            .role(Role::Group)
            .aria_label("Paste Sequences title")
            .track_focus(&self.view.read(cx).title_focus)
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
        let resize_focus = self.view.read(cx).resize_focus.clone();
        let grip = div()
            .id("paste-sequences-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Paste Sequences")
            .track_focus(&resize_focus)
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
            .child(self.view.clone())
            .child(grip)
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let escape_view = self.view.downgrade();
        floating_workspace::floating_frame(
            "paste-sequences-floating-frame".into(),
            "Paste Sequences",
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            self.title(cx),
            self.body(cx),
        )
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
        .capture_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Modifiers::default()
                && !window.has_active_dialog(cx)
            {
                let handled = escape_view
                    .update(cx, |view, cx| {
                        let frame_owns_focus = view.title_focus.contains_focused(window, cx)
                            || view.resize_focus.is_focused(window);
                        if frame_owns_focus
                            && view.floating_mount_is_current(mount)
                            && !event.is_held
                            && view.live(&view.mount, window)
                        {
                            view.close(window, cx);
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            }
        }))
        .into_any_element()
    }
}
