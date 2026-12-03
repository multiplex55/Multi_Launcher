use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

const KEY_PREFIX: &str = "screenshot-editor";
const MAX_RETAINED_IMAGE_PIXELS: u64 = 16_777_216;

pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 960.0,
    height: 680.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 320.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1920.0,
    height: 1600.0,
};

pub(super) struct ScreenshotEditor {
    mount: MountIdentity,
    image: Arc<RenderImage>,
    image_width: u32,
    image_height: u32,
    resize: FocusHandle,
}

impl ScreenshotEditor {
    fn new(
        mount: MountIdentity,
        image: Arc<RenderImage>,
        image_width: u32,
        image_height: u32,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            mount,
            image,
            image_width,
            image_height,
            resize: cx.focus_handle(),
        }
    }

    pub(super) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.mount == mount
    }

    pub(super) fn resize_is_focused(&self, window: &Window) -> bool {
        self.resize.is_focused(window)
    }

    pub(super) fn focus_resize_handle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize.focus(window, cx);
    }
}

fn dimensions_are_admissible(width: u32, height: u32) -> bool {
    retained_dimensions_are_admissible(0, width, height)
}

fn retained_dimensions_are_admissible(existing_pixels: u64, width: u32, height: u32) -> bool {
    u64::from(width)
        .checked_mul(u64::from(height))
        .is_some_and(|pixels| {
            pixels > 0
                && existing_pixels
                    .checked_add(pixels)
                    .is_some_and(|total| total <= MAX_RETAINED_IMAGE_PIXELS)
        })
}

fn bgra_for_render_image(rgba: &image::RgbaImage) -> Option<image_025::RgbaImage> {
    let mut bgra = rgba.clone().into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image_025::RgbaImage::from_raw(rgba.width(), rgba.height(), bgra)
}

impl RootWindow {
    pub(super) fn capture_screenshot_window_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.screenshot_editor_enabled {
            return Err(
                "Screenshot Editor is disabled in settings; GPUI does not support this screenshot destination yet".to_owned(),
            );
        }
        let Some(native) = self.native_window else {
            return Err("the launcher has no checked native window target".to_owned());
        };
        if self.restart_admission.is_fenced()
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
        {
            return Err("activate the owned launcher window before capturing it".to_owned());
        }

        #[cfg(not(windows))]
        {
            return Err("active-window screenshots are available only on Windows".to_owned());
        }

        #[cfg(windows)]
        {
            // The service repeats this identity check at the
            // GetForegroundWindow boundary and rejects any foreign window
            // that covers the target.
            let captured =
                multi_launcher::actions::screenshot::capture_active_window_for_owned_target(
                    native.identity.process_id,
                    native.identity.hwnd,
                )
                .map_err(|error| error.to_string())?;

            let (image_width, image_height) = captured.dimensions();
            if !dimensions_are_admissible(image_width, image_height) {
                return Err(format!(
                    "the captured image must be nonempty and no larger than {MAX_RETAINED_IMAGE_PIXELS} pixels"
                ));
            }
            let retained_pixels = self
                .screenshot_editors
                .values()
                .try_fold(0_u64, |total, editor| {
                    let editor = editor.read(cx);
                    let pixels = u64::from(editor.image_width)
                        .checked_mul(u64::from(editor.image_height))?;
                    total.checked_add(pixels)
                })
                .ok_or_else(|| {
                    "the retained Screenshot Editor image budget is inconsistent".to_owned()
                })?;
            if !retained_dimensions_are_admissible(retained_pixels, image_width, image_height) {
                return Err(format!(
                    "the retained Screenshot Editor image budget is {MAX_RETAINED_IMAGE_PIXELS} pixels"
                ));
            }

            let id = self
                .screenshot_editor_sequence
                .checked_add(1)
                .ok_or_else(|| "Screenshot Editor session IDs are exhausted".to_owned())?;
            let mount = MountIdentity {
                generation: id,
                session_epoch: id,
            };
            let image = bgra_for_render_image(&captured).ok_or_else(|| {
                "the captured screenshot pixels could not be converted for GPUI".to_owned()
            })?;
            let image = Arc::new(RenderImage::new(vec![image_025::Frame::new(image)]));
            let editor =
                cx.new(|cx| ScreenshotEditor::new(mount, image, image_width, image_height, cx));

            self.screenshot_editor_sequence = id;
            self.screenshot_editors.insert(id, editor);
            self.floating_workspace
                .mount(FloatingWindowKey::ScreenshotEditor(id), mount);
            panel_stack::ensure(&mut self.panel_stack, Panel::ScreenshotEditor);
            cx.notify();
            Ok(())
        }
    }

    fn close_screenshot_editor(
        &mut self,
        id: u64,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = FloatingWindowKey::ScreenshotEditor(id);
        let Some(editor) = self.screenshot_editors.get(&id) else {
            return;
        };
        if !editor.read(cx).floating_mount_is_current(mount)
            || !self.floating_workspace_mount_is_current(key, mount, cx)
        {
            return;
        }

        let image = Arc::clone(&editor.read(cx).image);
        cx.drop_image(image, Some(window));
        self.screenshot_editors.remove(&id);
        self.floating_workspace.retire(key);
        if self.screenshot_editors.is_empty() {
            panel_stack::retire(&mut self.panel_stack, Panel::ScreenshotEditor);
        }
        cx.notify();
    }
}

pub(super) fn render_frames(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Vec<(u64, AnyElement)> {
    let ids: Vec<_> = root.screenshot_editors.keys().copied().collect();
    ids.into_iter()
        .filter_map(|id| {
            let editor = root.screenshot_editors.get(&id)?.clone();
            let (mount, image, image_width, image_height, resize) = {
                let editor = editor.read(cx);
                (
                    editor.mount,
                    Arc::clone(&editor.image),
                    editor.image_width,
                    editor.image_height,
                    editor.resize.clone(),
                )
            };
            let key = FloatingWindowKey::ScreenshotEditor(id);
            let available = root
                .root_body_viewport
                .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
            let fitted = root
                .floating_workspace
                .fitted_rect(key, DEFAULT_SIZE, available)?;
            let movement =
                root.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Move)?;
            let resize_capture =
                root.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Resize)?;
            Some((
                id,
                AttachedFrame {
                    root: cx.weak_entity(),
                    id,
                    mount,
                    image,
                    image_width,
                    image_height,
                    resize,
                    fitted,
                    movement,
                    resize_capture,
                    metrics,
                    palette,
                }
                .into_any_element(),
            ))
        })
        .collect()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    id: u64,
    mount: MountIdentity,
    image: Arc<RenderImage>,
    image_width: u32,
    image_height: u32,
    resize: FocusHandle,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(
                    FloatingWindowKey::ScreenshotEditor(self.id),
                    self.mount,
                    cx,
                )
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
        let id = self.id;
        let mount = self.mount;
        let drag = div()
            .id(format!("{KEY_PREFIX}-{id}-title-drag"))
            .flex()
            .flex_1()
            .h_full()
            .justify_center()
            .items_center()
            .child(
                Label::new("Screenshot Editor")
                    .id(format!("{KEY_PREFIX}-{id}-title"))
                    .text_size(px(self.metrics.heading_text_size)),
            );
        div()
            .flex()
            .items_center()
            .h(px(36.0))
            .px_2()
            .child(floating_workspace::pointer_region(
                drag,
                self.movement,
                self.fitted,
                cx,
            ))
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-close"))
                    .label("×")
                    .accessibility_label("Close Screenshot Editor")
                    .tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.close_screenshot_editor(id, mount, window, cx);
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn body(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let image = img(Arc::clone(&self.image)).w_full().h_full();
        let resize_grip = div()
            .id(format!("{KEY_PREFIX}-{id}-resize"))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Screenshot Editor")
            .track_focus(&self.resize)
            .tab_index(0)
            .child(Label::new("↘").id(format!("{KEY_PREFIX}-{id}-resize-glyph")))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        FloatingWindowKey::ScreenshotEditor(id),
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
            .id(format!("{KEY_PREFIX}-{id}-body"))
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .items_center()
            .justify_center()
            .p(px(12.0))
            .child(
                div()
                    .id(format!("{KEY_PREFIX}-{id}-image"))
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .items_center()
                    .justify_center()
                    .role(Role::Group)
                    .aria_label(format!(
                        "Captured image, {} by {} pixels",
                        self.image_width, self.image_height
                    ))
                    .child(image),
            )
            .child(floating_workspace::pointer_region(
                resize_grip,
                self.resize_capture,
                self.fitted,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let title = self.title(cx);
        let body = self.body(cx);
        floating_workspace::floating_frame(
            format!("{KEY_PREFIX}-{id}-floating-frame").into(),
            "Screenshot Editor",
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(
                    FloatingWindowKey::ScreenshotEditor(id),
                    mount,
                    window,
                    cx,
                );
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FloatingWindowKey::ScreenshotEditor(id),
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_RETAINED_IMAGE_PIXELS, bgra_for_render_image, dimensions_are_admissible,
        retained_dimensions_are_admissible,
    };
    use gpui_kit::RenderImage;

    #[test]
    fn retained_screenshot_image_dimensions_are_nonempty_and_bounded() {
        assert!(dimensions_are_admissible(1, 1));
        assert!(dimensions_are_admissible(4096, 4096));
        assert!(!dimensions_are_admissible(0, 1));
        assert!(!dimensions_are_admissible(1, 0));
        assert!(!dimensions_are_admissible(4097, 4096));
        assert!(MAX_RETAINED_IMAGE_PIXELS < u32::MAX as u64);
        assert!(retained_dimensions_are_admissible(
            MAX_RETAINED_IMAGE_PIXELS - 1,
            1,
            1
        ));
        assert!(!retained_dimensions_are_admissible(
            MAX_RETAINED_IMAGE_PIXELS,
            1,
            1
        ));
    }

    #[test]
    fn render_image_conversion_swaps_red_and_blue_without_mutating_rgba_source() {
        let source = image::RgbaImage::from_raw(1, 1, vec![10, 20, 30, 40]).unwrap();
        let converted =
            bgra_for_render_image(&source).expect("the fixture pixels are a valid RGBA image");
        let rendered = RenderImage::new(vec![image_025::Frame::new(converted)]);

        assert_eq!(source.as_raw(), &[10, 20, 30, 40]);
        assert_eq!(rendered.as_bytes(0), Some([30, 20, 10, 40].as_slice()));
    }
}
