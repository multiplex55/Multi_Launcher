use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::LegacyMacros;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 340.,
    height: 420.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 300.,
    height: 260.,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};

impl LegacyMacrosView {
    fn floating_mount(&self) -> Option<MountIdentity> {
        (self.open && self.mount.is_current()).then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }
    pub(in crate::gpui_frontend) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx) || self.resize.is_focused(window))
    }
    pub(in crate::gpui_frontend) fn focus_host(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.floating_mount() == Some(mount)
    }

    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool {
        self.resize.is_focused(window)
    }

    pub(in crate::gpui_frontend) fn focus_pointer(
        &mut self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus_host(window, cx),
            PointerKind::Resize => self.resize.focus(window, cx),
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_legacy_macros_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let view = self.legacy_macros.as_ref().map(|view| view.read(cx));
        let current = view
            .filter(|view| {
                self.root_window
                    .is_some_and(|root| root.window_id() == view.host)
            })
            .and_then(LegacyMacrosView::floating_mount);
        let Some(mount) = current else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            if let Ok(key) = UtilityToolKey::parse("legacy-macros") {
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

    pub(in crate::gpui_frontend) fn save_legacy_macros_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("legacy-macros") else {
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
                if let Some(view) = self.legacy_macros.as_ref() {
                    view.update(cx, |view, cx| {
                        view.status = Some(error.to_string());
                        cx.notify();
                    });
                }
            }
        }
    }
}

#[inline(never)]
pub(in crate::gpui_frontend) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_legacy_macros_workspace_mount(cx)?;
    let view = root.legacy_macros.clone()?;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            view,
            mount,
            fitted,
            movement,
            resize,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<LegacyMacrosView>,
    mount: MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize: floating_workspace::PointerCapturePayload,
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
        let close_view = self.view.downgrade();
        let mount = self.mount;
        let drag = div()
            .id("legacy-macros-title-drag")
            .flex()
            .flex_1()
            .h_full()
            .justify_center()
            .items_center()
            .child(
                Label::new(TITLE)
                    .id("legacy-macros-frame-title")
                    .text_size(px(self.metrics.heading_text_size)),
            );
        div()
            .flex()
            .items_center()
            .h(px(36.))
            .px_2()
            .child(floating_workspace::pointer_region(
                drag,
                self.movement,
                self.fitted,
                cx,
            ))
            .child(
                Button::new("legacy-macros-title-close")
                    .label("×")
                    .accessibility_label("Close Macros")
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let view = close_view.clone();
                        window.defer(cx, move |window, app| {
                            let _ = view.update(app, |view, cx| {
                                if view.floating_mount_is_current(mount) {
                                    view.dismiss(window, cx);
                                }
                            });
                        });
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn body(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let grip = div()
            .id("legacy-macros-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Macros")
            .track_focus(&self.view.read(cx).resize)
            .tab_index(0)
            .child(Label::new("↘").id("legacy-macros-resize-glyph"))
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
            }));
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(self.view.clone())
            .child(floating_workspace::pointer_region(
                grip,
                self.resize,
                self.fitted,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let title = self.title(cx);
        let body = self.body(cx);
        floating_workspace::floating_frame(
            "legacy-macros-floating-frame".into(),
            TITLE,
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            title,
            body,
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
        .into_any_element()
    }
}
