use super::*;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use multi_launcher::diagram::{
    DiagramExportFormat, DiagramImageSnapshot, DiagramRenderOutput, DiagramRenderedImageSnapshot, DiagramSession, DiagramSourceSnapshot,
    DiagramVisualExportOptions, DiagramVisualSnapshot, MermaidVisualCopySnapshot, SceneMetrics,
    StagedDiagramExport, StagedDrawioExport, VisualColor, VisualCopyDestination, VisualScene,
    generic_preview_family, prepare_diagram_export_destination, project_visual_scene, same_export_destination, visual_export_warning_summary,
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
pub(super) enum Choice {
    Export(DiagramExportFormat),
    Scale(f64),
    Background(Option<VisualColor>),
}

enum ExportInput {
    Source(DiagramSourceSnapshot),
    StructuredMermaid(DiagramImageSnapshot),
    RenderedMermaid(DiagramRenderedImageSnapshot),
    Visual { scene: VisualScene, options: DiagramVisualExportOptions },
    MermaidCopy(MermaidVisualCopySnapshot),
}

#[derive(Clone, Copy)]
enum ExportRequest {
    File(DiagramExportFormat),
    MermaidCopy,
}

enum StagedOutput {
    Export(StagedDiagramExport),
    Copy(StagedDrawioExport),
}

fn capture_mermaid_image(
    session: &DiagramSession,
    accepted_generic: impl FnOnce() -> Option<Arc<DiagramRenderOutput>>,
) -> Result<ExportInput, String> {
    if let Some(family) = generic_preview_family(session.draft()) {
        let Some(output) = accepted_generic() else { return Err("The current Mermaid render is not ready for image export.".into()); };
        if output.family != family {
            return Err("The current Mermaid render does not match the active source family.".into());
        }
        return Ok(ExportInput::RenderedMermaid(DiagramRenderedImageSnapshot::capture(session.revision(), output)));
    }
    DiagramImageSnapshot::capture(session, SceneMetrics::default())
        .map(ExportInput::StructuredMermaid).map_err(|error| error.to_string())
}

fn source_receipt_current(revision: u64, current_revision: u64, draft: &str, field: &str, composing: bool) -> bool {
    !composing && revision == current_revision && draft == field
}

#[derive(Clone)]
pub(super) struct ExportReceipt {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    revision: Option<u64>,
    source_revision: Option<u64>,
    mermaid: bool,
    options: DiagramVisualExportOptions,
}

fn export_choices(mermaid: bool, options: DiagramVisualExportOptions) -> impl Iterator<Item = (&'static str, Choice, bool)> {
    [
        ("Export SVG…", Choice::Export(DiagramExportFormat::Svg)),
        ("Export PNG…", Choice::Export(DiagramExportFormat::Png)),
        ("Image scale 0.5×", Choice::Scale(0.5)),
        ("Image scale 1×", Choice::Scale(1.)),
        ("Image scale 1.5×", Choice::Scale(1.5)),
        ("Image scale 2×", Choice::Scale(2.)),
        ("Transparent background", Choice::Background(None)),
        ("White background", Choice::Background(Some(VisualColor::rgba(255, 255, 255, 255)))),
        ("Charcoal background", Choice::Background(Some(VisualColor::rgba(34, 39, 46, 255)))),
    ].into_iter().filter_map(move |(label, choice)| {
        if mermaid && matches!(choice, Choice::Background(_)) { return None; }
        let checked = match choice {
            Choice::Export(_) => false,
            Choice::Scale(scale) => options.scale == scale,
            Choice::Background(color) => options.background == color,
        };
        Some((label, choice, checked))
    })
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

    pub(super) fn export_controls(&self, mermaid: bool, locked: bool, cx: &Context<Self>) -> impl IntoElement {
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
        if mermaid {
            let source_mount = mount.clone();
            let source_identity = identity.clone();
            controls = controls.child(self.jump.button(Button::new("diagram-export-mermaid-source").label("Export Mermaid source…")
                .disabled(locked || self.source.read(cx).has_active_composition())
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if studio.mount.matches(&source_mount) && studio.identity == source_identity && !studio.busy() && !studio.pending()
                        && !window.has_active_prompt() && !studio.source.read(cx).has_active_composition()
                        && studio.input_owner_current(window, cx) && studio.sync_source(cx)
                    {
                        studio.start_export(DiagramExportFormat::Mermaid, window, cx);
                    }
                })), "export-source", "Export Mermaid source", 19, !locked && !self.source.read(cx).has_active_composition(), cx));
        }
        let receipt = ExportReceipt {
            mount: self.mount.clone(), identity: self.identity.clone(),
            revision: self.document.as_ref().and_then(DiagramDocumentController::visual_revision),
            source_revision: self.document.as_ref().and_then(DiagramDocumentController::session).map(DiagramSession::revision),
            mermaid, options,
        };
        let enabled = !locked && !(mermaid && self.source.read(cx).has_active_composition());
        let items = export_choices(mermaid, options).map(|(label, choice, checked)| {
            super::popup_jump::Item::action(label,
                super::popup_jump::Command::Export(choice, receipt.clone()), true, checked)
        }).collect();
        controls = controls.child(self.diagram_picker_button(
            super::popup_jump::Menu::Export, "Export image".into(), items, !enabled, cx,
        ));
        if !locked && !mermaid {
            controls = controls.child(ColorPicker::new(&self.visual_export.color)
                .label("Custom background").accessibility_label("Custom image export background"));
        }
        controls
    }

    pub(super) fn apply_export_choice(&mut self, choice: Choice, receipt: &ExportReceipt,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.mount.matches(&receipt.mount) || self.identity != receipt.identity || self.busy()
            || self.pending() || !self.input_owner_current(window, cx) || window.has_active_prompt()
            || self.visual.template_interaction_blocked() || self.visual_export.options != receipt.options
            || !receipt.mermaid && self.document.as_ref().and_then(DiagramDocumentController::visual_revision) != receipt.revision
            || receipt.mermaid && (self.source.read(cx).has_active_composition()
                || self.document.as_ref().and_then(DiagramDocumentController::session).map(DiagramSession::revision) != receipt.source_revision)
        { return; }
        match choice {
            Choice::Export(format) => {
                if !receipt.mermaid || self.sync_source(cx) { self.start_export(format, window, cx); }
            }
            Choice::Scale(scale) => self.visual_export.options.scale = scale,
            Choice::Background(color) if !receipt.mermaid => {
                self.visual_export.options.background = color;
                self.visual_export.color.update(cx, |picker, cx| picker.set_value(picker_color(color), window, cx));
            }
            Choice::Background(_) => return,
        }
        cx.notify();
    }

    fn start_export(&mut self, format: DiagramExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        self.start_export_request(ExportRequest::File(format), window, cx);
    }

    pub(super) fn start_mermaid_visual_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_export_request(ExportRequest::MermaidCopy, window, cx);
    }

    fn start_export_request(&mut self, request: ExportRequest, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_prompt() || self.source.read(cx).has_active_composition()
        {
            return;
        }
        let Some(native) = self.native else { return; };
        let Some(document) = self.document.as_ref() else { return; };
        let (revision, input, expected_preview) = match request {
            ExportRequest::MermaidCopy => {
                let Some(session) = document.session() else { return; };
                let snapshot = match MermaidVisualCopySnapshot::capture(session) {
                    Ok(snapshot) => snapshot,
                    Err(error) => {
                        self.message = Some(format!("Could not prepare a Visual copy: {error}"));
                        cx.notify();
                        return;
                    }
                };
                (snapshot.revision(), ExportInput::MermaidCopy(snapshot), None)
            }
            ExportRequest::File(DiagramExportFormat::Mermaid) => {
                let Some(session) = document.session() else { return; };
                let snapshot = DiagramSourceSnapshot::capture(session);
                (snapshot.revision(), ExportInput::Source(snapshot), None)
            }
            ExportRequest::File(DiagramExportFormat::Svg | DiagramExportFormat::Png) if document.session().is_some() => {
                let Some(session) = document.session() else { return; };
                let revision = session.revision();
                let Some(key) = self.mermaid_preview_key(revision) else { return; };
                let input = match capture_mermaid_image(session, || self.preview.accepted_image(&key).flatten()) {
                    Ok(input) => input,
                    Err(error) => {
                        self.message = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let generic = matches!(input, ExportInput::RenderedMermaid(_));
                (revision, input, Some((key, generic)))
            }
            ExportRequest::File(DiagramExportFormat::Svg | DiagramExportFormat::Png) => {
                let (Some(revision), Some(scene)) = (document.visual_revision(), document.visual_scene()) else { return; };
                (revision, ExportInput::Visual { scene: scene.clone(), options: self.visual_export.options }, None)
            }
        };
        let Some(permit) = self.admission.admit() else { return; };
        let native_path = document.path().map(Path::to_path_buf);
        let scale = self.visual_export.options.scale;
        let (extension, format_name, suffix) = match request {
            ExportRequest::File(DiagramExportFormat::Mermaid) => ("mmd", "Mermaid source", ""),
            ExportRequest::File(DiagramExportFormat::Svg) => ("svg", "SVG image", ""),
            ExportRequest::File(DiagramExportFormat::Png) => ("png", "PNG image", ""),
            ExportRequest::MermaidCopy => (NATIVE_EXTENSION, "Visual copy", "-visual"),
        };
        let stem = native_path.as_deref().and_then(Path::file_stem).and_then(|stem| stem.to_str()).unwrap_or("diagram");
        let mut picker = rfd::FileDialog::new().set_parent(&*window).add_filter(format_name, &[extension])
            .set_file_name(format!("{stem}{suffix}.{extension}"));
        if let Some(directory) = native_path.as_deref().and_then(Path::parent) { picker = picker.set_directory(directory); }
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let identity = self.identity.clone();
        let host = self.host;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let admission = self.admission.clone();
        self.visual_export.running = Some(cancel.clone());
        self.message = Some(match request {
            ExportRequest::MermaidCopy => "Preparing a Visual copy…".into(),
            ExportRequest::File(_) => format!("Exporting {format_name}…"),
        });
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native)
                && !worker_cancel.load(Ordering::Acquire) && !admission.is_fenced();
            let staged = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let input = match input {
                    ExportInput::MermaidCopy(snapshot) => {
                        let document = snapshot.convert().map_err(|error| format!("Could not prepare a Visual copy: {error}"))?;
                        if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                        let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                        let destination = VisualCopyDestination::prepare_mermaid_copy(&path, native_path.as_deref())?;
                        if !current() { return Ok(None); }
                        return destination.stage_if_current(&document, &current).map(|staged| staged.filter(|_| current()).map(StagedOutput::Copy));
                    }
                    input => input,
                };
                let ExportRequest::File(format) = request else { return Ok(None); };
                let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                let destination = prepare_diagram_export_destination(format, &path, native_path.as_deref())?;
                if !current() { return Ok(None); }
                let staged = match input {
                    ExportInput::Source(snapshot) => destination.stage_source_if_current(snapshot, &current)?,
                    ExportInput::StructuredMermaid(snapshot) => destination.stage_structured_mermaid_if_current(snapshot, format, scale, &current)?,
                    ExportInput::RenderedMermaid(snapshot) => destination.stage_rendered_mermaid_if_current(snapshot, format, scale, &current)?,
                    ExportInput::Visual { scene, options } => {
                        let projection = project_visual_scene(&scene).map_err(|error| error.to_string())?;
                        if !current() { return Ok(None); }
                        let snapshot = DiagramVisualSnapshot::capture(revision, Arc::new(projection));
                        destination.stage_if_current(snapshot, format, options, &current)?
                    }
                    ExportInput::MermaidCopy(_) => return Ok(None),
                };
                Ok(staged.filter(|_| current()).map(StagedOutput::Export))
            })();
            (staged, permit)
        });
        cx.spawn(async move |view, cx| {
            let (staged, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if studio.visual_export.running.as_ref().is_none_or(|active| !Arc::ptr_eq(active, &cancel)) { return; }
                    studio.visual_export.running = None;
                    let source_current = || studio.document.as_ref().and_then(DiagramDocumentController::session).is_some_and(|session| {
                        let source = studio.source.read(cx);
                        source_receipt_current(revision, session.revision(), session.draft(), source.value().as_str(), source.has_active_composition())
                    });
                    let document_current = if let Some((expected, generic)) = &expected_preview {
                        source_current() && studio.mermaid_preview_key(revision).as_ref() == Some(expected)
                            && (!*generic || studio.preview.accepted_image(expected).flatten().is_some())
                    } else if matches!(request, ExportRequest::File(DiagramExportFormat::Mermaid) | ExportRequest::MermaidCopy) {
                        source_current()
                    } else {
                        studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == Some(revision)
                    };
                    let current = studio.open && mount.is_current() && studio.mount.matches(&mount)
                        && studio.identity == identity && studio.native == Some(native)
                        && studio.mounted(window.window_handle().window_id(), studio.popout)
                        && native_window_is_valid(native) && !studio.admission.is_fenced() && !studio.pending()
                        && !window.has_active_prompt() && !window.has_active_dialog(cx)
                        && document_current;
                    if current {
                        studio.message = if cancel.load(Ordering::Acquire) { None } else {
                            match staged {
                                Ok(Some(StagedOutput::Export(image))) if image.revision == revision => Some(publish_export(image, format_name, studio.document.as_ref().and_then(DiagramDocumentController::path))),
                                Ok(Some(StagedOutput::Copy(copy))) => Some(publish_mermaid_copy(copy, studio.document.as_ref().and_then(DiagramDocumentController::path))),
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

fn publish_mermaid_copy(copy: StagedDrawioExport, native: Option<&Path>) -> String {
    if let Some(native) = native {
        match same_export_destination(native, copy.path()) {
            Ok(true) => return format!("The copy destination aliases the active Diagram document: {}", copy.path().display()),
            Err(error) => return error.to_string(),
            Ok(false) => {}
        }
    }
    match copy.publish() {
        Ok(copy) => format!("Created a Visual copy at {}. The Mermaid document remains active.", copy.path().display()),
        Err(error) => error,
    }
}

fn publish_export(image: multi_launcher::diagram::StagedDiagramExport, format: &str, native: Option<&Path>) -> String {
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

#[cfg(test)]
mod tests {
    use super::{Choice, DiagramSession, DiagramVisualExportOptions, ExportInput, VisualColor, capture_mermaid_image, export_choices, source_receipt_current};

    #[::core::prelude::v1::test]
    fn export_menu_keeps_choices_and_checks_scoped_to_the_active_document_kind() {
        let options = DiagramVisualExportOptions {
            scale: 1.5,
            background: Some(VisualColor::rgba(255, 255, 255, 255)),
        };
        let visual: Vec<_> = export_choices(false, options).collect();
        let mermaid: Vec<_> = export_choices(true, options).collect();
        assert_eq!(visual.len(), 9);
        assert_eq!(mermaid.len(), 6);
        assert!(visual.iter().any(|(_, choice, checked)| *checked && matches!(choice, Choice::Scale(scale) if *scale == 1.5)));
        assert!(visual.iter().any(|(_, choice, checked)| *checked && matches!(choice, Choice::Background(Some(_)))));
        assert!(!mermaid.iter().any(|(_, choice, _)| matches!(choice, Choice::Background(_))));
        assert_eq!(mermaid.iter().filter(|(_, _, checked)| *checked).count(), 1);
        assert!(visual.iter().filter(|(_, choice, _)| matches!(choice, Choice::Export(_))).count() == 2);
    }

    #[test]
    fn source_export_receipt_rejects_composition_stale_revision_and_different_bytes() {
        assert!(source_receipt_current(4, 4, "図\r\n", "図\r\n", false));
        assert!(!source_receipt_current(4, 4, "図\r\n", "図\r\n", true));
        assert!(!source_receipt_current(4, 5, "図\r\n", "図\r\n", false));
        assert!(!source_receipt_current(4, 4, "図\r\n", "図\n", false));
    }

    #[test]
    fn same_frame_structural_edit_captures_current_image_while_generic_waits() {
        let mut session = DiagramSession::new();
        session.replace_source("flowchart TD\n  A[\"Original\"] --> B").unwrap();
        let initial = session.revision();
        session.replace_source("flowchart TD\n  A[\"ExactCurrent\"] --> B").unwrap();
        let captured = capture_mermaid_image(&session, || panic!("Structural capture does not wait on the renderer")).unwrap();
        let ExportInput::StructuredMermaid(snapshot) = captured else { panic!("Expected structural snapshot") };
        assert_ne!(snapshot.revision(), initial);
        assert_eq!(snapshot.revision(), session.revision());
        let svg = snapshot.encode_svg(1.).unwrap();
        assert!(std::str::from_utf8(svg.bytes()).unwrap().contains("ExactCurrent"));
        session.replace_source("flowchart TD\n  A[Unquoted] --> B").unwrap();
        assert!(capture_mermaid_image(&session, || panic!("Invalid structural source must never use stale renderer output")).is_err());
        session.replace_source("timeline\n  title RequiresRender\n  2025 : Start").unwrap();
        assert!(matches!(capture_mermaid_image(&session, || None), Err(error) if error.contains("not ready")));
    }
}
