use super::*;
use multi_launcher::diagram::{
    VisualCopyDestination, DrawioExportDestination, DrawioExportResult, DrawioImportResult, DrawioImportSource,
    DrawioReport, DrawioWireError, VisualScene, export_drawio_scene, import_drawio_xml, same_export_destination,
};
use std::path::Path;

#[derive(Clone)]
struct ExportScope {
    token: Arc<()>,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: NativeWindow,
    document: RenderDocumentIdentity,
    kind: DiagramAuthoringKind,
    revision: u64,
    importing: bool,
}

impl ExportScope {
    fn current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        studio.open && self.mount.is_current() && studio.mount.matches(&self.mount)
            && studio.mounted(self.host, studio.popout) && studio.native == Some(self.native)
            && studio.identity == self.document && !studio.pending() && !studio.admission.is_fenced()
            && studio.document.as_ref().and_then(document_revision) == Some((self.kind, self.revision))
            && studio.document.as_ref().and_then(DiagramDocumentController::session).is_none_or(|session| {
                let source = studio.source.read(cx);
                !source.has_active_composition() && source.value().as_str() == session.draft()
            })
    }

    fn same_receipt(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.token, &other.token)
    }
}

fn document_revision(document: &DiagramDocumentController) -> Option<(DiagramAuthoringKind, u64)> {
    let kind = document.authoring_kind()?;
    let revision = document.visual_revision().or_else(|| document.session().map(|session| session.revision()))?;
    Some((kind, revision))
}

enum Review {
    Ready(Arc<DrawioExportResult>),
    Import { source: Arc<DrawioImportSource>, candidate: Arc<DrawioImportResult>, copy: Option<PublishedDrawioFile> },
    Unsupported(DrawioReport),
}

#[derive(Clone)]
enum Publication {
    Export(Arc<DrawioExportResult>),
    Copy { source: Arc<DrawioImportSource>, candidate: Arc<DrawioImportResult> },
}

impl Publication {
    fn matches(&self, review: &Review) -> bool {
        match (self, review) {
            (Self::Export(expected), Review::Ready(candidate)) => Arc::ptr_eq(expected, candidate),
            (Self::Copy { source, candidate }, Review::Import { source: actual_source, candidate: actual_candidate, copy: None }) => {
                Arc::ptr_eq(source, actual_source) && Arc::ptr_eq(candidate, actual_candidate)
            }
            _ => false,
        }
    }
}

fn review_import(source: DrawioImportSource, bytes: &[u8]) -> Result<Review, String> {
    match import_drawio_xml(bytes) {
        Ok(result) => {
            Ok(Review::Import { source: Arc::new(source), candidate: Arc::new(result), copy: None })
        }
        Err(DrawioWireError::UnsupportedContent(report)) => Ok(Review::Unsupported(report)),
        Err(error) => Err(error.to_string()),
    }
}

fn review_scene(scene: &VisualScene) -> Result<Review, String> {
    match export_drawio_scene(scene) {
        Ok(result) if result.report.total_issues == 0 && result.report.issues.is_empty() && !result.bytes.is_empty() => {
            Ok(Review::Ready(Arc::new(result)))
        }
        Ok(result) => Ok(Review::Unsupported(result.report)),
        Err(DrawioWireError::UnsupportedContent(report)) => Ok(Review::Unsupported(report)),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Default)]
pub(super) struct ExportWorkflow {
    active: Option<Arc<AtomicBool>>,
    review: Option<(ExportScope, Review)>,
}

impl ExportWorkflow {
    pub(super) fn running(&self) -> bool { self.active.is_some() }

    pub(super) fn retire(&mut self) {
        if let Some(active) = &self.active { active.store(true, Ordering::Release); }
        self.review = None;
    }

    fn complete(&mut self, token: &Arc<AtomicBool>) -> bool {
        if self.active.as_ref().is_none_or(|active| !Arc::ptr_eq(active, token)) { return false; }
        self.active = None;
        true
    }
}

impl DiagramStudio {
    pub(super) fn retire_stale_drawio_export(&mut self, cx: &App) {
        if self.drawio_export.review.as_ref().is_some_and(|(scope, _)| !scope.current(self, cx)) {
            self.drawio_export.retire();
        }
    }

    pub(super) fn drawio_controls(&self, mermaid: bool, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let running = self.drawio_export.running();
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let disabled = locked || self.visual.template_interaction_blocked() || self.drawio_export.review.is_some()
            || mermaid && self.source.read(cx).has_active_composition();
        let mut controls = div().flex().gap_1();
        if running {
            return controls.child(Button::new("diagram-drawio-cancel").label("Cancel draw.io work")
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.mount.matches(&mount) || studio.identity != identity || !studio.input_owner_current(window, cx) { return; }
                    studio.drawio_export.retire();
                    studio.message = Some("Canceling draw.io work…".into());
                    cx.notify();
                })));
        }
        let revision = self.document.as_ref().and_then(document_revision);
        for (id, title, importing) in [
            ("diagram-drawio-import", "Import draw.io…", true),
            ("diagram-drawio-export", "Export draw.io…", false),
        ] {
            if mermaid && !importing { continue; }
            let mount = mount.clone();
            let identity = identity.clone();
            controls = controls.child(self.jump.button(Button::new(id).label(title).disabled(disabled)
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if !studio.mount.matches(&mount) || studio.identity != identity || window.has_active_prompt()
                        || !studio.input_owner_current(window, cx)
                        || studio.document.as_ref().and_then(document_revision) != revision
                    { return; }
                    studio.prepare_drawio_review(importing, window, cx);
                })), id, title, if importing { 24 } else { 25 }, !disabled, cx));
        }
        controls
    }

    pub(super) fn drawio_export_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let (scope, review) = self.drawio_export.review.as_ref()?;
        let mut panel = div().flex().flex_col().gap_1().child(Label::new(if scope.importing {
            "Review draw.io import"
        } else { "Review draw.io export" }));
        let report = match review {
            Review::Unsupported(report) => Some((report, true)),
            Review::Import { candidate, .. } if candidate.report.total_issues > 0 => Some((&candidate.report, false)),
            _ => None,
        };
        if let Some((report, unsupported)) = report {
            let reasons = report.issues.iter().enumerate().map(|(index, issue)| {
                Label::new(issue.source_id.as_ref().map_or_else(|| issue.property.to_owned(), |id| format!("{id} — {}", issue.property)))
                    .id(("diagram-drawio-issue", index))
            });
            let explanation = if unsupported {
                format!("{} unsupported properties. No file can be created.", report.total_issues)
            } else {
                format!("{} import notes", report.total_issues)
            };
            panel = panel.child(Label::new(explanation))
                .child(div().id("diagram-drawio-issues").flex().flex_col().max_h(px(120.)).overflow_y_scroll().children(reasons));
        }
        let scope = scope.clone();
        let close_scope = scope.clone();
        let open_scope = scope.clone();
        let mut open_copy = None;
        let choice = match review {
            Review::Ready(candidate) => {
                panel = panel.child(Label::new(format!("Complete export of the committed visual scene ({} bytes).", candidate.bytes.len())));
                Some(("diagram-drawio-publish", "Save .drawio…", Publication::Export(candidate.clone())))
            }
            Review::Import { source, candidate, copy } => {
                panel = panel.child(Label::new(format!("Reviewed {} ({} objects).", source.path().display(), candidate.document.scene().objects.len())));
                if let Some(copy) = copy {
                    panel = panel.child(Label::new(format!("Created {}", copy.path().display())));
                    open_copy = Some(copy.clone());
                    None
                } else {
                    Some(("diagram-drawio-create-copy", "Create Visual copy…", Publication::Copy { source: source.clone(), candidate: candidate.clone() }))
                }
            }
            Review::Unsupported(_) => None,
        };
        let actions = div().flex().gap_1()
            .when_some(choice, |actions, (id, title, publication)| {
                actions.child(Button::new(id).label(title)
                    .disabled(locked || self.visual.template_interaction_blocked())
                    .on_click(cx.listener(move |studio, _, window, cx| studio.publish_drawio_review(&scope, &publication, window, cx))))
            })
            .when_some(open_copy, |actions, copy| {
                actions.child(Button::new("diagram-drawio-open-copy").label("Open Visual copy")
                    .disabled(locked || self.visual.template_interaction_blocked())
                    .on_click(cx.listener(move |studio, _, window, cx| {
                        if !window.has_active_prompt() && open_scope.current(studio, cx)
                            && studio.drawio_export.review.as_ref().is_some_and(|(scope, review)| {
                                scope.same_receipt(&open_scope) && matches!(review, Review::Import { copy: Some(current), .. } if current == &copy)
                            })
                        {
                            studio.file_action_with_reviewed_copy(FileAction::Open, Some(copy.clone()), window, cx);
                        }
                    })))
            })
            .child(Button::new("diagram-drawio-dismiss-review").label("Dismiss review").disabled(self.drawio_export.running())
                .on_click(cx.listener(move |studio, _, window, cx| {
                    if studio.input_owner_current(window, cx)
                        && studio.drawio_export.review.as_ref().is_some_and(|(scope, _)| scope.same_receipt(&close_scope))
                    {
                        studio.drawio_export.retire();
                        studio.message = None;
                        cx.notify();
                    }
                })));
        Some(panel.child(actions))
    }

    fn prepare_drawio_review(&mut self, importing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.pending() || self.visual.template_interaction_blocked() || self.drawio_export.review.is_some() {
            return;
        }
        if importing && (self.source.read(cx).has_active_composition() || !self.sync_source(cx)) { return; }
        let (Some(native), Some(document)) = (self.native, self.document.as_ref()) else { return; };
        let Some((kind, revision)) = document_revision(document) else { return; };
        let scene = if importing { None } else { document.visual_scene().cloned() };
        if !importing && scene.is_none() { return; }
        let picker = importing.then(|| {
            let mut picker = rfd::FileDialog::new().set_parent(&*window).add_filter("draw.io diagram", &["drawio"]);
            if let Some(directory) = document.path().and_then(Path::parent) { picker = picker.set_directory(directory); }
            picker
        });
        let Some(permit) = self.admission.admit() else { return; };
        let scope = ExportScope { token: Arc::new(()), mount: self.mount.clone(), host: window.window_handle().window_id(), native, document: self.identity.clone(), kind, revision, importing };
        let host = self.host;
        let token = Arc::new(AtomicBool::new(false));
        let worker_token = token.clone();
        let worker_mount = scope.mount.clone();
        let admission = self.admission.clone();
        self.drawio_export.active = Some(token.clone());
        self.message = Some("Preparing draw.io review…".into());
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native)
                && !worker_token.load(Ordering::Acquire) && !admission.is_fenced();
            let result = (|| {
                if !current() { return Ok(None); }
                if let Some(picker) = picker {
                    if current_foreground_identity() != Some(native.identity) { return Ok(None); }
                    let Some(path) = picker.pick_file().filter(|_| current()) else { return Ok(None); };
                    let (source, bytes) = DrawioImportSource::read(&path)?;
                    if !current() { return Ok(None); }
                    review_import(source, &bytes).map(Some)
                } else if let Some(scene) = scene {
                    review_scene(&scene).map(Some)
                } else {
                    Ok(None)
                }
            })();
            (result, permit)
        });
        cx.spawn(async move |view, cx| {
            let (review, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.drawio_export.complete(&token) { return; }
                    if scope.current(studio, cx) {
                        studio.message = None;
                        if !token.load(Ordering::Acquire) && !window.has_active_prompt() && !window.has_active_dialog(cx) {
                            match review {
                                Ok(Some(review)) => studio.drawio_export.review = Some((scope, review)),
                                Err(error) => studio.message = Some(error),
                                Ok(None) => {}
                            }
                        }
                    }
                    cx.notify();
                });
            });
        }).detach();
        cx.notify();
    }

    fn publish_drawio_review(&mut self, scope: &ExportScope, publication: &Publication, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.visual.template_interaction_blocked() || window.has_active_prompt()
            || !scope.current(self, cx) || !self.input_owner_current(window, cx)
            || !self.drawio_export.review.as_ref().is_some_and(|(current, review)| {
                current.same_receipt(scope) && publication.matches(review)
            })
        { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let native_path = self.document.as_ref().and_then(DiagramDocumentController::path).map(Path::to_path_buf);
        let mut picker = rfd::FileDialog::new().set_parent(&*window);
        match publication {
            Publication::Export(_) => {
                let stem = native_path.as_deref().and_then(Path::file_stem).and_then(|name| name.to_str()).unwrap_or("diagram");
                picker = picker.add_filter("draw.io diagram", &["drawio"]).set_file_name(format!("{stem}.drawio"));
                if let Some(directory) = native_path.as_deref().and_then(Path::parent) { picker = picker.set_directory(directory); }
            }
            Publication::Copy { source, .. } => {
                let stem = source.path().file_stem().and_then(|name| name.to_str()).unwrap_or("drawio");
                picker = picker.add_filter("Diagram Studio document", &[NATIVE_EXTENSION]).set_file_name(format!("{stem}-imported.mld"));
                if let Some(directory) = source.path().parent() { picker = picker.set_directory(directory); }
            }
        }
        let scope = scope.clone();
        let worker_mount = scope.mount.clone();
        let native = scope.native;
        let host = self.host;
        let token = Arc::new(AtomicBool::new(false));
        let worker_token = token.clone();
        let admission = self.admission.clone();
        let publication = publication.clone();
        let worker_publication = publication.clone();
        self.drawio_export.active = Some(token.clone());
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native)
                && !worker_token.load(Ordering::Acquire) && !admission.is_fenced();
            let staged = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                let staged = match worker_publication {
                    Publication::Export(candidate) => {
                        let destination = DrawioExportDestination::prepare(&path, native_path.as_deref())?;
                        if !current() { return Ok(None); }
                        Some(destination.stage_reviewed(&candidate)?)
                    }
                    Publication::Copy { source, candidate } => {
                        let destination = VisualCopyDestination::prepare_drawio_copy(&path, &source, native_path.as_deref())?;
                        if !current() { return Ok(None); }
                        destination.stage_if_current(&candidate.document, &current)?
                    }
                };
                Ok(staged.filter(|_| current()))
            })();
            (staged, permit)
        });
        cx.spawn(async move |view, cx| {
            let (staged, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.drawio_export.complete(&token) { return; }
                    let current = scope.current(studio, cx) && native_window_is_valid(native)
                        && !window.has_active_prompt() && !window.has_active_dialog(cx)
                        && studio.drawio_export.review.as_ref().is_some_and(|(current, review)| {
                            current.same_receipt(&scope) && publication.matches(review)
                        });
                    if current && !token.load(Ordering::Acquire) {
                        match staged {
                            Ok(Some(staged)) => {
                                let native = studio.document.as_ref().and_then(DiagramDocumentController::path);
                                let checked = match &publication {
                                    Publication::Copy { source, .. } => source.check_copy_destination(staged.path(), native),
                                    Publication::Export(_) => {
                                        native.map_or(Ok(()), |native| match same_export_destination(native, staged.path()) {
                                            Ok(false) => Ok(()),
                                            Ok(true) => Err("Cannot export over the active native Diagram document.".into()),
                                            Err(error) => Err(error.to_string()),
                                        })
                                    }
                                };
                                match checked.and_then(|()| staged.publish()) {
                                    Ok(published) => {
                                        match &mut studio.drawio_export.review {
                                            Some((_, Review::Import { copy, .. })) => {
                                                studio.message = Some(format!("Created a reviewed Visual copy at {}.", published.path().display()));
                                                *copy = Some(published);
                                            }
                                            _ => {
                                                studio.drawio_export.review = None;
                                                studio.message = Some(format!("Published draw.io file to {}.", published.path().display()));
                                            }
                                        }
                                    }
                                    Err(error) => studio.message = Some(error),
                                }
                            }
                            Ok(None) => {}
                            Err(error) => studio.message = Some(error),
                        }
                    } else if token.load(Ordering::Acquire) && scope.current(studio, cx) {
                        studio.message = None;
                    }
                    cx.notify();
                });
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{DrawioImportSource, ExportWorkflow, Publication, Review, review_import, review_scene};
    use multi_launcher::diagram::{
        DEFAULT_LAYER_ID, VisualDiagramDocument, VisualObjectDraft, VisualObjectKind, VisualOperation,
        VisualPrimitiveShape, VisualStyle, VisualTransform,
    };
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

    #[test]
    fn drawio_review_exposes_complete_bytes_only_for_supported_scene() {
        let mut document = VisualDiagramDocument::new();
        assert!(matches!(review_scene(document.scene()), Ok(Review::Ready(result)) if !result.bytes.is_empty()));
        document.apply_transaction(&[VisualOperation::AddObject(VisualObjectDraft {
            layer_id: DEFAULT_LAYER_ID,
            transform: VisualTransform::default(),
            style: VisualStyle::default(),
            kind: VisualObjectKind::Primitive { shape: VisualPrimitiveShape::Cylinder },
        })]).unwrap();
        assert!(matches!(review_scene(document.scene()), Ok(Review::Unsupported(report))
            if report.issues.iter().any(|issue| issue.property == "primitive-shape-not-supported")));
    }

    #[test]
    fn drawio_cancel_keeps_worker_slot_until_same_operation_retires() {
        let token = Arc::new(AtomicBool::new(false));
        let mut workflow = ExportWorkflow { active: Some(token.clone()), review: None };
        workflow.retire();
        assert!(token.load(Ordering::Acquire));
        assert!(workflow.running());
        assert!(!workflow.complete(&Arc::new(AtomicBool::new(false))));
        assert!(workflow.complete(&token));
        assert!(!workflow.running());
    }

    #[test]
    fn drawio_import_review_copy_action_is_bound_to_the_exact_candidate_and_uncopied_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.drawio");
        let xml = multi_launcher::diagram::export_drawio_xml(&VisualDiagramDocument::new()).unwrap().bytes;
        std::fs::write(&path, xml).unwrap();
        let (source, bytes) = DrawioImportSource::read(&path).unwrap();
        let mut review = review_import(source, &bytes).unwrap();
        let Review::Import { source, candidate, .. } = &review else { panic!("Expected supported import") };
        assert!(candidate.report.issues.iter().any(|issue| issue.property == "page-name-not-retained"));
        let action = Publication::Copy { source: source.clone(), candidate: candidate.clone() };
        assert!(action.matches(&review));
        let (source, bytes) = DrawioImportSource::read(&path).unwrap();
        assert!(!action.matches(&review_import(source, &bytes).unwrap()));
        let Review::Import { copy, .. } = &mut review else { unreachable!() };
        let Publication::Copy { source, candidate } = &action else { unreachable!() };
        let receipt = multi_launcher::diagram::VisualCopyDestination::prepare_drawio_copy(&dir.path().join("copy.mld"), source, None)
            .unwrap().stage_if_current(&candidate.document, || true).unwrap().unwrap().publish().unwrap();
        *copy = Some(receipt);
        assert!(!action.matches(&review));
    }

    #[test]
    fn drawio_import_review_has_no_candidate_for_unsupported_shape() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsupported.drawio");
        let xml = br#"<mxGraphModel><root><mxCell id="0"/><mxCell id="layer" parent="0"/><mxCell id="bad-lane" parent="layer" vertex="1" style="swimlane;startSize=40;"><mxGeometry x="0" y="0" width="100" height="100" as="geometry"/></mxCell></root></mxGraphModel>"#;
        std::fs::write(&path, xml).unwrap();
        let (source, bytes) = DrawioImportSource::read(&path).unwrap();
        assert!(matches!(review_import(source, &bytes), Ok(Review::Unsupported(report))
            if report.issues.iter().any(|issue| issue.source_id.as_deref() == Some("bad-lane"))));
    }
}
