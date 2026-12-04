//! Retained preview of the current Note Editor draft on the shared print scene.

use super::*;
use gpui_kit::{RenderImage, img};
use multi_launcher::notes_markdown::{
    print_layout::{Orientation, PaginatedDocument, Paper, PrintSettings, raster::raster_page},
    publication::prepare_note_print_layout,
};

pub(super) struct PreviewHost {
    pub(super) window: AnyWindowHandle,
    pub(super) view: Entity<PrintPreview>,
}

struct VisiblePage {
    scene: Arc<PaginatedDocument>,
    page: usize,
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

pub(super) struct PrintPreview {
    owner: WeakEntity<NoteEditor>,
    source: Arc<str>,
    assets: PathBuf,
    date: String,
    settings: PrintSettings,
    request: Arc<AtomicU64>,
    page: Option<VisiblePage>,
    waiting: bool,
    error: Option<String>,
    zoom: Option<f32>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Drop for PrintPreview {
    fn drop(&mut self) {
        self.request.fetch_add(1, Ordering::AcqRel);
    }
}

impl PrintPreview {
    fn new(
        owner: WeakEntity<NoteEditor>,
        source: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            owner,
            source: Arc::from(source.as_str()),
            assets: note::notes_dir().join("assets"),
            date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            settings: PrintSettings::default(),
            request: Arc::new(AtomicU64::new(0)),
            page: None,
            waiting: false,
            error: None,
            zoom: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        };
        view.focus.focus(window, cx);
        view.prepare(cx);
        view
    }

    pub(super) fn replace_source(&mut self, source: SharedString, cx: &mut Context<Self>) {
        if self.source.as_ref() != source.as_str() {
            self.source = Arc::from(source.as_str());
            self.prepare(cx);
        }
    }

    fn prepare(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        self.start_page(0, None, cx);
    }

    fn start_page(
        &mut self,
        page: usize,
        scene: Option<Arc<PaginatedDocument>>,
        cx: &mut Context<Self>,
    ) {
        let expected = self.request.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let request = self.request.clone();
        let source = self.source.clone();
        let settings = self.settings.clone();
        let assets = self.assets.clone();
        let date = self.date.clone();
        self.waiting = true;
        self.error = None;
        let worker = cx.background_executor().spawn(async move {
            let cancelled = || request.load(Ordering::Acquire) != expected;
            let scene = match scene {
                Some(scene) => scene,
                None => Arc::new(
                    prepare_note_print_layout(&source, &assets, &settings, &date, cancelled)
                        .map_err(|error| error.to_string())?,
                ),
            };
            let raster =
                raster_page(&scene, page, 1.0, cancelled).map_err(|error| error.to_string())?;
            let rgba = image::RgbaImage::from_raw(raster.width, raster.height, raster.rgba)
                .ok_or("Invalid print raster.")?;
            let pixels = screenshot_editor::bgra_for_render_image(&rgba)
                .ok_or("Could not display the print raster.")?;
            Ok::<_, String>(VisiblePage {
                scene,
                page,
                image: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
                width: raster.width as f32,
                height: raster.height as f32,
            })
        });
        cx.spawn(async move |preview, cx| {
            let result = worker.await;
            let _ = preview.update(cx, |view, cx| {
                if view.request.load(Ordering::Acquire) != expected {
                    return;
                }
                view.waiting = false;
                match result {
                    Ok(page) => view.page = Some(page),
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn move_page(&mut self, relative: isize, cx: &mut Context<Self>) {
        let Some(current) = self.page.as_ref().filter(|_| !self.waiting) else {
            return;
        };
        let Some(next) = current.page.checked_add_signed(relative) else {
            return;
        };
        if next < current.scene.pages.len() {
            self.start_page(next, Some(current.scene.clone()), cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request.fetch_add(1, Ordering::AcqRel);
        let _ = self
            .owner
            .update(cx, |note, cx| note.forget_print_preview(window, cx));
        window.remove_window();
    }
}

impl Render for PrintPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let previous = self.page.as_ref().is_some_and(|page| page.page > 0);
        let next = self
            .page
            .as_ref()
            .is_some_and(|page| page.page + 1 < page.scene.pages.len());
        let summary = self.page.as_ref().map(|page| {
            format!(
                "Page {} of {} · {} warnings",
                page.page + 1,
                page.scene.pages.len(),
                page.scene.warnings.len(),
            )
        });
        let rendered = self.page.as_ref().map(|page| {
            let scale = self.zoom.unwrap_or_else(|| {
                ((f32::from(viewport.width) - 24.0) / page.width)
                    .min((f32::from(viewport.height) - 136.0) / page.height)
                    .clamp(0.05, 1.0)
            });
            img(page.image.clone())
                .w(px(page.width * scale))
                .h(px(page.height * scale))
                .flex_shrink_0()
        });
        div()
            .id("note-print-preview")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .gap_2()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    view.close(window, cx)
                }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(Label::new("Paper"))
                    .child(
                        Button::new("note-print-paper")
                            .label(if self.settings.paper == Paper::Letter {
                                "Letter"
                            } else {
                                "A4"
                            })
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.settings.paper = if view.settings.paper == Paper::Letter {
                                    Paper::A4
                                } else {
                                    Paper::Letter
                                };
                                view.prepare(cx);
                            })),
                    )
                    .child(Label::new("Orientation"))
                    .child(
                        Button::new("note-print-orientation")
                            .label(if self.settings.orientation == Orientation::Portrait {
                                "Portrait"
                            } else {
                                "Landscape"
                            })
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.settings.orientation =
                                    if view.settings.orientation == Orientation::Portrait {
                                        Orientation::Landscape
                                    } else {
                                        Orientation::Portrait
                                    };
                                view.prepare(cx);
                            })),
                    )
                    .child(
                        Button::new("note-print-close")
                            .label("Close")
                            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("note-print-previous")
                            .label("Previous")
                            .disabled(self.waiting || !previous)
                            .on_click(cx.listener(|view, _, _, cx| view.move_page(-1, cx))),
                    )
                    .child(
                        Button::new("note-print-next")
                            .label("Next")
                            .disabled(self.waiting || !next)
                            .on_click(cx.listener(|view, _, _, cx| view.move_page(1, cx))),
                    )
                    .child(
                        Button::new("note-print-fit")
                            .label("Fit")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.zoom = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("note-print-actual-size")
                            .label("100%")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.zoom = Some(1.0);
                                cx.notify();
                            })),
                    )
                    .children(summary.map(Label::new)),
            )
            .children(self.waiting.then(|| Label::new("Preparing preview…")))
            .children(self.error.clone().map(Label::new))
            .child(
                div()
                    .id("note-print-scroll")
                    .min_h(px(0.))
                    .flex_1()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children(rendered),
            )
    }
}

impl NoteEditor {
    pub(super) fn open_print_preview(
        &mut self,
        source: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(window, cx) || self.body.read(cx).value() != source {
            return;
        }
        if let Some(host) = &self.print_preview
            && host
                .window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let owner = cx.weak_entity();
        let result = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(820.), px(660.)), cx)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Export / Print".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            move |window, app| {
                let closing_owner = owner.clone();
                window.on_window_should_close(app, move |window, app| {
                    let _ =
                        closing_owner.update(app, |note, cx| note.forget_print_preview(window, cx));
                    true
                });
                app.new(|cx| PrintPreview::new(owner, source, window, cx))
            },
        );
        match result {
            Ok((window, view)) => self.print_preview = Some(PreviewHost { window, view }),
            Err(error) => self.message = Some(format!("Could not open Export / Print: {error}")),
        }
        cx.notify();
    }

    fn forget_print_preview(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self
            .print_preview
            .as_ref()
            .is_some_and(|host| host.window.window_id() == window.window_handle().window_id())
        {
            self.print_preview = None;
            cx.notify();
        }
    }

    pub(super) fn close_print_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.take_print_preview(cx) {
            let _ = host.update(cx, |_, window, _| window.remove_window());
        }
    }

    pub(super) fn take_print_preview(&mut self, cx: &mut Context<Self>) -> Option<AnyWindowHandle> {
        let host = self.print_preview.take()?;
        host.view.update(cx, |preview, _| {
            preview.request.fetch_add(1, Ordering::AcqRel);
        });
        Some(host.window)
    }
}

#[cfg(test)]
mod tests {
    use multi_launcher::notes_markdown::{
        print_layout::{Drawable, PrintSettings, raster::raster_page},
        publication::prepare_note_print_layout,
    };

    #[test]
    fn note_print_preview_layout_uses_live_source_and_note_assets() {
        let assets = tempfile::tempdir().unwrap();
        image::RgbaImage::new(12, 8)
            .save(assets.path().join("figure.png"))
            .unwrap();
        let source = "# Unsaved draft\n\n![Figure](assets/figure.png)";
        let scene = prepare_note_print_layout(
            source,
            assets.path(),
            &PrintSettings::default(),
            "2026-12-04",
            || false,
        )
        .unwrap();
        assert_eq!(scene.pages.len(), 1);
        let page = &scene.pages[0];
        assert!(page.drawables.iter().any(
            |item| matches!(item, Drawable::Text { text, .. } if text.contains("Unsaved draft"))
        ));
        assert!(
            page.drawables
                .iter()
                .any(|item| matches!(item, Drawable::Image { .. }))
        );
        let raster = raster_page(&scene, 0, 0.5, || false).unwrap();
        assert_eq!((raster.width, raster.height), (306, 396));
    }
}
