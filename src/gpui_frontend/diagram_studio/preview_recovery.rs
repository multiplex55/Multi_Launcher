//! Recover a legacy structural draft whose saved graph is missing or stale.
use super::*;
use multi_launcher::diagram::{DiagramSession, PreviewState, generic_preview_family};

#[derive(Clone)]
struct RecoverySource {
    revision: u64,
    source: Rc<str>,
}

impl RecoverySource {
    fn eligible(session: &DiagramSession, editor: &str) -> bool {
        if session.draft() != editor || generic_preview_family(editor).is_some() { return false; }
        let status = session.status();
        status.diagnostic.is_none() && match status.preview {
            PreviewState::Current => false,
            PreviewState::Stale => session.last_good_source().is_some_and(|source| source != editor),
            PreviewState::NoPreview => session.preview_graph().is_none(),
        }
    }

    fn from_session(session: &DiagramSession, editor: &str) -> Option<Self> {
        if !Self::eligible(session, editor) { return None; }
        Some(Self { revision: session.revision(), source: Rc::from(editor) })
    }

    fn current(&self, session: &DiagramSession, editor: &str) -> bool {
        self.revision == session.revision() && self.source.as_ref() == editor
            && Self::eligible(session, editor)
    }
}

fn recover_preview(document: &mut DiagramDocumentController, source: &RecoverySource, editor: &str)
    -> Result<bool, DiagramDocumentError>
{
    if !document.session().is_some_and(|session| source.current(session, editor)) { return Ok(false); }
    // Replacing identical source reparses a missing or stale graph as one history entry.
    document.replace_source(source.source.as_ref())
}

#[derive(Clone)]
struct RecoveryReceipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    mode: ViewMode,
    source: RecoverySource,
}

impl DiagramStudio {
    fn preview_recovery_allowed(&self, cx: &App) -> bool {
        self.open && !self.busy() && !self.pending() && !self.visual.template_interaction_blocked()
            && !self.source.read(cx).has_active_composition() && self.mermaid_graph_rehost_ready(cx)
            && self.mermaid_colors_rehost_ready(cx) && !self.editor_camera.structural_capture_active()
    }

    fn preview_recovery_receipt(&self, cx: &App) -> Option<RecoveryReceipt> {
        if !self.preview_recovery_allowed(cx) { return None; }
        let session = self.document.as_ref()?.session()?;
        let source = RecoverySource::from_session(session, self.source.read(cx).value().as_str())?;
        Some(RecoveryReceipt { mount: self.mount.clone(), host: self.host.window_id(), native: self.native,
            identity: self.identity.clone(), editor: self.source.clone(), mode: self.mode, source })
    }

    fn apply_preview_recovery(&mut self, receipt: &RecoveryReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.mount.is_current() || !self.mount.matches(&receipt.mount)
            || self.host.window_id() != receipt.host || window.window_handle().window_id() != receipt.host
            || self.native != receipt.native || self.identity != receipt.identity || self.source != receipt.editor
            || self.mode != receipt.mode || !self.preview_recovery_allowed(cx)
            || !self.input_owner_current(window, cx) || window.has_active_prompt() { return; }
        let editor = self.source.read(cx).value();
        let Some(document) = self.document.as_mut() else { return; };
        match recover_preview(document, &receipt.source, editor.as_str()) {
            Ok(true) => {
                self.message = None;
                self.reconcile_mermaid_graph();
                self.refresh_preview(cx);
                self.publish_viewer(cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => { self.message = Some(error.to_string()); cx.notify(); }
        }
    }

    pub(super) fn mermaid_preview_recovery_control(&self, locked: bool, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let receipt = self.preview_recovery_receipt(cx)?;
        Some(self.jump.button(Button::new("diagram-mermaid-refresh-preview").label("Refresh preview").disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| studio.apply_preview_recovery(&receipt, window, cx))),
            "refresh", "Refresh preview", 18, !locked, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_bytes(source: &str) -> Vec<u8> {
        let mut wire: serde_json::Value = serde_json::from_slice(&DiagramSession::new().encode().unwrap()).unwrap();
        wire["current"]["draft"] = serde_json::Value::String(source.to_owned());
        wire["current"]["last_good"] = serde_json::Value::Null;
        serde_json::to_vec(&wire).unwrap()
    }

    fn legacy_stale_bytes(source: &str) -> Vec<u8> {
        let mut session = DiagramSession::new();
        session.replace_source("flowchart TD\nA[\"Anchor\"]\n").unwrap();
        let mut wire: serde_json::Value = serde_json::from_slice(&session.encode().unwrap()).unwrap();
        // A legacy reader retained its previous graph when it encountered expanded syntax.
        wire["current"]["draft"] = serde_json::Value::String(source.to_owned());
        wire["undo_len"] = serde_json::Value::from(0);
        wire["history"] = serde_json::Value::Array(Vec::new());
        serde_json::to_vec(&wire).unwrap()
    }

    #[::core::prelude::v1::test]
    fn legacy_refresh_reparses_once_without_changing_source_or_disk() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.mld");
        let source = "%% legacy comment\r\ngraph TD; A --> B\r\n";
        let bytes = legacy_bytes(source);
        std::fs::write(&path, &bytes).unwrap();
        let mut document = DiagramDocumentController::new();
        assert_eq!(document.request_open(&path).unwrap(), TransitionOutcome::Applied);
        let session = document.session().unwrap();
        assert_eq!(session.status().preview, PreviewState::NoPreview);
        let target = RecoverySource::from_session(session, source).unwrap();
        let revision = session.revision();
        let depth = session.undo_depth();
        assert!(!recover_preview(&mut document, &target, "flowchart TD\nC --> D").unwrap());
        let stale = RecoverySource { revision: revision + 1, ..target.clone() };
        assert!(!recover_preview(&mut document, &stale, source).unwrap());
        assert!(recover_preview(&mut document, &target, source).unwrap());
        let session = document.session().unwrap();
        assert_eq!(session.draft(), source);
        assert_eq!(session.status().preview, PreviewState::Current);
        assert_eq!(session.revision(), revision + 1);
        assert_eq!(session.undo_depth(), depth + 1);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        let key = PreviewKey {
            render: RenderKey::new(RenderDocumentIdentity::fresh(), session.revision(), RenderOptions::default()),
            size: RasterSize::new(320, 240).unwrap(),
        };
        let mut preview = Preview::default();
        preview.request(Request::from_session(key.clone(), session).unwrap());
        let request = preview.start().unwrap();
        preview.complete(key.clone(), request.render());
        assert!(preview.structural_view().is_some_and(|(shown, _, _, _)| *shown == key));
        assert!(!recover_preview(&mut document, &target, source).unwrap());
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), source);
        assert_eq!(document.session().unwrap().status().preview, PreviewState::NoPreview);
        assert!(!recover_preview(&mut document, &target, source).unwrap());
        assert!(document.redo().unwrap());
        assert_eq!(document.session().unwrap().status().preview, PreviewState::Current);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[::core::prelude::v1::test]
    fn recovery_excludes_invalid_generic_and_unsynchronized_sources() {
        for source in ["flowchart TD\nA -->\n", "sequenceDiagram\nA->>B: hello\n"] {
            let mut session = DiagramSession::new();
            session.replace_source(source).unwrap();
            let session = DiagramSession::decode(&session.encode().unwrap()).unwrap();
            assert!(RecoverySource::from_session(&session, source).is_none());
        }
        let source = "%% legacy comment\nflowchart TD\nA --> B\n";
        let session = DiagramSession::decode(&legacy_stale_bytes(source)).unwrap();
        assert!(RecoverySource::from_session(&session, source).is_some());
        assert!(RecoverySource::from_session(&session, "flowchart TD\nA --> C\n").is_none());
    }

    #[::core::prelude::v1::test]
    fn legacy_stale_refresh_restores_the_retained_snapshot_with_one_undo() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stale.mld");
        let source = "%% legacy comment\r\ngraph TD; A --> B\r\n";
        let bytes = legacy_stale_bytes(source);
        std::fs::write(&path, &bytes).unwrap();
        let mut document = DiagramDocumentController::new();
        assert_eq!(document.request_open(&path).unwrap(), TransitionOutcome::Applied);
        let session = document.session().unwrap();
        assert_eq!(session.status().preview, PreviewState::Stale);
        assert!(session.status().diagnostic.is_none());
        let old_source = session.last_good_source().unwrap().to_owned();
        let old_graph = session.preview_graph().unwrap().clone();
        let depth = session.undo_depth();
        let revision = session.revision();
        let target = RecoverySource::from_session(session, source).unwrap();
        assert!(recover_preview(&mut document, &target, source).unwrap());
        let session = document.session().unwrap();
        assert_eq!(session.draft(), source);
        assert_eq!(session.last_good_source(), Some(source));
        assert_eq!(session.status().preview, PreviewState::Current);
        assert_eq!(session.revision(), revision + 1);
        assert_eq!(session.undo_depth(), depth + 1);
        assert!(RecoverySource::from_session(session, source).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        assert!(document.undo().unwrap());
        let session = document.session().unwrap();
        assert_eq!(session.draft(), source);
        assert_eq!(session.status().preview, PreviewState::Stale);
        assert_eq!(session.last_good_source(), Some(old_source.as_str()));
        assert_eq!(session.preview_graph(), Some(&old_graph));
        assert_eq!(session.undo_depth(), depth);
        assert!(!recover_preview(&mut document, &target, source).unwrap());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[::core::prelude::v1::test]
    fn stale_recovery_still_rejects_diagnostics_and_generic_families() {
        for source in ["flowchart TD\nA -->\n", "sequenceDiagram\nA->>B: hello\n"] {
            let session = DiagramSession::decode(&legacy_stale_bytes(source)).unwrap();
            assert!(session.preview_graph().is_some());
            assert!(RecoverySource::from_session(&session, source).is_none());
        }
    }
}
