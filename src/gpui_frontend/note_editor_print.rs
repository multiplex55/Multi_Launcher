//! Retained preview of the current Note Editor draft on the shared print scene.

use super::*;
#[path = "note_editor_print_controls.rs"]
mod controls;
#[path = "note_editor_print_pdf.rs"]
mod pdf_output;
#[cfg(windows)]
#[path = "note_editor_print_printer.rs"]
mod printer_output;
use controls::LayoutControls;
use gpui_kit::component::input::NumberInput;
use gpui_kit::{RenderImage, img};
use multi_launcher::notes_markdown::{
    print_layout::{Orientation, PaginatedDocument, Paper, PrintSettings, raster::raster_page},
    publication::prepare_note_print_layout,
};

pub(super) struct PreviewHost {
    pub(super) window: AnyWindowHandle,
    pub(super) view: Entity<PrintPreview>,
}

struct OutputTicket {
    scene: Arc<PaginatedDocument>,
    source_path: PathBuf,
    revision: Arc<AtomicU64>,
    expected: u64,
    note_revision: Arc<AtomicU64>,
    expected_note: u64,
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    admission: Arc<RestartAdmission>,
}

impl OutputTicket {
    fn current(&self) -> bool {
        self.revision.load(Ordering::Acquire) == self.expected
            && self.note_revision.load(Ordering::Acquire) == self.expected_note
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && native_window_is_valid(self.native)
    }

    fn active_path(&self) -> Option<&std::path::Path> {
        (!self.source_path.as_os_str().is_empty()).then_some(self.source_path.as_path())
    }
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
    layout: LayoutControls,
    settings: Option<PrintSettings>,
    request: Arc<AtomicU64>,
    page: Option<VisiblePage>,
    waiting: bool,
    error: Option<String>,
    fit: bool,
    zoom: Entity<InputState>,
    zoom_percent: f32,
    _zoom_subscription: Subscription,
    warnings_expanded: bool,
    output_revision: Arc<AtomicU64>,
    pdf: pdf_output::Output,
    #[cfg(windows)]
    printer: printer_output::Output,
    focus: FocusHandle,
    review_cancel_focus: FocusHandle,
    review_focus_pending: bool,
    scroll: ScrollHandle,
}

impl Drop for PrintPreview {
    fn drop(&mut self) {
        self.request.fetch_add(1, Ordering::AcqRel);
        self.invalidate_output();
    }
}

impl PrintPreview {
    fn output_ticket(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<OutputTicket> {
        if self.waiting
            || !self.output_idle()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return None;
        }
        let native = checked_native_window(window).ok().flatten()?;
        if current_foreground_identity() != Some(native.identity) {
            return None;
        }
        let owner = self.owner.upgrade()?;
        let note = owner.read(cx);
        if !note.open
            || note.pending
            || note.transition_pending
            || note.admission.is_fenced()
            || note
                .print_preview
                .as_ref()
                .is_none_or(|host| host.window.window_id() != window.window_handle().window_id())
            || note.body.read(cx).value().as_str() != self.source.as_ref()
        {
            return None;
        }
        Some(OutputTicket {
            scene: self.page.as_ref()?.scene.clone(),
            source_path: note.note.path.clone(),
            revision: self.output_revision.clone(),
            expected: self.output_revision.load(Ordering::Acquire),
            note_revision: note.link_revision.clone(),
            expected_note: note.link_revision.load(Ordering::Acquire),
            mount: note.mount.clone(),
            native,
            admission: note.admission.clone(),
        })
    }

    fn output_idle(&self) -> bool {
        #[cfg(windows)]
        if !self.printer.idle() {
            return false;
        }
        self.pdf.idle()
    }

    fn invalidate_output(&mut self) {
        self.output_revision.fetch_add(1, Ordering::AcqRel);
        self.pdf.invalidate();
        #[cfg(windows)]
        self.printer.invalidate();
    }

    fn new(
        owner: WeakEntity<NoteEditor>,
        source: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let layout = LayoutControls::new(window, cx);
        let zoom = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("100")
                .min(20.)
                .max(300.)
                .step(5.)
        });
        let zoom_subscription = cx.subscribe(&zoom, |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Ok(value) = input.read(cx).value().trim().parse::<f32>()
                && (20.0..=300.0).contains(&value)
            {
                view.zoom_percent = value;
                cx.notify();
            }
        });
        let mut view = Self {
            owner,
            source: Arc::from(source.as_str()),
            assets: note::notes_dir().join("assets"),
            date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            layout,
            settings: None,
            request: Arc::new(AtomicU64::new(0)),
            page: None,
            waiting: false,
            error: None,
            fit: true,
            zoom,
            zoom_percent: 100.,
            _zoom_subscription: zoom_subscription,
            warnings_expanded: false,
            output_revision: Arc::new(AtomicU64::new(0)),
            pdf: pdf_output::Output::default(),
            #[cfg(windows)]
            printer: printer_output::Output::default(),
            focus: cx.focus_handle(),
            review_cancel_focus: cx.focus_handle(),
            review_focus_pending: false,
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
        self.invalidate_output();
        self.page = None;
        self.settings = match self.layout.settings(cx) {
            Ok(settings) => Some(settings),
            Err(error) => {
                self.request.fetch_add(1, Ordering::AcqRel);
                self.waiting = false;
                self.error = Some(error);
                cx.notify();
                None
            }
        };
        self.start_page(0, None, cx);
    }

    fn layout_changed(&mut self, cx: &mut Context<Self>) {
        let settings = self.layout.settings(cx);
        if self.settings.as_ref() != settings.as_ref().ok() || settings.is_err() {
            self.prepare(cx);
        } else {
            cx.notify();
        }
    }

    fn start_page(
        &mut self,
        page: usize,
        scene: Option<Arc<PaginatedDocument>>,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let expected = self.request.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let request = self.request.clone();
        let source = self.source.clone();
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
            let geometry = &scene
                .pages
                .get(page)
                .ok_or("Print page is unavailable.")?
                .geometry;
            let (width, height) = (geometry.width, geometry.height);
            let rgba = image::RgbaImage::from_raw(raster.width, raster.height, raster.rgba)
                .ok_or("Invalid print raster.")?;
            let pixels = screenshot_editor::bgra_for_render_image(&rgba)
                .ok_or("Could not display the print raster.")?;
            Ok::<_, String>(VisiblePage {
                scene,
                page,
                image: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
                width,
                height,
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
        self.invalidate_output();
        self.request.fetch_add(1, Ordering::AcqRel);
        let owner = self.owner.clone();
        let preview = cx.entity_id();
        window.defer(cx, move |window, app| {
            let accepted = owner.update(app, |note, cx| {
                if note.print_preview.as_ref().is_some_and(|host| {
                    host.view.entity_id() == preview
                        && host.window.window_id() == window.window_handle().window_id()
                }) {
                    note.take_print_preview(cx);
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if matches!(accepted, Ok(true) | Err(_)) {
                window.remove_window();
            }
        });
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cancelled = self.pdf.cancel_review();
        #[cfg(windows)]
        let cancelled = self.printer.cancel_review() || cancelled;
        if cancelled {
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }
}

impl Render for PrintPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pdf.retire_stale_review();
        #[cfg(windows)]
        self.printer.retire_stale_review();
        let reviewing = self.pdf.reviewing();
        #[cfg(windows)]
        let reviewing = self.printer.reviewing() || reviewing;
        if !reviewing {
            self.review_focus_pending = false;
        } else if self.review_focus_pending && window.is_window_active() {
            self.review_focus_pending = false;
            self.review_cancel_focus.focus(window, cx);
        }
        #[cfg(windows)]
        let printer = Some(self.render_printer_controls(cx));
        #[cfg(not(windows))]
        let printer: Option<gpui::Div> = None;
        let viewport = window.viewport_size();
        let settings_width = ((f32::from(viewport.width) - 16.0) / 2.0).clamp(210.0, 310.0);
        let previous = self.page.as_ref().is_some_and(|page| page.page > 0);
        let next = self
            .page
            .as_ref()
            .is_some_and(|page| page.page + 1 < page.scene.pages.len());
        let summary = self.page.as_ref().map_or_else(
            || "Page preview".to_owned(),
            |page| format!("Page {} of {}", page.page + 1, page.scene.pages.len()),
        );
        let rendered = self.page.as_ref().map(|page| {
            let scale = if self.fit {
                let width = (f32::from(viewport.width) - settings_width - 48.0).max(120.0);
                let height = (f32::from(viewport.height) - 136.0).max(120.0);
                let fit = (width / page.width)
                    .min(height / page.height)
                    .clamp(f32::MIN_POSITIVE, 2.0);
                ((fit * 128.0).floor() / 128.0).max(fit.min(1.0 / 128.0))
            } else {
                self.zoom_percent / 100.0
            };
            img(page.image.clone())
                .w(px(page.width * scale))
                .h(px(page.height * scale))
                .flex_shrink_0()
        });
        let warnings = self
            .page
            .as_ref()
            .filter(|page| !page.scene.warnings.is_empty())
            .map(|page| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        Button::new("print-warning-toggle")
                            .small()
                            .label(format!("Warnings ({})", page.scene.warnings.len()))
                            .selected(self.warnings_expanded)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.warnings_expanded = !view.warnings_expanded;
                                cx.notify();
                            })),
                    )
                    .when(self.warnings_expanded, |panel| {
                        panel.child(
                            div()
                                .id("print-warnings")
                                .max_h(px(98.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(
                                    page.scene
                                        .warnings
                                        .iter()
                                        .map(|warning| Label::new(warning.message.clone())),
                                ),
                        )
                    })
            });
        let fit_owner = cx.weak_entity();
        let page_controls = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(
                Button::new("note-print-previous")
                    .label("Previous")
                    .disabled(self.waiting || !previous)
                    .on_click(cx.listener(|view, _, _, cx| view.move_page(-1, cx))),
            )
            .child(Label::new(summary))
            .child(
                Button::new("note-print-next")
                    .label("Next")
                    .disabled(self.waiting || !next)
                    .on_click(cx.listener(|view, _, _, cx| view.move_page(1, cx))),
            )
            .child(
                Checkbox::new("note-print-fit")
                    .checked(self.fit)
                    .accessibility_label("Fit page")
                    .on_change(move |state, _, _, app| {
                        let _ = fit_owner.update(app, |view, cx| {
                            view.fit = state == CheckboxState::Checked;
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                CheckboxIndicator::new()
                                    .checked(self.fit)
                                    .size(px(16.))
                                    .border_1()
                                    .child(if self.fit { "✓" } else { "" }),
                            )
                            .child(Label::new("Fit page")),
                    ),
            )
            .child(
                NumberInput::new(&self.zoom)
                    .accessibility_label("Zoom percent")
                    .disabled(self.fit)
                    .w(px(76.)),
            )
            .child(Label::new("%"));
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
                    view.escape(window, cx)
                }),
            )
            .child(
                Button::new("note-print-close")
                    .label("Close")
                    .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
            )
            .child(self.render_pdf_controls(cx))
            .children(printer)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_3()
                    .child(self.layout.render(settings_width, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.))
                            .min_w(px(0.))
                            .gap_2()
                            .child(page_controls)
                            .children(warnings)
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
                            ),
                    ),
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
            self.take_print_preview(cx);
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
            preview.invalidate_output();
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
