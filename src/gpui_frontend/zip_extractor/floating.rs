use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::ZipExtractor;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 900.0,
    height: 620.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 460.0,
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

impl ZipExtractorView {
    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.is_mounted_in(self.host.window_id(), false) && identity(&self.mount) == mount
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
    pub(in crate::gpui_frontend) fn sync_zip_extractor_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let mount = self.root_window.and_then(|host| {
            let view = self.zip_extractor_view.as_ref()?.read(cx);
            view.is_mounted_in(host.window_id(), false)
                .then(|| identity(&view.mount))
        });
        let Some(mount) = mount else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        panel_stack::ensure(&mut self.panel_stack, Panel::ZipExtractorDialog);
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            if let Ok(key) = multi_launcher::settings::UtilityToolKey::parse("zip-extractor") {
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

    pub(in crate::gpui_frontend) fn raise_zip_extractor_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_zip_extractor_workspace_mount(cx) {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn save_zip_extractor_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = multi_launcher::settings::UtilityToolKey::parse("zip-extractor") else {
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
                if let Some(view) = &self.zip_extractor_view {
                    view.update(cx, |view, cx| {
                        view.geometry_error = Some(format!(
                            "Could not save ZIP Extractor attached size: {error}"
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
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_zip_extractor_workspace_mount(cx)?;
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
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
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
    let view = root.zip_extractor_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("zip-extractor-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("ZIP Extractor").text_size(px(metrics.heading_text_size)));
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
            Button::new("zip-extractor-title-close")
                .label("×")
                .accessibility_label("Close ZIP Extractor")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !root.floating_workspace_host_is_current()
                        || !root.floating_workspace_mount_is_current(KEY, mount, cx)
                    {
                        return;
                    }
                    let close = close.clone();
                    window.defer(cx, move |window, app| {
                        let _ = close.update(app, |view, cx| {
                            if view.floating_mount_is_current(mount)
                                && view.current(window, cx)
                            {
                                view.close(window, cx);
                            }
                        });
                    });
                })),
        );
    let grip = div()
        .id("zip-extractor-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize ZIP Extractor")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ZipExtractorPane")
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
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "zip-extractor-floating-frame".into(),
            "ZIP Extractor",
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
        .into_any_element(),
    )
}
