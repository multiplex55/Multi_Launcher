//! Retained full-size viewer for images activated from the Note Editor.

use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::{RenderImage, img};
use std::path::{Path, PathBuf};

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
    zoom_control: Entity<SliderState>,
    zoom: f32,
    image: Option<ViewerImage>,
    loading: bool,
    error: Option<String>,
    _zoom_subscription: Subscription,
}

impl NoteImageViewer {
    fn new(
        path: PathBuf,
        root: WeakEntity<RootWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
        focus.focus(window, cx);
        Self {
            path,
            root,
            focus,
            zoom_control,
            zoom: 1.0,
            image: None,
            loading: true,
            error: None,
            _zoom_subscription: zoom_subscription,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, _| {
            root.retire_note_image_viewer(&self.path, window)
        });
        window.remove_window();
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
    fn retire_note_image_viewer(&mut self, path: &Path, window: &Window) {
        if self
            .note_image_viewers
            .get(path)
            .is_some_and(|host| host.window_id() == window.window_handle().window_id())
        {
            self.note_image_viewers.remove(path);
        }
    }

    pub(super) fn open_note_image_viewer(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(host) = self.note_image_viewers.get(&path) {
            if host
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return Ok(());
            }
            self.note_image_viewers.remove(&path);
        }
        if !path.is_file() {
            return Err(format!("Image not found: {}", path.display()));
        }
        if image::ImageFormat::from_path(&path).is_err() {
            return Err(format!("Unsupported image format: {}", path.display()));
        }
        let title = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Image")
            .to_owned();
        let root = cx.weak_entity();
        let source = path.clone();
        let (host, _) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(620.0), px(480.0)), cx)),
                window_min_size: Some(size(px(200.0), px(160.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            move |window, app| {
                let close_root = root.clone();
                let close_path = source.clone();
                window.on_window_should_close(app, move |window, app| {
                    let _ = close_root.update(app, |root, _| {
                        root.retire_note_image_viewer(&close_path, window)
                    });
                    true
                });
                app.new(|cx| NoteImageViewer::new(source, root, window, cx))
            },
        )
        .map_err(|error| format!("Could not open image viewer: {error}"))?;
        self.note_image_viewers.insert(path, host);
        Ok(())
    }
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
