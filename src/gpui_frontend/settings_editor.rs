//! Attached presentation for the retained, typed Settings editor.
use super::*;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::Settings;
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 360.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};
pub(super) const FLOATING_WIDTH: f32 = 640.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsOpenOrigin {
    Search,
    Menu,
}

#[derive(Default)]
pub(super) struct SettingsEditorState {
    pub open: bool,
    pub status: Option<String>,
    owner: utility_mount::MountOwner,
    mount: Option<utility_mount::MountReceipt>,
}

pub(super) struct DashboardHandoff {
    pub settings_mount: floating_workspace::MountIdentity,
    pub dashboard_entity: EntityId,
    pub dashboard_mount: utility_mount::MountReceipt,
    pub return_focus: FocusHandle,
    pub visibility_revision: u64,
    pub native_identity: Option<ForegroundIdentity>,
    pub focus_intent_epoch: u64,
}

impl SettingsEditorState {
    pub(super) fn attach(&mut self) -> floating_workspace::MountIdentity {
        let mount = self.owner.attach();
        let identity = floating_workspace::MountIdentity {
            generation: mount.generation(),
            session_epoch: mount.owner_identity(),
        };
        self.mount = Some(mount);
        self.open = true;
        identity
    }

    pub(super) fn retire(&mut self) {
        self.open = false;
        self.status = None;
        self.owner.retire();
        self.mount = None;
    }

    pub(super) fn mount_identity(&self) -> Option<floating_workspace::MountIdentity> {
        let mount = self.mount.as_ref()?;
        Some(floating_workspace::MountIdentity {
            generation: mount.generation(),
            session_epoch: mount.owner_identity(),
        })
    }

    pub(super) fn is_current(&self, identity: floating_workspace::MountIdentity) -> bool {
        self.open
            && self.mount.as_ref().is_some_and(|mount| {
                mount.is_current()
                    && mount.generation() == identity.generation
                    && mount.owner_identity() == identity.session_epoch
            })
    }
}

pub(super) fn default_size(available: AppliedWindowSize) -> PreferredWindowSize {
    PreferredWindowSize {
        width: FLOATING_WIDTH,
        height: (available.height * 0.5).clamp(FLOATING_MIN_SIZE.height, 720.0),
    }
}

pub(super) fn owns_focus(
    pane: &FocusHandle,
    close: &FocusHandle,
    resize: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    pane.contains_focused(window, cx) || close.is_focused(window) || resize.is_focused(window)
}

pub(super) fn contains_focus(
    pane: &FocusHandle,
    close: &FocusHandle,
    resize: &FocusHandle,
    target: &FocusHandle,
    window: &Window,
) -> bool {
    pane.contains(target, window)
        || close.contains(target, window)
        || resize.contains(target, window)
}

#[derive(IntoElement)]
pub(super) struct SettingsEditorPanel {
    pub root: WeakEntity<RootWindow>,
    pub mount: floating_workspace::MountIdentity,
    pub navigation: Option<Entity<settings_navigation::SettingsNavigation>>,
    pub scroll: ScrollHandle,
    pub search: Option<Entity<settings_search::SearchSettings>>,
    pub actions: Option<Entity<settings_actions::ActionsSettings>>,
    pub omni: Option<Entity<settings_omni::SettingsOmni>>,
    pub hotkey: Option<Entity<settings_hotkey::SettingsHotkey>>,
    pub busy: bool,
    pub status: Option<String>,
    pub index_busy: bool,
    pub index_status: Option<String>,
    pub width: f32,
    pub metrics: multi_launcher::gui::theme::ThemeMetrics,
    pub palette: multi_launcher::gui::theme::SemanticPalette,
    pub settings_owner_focus_handle: FocusHandle,
    pub visibility_revision: u64,
}

impl RenderOnce for SettingsEditorPanel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let reload_root = self.root.clone();
        let dashboard_root = self.root.clone();
        let settings_focus = self.settings_owner_focus_handle.clone();
        let navigation_id = self.navigation.as_ref().map(|view| view.entity_id());
        let mount = self.mount;
        let visibility_revision = self.visibility_revision;
        let cancel_root = self.root;
        let cancel_mount = mount;
        let scroll = self.scroll.clone();
        let line_height = px(self.metrics.line_height);
        div()
            .id("settings-editor-content")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .gap_y(px(self.metrics.item_spacing_y))
            .w(px(self.width))
            .max_w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(move |event, _, cx| {
                let pixels = event.delta.pixel_delta(line_height);
                let delta = if pixels.y.is_zero() {
                    pixels.x
                } else {
                    pixels.y
                }
                .as_f32();
                let offset = scroll.offset();
                let maximum = scroll.max_offset().y.as_f32();
                let previous = (offset.y.as_f32() - delta).clamp(-maximum, 0.0);
                scroll.set_offset(point(offset.x, px(offset.y.as_f32().clamp(-maximum, 0.0))));
                if inner_results_consumed_scroll(previous, maximum, delta) {
                    cx.stop_propagation();
                }
            })
            .p(px(self.metrics.panel_padding))
            .bg(appearance::to_hsla(self.palette.panel_surface))
            .rounded(px(self.metrics.corner_radius))
            .text_color(appearance::to_hsla(self.palette.primary_text))
            .text_size(px(self.metrics.body_text_size))
            .line_height(px(self.metrics.line_height))
            .when_some(self.navigation, |panel, navigation| panel.child(navigation))
            .when_some(self.hotkey, |panel, hotkey| panel.child(hotkey))
            .when_some(self.search, |panel, search| panel.child(search))
            .when_some(self.actions, |panel, actions| panel.child(actions))
            .when_some(self.omni, |panel, omni| panel.child(omni))
            .child(
                Button::new("settings-customize-dashboard")
                    .label("Customize Dashboard")
                    .disabled(self.busy)
                    .on_click(move |_, window, app| {
                        let _ = dashboard_root.update(app, |root, cx| {
                            if !root.settings_editor.is_current(mount)
                                || !root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                                || root
                                    .settings_navigation
                                    .as_ref()
                                    .map(|view| view.entity_id())
                                    != navigation_id
                                || !settings_focus.contains_focused(window, cx)
                                || !window.is_window_active()
                                || window.has_active_dialog(cx)
                                || root.restart_admission.is_fenced()
                                || !root.external_owner_is_current(
                                    window.focused(cx).as_ref(),
                                    window,
                                    cx,
                                )
                                || root
                                    .settings_search
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_actions
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_hotkey
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || root
                                    .settings_omni
                                    .as_ref()
                                    .is_some_and(|view| view.read(cx).busy())
                                || !root.native_window.is_some_and(|native| {
                                    current_foreground_identity() == Some(native.identity)
                                        && json_utility::native_host_current(
                                            &root.root_visibility,
                                            visibility_revision,
                                            Some(native),
                                            false,
                                        )
                                })
                            {
                                return;
                            }
                            let Some(_permit) = root.restart_admission.admit() else {
                                return;
                            };
                            root.open_dashboard_editor(window, cx);
                            let dashboard = root.dashboard_editor.as_ref().and_then(|view| {
                                let editor = view.read(cx);
                                editor
                                    .open
                                    .then(|| (view.entity_id(), editor.mount_receipt()))
                            });
                            if let Some((dashboard_entity, dashboard_mount)) = dashboard {
                                root.settings_dashboard_handoff = Some(DashboardHandoff {
                                    settings_mount: mount,
                                    dashboard_entity,
                                    dashboard_mount,
                                    return_focus: root.query.focus_handle(cx),
                                    visibility_revision: root
                                        .root_visibility
                                        .request_revision
                                        .load(Ordering::Acquire),
                                    native_identity: root
                                        .native_window
                                        .map(|native| native.identity),
                                    focus_intent_epoch: root.settings_focus_intent_epoch,
                                });
                                root.floating_workspace.unmount(FLOATING_KEY);
                                cx.notify();
                            }
                        });
                    }),
            )
            .child(
                Button::new("settings-reload-application-index")
                    .label("Reload application index")
                    .disabled(self.index_busy || self.busy)
                    .on_click(move |_, _, app| {
                        let _ = reload_root.update(app, |root, cx| {
                            if root.settings_editor.is_current(mount)
                                && root.floating_workspace.is_mounted(FLOATING_KEY, mount)
                            {
                                root.reload_application_index(cx);
                            }
                        });
                    }),
            )
            .children(
                self.index_status
                    .map(|status| Label::new(status).id("settings-index-status")),
            )
            .children(
                self.status
                    .map(|status| Label::new(status).id("settings-save-status")),
            )
            .child(
                Button::new("settings-cancel")
                    .label("Cancel")
                    .disabled(self.busy)
                    .on_click(move |_, window, app| {
                        let _ = cancel_root.update(app, |root, cx| {
                            if root.settings_editor.is_current(cancel_mount)
                                && root
                                    .floating_workspace
                                    .is_mounted(FLOATING_KEY, cancel_mount)
                            {
                                root.cancel_settings_editor(window, cx, true);
                            }
                        });
                    }),
            )
    }
}

pub(super) fn floating_frame(
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    pane_focus: FocusHandle,
    close_focus: FocusHandle,
    resize_focus: FocusHandle,
    busy: bool,
    content: SettingsEditorPanel,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let title_payload = FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: fitted,
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let focused = owns_focus(&pane_focus, &close_focus, &resize_focus, window, cx);
    let close_button = Button::new("settings-floating-close")
        .label("Close")
        .disabled(busy)
        .track_focus(&close_focus)
        .tab_index(0)
        .on_click(cx.listener(move |root, _, window, cx| {
            if root.settings_editor.is_current(mount)
                && root.floating_workspace.is_mounted(key, mount)
            {
                root.cancel_settings_editor(window, cx, true);
            }
        }));
    let title_bar = div()
        .id("settings-floating-titlebar")
        .role(Role::Group)
        .aria_label("Settings title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(36.0))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(
            div()
                .id("settings-floating-drag-region")
                .role(Role::Group)
                .aria_label("Settings title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Settings").text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("settings-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Settings window")
        .key_context("SettingsEditor")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(
                    &resize_mouse_down,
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
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    floating_workspace::floating_frame(
        SharedString::from("settings-floating-frame"),
        "Settings floating window",
        fitted,
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        div()
            .id("settings-floating-content")
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .child(content)
            .child(resize_handle),
    )
    .track_focus(&pane_focus)
    .key_context("SettingsEditor")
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
    pub(super) fn sync_settings_dashboard_handoff(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handoff) = self.settings_dashboard_handoff.as_ref() else {
            return;
        };
        if self.settings_mount_suspended_by_dashboard(handoff.settings_mount, cx) {
            self.floating_workspace.unmount(FLOATING_KEY);
            return;
        }

        let Some(handoff) = self.settings_dashboard_handoff.take() else {
            return;
        };
        if self.settings_editor.is_current(handoff.settings_mount) {
            self.floating_workspace
                .mount(FLOATING_KEY, handoff.settings_mount);
            let child_returned_focus = self.dashboard_editor.as_ref().is_some_and(|view| {
                view.entity_id() == handoff.dashboard_entity
                    && view
                        .read(cx)
                        .closed_mount_owned_focus(&handoff.dashboard_mount)
            });
            let exact_return_owner = child_returned_focus
                && handoff.return_focus.is_focused(window)
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && self.external_owner_is_current(Some(&handoff.return_focus), window, cx)
                && self.settings_focus_intent_epoch == handoff.focus_intent_epoch
                && self
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire)
                    == handoff.visibility_revision
                && handoff.native_identity.is_some_and(|identity| {
                    self.native_window
                        .is_some_and(|native| native.identity == identity)
                        && current_foreground_identity() == Some(identity)
                })
                && self.floating_workspace_host_is_current();
            if exact_return_owner {
                let root = cx.entity().downgrade();
                let settings_mount = handoff.settings_mount;
                let return_focus = handoff.return_focus.clone();
                let visibility_revision = handoff.visibility_revision;
                let native_identity = handoff.native_identity;
                let focus_epoch = handoff.focus_intent_epoch;
                window.defer(cx, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        if root.settings_dashboard_handoff.is_some()
                            || !root.settings_editor.is_current(settings_mount)
                            || !root
                                .floating_workspace
                                .is_mounted(FLOATING_KEY, settings_mount)
                            || root.settings_focus_intent_epoch != focus_epoch
                            || !return_focus.is_focused(window)
                            || !window.is_window_active()
                            || window.has_active_dialog(cx)
                            || !root.external_owner_is_current(Some(&return_focus), window, cx)
                            || root
                                .root_visibility
                                .request_revision
                                .load(Ordering::Acquire)
                                != visibility_revision
                            || !native_identity.is_some_and(|identity| {
                                root.native_window
                                    .is_some_and(|native| native.identity == identity)
                                    && current_foreground_identity() == Some(identity)
                            })
                            || !root.floating_workspace_host_is_current()
                        {
                            return;
                        }
                        root.settings_search_focus_handle.focus(window, cx);
                        cx.notify();
                    });
                });
            }
            cx.notify();
        }
    }

    pub(super) fn settings_mount_suspended_by_dashboard(
        &self,
        mount: floating_workspace::MountIdentity,
        cx: &App,
    ) -> bool {
        self.settings_dashboard_handoff
            .as_ref()
            .is_some_and(|handoff| {
                handoff.settings_mount == mount
                    && self.dashboard_editor.as_ref().is_some_and(|view| {
                        view.entity_id() == handoff.dashboard_entity
                            && view.read(cx).mount_is_current(&handoff.dashboard_mount)
                    })
            })
    }

    pub(super) fn release_settings_dashboard_handoff(
        &mut self,
    ) -> Option<floating_workspace::MountIdentity> {
        let handoff = self.settings_dashboard_handoff.take()?;
        if !self.settings_editor.is_current(handoff.settings_mount) {
            return None;
        }
        self.floating_workspace
            .mount(FLOATING_KEY, handoff.settings_mount);
        Some(handoff.settings_mount)
    }
}

#[cfg(test)]
mod tests {
    use super::{SettingsEditorState, default_size};
    use crate::gpui_frontend::AppliedWindowSize;

    #[test]
    fn close_and_reopen_issue_a_new_exact_workspace_mount() {
        let mut state = SettingsEditorState::default();
        let first = state.attach();
        assert!(state.is_current(first));
        state.retire();
        assert!(!state.is_current(first));

        let second = state.attach();
        assert!(state.is_current(second));
        assert_ne!(first.generation, second.generation);
        assert_eq!(first.session_epoch, second.session_epoch);
        assert!(!state.is_current(first));
    }

    #[test]
    fn attached_default_keeps_stock_width_and_half_height_with_stock_limits() {
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 500.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 360.0,
            }
        );
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 1000.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 500.0,
            }
        );
        assert_eq!(
            default_size(AppliedWindowSize {
                width: 1200.0,
                height: 2000.0,
            }),
            super::PreferredWindowSize {
                width: 640.0,
                height: 720.0,
            }
        );
    }
}
