//! Retained Screenshot Pins list backed by the launcher-owned board.

use super::search_providers::StaticPinboard;
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::{commands::PinboardCommand, pinboard::Pinboard, plugin::Plugin};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::PinboardList;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.0,
    height: 420.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.0,
    height: 220.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.0,
    height: 1600.0,
};

const EMPTY_MESSAGE: &str = "No screenshot pins are open.";
const KEYBOARD_HINT: &str =
    "Tab or Shift+Tab moves between controls; Space or Enter activates a focused control.";

/// Accept only installed actions emitted by the stock `pinboard` provider
/// for this current query and capability profile.
pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("pinboard"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "pinboard")
        && action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Pinboard(
                PinboardCommand::List | PinboardCommand::Capture | PinboardCommand::Live
            ))
        )
        && search_providers::search_routed(
            [&StaticPinboard as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "pinboard" && row == *action)
}

pub(super) struct PinboardListView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    lifetime: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    focus: FocusHandle,
    close_all: FocusHandle,
    recover_all: FocusHandle,
    owner: WeakEntity<RootWindow>,
    pinboard: Entity<Pinboard>,
}

impl PinboardListView {
    pub(super) fn new(
        owner: WeakEntity<RootWindow>,
        pinboard: Entity<Pinboard>,
        cx: &mut Context<Self>,
    ) -> Self {
        let lifetime = utility_mount::MountOwner::default();
        let receipt = lifetime.attach();
        let mount = MountIdentity {
            generation: receipt.generation(),
            session_epoch: receipt.owner_identity(),
        };
        Self {
            open: true,
            mount,
            resize_focus: cx.focus_handle(),
            lifetime,
            receipt,
            focus: cx.focus_handle(),
            close_all: cx.focus_handle(),
            recover_all: cx.focus_handle(),
            owner,
            pinboard,
        }
    }

    pub(super) fn is_current(&self, mount: MountIdentity) -> bool {
        self.open && self.mount == mount && self.receipt.is_current()
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_current(self.mount) && !self.owns_focus(window, cx) {
            if self.pinboard.read(cx).is_empty() {
                self.focus.focus(window, cx);
            } else if self.pinboard.read(cx).pins().any(|pin| pin.click_through()) {
                self.recover_all.focus(window, cx);
            } else {
                self.close_all.focus(window, cx);
            }
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.is_current(self.mount)
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn retire(&mut self) {
        self.lifetime.retire();
        self.open = false;
    }
}

impl Render for PinboardListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || !self.receipt.is_current() {
            return Empty.into_any_element();
        }
        let Some(owner) = self.owner.upgrade() else {
            return Empty.into_any_element();
        };
        let root = owner.read(cx);
        let rows = root.pinboard_host.rows(self.pinboard.read(cx), cx);
        let enabled = !root.pinboard_host.is_busy() && !root.restart_admission.is_fenced();
        let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
        let mounts = rows.iter().map(|row| row.mount).collect::<Vec<_>>();
        let recover = rows
            .iter()
            .filter(|row| row.click_through || !row.confirmed)
            .map(|row| row.mount)
            .collect::<Vec<_>>();
        let recover_owner = self.owner.clone();
        let can_recover = enabled && !recover.is_empty();
        let empty = mounts.is_empty();
        let owner = self.owner.clone();
        let mount = self.mount;
        let separator = cx.theme().border;
        let mut content = div()
            .id("screenshot-pins-content")
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .p_3()
            .child(
                Label::new(KEYBOARD_HINT)
                    .id("screenshot-pins-keyboard-hint")
                    .text_size(px(12.0)),
            )
            .child(
                div()
                    .id("screenshot-pins-bulk-actions")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("screenshot-pins-recover-all")
                            .track_focus(&self.recover_all)
                            .label("Recover All")
                            .disabled(!can_recover)
                            .tab_stop(can_recover)
                            .on_click(move |_, window, app| {
                                pinboard_host::recover_from_list(
                                    &recover_owner,
                                    mount,
                                    &recover,
                                    window,
                                    app,
                                );
                            }),
                    )
                    .child(
                        Button::new("screenshot-pins-close-all")
                            .track_focus(&self.close_all)
                            .label("Close All")
                            .disabled(empty || !enabled)
                            .tab_stop(!empty && enabled)
                            .on_click(move |_, window, app| {
                                pinboard_host::close_from_list(&owner, mount, &mounts, window, app);
                            }),
                    ),
            )
            .child(
                div()
                    .id("screenshot-pins-separator")
                    .w_full()
                    .h(px(1.))
                    .bg(separator),
            );
        if empty {
            content = content.child(
                Label::new(EMPTY_MESSAGE)
                    .id("screenshot-pins-empty-message")
                    .text_size(px(13.)),
            );
        } else {
            let mut entries = div()
                .id("screenshot-pin-rows")
                .min_h(px(0.))
                .flex_1()
                .overflow_y_scroll();
            for row in rows {
                let id = row.mount.id.get();
                let preview = div()
                    .w(px(112.))
                    .h(px(72.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center();
                let preview = match row.preview {
                    Some(image) => preview.child(img(image).size_full()),
                    None => preview.child("Preparing preview…"),
                };
                let target = row.mount;
                let owner = self.owner.clone();
                let recover_owner = self.owner.clone();
                let recover_target = row.mount;
                let can_recover = enabled && (row.click_through || !row.confirmed);
                let live_owner = self.owner.clone();
                let live = row.live_status.map(|rendered| {
                    let can_toggle = enabled && row.live_available && pinboard_host::list_live_toggle_available(&rendered);
                    let status = pinboard_host::list_live_status_label(&rendered);
                    let label = pinboard_host::list_live_toggle_label(&rendered);
                    div().flex().flex_col().gap_1()
                        .child(Label::new(status).id(SharedString::from(format!("screenshot-pin-live-status-{id}"))))
                        .child(Button::new(SharedString::from(format!("screenshot-pin-live-toggle-{id}")))
                            .label(label).disabled(!can_toggle).tab_stop(can_toggle)
                            .on_click(move |_, window, app| {
                                pinboard_host::toggle_live_from_list(&live_owner, mount, revision, target, &rendered, window, app);
                            }))
                });
                let status = if !row.confirmed {
                    "Native controls awaiting confirmation"
                } else if row.click_through {
                    "Click-through"
                } else if row.topmost {
                    "Always on Top"
                } else {
                    "Normal window"
                };
                let (width, height) = row.dimensions;
                let label = format!("Pin {id} · {width} × {height}");
                entries =
                    entries.child(
                        div()
                            .id(SharedString::from(format!("screenshot-pin-row-{id}")))
                            .flex()
                            .gap_2()
                            .p_2()
                            .mb_2()
                            .border_1()
                            .border_color(separator)
                            .child(preview)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(Label::new(label).id(SharedString::from(format!(
                                        "screenshot-pin-title-{id}"
                                    ))))
                                    .child(Label::new(status).id(SharedString::from(format!(
                                        "screenshot-pin-status-{id}"
                                    ))))
                                    .children(live)
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1()
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "screenshot-pin-recover-{id}"
                                                )))
                                                .label("Recover")
                                                .disabled(!can_recover)
                                                .on_click(move |_, window, app| {
                                                    pinboard_host::recover_from_list(
                                                        &recover_owner,
                                                        mount,
                                                        &[recover_target],
                                                        window,
                                                        app,
                                                    );
                                                }),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "screenshot-pin-close-{id}"
                                                )))
                                                .label("Close")
                                                .accessibility_label(format!(
                                                    "Close screenshot pin {id}"
                                                ))
                                                .disabled(!enabled)
                                                .on_click(move |_, window, app| {
                                                    pinboard_host::close_from_list(
                                                        &owner,
                                                        mount,
                                                        &[target],
                                                        window,
                                                        app,
                                                    );
                                                }),
                                            ),
                                    ),
                            ),
                    );
            }
            content = content.child(entries);
        }
        div()
            .id("screenshot-pins-pane")
            .size_full()
            .track_focus(&self.focus)
            .tab_index(0)
            .key_context("ScreenshotPinsPane")
            .child(content)
            .into_any_element()
    }
}

pub(super) fn render_frame(
    view: &Entity<PinboardListView>,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view_state = view.read(cx);
    if !view_state.is_current(view_state.mount) {
        return None;
    }
    let mount = view_state.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            view: view.clone(),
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
    view: Entity<PinboardListView>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx)
                    && self.view.read(cx).is_current(self.mount)
                {
                    build_frame(root, self.view, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

fn build_frame(
    root: &mut RootWindow,
    view: Entity<PinboardListView>,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let fitted = root
        .floating_workspace
        .fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("screenshot-pins-title-drag")
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(
            Label::new("Screenshot Pins")
                .id("screenshot-pins-title-label")
                .text_size(px(metrics.heading_text_size)),
        );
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
            Button::new("screenshot-pins-close")
                .label("×")
                .accessibility_label("Close window")
                .tab_stop(false)
                .on_click({
                    let view = view.clone();
                    cx.listener(move |root, _, window, cx| {
                        close_attached(root, &view, mount, window, cx)
                    })
                }),
        );
    let grip = div()
        .id("screenshot-pins-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Screenshot Pins")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ScreenshotPinsPane")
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
        .child(Label::new("↘").id("screenshot-pins-resize-label"));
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
            "screenshot-pins-floating-frame".into(),
            "Screenshot Pins",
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

fn close_attached(
    root: &mut RootWindow,
    view: &Entity<PinboardListView>,
    mount: MountIdentity,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    if !root.floating_workspace_mount_is_current(KEY, mount, cx)
        || !view.read(cx).is_current(mount)
        || window.has_active_dialog(cx)
    {
        return;
    }
    view.update(cx, |view, cx| {
        view.retire();
        cx.notify();
    });
    root.floating_workspace.unmount(KEY);
    root.focus_focused_floating_window(window, cx);
    cx.notify();
}

pub(super) fn handle_escape(
    root: &mut RootWindow,
    view: &Entity<PinboardListView>,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
    held: bool,
) -> bool {
    let view_state = view.read(cx);
    if window.has_active_prompt()
        || !view_state.owns_focus(window, cx)
        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
    {
        return false;
    }
    let mount = view_state.mount;
    if window.has_active_dialog(cx) || !root.floating_workspace_mount_is_current(KEY, mount, cx) {
        return false;
    }
    window.prevent_default();
    if !held && !root.pane_escape_latched {
        root.pane_escape_latched = true;
        close_attached(root, view, mount, window, cx);
    }
    true
}
