//! Attached chrome for the three root-owned, read-only utility panels.
//! Their filters, requests, close guards and return focus stay with RootWindow.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::gui::theme::{SemanticPalette, ThemeMetrics};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Kind {
    Quick,
    Command,
    Toast,
}

impl Kind {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Quick => "quick-help",
            Self::Command => "command-help",
            Self::Toast => "toast-log",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Quick => "Quick Help",
            Self::Command => "Command Help",
            Self::Toast => "Toast Log",
        }
    }

    fn panel(self) -> Panel {
        match self {
            Self::Quick => Panel::HelpOverlay,
            Self::Command => Panel::HelpWindow,
            Self::Toast => Panel::ToastLogDialog,
        }
    }

    fn key(self) -> FloatingWindowKey {
        FloatingWindowKey::Help(self)
    }

    fn default_size(self) -> PreferredWindowSize {
        let (width, height) = match self {
            Self::Quick => (300., 200.),
            Self::Command => (400., 300.),
            Self::Toast => (360., 200.),
        };
        PreferredWindowSize { width, height }
    }
}

#[derive(Default)]
pub(super) struct Frames {
    generation: u64,
    resize_focus: [Option<FocusHandle>; 3],
}

impl Frames {
    fn next_mount(&mut self) -> MountIdentity {
        self.generation = self.generation.wrapping_add(1).max(1);
        MountIdentity {
            generation: self.generation,
            session_epoch: 0,
        }
    }
}

impl RootWindow {
    fn help_open(&self, kind: Kind) -> bool {
        match kind {
            Kind::Quick => self.quick_help.open,
            Kind::Command => self.command_help.open,
            Kind::Toast => self.toast_log_viewer.open,
        }
    }

    pub(super) fn help_mount_is_current(&self, kind: Kind, mount: MountIdentity) -> bool {
        self.help_open(kind) && self.floating_workspace.is_mounted(kind.key(), mount)
    }

    fn sync_help_frame(&mut self, kind: Kind, cx: &mut Context<Self>) -> Option<MountIdentity> {
        if !self.help_open(kind) {
            self.unmount_help_frame(kind);
            return None;
        }
        let key = kind.key();
        if let Some(mount) = self.floating_workspace.mounted_identity(key) {
            return Some(mount);
        }
        let mount = self.help_frames.next_mount();
        self.help_frames.resize_focus[kind as usize] = Some(cx.focus_handle());
        self.floating_workspace.mount_preserving_focus(key, mount);
        // Quick Help may be opened by a shortcut while another owner keeps input.
        self.floating_workspace.raise_preserving_focus(key);
        self.seed_attached_utility_size(key, cx);
        Some(mount)
    }

    pub(super) fn unmount_help_frame(&mut self, kind: Kind) {
        self.floating_workspace.unmount(kind.key());
        self.help_frames.resize_focus[kind as usize] = None;
    }

    pub(super) fn raise_help_frame(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_help_frame(kind, cx) {
            self.raise_floating_workspace_window(kind.key(), mount, window, cx);
        }
    }

    pub(super) fn help_owner(&self, kind: Kind) -> &FocusHandle {
        match kind {
            Kind::Quick => &self.quick_help_owner_focus_handle,
            Kind::Command => &self.command_help_owner_focus_handle,
            Kind::Toast => &self.toast_log_owner_focus_handle,
        }
    }

    pub(super) fn focus_help_frame(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.help_open(kind) {
            return;
        }
        panel_stack::promote(&mut self.panel_stack, kind.panel());
        if self.help_owner(kind).contains_focused(window, cx) {
            return;
        }
        match kind {
            Kind::Quick => self.quick_help_filter.focus_handle(cx).focus(window, cx),
            Kind::Command => self.command_help_filter.focus_handle(cx).focus(window, cx),
            Kind::Toast => self.toast_log_focus_handle.focus(window, cx),
        }
    }

    pub(super) fn focus_help_pointer(
        &mut self,
        kind: Kind,
        pointer: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pointer {
            PointerKind::Move => self.focus_help_frame(kind, window, cx),
            PointerKind::Resize => {
                if let Some(focus) = &self.help_frames.resize_focus[kind as usize] {
                    panel_stack::promote(&mut self.panel_stack, kind.panel());
                    focus.focus(window, cx);
                }
            }
        }
    }

    pub(super) fn help_resize_focused(&self, kind: Kind, window: &Window) -> bool {
        self.help_frames.resize_focus[kind as usize]
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(super) fn help_size_policy(
        &self,
        kind: Kind,
    ) -> (
        PreferredWindowSize,
        PreferredWindowSize,
        PreferredWindowSize,
    ) {
        let minimum = match kind {
            Kind::Command => PreferredWindowSize {
                width: 300.,
                height: 220.,
            },
            Kind::Quick | Kind::Toast => PreferredWindowSize {
                width: 240.,
                height: 160.,
            },
        };
        (
            minimum,
            PreferredWindowSize {
                width: 2400.,
                height: 1600.,
            },
            self.floating_workspace
                .preferred_size(kind.key(), kind.default_size()),
        )
    }

    pub(super) fn render_help_frame(
        &mut self,
        kind: Kind,
        metrics: ThemeMetrics,
        palette: SemanticPalette,
        cx: &mut Context<Self>,
        content: impl FnOnce(&mut Self, MountIdentity, f32, f32, &mut Context<Self>) -> AnyElement,
    ) -> Option<AnyElement> {
        let mount = self.sync_help_frame(kind, cx)?;
        let key = kind.key();
        let id = kind.id();
        let title = kind.title();
        let (context, close_id, close_focus) = match kind {
            Kind::Quick => (
                "QuickHelp",
                "quick-help-close",
                &self.quick_help_close_focus_handle,
            ),
            Kind::Command => (
                "CommandHelp",
                "command-help-close",
                &self.command_help_close_focus_handle,
            ),
            Kind::Toast => (
                "ToastLogViewer",
                "toast-log-close",
                &self.toast_log_focus_handle,
            ),
        };
        let available = self.floating_move_viewport(key);
        let workspace = &mut self.floating_workspace;
        let fitted = workspace.fitted_rect(key, kind.default_size(), available)?;
        let movement = workspace.reserve_capture(key, mount, PointerKind::Move)?;
        let resize = workspace.reserve_capture(key, mount, PointerKind::Resize)?;
        let title_drag = div()
            .id(format!("{id}-title-drag"))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(Label::new(title).text_size(px(metrics.heading_text_size)));
        const TITLE_HEIGHT: f32 = 36.;
        let header = div()
            .flex()
            .flex_shrink_0()
            .h(px(TITLE_HEIGHT))
            .items_center()
            .px_2()
            .bg(appearance::to_hsla(
                if workspace.focused_window() == Some(key) {
                    palette.control_active_fill
                } else {
                    palette.panel_surface
                },
            ))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(floating_workspace::pointer_region(
                title_drag, movement, fitted, cx,
            ))
            .child(
                Button::new(close_id)
                    .small()
                    .ghost()
                    .label("×")
                    .accessibility_label(format!("Close {title}"))
                    .disabled(kind == Kind::Command && self.command_help.pending.is_some())
                    .tab_stop(true)
                    .track_focus(close_focus)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if !root.floating_workspace_host_is_current()
                            || !root.help_mount_is_current(kind, mount)
                        {
                            return;
                        }
                        match kind {
                            Kind::Quick => root.close_quick_help(window, cx, true),
                            Kind::Command => root.close_command_help(window, cx, true),
                            Kind::Toast => root.close_toast_log_viewer(window, cx, true),
                        }
                    })),
            );
        let grip = div()
            .id(format!("{id}-resize"))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label(format!("Resize {title}"))
            .track_focus(self.help_frames.resize_focus[kind as usize].as_ref()?)
            .tab_index(0)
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
            .child(Label::new("↘"));
        let width = (fitted.fitted.width - 2.).max(0.);
        let height = (fitted.fitted.height - TITLE_HEIGHT - 2.).max(0.);
        let body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(
                div()
                    .id(format!("{id}-attached-scroll"))
                    .size_full()
                    .overflow_y_scroll()
                    .child(content(self, mount, width, height, cx)),
            )
            .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
        Some(
            floating_workspace::floating_frame(
                format!("{id}-floating-frame").into(),
                title,
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(palette.control_border),
                metrics.corner_radius,
                header,
                body,
            )
            .track_focus(self.help_owner(kind))
            .key_context(context)
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use floating_workspace::FloatingWorkspace;

    #[::core::prelude::v1::test]
    fn help_frame_defaults_and_size_keys_match_the_three_stock_dialogs() {
        for (kind, id, width, height) in [
            (Kind::Quick, "quick-help", 300., 200.),
            (Kind::Command, "command-help", 400., 300.),
            (Kind::Toast, "toast-log", 360., 200.),
        ] {
            assert_eq!(
                docked_utility_sizes::utility_key(kind.key())
                    .unwrap()
                    .as_str(),
                id
            );
            assert_eq!(kind.default_size(), PreferredWindowSize { width, height });
        }
    }

    #[::core::prelude::v1::test]
    fn reopening_help_revokes_old_resize_and_keeps_other_panels_independent() {
        let mut frames = Frames::default();
        let mut workspace = FloatingWorkspace::default();
        let quick = Kind::Quick.key();
        let toast = Kind::Toast.key();
        let command = Kind::Command.key();
        workspace.mount(command, frames.next_mount());
        workspace.mount(toast, frames.next_mount());
        let old = frames.next_mount();
        workspace.mount_preserving_focus(quick, old);
        workspace.raise_preserving_focus(quick);
        assert_eq!(workspace.focused_window(), Some(toast));
        let saved = PreferredWindowSize {
            width: 640.,
            height: 440.,
        };
        workspace.seed_preferred_size(quick, saved);
        workspace.seed_preferred_size(command, saved);
        let viewport = AppliedWindowSize {
            width: 480.,
            height: 320.,
        };
        let rect = workspace
            .fitted_rect(quick, Kind::Quick.default_size(), viewport)
            .unwrap();
        assert_eq!(rect.fitted.width, viewport.width);
        assert_eq!(rect.fitted.height, viewport.height);
        let resize = workspace
            .reserve_capture(quick, old, PointerKind::Resize)
            .unwrap();
        assert!(workspace.begin_capture(resize, 480., 320., rect));
        workspace.unmount(quick);
        workspace.mount(quick, frames.next_mount());
        assert!(!workspace.begin_capture(resize, 480., 320., rect));
        assert_eq!(
            workspace.preferred_size(quick, Kind::Quick.default_size()),
            saved
        );
        assert!(workspace.reset_preferred_size(quick));
        assert_eq!(
            workspace.preferred_size(quick, Kind::Quick.default_size()),
            Kind::Quick.default_size()
        );
        assert_eq!(
            workspace.preferred_size(command, Kind::Command.default_size()),
            saved
        );
        assert_eq!(
            workspace.preferred_size(toast, Kind::Toast.default_size()),
            Kind::Toast.default_size()
        );
    }
}
