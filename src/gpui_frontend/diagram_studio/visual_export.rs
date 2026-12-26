use super::*;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use multi_launcher::diagram::{
    DiagramExportFormat, DiagramVisualExportOptions, DiagramVisualSnapshot, VisualColor,
    prepare_visual_image_destination, project_visual_scene, same_export_destination, visual_export_warning_summary,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct VisualExport {
    options: DiagramVisualExportOptions,
    color: Entity<ColorPickerState>,
    _color_subscription: Subscription,
    running: Option<Arc<AtomicBool>>,
}

fn picker_color(color: Option<VisualColor>) -> Hsla {
    let color = color.unwrap_or(VisualColor::rgba(255, 255, 255, 255));
    Rgba {
        r: f32::from(color.red) / 255.,
        g: f32::from(color.green) / 255.,
        b: f32::from(color.blue) / 255.,
        a: f32::from(color.alpha) / 255.,
    }.into()
}

impl VisualExport {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiagramStudio>) -> Self {
        let options = DiagramVisualExportOptions::default();
        let (color, subscription) = Self::bind_color(options.background, window, cx);
        Self { options, color, _color_subscription: subscription, running: None }
    }

    fn bind_color(initial: Option<VisualColor>, window: &mut Window, cx: &mut Context<DiagramStudio>) -> (Entity<ColorPickerState>, Subscription) {
        let color = cx.new(|cx| ColorPickerState::new(window, cx).default_value(picker_color(initial)));
        let subscription = cx.subscribe_in(&color, window, |studio, source, event: &ColorPickerEvent, window, cx| {
            if source.entity_id() != studio.visual_export.color.entity_id()
                || studio.busy() || studio.pending() || studio.visual.template_interaction_blocked()
                || !studio.input_owner_current(window, cx)
            {
                return;
            }
            let ColorPickerEvent::Change(color) = event;
            studio.visual_export.options.background = color.map(|color| {
                let color = Rgba::from(color);
                let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
                VisualColor::rgba(channel(color.r), channel(color.g), channel(color.b), channel(color.a))
            });
            cx.notify();
        });
        (color, subscription)
    }

    pub(super) fn running(&self) -> bool { self.running.is_some() }

    pub(super) fn cancel(&mut self) {
        if let Some(running) = &self.running { running.store(true, Ordering::Release); }
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Export(DiagramExportFormat),
    Scale(f64),
    Background(Option<VisualColor>),
}

impl DiagramStudio {
    pub(super) fn rebind_visual_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (color, subscription) = VisualExport::bind_color(self.visual_export.options.background, window, cx);
        self.visual_export.color = color;
        self.visual_export._color_subscription = subscription;
    }

    pub(super) fn visual_export_color_focused(&self, window: &Window, cx: &App) -> bool {
        self.visual_export.color.read(cx).hex_input().focus_handle(cx).is_focused(window)
    }

    pub(super) fn visual_export_controls(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let mut controls = div().flex().items_center().gap_1();
        if self.visual_export.running() {
            return controls.child(Button::new("diagram-cancel-visual-export").label("Cancel export")
                .on_click(cx.listener(|studio, _, window, cx| {
                    if studio.input_owner_current(window, cx) {
                        studio.visual_export.cancel();
                        studio.message = Some("Canceling visual export…".into());
                        cx.notify();
                    }
                })));
        }
        let locked = locked || self.visual.template_interaction_blocked();
        let options = self.visual_export.options;
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let revision = self.document.as_ref().and_then(DiagramDocumentController::visual_revision);
        let owner = cx.weak_entity();
        controls = controls.child(Button::new("diagram-visual-export").label("Export image").disabled(locked)
            .dropdown_menu(move |mut menu, _, _| {
                let choices = [
                    ("Export SVG…", Choice::Export(DiagramExportFormat::Svg)),
                    ("Export PNG…", Choice::Export(DiagramExportFormat::Png)),
                    ("Image scale 0.5×", Choice::Scale(0.5)),
                    ("Image scale 1×", Choice::Scale(1.)),
                    ("Image scale 1.5×", Choice::Scale(1.5)),
                    ("Image scale 2×", Choice::Scale(2.)),
                    ("Transparent background", Choice::Background(None)),
                    ("White background", Choice::Background(Some(VisualColor::rgba(255, 255, 255, 255)))),
                    ("Charcoal background", Choice::Background(Some(VisualColor::rgba(34, 39, 46, 255)))),
                ];
                for (label, choice) in choices {
                    let owner = owner.clone();
                    let mount = mount.clone();
                    let identity = identity.clone();
                    let checked = match choice {
                        Choice::Export(_) => false,
                        Choice::Scale(scale) => options.scale == scale,
                        Choice::Background(color) => options.background == color,
                    };
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, window, app| {
                        let owner = owner.clone();
                        let mount = mount.clone();
                        let identity = identity.clone();
                        window.defer(app, move |window, app| {
                            let _ = owner.update(app, |studio, cx| {
                                if !studio.mount.matches(&mount) || studio.identity != identity || studio.busy()
                                    || studio.pending() || !studio.input_owner_current(window, cx)
                                    || studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) != revision
                                    || studio.visual.template_interaction_blocked()
                                {
                                    return;
                                }
                                match choice {
                                    Choice::Export(format) => studio.start_visual_image_export(format, window, cx),
                                    Choice::Scale(scale) => studio.visual_export.options.scale = scale,
                                    Choice::Background(color) => {
                                        studio.visual_export.options.background = color;
                                        studio.visual_export.color.update(cx, |picker, cx| picker.set_value(picker_color(color), window, cx));
                                    }
                                }
                                cx.notify();
                            });
                        });
                    }));
                }
                menu
            }));
        if !locked {
            controls = controls.child(ColorPicker::new(&self.visual_export.color)
                .label("Custom background").accessibility_label("Custom image export background"));
        }
        controls
    }

    fn start_visual_image_export(&mut self, format: DiagramExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return; };
        let Some(document) = self.document.as_ref() else { return; };
        let (Some(revision), Some(scene)) = (document.visual_revision(), document.visual_scene()) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let native_path = document.path().map(Path::to_path_buf);
        let scene = scene.clone();
        let options = self.visual_export.options;
        let extension = format.extension();
        let format_name = if format == DiagramExportFormat::Svg { "SVG image" } else { "PNG image" };
        let stem = native_path.as_deref().and_then(Path::file_stem).and_then(|stem| stem.to_str()).unwrap_or("diagram");
        let mut picker = rfd::FileDialog::new().set_parent(&*window).add_filter(format_name, &[extension])
            .set_file_name(format!("{stem}.{extension}"));
        if let Some(directory) = native_path.as_deref().and_then(Path::parent) { picker = picker.set_directory(directory); }
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let identity = self.identity.clone();
        let host = self.host;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let admission = self.admission.clone();
        self.visual_export.running = Some(cancel.clone());
        self.message = Some(format!("Exporting {format_name}…"));
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native)
                && !worker_cancel.load(Ordering::Acquire) && !admission.is_fenced();
            let staged = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                let destination = prepare_visual_image_destination(format, &path, native_path.as_deref())?;
                if !current() { return Ok(None); }
                let projection = project_visual_scene(&scene).map_err(|error| error.to_string())?;
                if !current() { return Ok(None); }
                let snapshot = DiagramVisualSnapshot::capture(revision, Arc::new(projection));
                let staged = destination.stage_if_current(snapshot, format, options, &current)?;
                Ok(staged.filter(|_| current()))
            })();
            (staged, permit)
        });
        cx.spawn(async move |view, cx| {
            let (staged, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if studio.visual_export.running.as_ref().is_none_or(|active| !Arc::ptr_eq(active, &cancel)) { return; }
                    studio.visual_export.running = None;
                    let current = studio.open && mount.is_current() && studio.mount.matches(&mount)
                        && studio.identity == identity && studio.native == Some(native)
                        && studio.mounted(window.window_handle().window_id(), studio.popout)
                        && native_window_is_valid(native) && !studio.admission.is_fenced() && !studio.pending()
                        && studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == Some(revision);
                    if current {
                        studio.message = if cancel.load(Ordering::Acquire) { None } else {
                            match staged {
                                Ok(Some(image)) if image.revision == revision => Some(publish_visual_image(image, format_name, studio.document.as_ref().and_then(DiagramDocumentController::path))),
                                Ok(_) => None,
                                Err(error) => Some(error),
                            }
                        };
                    }
                    cx.notify();
                });
            });
        }).detach();
        cx.notify();
    }
}

fn publish_visual_image(image: multi_launcher::diagram::StagedVisualImage, format: &str, native: Option<&Path>) -> String {
    let target = image.destination().to_path_buf();
    if let Some(native) = native {
        match same_export_destination(native, &target) {
            Ok(true) => return format!("Cannot export over the active native Diagram document: {}", target.display()),
            Err(error) => return format!("Could not resolve the export destination {}: {error}", target.display()),
            Ok(false) => {}
        }
    }
    let size = image.dimensions.map_or_else(String::new, |(width, height)| format!(" ({width}×{height})"));
    let warnings = visual_export_warning_summary(image.warnings);
    let warning_text = if warnings.is_empty() { String::new() } else { format!(" · {warnings}") };
    match image.publish() {
        Ok(()) => format!("Exported {format} to {}{size}{warning_text}.", target.display()),
        Err(error) => error,
    }
}
