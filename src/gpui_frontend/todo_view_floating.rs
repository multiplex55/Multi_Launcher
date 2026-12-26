use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const FLOATING_KEY: FloatingWindowKey = FloatingWindowKey::TodoView;
const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 260.,
};

pub(super) fn identity(receipt: &utility_mount::MountReceipt) -> MountIdentity {
    MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

impl TodoView {
    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.mounted(self.host.window_id(), false) && identity(&self.mount) == mount
    }

    pub(in crate::gpui_frontend) fn focus_floating(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns_focus(window, cx) {
            self.focus_host(window, cx);
        }
    }
}

impl TodoView {
    fn owns_attached_reveal(
        &self,
        receipt: &utility_mount::MountReceipt,
        source: NativeWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        if !self.note_destination_current(window.window_handle().window_id(), receipt, cx) {
            return false;
        }
        // Dock owns a staged input transfer. The Note route owns a retained
        // source row and snapshot while it raises the already attached pane.
        match (&self.transfer, self.rehosting, self.note_reveal.is_some()) {
            (Some(transfer), true, false) => {
                transfer.source_native == Some(source)
                    && transfer.prepared.as_ref().is_some_and(|prepared| {
                        prepared.destination.is_current() && prepared.destination.matches(receipt)
                    })
            }
            (None, false, true) => self.owns_note_reveal(source, cx),
            _ => false,
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_todo_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        // A cold Gesture Pop Out is private until its native handoff commits.
        if self.todo_view.as_ref().is_some_and(|view| view.read(cx).provisional_gesture.is_some()) {
            return None;
        }
        let mount = self.root_window.and_then(|host| {
            let view = self.todo_view.as_ref()?.read(cx);
            (view.note_handoff.is_none() && view.mounted(host.window_id(), false))
                .then(|| identity(&view.mount))
        });
        let Some(mount) = mount else {
            self.floating_workspace.unmount(FLOATING_KEY);
            return None;
        };
        panel_stack::ensure(&mut self.panel_stack, Panel::TodoViewDialog);
        if !self.floating_workspace.is_mounted(FLOATING_KEY, mount) {
            self.floating_workspace
                .mount_preserving_focus(FLOATING_KEY, mount);
        }
        Some(mount)
    }

    pub(in crate::gpui_frontend) fn focus_todo_reveal_destination(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        source: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.todo_view.clone() else {
            return false;
        };
        if !view
            .read(cx)
            .owns_attached_reveal(receipt, source, window, cx)
            || self.sync_todo_workspace_mount(cx) != Some(identity(receipt))
            || !self.floating_workspace.raise(FLOATING_KEY)
        {
            return false;
        }
        view.update(cx, |tool, cx| tool.focus.focus(window, cx));
        self.todo_reveal_focus_is_current(receipt, source, window, cx)
    }

    pub(in crate::gpui_frontend) fn todo_reveal_focus_is_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        source: NativeWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.floating_workspace
            .is_mounted(FLOATING_KEY, identity(receipt))
            && self.floating_workspace.focused_window() == Some(FLOATING_KEY)
            && self.todo_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.owns_attached_reveal(receipt, source, window, cx)
                    && view.focus.is_focused(window)
            })
    }

    pub(in crate::gpui_frontend) fn raise_todo_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_todo_workspace_mount(cx) {
            self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        }
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_todo_workspace_mount(cx)?;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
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
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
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
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.todo_view.clone()?;
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fit_client_window(FLOATING_KEY, DEFAULT_SIZE, None)?;
    let movement = workspace.reserve_capture(FLOATING_KEY, mount, PointerKind::Move)?;
    let active = workspace.focused_window() == Some(FLOATING_KEY);
    let title_drag = div()
        .id("todo-view-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("View Todos").text_size(px(metrics.heading_text_size)));
    let close = view.downgrade();
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px(px(metrics.panel_padding))
        .bg(appearance::to_hsla(if active {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .child(div().w(px(28.0)).flex_shrink_0())
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("todo-view-title-close")
                .label("×")
                .accessibility_label("Close View Todos")
                .small()
                .ghost()
                .w(px(28.0))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !root.floating_workspace_host_is_current()
                        || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                    {
                        return;
                    }
                    let close = close.clone();
                    window.defer(cx, move |window, app| {
                        let _ = close.update(app, |view, cx| {
                            if view.floating_mount_is_current(mount) && view.current(window, cx) {
                                view.close(window, cx);
                            }
                        });
                    });
                })),
        );
    let body = div()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view);
    Some(
        floating_workspace::floating_frame(
            "todo-view-floating-frame".into(),
            "View Todos",
            fitted.relative_to(root.root_scroll.bounds().origin),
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
                root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FLOATING_KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        FLOATING_KEY, FloatingWindowKey, PointerKind, floating_workspace, identity, utility_mount,
    };

    #[test]
    fn todo_view_rehost_rejects_stale_attached_rows_and_preserves_other_windows() {
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        let todo = utility_mount::MountOwner::default();
        let attached = todo.attach();
        let other = FloatingWindowKey::CalculationPad;
        let other_mount = utility_mount::MountOwner::default().attach();
        workspace.mount(other, identity(&other_mount));
        workspace.mount_preserving_focus(FLOATING_KEY, identity(&attached));
        assert!(workspace.raise(FLOATING_KEY));

        workspace.unmount(FLOATING_KEY);
        let native = todo.attach();
        assert!(!attached.is_current());
        assert!(native.is_current());
        let docked = todo.attach();
        workspace.mount_preserving_focus(FLOATING_KEY, identity(&docked));

        assert!(!native.is_current());
        assert!(
            workspace
                .reserve_capture(FLOATING_KEY, identity(&attached), PointerKind::Move)
                .is_none()
        );
        assert!(
            workspace
                .reserve_capture(FLOATING_KEY, identity(&docked), PointerKind::Move)
                .is_some()
        );
        assert!(workspace.is_mounted(other, identity(&other_mount)));
    }
}
