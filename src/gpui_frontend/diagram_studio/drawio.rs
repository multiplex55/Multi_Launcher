use super::*;
use multi_launcher::diagram::{
    DrawioExportDestination, DrawioExportResult, DrawioReport, DrawioWireError, VisualScene,
    export_drawio_scene, same_export_destination,
};
use std::path::Path;

#[derive(Clone)]
struct ExportScope {
    token: Arc<()>,
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: NativeWindow,
    document: RenderDocumentIdentity,
    revision: u64,
}

impl ExportScope {
    fn current(&self, studio: &DiagramStudio) -> bool {
        studio.open && self.mount.is_current() && studio.mount.matches(&self.mount)
            && studio.mounted(self.host, studio.popout) && studio.native == Some(self.native)
            && studio.identity == self.document && !studio.pending() && !studio.admission.is_fenced()
            && studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == Some(self.revision)
    }

    fn same_receipt(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.token, &other.token)
    }
}

enum Review {
    Ready(Arc<DrawioExportResult>),
    Unsupported(DrawioReport),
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
    pub(super) fn retire_stale_drawio_export(&mut self) {
        if self.drawio_export.review.as_ref().is_some_and(|(scope, _)| !scope.current(self)) {
            self.drawio_export.retire();
        }
    }

    pub(super) fn drawio_export_control(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let running = self.drawio_export.running();
        let mount = self.mount.clone();
        let identity = self.identity.clone();
        let revision = self.document.as_ref().and_then(DiagramDocumentController::visual_revision);
        Button::new("diagram-drawio-export")
            .label(if running { "Cancel draw.io export" } else { "Export draw.io…" })
            .disabled(!running && (locked || self.visual.template_interaction_blocked() || self.drawio_export.review.is_some()))
            .on_click(cx.listener(move |studio, _, window, cx| {
                if !studio.mount.matches(&mount) || studio.identity != identity || window.has_active_prompt()
                    || !studio.input_owner_current(window, cx)
                { return; }
                if running && studio.drawio_export.running() {
                    studio.drawio_export.retire();
                    studio.message = Some("Canceling draw.io export…".into());
                    cx.notify();
                } else if studio.document.as_ref().and_then(DiagramDocumentController::visual_revision) == revision {
                    studio.prepare_drawio_export(window, cx);
                }
            }))
    }

    pub(super) fn drawio_export_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let (scope, review) = self.drawio_export.review.as_ref()?;
        let mut panel = div().flex().flex_col().gap_1().child(Label::new("Review draw.io export"));
        if let Review::Unsupported(report) = review {
            let reasons = report.issues.iter().map(|issue| {
                Label::new(issue.source_id.as_ref().map_or_else(|| issue.property.to_owned(), |id| format!("{id} — {}", issue.property)))
            });
            panel = panel.child(Label::new(format!("{} unsupported properties. No export is available.", report.total_issues)))
                .child(div().id("diagram-drawio-issues").flex().flex_col().max_h(px(120.)).overflow_y_scroll().children(reasons));
        }
        let scope = scope.clone();
        let close_scope = scope.clone();
        let choice = match review {
            Review::Ready(candidate) => {
                panel = panel.child(Label::new(format!("Complete export of the committed visual scene ({} bytes).", candidate.bytes.len())));
                Some(candidate.clone())
            }
            Review::Unsupported(_) => None,
        };
        let actions = div().flex().gap_1()
            .when_some(choice, |actions, candidate| {
                actions.child(Button::new("diagram-drawio-publish").label("Publish draw.io…")
                    .disabled(locked || self.visual.template_interaction_blocked())
                    .on_click(cx.listener(move |studio, _, window, cx| studio.publish_drawio_review(&scope, &candidate, window, cx))))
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

    fn prepare_drawio_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.pending() || self.visual.template_interaction_blocked() || self.drawio_export.review.is_some() {
            return;
        }
        let (Some(native), Some(document)) = (self.native, self.document.as_ref()) else { return; };
        let (Some(revision), Some(scene)) = (document.visual_revision(), document.visual_scene()) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let scene = scene.clone();
        let scope = ExportScope { token: Arc::new(()), mount: self.mount.clone(), host: window.window_handle().window_id(), native, document: self.identity.clone(), revision };
        let host = self.host;
        let token = Arc::new(AtomicBool::new(false));
        let worker_token = token.clone();
        let worker_mount = scope.mount.clone();
        let admission = self.admission.clone();
        self.drawio_export.active = Some(token.clone());
        self.message = Some("Preparing draw.io review…".into());
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && !worker_token.load(Ordering::Acquire) && !admission.is_fenced();
            let result = current().then(|| review_scene(&scene)).filter(|_| current());
            (result, permit)
        });
        cx.spawn(async move |view, cx| {
            let (review, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.drawio_export.complete(&token) { return; }
                    if scope.current(studio) {
                        studio.message = None;
                        if !token.load(Ordering::Acquire) && !window.has_active_prompt() && !window.has_active_dialog(cx) {
                            match review {
                                Some(Ok(review)) => studio.drawio_export.review = Some((scope, review)),
                                Some(Err(error)) => studio.message = Some(error),
                                None => {}
                            }
                        }
                    }
                    cx.notify();
                });
            });
        }).detach();
        cx.notify();
    }

    fn publish_drawio_review(&mut self, scope: &ExportScope, candidate: &Arc<DrawioExportResult>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.visual.template_interaction_blocked() || window.has_active_prompt()
            || !scope.current(self) || !self.input_owner_current(window, cx)
            || !self.drawio_export.review.as_ref().is_some_and(|(current, review)| {
                current.same_receipt(scope) && matches!(review, Review::Ready(ready) if Arc::ptr_eq(ready, candidate))
            })
        { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let native_path = self.document.as_ref().and_then(DiagramDocumentController::path).map(Path::to_path_buf);
        let stem = native_path.as_deref().and_then(Path::file_stem).and_then(|name| name.to_str()).unwrap_or("diagram");
        let mut picker = rfd::FileDialog::new().set_parent(&*window).add_filter("draw.io diagram", &["drawio"])
            .set_file_name(format!("{stem}.drawio"));
        if let Some(directory) = native_path.as_deref().and_then(Path::parent) { picker = picker.set_directory(directory); }
        let scope = scope.clone();
        let worker_mount = scope.mount.clone();
        let native = scope.native;
        let host = self.host;
        let token = Arc::new(AtomicBool::new(false));
        let worker_token = token.clone();
        let admission = self.admission.clone();
        let candidate = candidate.clone();
        self.drawio_export.active = Some(token.clone());
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native)
                && !worker_token.load(Ordering::Acquire) && !admission.is_fenced();
            let staged = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                let destination = DrawioExportDestination::prepare(&path, native_path.as_deref())?;
                if !current() { return Ok(None); }
                let staged = destination.stage_reviewed(&candidate)?;
                Ok(current().then_some(staged))
            })();
            (staged, permit)
        });
        cx.spawn(async move |view, cx| {
            let (staged, _permit) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.drawio_export.complete(&token) { return; }
                    let current = scope.current(studio) && native_window_is_valid(native)
                        && !window.has_active_prompt() && !window.has_active_dialog(cx)
                        && studio.drawio_export.review.as_ref().is_some_and(|(review, _)| review.same_receipt(&scope));
                    if current && !token.load(Ordering::Acquire) {
                        match staged {
                            Ok(Some(staged)) => {
                                let native = studio.document.as_ref().and_then(DiagramDocumentController::path);
                                let result = if let Some(native) = native {
                                    match same_export_destination(native, staged.path()) {
                                        Ok(false) => staged.publish(),
                                        Ok(true) => Err("Cannot export over the active native Diagram document.".into()),
                                        Err(error) => Err(error.to_string()),
                                    }
                                } else { staged.publish() };
                                match result {
                                    Ok(path) => {
                                        studio.drawio_export.review = None;
                                        studio.message = Some(format!("Published draw.io file to {}.", path.display()));
                                    }
                                    Err(error) => studio.message = Some(error),
                                }
                            }
                            Ok(None) => {}
                            Err(error) => studio.message = Some(error),
                        }
                    } else if token.load(Ordering::Acquire) && scope.current(studio) {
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
    use super::{ExportWorkflow, Review, review_scene};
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
}
