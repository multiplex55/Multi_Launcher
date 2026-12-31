//! Retained Screenshot Pins list backed by the launcher-owned board.

use super::search_providers::StaticPinboard;
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use pinboard_capture::PinMount;
use pinboard_host::{ListChange, ListToggle};
use std::{cell::Cell, rc::Rc};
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

fn gesture_pinboard_list_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    effective.eq_ignore_ascii_case("pinboard list")
        && results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
            && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "pinboard")
            && row.action.action == "pinboard:list" && row.action.args.is_none()
            && current_provider(&effective, &row.action, enabled, caps)
            && multi_launcher::common::query::action_matches_filters(
                &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

fn gesture_pinboard_dock_matches(view: Option<MountIdentity>, dock: Option<MountIdentity>, owner_current: bool) -> bool {
    view == dock && owner_current
}

impl RootWindow {
    pub(super) fn gesture_pinboard_list_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "pinboard")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_pinboard_list_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_pinboard_list(&mut self, receipt: gesture_query::GesturePinboardListReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.current(self, cx) || !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx) { return; }

        // A live list must own the exact dock mount. A retired list may be
        // replaced by the ordinary opener only when its dock is unmounted.
        let existing = self.pinboard_list_view.as_ref().filter(|view| {
            let state = view.read(cx);
            state.is_current(state.mount)
        });
        let mount = existing.map(|view| view.read(cx).mount);
        let owner_current = existing.is_none_or(|view| {
            let state = view.read(cx);
            state.pinboard.entity_id() == self.pinboard.entity_id()
                && state.owner.upgrade().is_some_and(|owner| owner.entity_id() == cx.entity().entity_id())
        });
        if !gesture_pinboard_dock_matches(mount, self.floating_workspace.mounted_identity(KEY), owner_current) { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        let claimed = self.restart_admission.claim_if_unfenced(|| self.root_visibility.claim_without_visibility_request(||
            receipt.claim_admitted(&self.root_visibility))).flatten();
        if claimed != Some(true) { return; }
        if let Err(error) = self.open_pinboard_list(window, cx) {
            tracing::debug!(%error, "Gesture Screenshot Pins list could not be opened");
            return;
        }
        let Some(view) = self.pinboard_list_view.clone() else { return; };
        let mount = view.read(cx).mount;
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let Some(root) = root.upgrade() else { return; };
            if !receipt.current(root.read(app), app) || !window.is_window_active() || window.has_active_dialog(app)
                || window.has_active_prompt() || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) { return; }
            let root = root.read(app);
            if !root.pinboard_list_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                || !root.floating_workspace_mount_is_current(KEY, mount, app) { return; }
            let focused = root.floating_workspace.focused_window() == Some(KEY) && view.read(app).owns_focus(window, app);
            if !focused { tracing::debug!("Gesture Screenshot Pins list focus did not settle"); }
        });
    }
}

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

struct OpacityEditor {
    target: PinMount,
    revision: u64,
    rendered: Rc<Cell<u8>>,
    slider: Entity<SliderState>,
    _subscription: Subscription,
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
    opacity: Vec<OpacityEditor>,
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
            opacity: Vec::new(),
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
        self.opacity.clear();
        self.open = false;
    }

    fn opacity_editor(&mut self, target: PinMount, revision: u64, opacity: u8, enabled: bool,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let list = self.mount;
        let owner = self.owner.clone();
        let id = target.id.get();
        let slider = if let Some(editor) = self.opacity.iter().find(|editor| editor.target == target) {
            if editor.rendered.replace(opacity) != opacity {
                editor.slider.update(cx, |state, cx| state.set_value(f32::from(opacity), window, cx));
            }
            editor.slider.clone()
        } else {
            let slider = cx.new(|_| SliderState::new()
                .min(f32::from(multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT))
                .max(f32::from(multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT))
                .step(1.).default_value(f32::from(opacity)));
            let rendered = Rc::new(Cell::new(opacity));
            let previous = rendered.clone();
            let slider_owner = owner.clone();
            let subscription = window.subscribe(&slider, cx, move |slider, event: &SliderEvent, window, app| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
                let rendered = previous.get();
                pinboard_host::change_from_list(&slider_owner, list, revision, target,
                    ListChange::Opacity { rendered, value: Some(value.round() as u8) }, window, app);
                let current = slider_owner.upgrade().and_then(|root| {
                    root.read(app).pinboard.read(app).get(target.id).map(|pin| pin.opacity_percent())
                }).unwrap_or(rendered);
                previous.set(current);
                if f32::from(current) != *value {
                    slider.update(app, |state, cx| state.set_value(f32::from(current), window, cx));
                }
            });
            self.opacity.push(OpacityEditor { target, revision, rendered, slider: slider.clone(), _subscription: subscription });
            slider
        };
        div().flex().flex_wrap().items_center().gap_1()
            .child(Label::new(format!("Opacity {opacity}%")).id(SharedString::from(format!("pin-list-opacity-{id}"))))
            .child(Slider::new(&slider).accessibility_label(format!("Pin {id} opacity"))
                .disabled(!enabled).w(px(128.)).h(px(24.)))
            .child(Button::new(SharedString::from(format!("pin-list-reset-{id}")))
                .label("Reset 100%").disabled(!enabled).tab_stop(enabled)
                .on_click(move |_, window, app| {
                    pinboard_host::change_from_list(&owner, list, revision, target,
                        ListChange::Opacity { rendered: opacity, value: None }, window, app);
                }))
    }
}

impl Render for PinboardListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        self.opacity.retain(|editor| editor.revision == revision && mounts.contains(&editor.target));
        let recover = rows
            .iter()
            .filter(|row| row.controls_available && (row.controls.click_through || !row.confirmed))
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
                let controls = row.controls;
                let can_change = enabled && row.controls_available;
                let can_recover = can_change && (controls.click_through || !row.confirmed);
                let mut toggles = div().flex().flex_wrap().items_center().gap_2();
                for (key, label, field, checked) in [
                    ("pin-list-topmost", "Topmost", ListToggle::Topmost, controls.topmost),
                    ("pin-list-click-through", "Click-Through", ListToggle::ClickThrough, controls.click_through),
                ] {
                    let toggle_owner = self.owner.clone();
                    let toggle = Checkbox::new(SharedString::from(format!("{key}-{id}")))
                        .accessibility_label(format!("Pin {id} {label}"))
                        .checked(checked).disabled(!can_change).tab_stop(can_change)
                        .on_change(move |state, _, window, app| {
                            pinboard_host::change_from_list(&toggle_owner, mount, revision, target,
                                ListChange::Toggle { field, rendered: controls, checked: state == CheckboxState::Checked },
                                window, app);
                        })
                        .child(div().flex().items_center().gap_1()
                            .child(appearance::checkbox_indicator(checked, cx))
                            .child(Label::new(label).id(SharedString::from(format!("{key}-label-{id}")))));
                    toggles = toggles.child(toggle);
                }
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
                                pinboard_host::change_from_list(&live_owner, mount, revision, target, ListChange::Live(&rendered), window, app);
                            }))
                });
                let status = if !row.confirmed {
                    "Native controls awaiting confirmation"
                } else if controls.click_through {
                    "Click-through"
                } else if controls.topmost {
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
                                    .child(toggles)
                                    .child(self.opacity_editor(target, revision, controls.opacity, can_change, window, cx))
                                    .child(Label::new(row.opacity_status)
                                        .id(SharedString::from(format!("pin-list-opacity-status-{id}")))
                                        .whitespace_normal()
                                        .when(!row.confirmed, |label| label.text_color(cx.theme().warning)))
                                    .when(can_recover, |body| body.child(Label::new(pinboard_host::RECOVERY_HINT)
                                        .id(SharedString::from(format!("pin-list-recover-hint-{id}"))).whitespace_normal()))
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

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn gesture_pinboard_list_requires_exact_stock_rank_zero_and_capability() {
        for query in ["pinboard list", "  Pinboard  List\t", "kind:pinboard pinboard list"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: StaticPinboard.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("pinboard".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_pinboard_list_row_current(&results, query, &row, 7, None, None));
            assert!(!gesture_pinboard_list_row_current(&results, query, &row, 6, None, None));
            assert!(!gesture_pinboard_list_row_current(&results, query, &row, 7, Some(&HashSet::new()), None));
            let caps = HashMap::from([("pinboard".into(), Vec::new())]);
            assert!(!gesture_pinboard_list_row_current(&results, query, &row, 7, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_pinboard_list_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_pinboard_list_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_pinboard_list_row_current(&results, query, &forged, 7, None, None));
            results.actions = vec![forged, row.clone()];
            assert!(!gesture_pinboard_list_row_current(&results, query, &row, 7, None, None));
        }
        let row = LauncherSearchResult { action: StaticPinboard.search("pinboard list").remove(0),
            origin: LauncherResultOrigin::Provider("pinboard".into()), display_label: None, hide_description: false };
        for query in ["pinboard", "pinboard capture", "pinboard live", "pinboard list now", "!kind:pinboard pinboard list"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions.push(row.clone());
            assert!(!gesture_pinboard_list_row_current(&results, query, &row, 7, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_pinboard_requires_matching_dock_and_owner() {
        let first = MountIdentity { generation: 1, session_epoch: 2 };
        let second = MountIdentity { generation: 2, session_epoch: 2 };
        assert!(gesture_pinboard_dock_matches(None, None, true));
        assert!(gesture_pinboard_dock_matches(Some(first), Some(first), true));
        assert!(!gesture_pinboard_dock_matches(Some(first), Some(second), true));
        assert!(!gesture_pinboard_dock_matches(Some(first), None, true));
        assert!(!gesture_pinboard_dock_matches(None, Some(first), true));
        assert!(!gesture_pinboard_dock_matches(Some(first), Some(first), false));
    }
}
