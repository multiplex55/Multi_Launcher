//! Shared retained Export / Print preview for Note Editor and Markdown Studio.

use super::*;
#[path = "note_editor_print_controls.rs"]
mod controls;
#[path = "note_editor_print_host.rs"]
mod host;
#[path = "note_editor_print_geometry.rs"]
mod geometry;
#[path = "note_editor_print_parent.rs"]
mod parent;
#[path = "note_editor_print_pdf.rs"]
mod pdf_output;
#[cfg(windows)]
#[path = "note_editor_print_printer.rs"]
mod printer_output;
use controls::LayoutControls;
use gpui_kit::component::input::NumberInput;
use gpui_kit::{RenderImage, img};
pub(in crate::gpui_frontend) use host::PreviewParent;
use multi_launcher::notes_markdown::{
    print_layout::{Orientation, PaginatedDocument, Paper, PrintSettings, raster::raster_page},
    publication::prepare_note_print_layout,
};
pub(in crate::gpui_frontend) use parent::{
    PrintAssets, PrintDraft, PrintParent, PrintParentContext, PrintParentRead,
};

use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};

pub(in crate::gpui_frontend) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 850.,
    height: 660.,
};
pub(in crate::gpui_frontend) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.,
    height: 380.,
};

#[derive(Clone, Copy)]
enum Presentation {
    Attached(AnyWindowHandle),
    Native(AnyWindowHandle),
}

impl Presentation {
    fn window(self) -> AnyWindowHandle {
        match self {
            Self::Attached(window) | Self::Native(window) => window,
        }
    }

    fn native(self) -> Option<AnyWindowHandle> {
        match self {
            Self::Native(window) => Some(window),
            Self::Attached(_) => None,
        }
    }
}

pub(in crate::gpui_frontend) struct PreviewHost {
    geometry: Option<geometry::PrintGeometry>,
    presentation: Presentation,
    generation: u64,
    pub(in crate::gpui_frontend) view: Entity<PrintPreview>,
    dock: Option<PendingDock>,
}

struct PendingDock {
    owner: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    target: AnyWindowHandle,
}

impl Drop for PendingDock {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

impl PreviewHost {
    pub(in crate::gpui_frontend) fn dock_matches(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.dock.as_ref().is_some_and(|dock| {
            dock.target.window_id() == window
                && receipt.is_current()
                && dock.receipt.matches(receipt)
        })
    }
    pub(in crate::gpui_frontend) fn native_window(&self) -> Option<AnyWindowHandle> {
        self.presentation.native()
    }

    fn key(&self) -> FloatingWindowKey {
        FloatingWindowKey::NotePrint(self.view.entity_id())
    }

    pub(in crate::gpui_frontend) fn attached_mount(&self) -> Option<MountIdentity> {
        self.native_window().is_none().then_some(MountIdentity {
            generation: self.generation,
            session_epoch: 1,
        })
    }

    fn accepts(&self, id: gpui::EntityId, generation: u64, window: WindowId) -> bool {
        self.view.entity_id() == id
            && self.generation == generation
            && self.presentation.window().window_id() == window
    }
}

struct OutputTicket {
    scene: Arc<PaginatedDocument>,
    source_path: Option<PathBuf>,
    revision: Arc<AtomicU64>,
    expected: u64,
    parent_revision: Arc<AtomicU64>,
    expected_parent: u64,
    mount: utility_mount::MountReceipt,
    native: NativeWindow,
    admission: Arc<RestartAdmission>,
}

impl OutputTicket {
    fn current(&self) -> bool {
        self.revision.load(Ordering::Acquire) == self.expected
            && self.parent_revision.load(Ordering::Acquire) == self.expected_parent
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && native_window_is_valid(self.native)
    }

    fn active_path(&self) -> Option<&std::path::Path> {
        self.source_path.as_deref()
    }
}

fn prepare_print_draft(
    source: &str,
    assets: &PrintAssets,
    settings: &PrintSettings,
    date: &str,
    mut cancelled: impl FnMut() -> bool,
) -> Result<PaginatedDocument, String> {
    use multi_launcher::notes_markdown::print_layout::paginate_with_assets;

    match assets {
        PrintAssets::Note(base) => {
            prepare_note_print_layout(source, base, settings, date, cancelled)
        }
        PrintAssets::Studio(base) => {
            let assets = multi_launcher::markdown_studio::StudioLocalAssets::load_for_print(
                base.as_deref(),
                source,
                &mut cancelled,
            );
            paginate_with_assets(source, settings, date, Some(&assets), cancelled)
        }
    }
    .map_err(|error| error.to_string())
}
struct VisiblePage {
    scene: Arc<PaginatedDocument>,
    page: usize,
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

pub(in crate::gpui_frontend) struct PrintPreview {
    owner: PrintParent,
    source: Arc<str>,
    assets: PrintAssets,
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
    resize_focus: FocusHandle,
    host_generation: u64,
    attached_extent: Option<PreferredWindowSize>,
    popout: bool,
    docking: bool,
    host_error: Option<String>,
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
    fn accepted_output_window(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<NativeWindow> {
        if self.docking || !window.is_window_active() || window.has_active_dialog(cx) {
            return None;
        }
        let native = checked_native_window(window).ok().flatten()?;
        if current_foreground_identity() != Some(native.identity) {
            return None;
        }
        self.owner
            .read(cx, |owner| {
                let parent = owner.print_context();
                let host = owner.print_host()?;
                if !parent.current()
                    || !host.accepts(
                        cx.entity_id(),
                        self.host_generation,
                        window.window_handle().window_id(),
                    )
                    || owner.print_draft(cx)?.source.as_str() != self.source.as_ref()
                {
                    return None;
                }
                if let Some(mount) = host.attached_mount() {
                    let root = parent.root.upgrade()?;
                    let root = root.read(cx);
                    if root.root_window != Some(host.presentation.window())
                        || root.floating_workspace.mounted_identity(host.key()) != Some(mount)
                        || root.floating_workspace.focused_window() != Some(host.key())
                        || !self.focus.contains_focused(window, cx)
                    {
                        return None;
                    }
                }
                Some(native)
            })
            .flatten()
    }

    fn output_ticket(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<OutputTicket> {
        if self.waiting || !self.output_idle() {
            return None;
        }
        let native = self.accepted_output_window(window, cx)?;
        self.owner
            .read(cx, |owner| {
                let parent = owner.print_context();
                let draft = owner.print_draft(cx)?;
                (draft.assets == self.assets).then_some(())?;
                Some(OutputTicket {
                    scene: self.page.as_ref()?.scene.clone(),
                    source_path: draft.path,
                    revision: self.output_revision.clone(),
                    expected: self.output_revision.load(Ordering::Acquire),
                    parent_revision: parent.revision.clone(),
                    expected_parent: parent.revision.load(Ordering::Acquire),
                    mount: parent.mount.clone(),
                    native,
                    admission: parent.admission.clone(),
                })
            })
            .flatten()
    }
    fn output_idle(&self) -> bool {
        #[cfg(windows)]
        if !self.printer.idle() {
            return false;
        }
        self.pdf.idle()
    }

    pub(in crate::gpui_frontend) fn invalidate_output(&mut self) {
        self.output_revision.fetch_add(1, Ordering::AcqRel);
        self.pdf.invalidate();
        #[cfg(windows)]
        self.printer.invalidate();
    }

    fn new(
        owner: PrintParent,
        draft: PrintDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let layout = LayoutControls::new(window, cx);
        let (zoom, zoom_subscription) = Self::make_zoom("100".into(), window, cx);
        let mut view = Self {
            owner,
            source: Arc::from(draft.source.as_str()),
            assets: draft.assets,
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
            resize_focus: cx.focus_handle(),
            host_generation: 1,
            attached_extent: None,
            popout: false,
            docking: false,
            host_error: None,
            review_cancel_focus: cx.focus_handle(),
            review_focus_pending: false,
            scroll: ScrollHandle::new(),
        };
        view.focus.focus(window, cx);
        view.prepare(cx);
        view
    }

    fn make_zoom(
        value: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let zoom = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value)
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
        (zoom, zoom_subscription)
    }

    fn rebind(
        &mut self,
        generation: u64,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_output();
        self.host_generation = generation;
        self.attached_extent = None;
        self.popout = popout;
        self.docking = false;
        self.host_error = None;
        self.layout = self.layout.rebind(window, cx);
        let text = self.zoom.read(cx).value();
        (self.zoom, self._zoom_subscription) = Self::make_zoom(text, window, cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn replace_source(
        &mut self,
        source: SharedString,
        cx: &mut Context<Self>,
    ) {
        if self.source.as_ref() != source.as_str() {
            self.source = Arc::from(source.as_str());
            self.prepare(cx);
        }
    }

    pub(in crate::gpui_frontend) fn replace_draft(
        &mut self,
        draft: PrintDraft,
        cx: &mut Context<Self>,
    ) {
        if self.source.as_ref() != draft.source.as_str() || self.assets != draft.assets {
            self.source = Arc::from(draft.source.as_str());
            self.assets = draft.assets;
            self.prepare(cx);
        } else {
            self.invalidate_output();
            cx.notify();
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
                None => Arc::new(prepare_print_draft(
                    &source, &assets, &settings, &date, cancelled,
                )?),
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
        let owner = self.owner.clone();
        let preview = cx.entity_id();
        let generation = self.host_generation;
        window.defer(cx, move |window, app| {
            owner.close_preview(preview, generation, window, app);
        });
    }

    fn rehost(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = checked_native_window(window).ok().flatten() else {
            return;
        };
        if self.docking
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || current_foreground_identity() != Some(source.identity)
            || !self.focus.contains_focused(window, cx)
        {
            return;
        }
        let owner = self.owner.clone();
        let preview = cx.entity_id();
        let generation = self.host_generation;
        window.defer(cx, move |window, app| {
            owner.rehost_preview(preview, generation, source, window, app);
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

fn print_viewport(scroll: &ScrollHandle) -> Option<(f32, f32)> {
    let bounds = scroll.bounds().size;
    let width = f32::from(bounds.width).floor();
    let height = f32::from(bounds.height).floor();
    (width > 0. && height > 0. && width.is_finite() && height.is_finite()).then_some((width, height))
}

fn print_fit_scale((width, height): (f32, f32), page: (f32, f32)) -> f32 {
    let fit = (width / page.0).min(height / page.1).clamp(f32::MIN_POSITIVE, 2.0);
    ((fit * 128.0).floor() / 128.0).max(fit.min(1.0 / 128.0))
}

fn print_fit_changed(rendered: f32, page: (f32, f32), measured: Option<(f32, f32)>) -> bool {
    measured.is_some_and(|extent| print_fit_scale(extent, page) != rendered)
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
        } else if self.review_focus_pending && self.accepted_output_window(window, cx).is_some() {
            self.review_focus_pending = false;
            self.review_cancel_focus.focus(window, cx);
        }
        #[cfg(windows)]
        let printer = Some(self.render_printer_controls(cx));
        #[cfg(not(windows))]
        let printer: Option<gpui::Div> = None;
        let viewport = self
            .attached_extent
            .map(|extent| size(px(extent.width), px(extent.height)))
            .unwrap_or_else(|| window.viewport_size());
        let settings_width = controls::settings_width(f32::from(viewport.width));
        let previous = self.page.as_ref().is_some_and(|page| page.page > 0);
        let next = self
            .page
            .as_ref()
            .is_some_and(|page| page.page + 1 < page.scene.pages.len());
        let summary = self.page.as_ref().map_or_else(
            || "Page preview".to_owned(),
            |page| format!("Page {} of {}", page.page + 1, page.scene.pages.len()),
        );
        let fitted = self.page.as_ref().filter(|_| self.fit).map(|page| {
            let dimensions = (page.width, page.height);
            let extent = print_viewport(&self.scroll).unwrap_or_else(|| (
                (f32::from(viewport.width) - settings_width - 48.).max(1.),
                (f32::from(viewport.height) - 136.).max(1.),
            ));
            (dimensions, print_fit_scale(extent, dimensions))
        });
        let rendered = self.page.as_ref().map(|page| {
            let scale = fitted.map_or(self.zoom_percent / 100., |(_, scale)| scale);
            img(page.image.clone())
                .w(px(page.width * scale))
                .h(px(page.height * scale))
                .flex_shrink_0()
        });
        // Scroll bounds are published during prepaint. Only request another
        // frame if wrapping or resizing actually changed the fitted scale.
        let measure = fitted.map(|(dimensions, scale)| {
            let owner = cx.weak_entity();
            let generation = self.host_generation;
            let scroll = self.scroll.clone();
            gpui::canvas(|_, _, _| (), move |_, _, window, app| {
                if print_fit_changed(scale, dimensions, print_viewport(&scroll)) {
                    window.defer(app, move |_, app| {
                        let _ = owner.update(app, |view, cx| {
                            if view.fit && view.host_generation == generation
                                && print_fit_changed(scale, dimensions, print_viewport(&view.scroll))
                            {
                                cx.notify();
                            }
                        });
                    });
                }
            }).absolute().inset_0()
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
                                        .enumerate()
                                        .map(|(index, warning)| {
                                            Label::new(warning.message.clone()).id(("print-warning", index))
                                        }),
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
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(
                        NumberInput::new(&self.zoom)
                            .accessibility_label("Zoom percent")
                            .disabled(self.fit)
                            .min_w(px(controls::NUMBER_MIN_WIDTH)),
                    )
                    .child(Label::new("%")),
            );
        div()
            .id(("note-print-preview", cx.entity_id()))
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
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_2()
                    .child(
                        Button::new("note-print-presentation")
                            .label(if self.popout { "Dock" } else { "Pop Out" })
                            .disabled(self.docking)
                            .on_click(cx.listener(|view, _, window, cx| view.rehost(window, cx))),
                    )
                    .child(
                        Button::new("note-print-close")
                            .label("Close")
                            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                    )
                    .child(self.render_pdf_controls(cx)),
            )
            .children(printer)
            .children(self.host_error.clone().map(|text| Label::new(text).id("print-host-error")))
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
                            .children(self.error.clone().map(|text| Label::new(text).id("print-layout-error")))
                            .child(
                                div()
                                    .id("note-print-scroll")
                                    .relative()
                                    .min_h(px(0.))
                                    .flex_1()
                                    .overflow_scroll()
                                    .track_scroll(&self.scroll)
                                    .children(rendered)
                                    .children(measure),
                            ),
                    ),
            )
    }
}
#[cfg(test)]
mod tests {
    use multi_launcher::notes_markdown::{
        print_layout::{Drawable, PrintSettings, raster::raster_page},
        publication::prepare_note_print_layout,
    };

    #[test]
    fn print_fit_settles_after_compact_controls_wrap() {
        use super::{print_fit_changed, print_fit_scale};
        let page = (612., 792.);
        let initial = print_fit_scale((240., 244.), page);
        let compact = (236., 92.);
        assert!(print_fit_changed(initial, page, Some(compact)));
        let scale = print_fit_scale(compact, page);
        assert!(scale * page.0 <= compact.0 && scale * page.1 <= compact.1);
        assert!(!print_fit_changed(scale, page, Some(compact)));
        assert!(!print_fit_changed(scale, page, Some((235., 92.))));
        assert!(!print_fit_changed(scale, page, None));
        assert!(print_fit_changed(scale, page, Some((480., 510.))));
    }

    #[test]
    fn studio_print_uses_current_source_and_resolves_only_from_its_document_base() {
        use super::{PrintAssets, prepare_print_draft};

        let workspace = tempfile::tempdir().unwrap();
        let base = workspace.path().join("document");
        std::fs::create_dir(&base).unwrap();
        let pixels = image_025::RgbaImage::from_pixel(2, 1, image_025::Rgba([10, 20, 30, 255]));
        pixels.save(base.join("figure.png")).unwrap();
        pixels.save(workspace.path().join("outside.png")).unwrap();
        let source = "# Current Studio draft\n\n![Inside](figure.png) ![Outside](../outside.png)";
        let settings = PrintSettings::default();
        let unsaved =
            prepare_print_draft(source, &PrintAssets::Studio(None), &settings, "", || false)
                .expect("an unsaved Studio document remains printable");
        assert!(unsaved.pages.iter().flat_map(|page| &page.drawables).any(|item| {
            matches!(item, Drawable::Text { text, .. } if text.contains("Current Studio draft"))
        }));
        assert!(
            !unsaved
                .pages
                .iter()
                .flat_map(|page| &page.drawables)
                .any(|item| { matches!(item, Drawable::Image { .. }) })
        );

        #[cfg(windows)]
        {
            let saved = prepare_print_draft(
                source,
                &PrintAssets::Studio(Some(base)),
                &settings,
                "",
                || false,
            )
            .unwrap();
            assert_eq!(
                saved
                    .pages
                    .iter()
                    .flat_map(|page| &page.drawables)
                    .filter(|item| matches!(item, Drawable::Image { .. }))
                    .count(),
                1,
            );
        }
    }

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
