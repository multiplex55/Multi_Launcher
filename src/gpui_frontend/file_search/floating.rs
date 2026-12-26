use super::*;
use floating_workspace::{
    FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload, PointerKind,
};

const TITLE_HEIGHT: f32 = 43.0;
const COLLAPSED_WIDTH: f32 = 169.0;
const DIAGNOSTICS_DISCLOSURE_GROWTH: f32 = 29.0;

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::FileSearch;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.0,
    height: 560.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.0,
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

impl FileSearchView {
    pub(in crate::gpui_frontend) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.floating_mount_identity() == Some(mount)
    }

    fn floating_mount_identity(&self) -> Option<MountIdentity> {
        (self.open && !self.popout && self.gesture_cold.is_none() && self.mount_receipt.is_current())
            .then(|| identity(&self.mount_receipt))
    }

    pub(super) fn raise_attached_row_menu(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.popout {
            return true;
        }
        let (Some(mount), Some(root)) = (self.floating_mount_identity(), self.root.upgrade()) else {
            return false;
        };
        let owner = cx.entity_id();
        let host = window.window_handle().window_id();
        root.update(cx, |root, cx| {
            // This listener already owns the mutable File Search view.
            if root.file_search.as_ref().is_none_or(|view| view.entity_id() != owner)
                || root.root_window.is_none_or(|window| window.window_id() != host)
                || !root.floating_workspace_host_is_current()
                || !root.floating_workspace.is_mounted(KEY, mount)
                || !root.floating_workspace.raise(KEY)
            {
                return false;
            }
            cx.notify();
            true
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
        if !self.manual_arrival_owns_initial_focus() && !self.owns_focus(window, cx) {
            if self.collapsed {
                self.title_focus.focus(window, cx);
            } else {
                self.term.focus_handle(cx).focus(window, cx);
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
        self.collapsed = !self.collapsed;
        if self.collapsed {
            self.title_focus.focus(window, cx);
        } else {
            self.term.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn sync_file_search_workspace_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let current = self.root_window.and_then(|host| {
            let view = self.file_search.as_ref()?.read(cx);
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
            if let Ok(key) = UtilityToolKey::parse("file-search") {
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

    pub(in crate::gpui_frontend) fn raise_file_search_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_file_search_workspace_mount(cx) {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn save_file_search_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("file-search") else {
            return;
        };
        let result = self
            .utility_size_store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(key, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => self.set_file_search_size_error(
                Some(format!("Could not save File Search attached size: {error}")),
                cx,
            ),
        }
    }
}

pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_file_search_workspace_mount(cx)?;
    let view = root.file_search.clone()?;
    let search = view.read(cx);
    let collapsed = search.collapsed;
    let expanded = search.mode_preferences.filters_expanded();
    let diagnostics_expanded = search.diagnostics.expanded();
    let workspace_origin = root.root_scroll.bounds().origin;
    let workspace = &mut root.floating_workspace;
    // Stock Filters grows the attached surface to the bottom of the reference
    // launcher client and retains that size after the disclosure is closed.
    let content_size = if expanded {
        let viewport = workspace.client_viewport_for(KEY)?;
        PreferredWindowSize {
            height: viewport.height.clamp(DEFAULT_SIZE.height, MAX_SIZE.height),
            ..DEFAULT_SIZE
        }
    } else if diagnostics_expanded {
        PreferredWindowSize {
            height: DEFAULT_SIZE.height + DIAGNOSTICS_DISCLOSURE_GROWTH,
            ..DEFAULT_SIZE
        }
    } else {
        DEFAULT_SIZE
    };
    let fitted = if collapsed {
        let preferred = workspace.preferred_size(KEY, DEFAULT_SIZE);
        workspace.fit_client_window_with_compact_title(KEY, preferred,
            Some(PreferredWindowSize { width: COLLAPSED_WIDTH, height: TITLE_HEIGHT }))?
    } else {
        workspace.fit_content_sized_client_window(KEY, content_size, None)?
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
            workspace_origin,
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
    view: Entity<FileSearchView>,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    workspace_origin: Point<Pixels>,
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
        let collapse = Button::new("file-search-collapse")
            .child(Label::new(if self.collapsed { "▶" } else { "▼" }).text_size(px(14.0)))
            .small().ghost().w(px(28.0)).px_0()
            .accessibility_label(if self.collapsed {
                "Expand File Search"
            } else {
                "Collapse File Search"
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
        let close = Button::new("file-search-title-close")
            .child(Label::new("×").text_size(px(20.0)))
            .small().ghost().w(px(28.0)).px_0()
            .accessibility_label("Close File Search")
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
            .id("file-search-title-drag")
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(Label::new("File Search").text_size(px(self.metrics.heading_text_size)));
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
            .id("file-search-title")
            .role(Role::Group)
            .aria_label("File Search title")
            .track_focus(&self.view.read(cx).title_focus)
            .flex()
            .flex_shrink_0()
            .h(px(TITLE_HEIGHT))
            .items_center()
            .px(px(4.0))
            .bg(appearance::to_hsla(self.palette.control_active_fill))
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
        let (resize_focus, outer_scroll) = {
            let view = self.view.read(cx);
            (view.resize_focus.clone(), view.outer_scroll.clone())
        };
        let grip = div()
            .id("file-search-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize File Search")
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
            .child(
                div()
                    .id("file-search-attached-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&outer_scroll)
                    .child(self.view.clone()),
            )
            .child(grip)
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.mount;
        let escape_view = self.view.downgrade();
        floating_workspace::floating_frame(
            "file-search-floating-frame".into(),
            "File Search",
            self.fitted.relative_to(self.workspace_origin),
            appearance::to_hsla(self.palette.window_surface),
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
                        frame_owns_focus
                            && view.floating_mount_is_current(mount)
                            && view.handle_escape(window, cx, event.is_held.then_some(true))
                    })
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            }
        }))
        .capture_key_up(cx.listener(move |root, event: &KeyUpEvent, _, cx| {
            if event.keystroke.key == "escape" {
                if let Some(view) = &root.file_search {
                    view.update(cx, |view, _| view.escape_waiting_for_release = false);
                }
            }
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_SIZE, KEY, PointerKind, identity};
    use crate::gpui_frontend::{
        AppliedWindowSize, PreferredWindowSize, floating_workspace::FloatingWorkspace,
        utility_mount::MountOwner,
    };

    #[test]
    fn attached_file_search_rebind_rejects_old_pointer_and_keeps_geometry() {
        let owner = MountOwner::default();
        let old = owner.attach();
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(KEY, identity(&old));
        let capture = workspace
            .reserve_capture(KEY, identity(&old), PointerKind::Move)
            .unwrap();
        let preferred = PreferredWindowSize {
            width: 640.0,
            height: 420.0,
        };
        workspace.set_preferred_size(KEY, preferred);
        let geometry = workspace
            .fitted_rect(
                KEY,
                DEFAULT_SIZE,
                AppliedWindowSize {
                    width: 900.0,
                    height: 670.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(capture, geometry.fitted.x, geometry.fitted.y, geometry));
        assert!(workspace.capture_is_current(capture));
        workspace.unmount(KEY);

        let docked = owner.attach();
        workspace.mount_preserving_focus(KEY, identity(&docked));
        workspace.seed_preferred_size(KEY, DEFAULT_SIZE);
        assert!(!old.is_current());
        assert!(!workspace.capture_is_current(capture));
        assert!(workspace.is_mounted(KEY, identity(&docked)));
        assert_eq!(workspace.preferred_size(KEY, DEFAULT_SIZE), preferred);
    }
}
