//! Retained full-size viewer for images activated from the Note Editor.

use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::{RenderImage, img};
use std::path::{Path, PathBuf};

pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.,
    height: 480.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.,
    height: 160.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = note_editor::FLOATING_MAX_SIZE;

pub(super) struct Session {
    view: Entity<NoteImageViewer>,
    pub(super) native: Option<AnyWindowHandle>,
    generation: u64,
}

impl Session {
    fn key(&self) -> FloatingWindowKey {
        FloatingWindowKey::NoteImageViewer(self.view.entity_id())
    }

    pub(super) fn attached_mount(&self) -> Option<MountIdentity> {
        self.native.is_none().then_some(MountIdentity {
            generation: self.generation,
            session_epoch: 1,
        })
    }
}

struct ViewerImage {
    texture: Arc<RenderImage>,
    width: f32,
    height: f32,
}

impl ViewerImage {
    fn load(path: &Path) -> Option<Self> {
        let rgba = image::open(path).ok()?.into_rgba8();
        let (width, height) = rgba.dimensions();
        let pixels = screenshot_editor::bgra_for_render_image(&rgba)?;
        Some(Self {
            texture: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
            width: width as f32,
            height: height as f32,
        })
    }
}

struct NoteImageViewer {
    path: PathBuf,
    root: WeakEntity<RootWindow>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    scroll: ScrollHandle,
    popout: bool,
    zoom_control: Entity<SliderState>,
    zoom: f32,
    image: Option<ViewerImage>,
    loading: bool,
    error: Option<String>,
    _zoom_subscription: Subscription,
}

impl NoteImageViewer {
    fn new(path: PathBuf, root: WeakEntity<RootWindow>, cx: &mut Context<Self>) -> Self {
        let zoom_control = cx.new(|_| {
            SliderState::new()
                .min(0.1)
                .max(5.0)
                .step(0.01)
                .default_value(1.0)
        });
        let zoom_subscription = cx.subscribe(&zoom_control, |view, _, event, cx| {
            if let SliderEvent::Change(SliderValue::Single(zoom))
            | SliderEvent::Release(SliderValue::Single(zoom)) = event
            {
                view.zoom = *zoom;
                cx.notify();
            }
        });
        let source = path.clone();
        let load = cx
            .background_executor()
            .spawn(async move { ViewerImage::load(&source) });
        cx.spawn(async move |viewer, cx| {
            let image = load.await;
            let _ = viewer.update(cx, |viewer, cx| {
                viewer.image = image;
                viewer.loading = false;
                cx.notify();
            });
        })
        .detach();
        let focus = cx.focus_handle();
        Self {
            path,
            root,
            focus,
            resize_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            popout: false,
            zoom_control,
            zoom: 1.0,
            image: None,
            loading: true,
            error: None,
            _zoom_subscription: zoom_subscription,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .root
            .update(cx, |root, cx| {
                root.retire_note_image_viewer(&self.path, window, cx)
            })
            .unwrap_or(false)
            && self.popout
        {
            window.remove_window();
        }
    }
}

impl Render for NoteImageViewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("note-image-viewer")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .on_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    view.close(window, cx)
                }),
            )
            .child(
                Button::new("note-image-presentation")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .on_click(cx.listener(|view, _, window, cx| {
                        if !window.is_window_active() || window.has_active_dialog(cx) {
                            return;
                        }
                        let root = view.root.clone();
                        let path = view.path.clone();
                        let id = cx.entity_id();
                        window.defer(cx, move |window, app| {
                            let _ = root.update(app, |root, cx| {
                                root.rehost_note_image_viewer(&path, id, window, cx);
                            });
                        });
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Zoom")
                    .child(Slider::new(&self.zoom_control).w(px(140.0)))
                    .child(
                        Button::new("note-image-external")
                            .label("Open in Default Viewer")
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Err(error) = open::that(&view.path) {
                                    view.error = Some(format!("Could not open image: {error}"));
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("note-image-close")
                            .label("Close")
                            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                    ),
            )
            .children(self.error.as_ref().map(|error| div().child(error.clone())))
            .child(
                div()
                    .id("note-image-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children(self.image.as_ref().map(|image| {
                        img(image.texture.clone())
                            .w(px(image.width * self.zoom))
                            .h(px(image.height * self.zoom))
                            .flex_shrink_0()
                    }))
                    .when(self.image.is_none(), |content| {
                        content.child(if self.loading {
                            "Loading image…"
                        } else {
                            "Failed to load image"
                        })
                    }),
            )
    }
}

impl RootWindow {
    pub(super) fn note_image_viewer_session(&self, id: gpui::EntityId) -> Option<&Session> {
        self.note_image_viewers
            .values()
            .find(|session| session.view.entity_id() == id)
    }

    pub(super) fn focus_note_image_viewer(
        &self,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(session) = self.note_image_viewer_session(id) {
            let view = session.view.read(cx);
            if !view.focus.contains_focused(window, cx) && !view.resize_focus.is_focused(window) {
                view.focus.clone().focus(window, cx);
            }
        }
    }

    pub(super) fn note_image_viewer_owns_focus(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.note_image_viewer_session(id).is_some_and(|session| {
            let view = session.view.read(cx);
            view.focus.contains_focused(window, cx) || view.resize_focus.is_focused(window)
        })
    }

    pub(super) fn focus_note_image_resize(
        &self,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(session) = self.note_image_viewer_session(id) {
            session.view.read(cx).resize_focus.clone().focus(window, cx);
        }
    }

    pub(super) fn note_image_resize_focused(
        &self,
        id: gpui::EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.note_image_viewer_session(id)
            .is_some_and(|session| session.view.read(cx).resize_focus.is_focused(window))
    }

    fn retire_note_image_viewer(
        &mut self,
        path: &Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.note_image_viewers.get(path) else {
            return false;
        };
        let expected = session.native.or(self.root_window);
        if expected.map(|host| host.window_id()) != Some(window.window_handle().window_id()) {
            return false;
        }
        self.floating_workspace.retire(session.key());
        self.note_image_viewers.remove(path);
        cx.notify();
        true
    }

    fn native_note_image_viewer(
        &self,
        path: &Path,
        view: Entity<NoteImageViewer>,
        preferred: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) -> Result<AnyWindowHandle, String> {
        let title = image_title(path).to_owned();
        let root = cx.weak_entity();
        let close_path = path.to_owned();
        let (host, _) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(
                    size(px(preferred.width), px(preferred.height)),
                    cx,
                )),
                window_min_size: Some(size(px(MIN_SIZE.width), px(MIN_SIZE.height))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            move |window, app| {
                window.on_window_should_close(app, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        root.retire_note_image_viewer(&close_path, window, cx)
                    });
                    true
                });
                view.read(app).focus.clone().focus(window, app);
                view
            },
        )
        .map_err(|error| format!("Could not open image viewer: {error}"))?;
        Ok(host)
    }

    pub(super) fn open_note_image_viewer(
        &mut self,
        path: PathBuf,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(session) = self.note_image_viewers.get(&path) {
            if let Some(host) = session.native {
                if host
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
                {
                    return Ok(());
                }
                self.floating_workspace.retire(session.key());
                self.note_image_viewers.remove(&path);
            } else {
                let key = session.key();
                let view = session.view.clone();
                if let Some(root) = self.native_window
                    && current_foreground_identity() != Some(root.identity)
                {
                    activate_native_window(root)?;
                }
                self.floating_workspace.raise(key);
                let root_is_source = self.root_window.map(|root| root.window_id())
                    == Some(window.window_handle().window_id());
                if root_is_source {
                    view.read(cx).focus.clone().focus(window, cx);
                } else if let Some(root) = self.root_window {
                    let _ = root.update(cx, |_, window, app| {
                        view.read(app).focus.clone().focus(window, app)
                    });
                }
                cx.notify();
                return Ok(());
            }
        }
        if !path.is_file() {
            return Err(format!("Image not found: {}", path.display()));
        }
        if image::ImageFormat::from_path(&path).is_err() {
            return Err(format!("Unsupported image format: {}", path.display()));
        }
        let root = cx.weak_entity();
        let view = cx.new(|cx| NoteImageViewer::new(path.clone(), root, cx));
        let mut session = Session {
            view: view.clone(),
            native: None,
            generation: 1,
        };
        if popout {
            session.native =
                Some(self.native_note_image_viewer(&path, view.clone(), DEFAULT_SIZE, cx)?);
            view.update(cx, |view, cx| {
                view.popout = true;
                cx.notify();
            });
        } else if let Some(mount) = session.attached_mount() {
            self.floating_workspace.mount(session.key(), mount);
            view.read(cx).focus.clone().focus(window, cx);
        }
        self.note_image_viewers.insert(path, session);
        cx.notify();
        Ok(())
    }

    fn rehost_note_image_viewer(
        &mut self,
        path: &Path,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.note_image_viewers.get(path) else {
            return;
        };
        let expected = session.native.or(self.root_window);
        if session.view.entity_id() != id
            || !window.is_window_active()
            || self.restart_admission.is_fenced()
            || !checked_native_window(window)
                .ok()
                .flatten()
                .is_some_and(|native| {
                    native_window_is_valid(native)
                        && current_foreground_identity() == Some(native.identity)
                })
            || expected.map(|host| host.window_id()) != Some(window.window_handle().window_id())
        {
            return;
        }
        let view = session.view.clone();
        let key = session.key();
        let result = if session.native.is_none() {
            let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
            self.native_note_image_viewer(path, view.clone(), preferred, cx)
                .map(Some)
        } else if let Some(root) = self
            .native_window
            .filter(|_| self.root_visibility.visible.load(Ordering::Acquire))
        {
            activate_native_window(root).map(|()| None)
        } else {
            Err("Show the launcher before docking this Image Viewer.".into())
        };
        let native = match result {
            Ok(native) => native,
            Err(error) => {
                view.update(cx, |view, cx| {
                    view.error = Some(error);
                    cx.notify();
                });
                return;
            }
        };
        let Some(session) = self.note_image_viewers.get_mut(path) else {
            return;
        };
        session.native = native;
        session.generation = session.generation.wrapping_add(1).max(1);
        view.update(cx, |view, cx| {
            view.popout = native.is_some();
            view.error = None;
            cx.notify();
        });
        if let Some(mount) = session.attached_mount() {
            self.floating_workspace.mount(key, mount);
            if let Some(root) = self.root_window {
                let _ = root.update(cx, |_, window, app| {
                    view.read(app).focus.clone().focus(window, app)
                });
            }
            window.remove_window();
        } else {
            self.floating_workspace.unmount(key);
        }
        cx.notify();
    }

    pub(super) fn render_note_image_viewer(
        &mut self,
        id: gpui::EntityId,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let session = self.note_image_viewer_session(id)?;
        let mount = session.attached_mount()?;
        let key = session.key();
        let view = session.view.clone();
        let state = view.read(cx);
        let path = state.path.clone();
        let resize_focus = state.resize_focus.clone();
        let focused = state.focus.contains_focused(window, cx) || resize_focus.is_focused(window);
        let viewport = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(key, DEFAULT_SIZE);
        let fitted = self
            .floating_workspace
            .fitted_rect(key, preferred, viewport)?;
        let movement = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Move)?;
        let resizing = self
            .floating_workspace
            .reserve_capture(key, mount, PointerKind::Resize)?;
        let title = div()
            .id(("note-image-title", id))
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(
                Label::new(image_title(&path).to_owned()).text_size(px(metrics.heading_text_size)),
            );
        let title = div()
            .flex()
            .flex_shrink_0()
            .h(px(36.))
            .items_center()
            .px_2()
            .child(floating_workspace::pointer_region(
                title, movement, fitted, cx,
            ))
            .child(
                Button::new(("note-image-close-title", id))
                    .label("×")
                    .accessibility_label("Close Image Viewer")
                    .tab_stop(false)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.retire_note_image_viewer(&path, window, cx);
                    })),
            );
        let grip = div()
            .id(("note-image-resize", id))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .track_focus(&resize_focus)
            .tab_index(0)
            .role(Role::Button)
            .aria_label("Resize Image Viewer")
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
        Some(
            floating_workspace::floating_frame(
                SharedString::from(format!("note-image-viewer-{id}")),
                "Image Viewer",
                fitted,
                appearance::to_hsla(palette.panel_surface),
                appearance::to_hsla(if focused {
                    palette.focus
                } else {
                    palette.control_border
                }),
                metrics.corner_radius,
                title,
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(view)
                    .child(floating_workspace::pointer_region(
                        grip, resizing, fitted, cx,
                    )),
            )
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_workspace_window(key, mount, window, cx);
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

fn image_title(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Image")
}
#[cfg(test)]
mod tests {
    use super::ViewerImage;

    #[test]
    fn note_image_viewer_loads_full_size_png_and_rejects_corrupt_data() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("image.png");
        image::RgbaImage::new(641, 13).save(&path).unwrap();
        let image = ViewerImage::load(&path).unwrap();
        assert_eq!((image.width, image.height), (641.0, 13.0));
        std::fs::write(&path, b"corrupt").unwrap();
        assert!(ViewerImage::load(&path).is_none());
    }
}
