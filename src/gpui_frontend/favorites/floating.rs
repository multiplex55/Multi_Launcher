use super::*;
use crate::gpui_frontend::{
    FloatingWorkspacePointerPayload, PreferredWindowSize, UtilityToolKey,
    context_stack_has_primary,
    floating_workspace::{
        self, FittedFloatingRect, FloatingRect, FloatingWindowKey, PointerCapturePayload,
        PointerKind,
    },
    quick_help_escape_capture_should_close, root_scroll_viewport_size,
};
use gpui_kit::component::WindowExt as _;

pub(in crate::gpui_frontend) const KEY: FloatingWindowKey = FloatingWindowKey::Favorites;
pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 340.0,
    height: 420.0,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 280.0,
    height: 240.0,
};
pub(in crate::gpui_frontend) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1600.0,
    height: 1200.0,
};
const TITLE_HEIGHT: f32 = 36.0;

pub(super) struct FrameFocus {
    title: FocusHandle,
    resize: FocusHandle,
    resume: Option<FocusHandle>,
    resume_draft: Option<Entity<SelectState<Vec<String>>>>,
    collapsed: bool,
}

impl FrameFocus {
    pub(super) fn new(cx: &mut Context<RootWindow>) -> Self {
        Self {
            title: cx.focus_handle(),
            resize: cx.focus_handle(),
            resume: None,
            resume_draft: None,
            collapsed: false,
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn focus_favorites_frame(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.result_favorites;
        if !state.owns_focus(window, cx)
            && let (Some(chrome), Some(owner)) = (&state.chrome, &state.owner)
        {
            if chrome.collapsed {
                chrome.title.focus(window, cx);
            } else {
                owner.focus(window, cx);
            }
        }
    }

    pub(in crate::gpui_frontend) fn focus_favorites_pointer(
        &self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            PointerKind::Move => self.focus_favorites_frame(window, cx),
            PointerKind::Resize => {
                if let Some(chrome) = &self.result_favorites.chrome
                    && !chrome.collapsed
                {
                    chrome.resize.focus(window, cx);
                }
            }
        }
    }

    pub(in crate::gpui_frontend) fn favorites_resize_focused(&self, window: &Window) -> bool {
        self.result_favorites
            .chrome
            .as_ref()
            .is_some_and(|chrome| !chrome.collapsed && chrome.resize.is_focused(window))
    }

    pub(super) fn sync_favorites_workspace_mount(&mut self) -> Option<MountIdentity> {
        let mount = self.result_favorites.current_mount()?;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
            if let Ok(key) = UtilityToolKey::parse("favorites") {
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

    pub(super) fn reveal_favorites_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mount) = self.sync_favorites_workspace_mount() {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn save_favorites_attached_size(
        &mut self,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Ok(key) = UtilityToolKey::parse("favorites") else {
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
                self.result_favorites.status =
                    Some(format!("Could not save Favorites attached size: {error}"));
                cx.notify();
            }
        }
    }

    pub(super) fn favorites_frame_is_current(
        &self,
        mount: MountIdentity,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        self.root_window
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.floating_workspace_host_is_current()
            && self.floating_workspace_mount_is_current(KEY, mount, cx)
    }

    fn remember_favorites_body_focus(
        &mut self,
        mount: MountIdentity,
        window: &Window,
        cx: &Context<Self>,
    ) {
        if !self.favorites_frame_is_current(mount, window, cx) {
            return;
        }
        let state = &mut self.result_favorites;
        if let (Some(owner), Some(chrome)) = (&state.owner, &mut state.chrome)
            && !chrome.collapsed
        {
            chrome.resume = window.focused(cx).filter(|focus| {
                owner.contains(focus, window) && !chrome.title.contains(focus, window)
            });
            chrome.resume_draft = state.draft.as_ref().map(|draft| draft.category.clone());
        }
    }

    fn toggle_favorites_collapsed(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.favorites_frame_is_current(mount, window, cx) {
            return;
        }
        let state = &mut self.result_favorites;
        let (Some(owner), Some(chrome)) = (&state.owner, &mut state.chrome) else {
            return;
        };
        chrome.collapsed = !chrome.collapsed;
        if chrome.collapsed {
            chrome.title.focus(window, cx);
        } else {
            let draft = state.draft.as_ref().map(|draft| &draft.category);
            let previous = chrome.resume.take();
            let same_body = chrome.resume_draft.take().as_ref() == draft;
            previous
                .filter(|_| same_body)
                .unwrap_or_else(|| owner.clone())
                .focus(window, cx);
        }
        cx.notify();
    }
}

#[inline(never)]
pub(in crate::gpui_frontend) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: ThemeMetrics,
    palette: SemanticPalette,
) -> Option<AnyElement> {
    let mount = root.sync_favorites_workspace_mount()?;
    let state = &root.result_favorites;
    let chrome = state.chrome.as_ref()?;
    let collapsed = chrome.collapsed;
    let owner = state.owner.clone()?;
    let title_focus = chrome.title.clone();
    let resize_focus = chrome.resize.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let fitted = if collapsed {
        FittedFloatingRect {
            fitted: floating_workspace::fit_rect(
                FloatingRect {
                    width: 176.0,
                    height: TITLE_HEIGHT,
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
            owner,
            title_focus,
            fitted,
            movement,
            body: resize.map(|resize| FrameBody {
                panel: root.favorites_panel(mount, metrics, cx),
                resize,
                resize_focus,
            }),
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    owner: FocusHandle,
    title_focus: FocusHandle,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    body: Option<FrameBody>,
    metrics: ThemeMetrics,
    palette: SemanticPalette,
}

struct FrameBody {
    panel: FavoritesPanel,
    resize: PointerCapturePayload,
    resize_focus: FocusHandle,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(KEY, self.movement.mount, cx)
                    .then(|| self.render_frame(cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn render_frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let Self {
            owner,
            title_focus,
            fitted,
            movement,
            body,
            metrics,
            palette,
            ..
        } = self;
        let mount = movement.mount;
        let title = frame_title(
            mount,
            fitted,
            movement,
            body.is_none(),
            &title_focus,
            metrics,
            cx,
        );
        let body = body
            .map(|body| body.render(fitted, cx))
            .unwrap_or_else(|| Empty.into_any_element());
        floating_workspace::floating_frame(
            "favorites-floating-frame".into(),
            "Favorites",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&owner)
        .key_context("ResultFavorites")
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
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Modifiers::default()
                && !window.has_active_dialog(cx)
                && root.favorites_frame_is_current(mount, window, cx)
                && quick_help_escape_capture_should_close(
                    &window.context_stack(),
                    root.result_favorites.owns_focus(window, cx),
                )
                && !context_stack_has_primary(&window.context_stack(), "List")
            {
                if !event.is_held {
                    root.pane_escape_latched = true;
                    root.dismiss_result_favorites(DismissSource::Body, window, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
            }
        }))
        .into_any_element()
    }
}

impl FrameBody {
    #[inline(never)]
    fn render(self, fitted: FittedFloatingRect, cx: &mut Context<RootWindow>) -> AnyElement {
        let mount = self.resize.mount;
        let indicator = Label::new("↘").into_any_element();
        let grip = div()
            .id("favorites-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Favorites")
            .track_focus(&self.resize_focus)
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
            .child(indicator);
        let grip =
            floating_workspace::pointer_region(grip, self.resize, fitted, cx).into_any_element();
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .child(self.panel.into_any_element())
            .child(grip)
            .into_any_element()
    }
}

#[inline(never)]
fn frame_title(
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    collapsed: bool,
    title_focus: &FocusHandle,
    metrics: ThemeMetrics,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let collapse = Button::new("favorites-collapse")
        .label(if collapsed { "▸" } else { "▾" })
        .accessibility_label(if collapsed {
            "Expand Favorites"
        } else {
            "Collapse Favorites"
        })
        .tab_stop(true)
        .on_click(cx.listener(move |root, _, window, cx| {
            root.toggle_favorites_collapsed(mount, window, cx);
        }))
        .into_any_element();
    let close = Button::new("favorites-title-close")
        .label("×")
        .accessibility_label("Close Favorites")
        .tab_stop(true)
        .on_click(cx.listener(move |root, _, window, cx| {
            if root.favorites_frame_is_current(mount, window, cx) {
                root.dismiss_result_favorites(DismissSource::Title, window, cx);
            }
        }))
        .into_any_element();
    let caption = Label::new("Favorites")
        .text_size(px(metrics.heading_text_size))
        .into_any_element();
    let title = div()
        .id("favorites-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(caption);
    let title = floating_workspace::pointer_region(
        title,
        movement,
        if collapsed {
            fitted.drag_visible_size()
        } else {
            fitted
        },
        cx,
    )
    .into_any_element();
    let collapse = div()
        .id("favorites-collapse-pointer")
        .capture_any_mouse_down(
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left {
                    root.remember_favorites_body_focus(mount, window, cx);
                }
            }),
        )
        .child(collapse)
        .into_any_element();
    div()
        .id("favorites-frame-title")
        .role(Role::Group)
        .aria_label("Favorites title")
        .track_focus(title_focus)
        .flex()
        .flex_shrink_0()
        .h(px(TITLE_HEIGHT))
        .items_center()
        .px_2()
        .child(collapse)
        .child(title)
        .child(close)
        .into_any_element()
}
