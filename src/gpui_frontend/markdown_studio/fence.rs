//! A source-copy origin binds one Diagram document to one exact Markdown fence.
use super::*;
use multi_launcher::{
    diagram::{
        DiagramDocumentController, DiagramDocumentError, DiagramSourceCopy, DiagramSourceCopyOrigin,
    },
    notes_markdown::{MarkdownEditError, MarkdownPreview, PreparedMarkdownEdit},
};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    owner: Owner,
    pub host: AnyWindowHandle,
    pub native: NativeWindow,
    pub popout: bool,
    pub mount: utility_mount::MountReceipt,
    pub epoch: u64,
    pub(in crate::gpui_frontend) fence: Fence,
    pub token: DiagramSourceCopyOrigin,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Fence {
    pub(in crate::gpui_frontend) revision: u64,
    pub(in crate::gpui_frontend) path: Option<PathBuf>,
    pub(in crate::gpui_frontend) preview: Arc<MarkdownPreview>,
    pub(in crate::gpui_frontend) index: usize,
}

impl Fence {
    fn matches(&self, document: &MarkdownDocument) -> bool {
        document.path() == self.path.as_deref()
            && document.revision() == Some(self.revision)
            && document.source() == Some(self.preview.source())
    }

    pub(in crate::gpui_frontend) fn prepare(
        &self,
        source: &str,
    ) -> Result<PreparedMarkdownEdit, MarkdownEditError> {
        self.preview.prepare_fence_replacement(self.index, source)
    }
}

#[derive(Clone)]
enum Owner {
    Studio(WeakEntity<Studio>),
    Note(
        WeakEntity<crate::gpui_frontend::note_editor::NoteEditor>,
        String,
    ),
}

enum ReturnOwner {
    Studio(Entity<Studio>),
    Note(Entity<crate::gpui_frontend::note_editor::NoteEditor>),
}

impl Origin {
    pub(in crate::gpui_frontend) fn authorizes_open(&self, window: &Window) -> bool {
        window.window_handle() == self.host
            && window.is_window_active()
            && checked_native_window(window).ok().flatten() == Some(self.native)
            && current_foreground_identity() == Some(self.native.identity)
    }

    pub(in crate::gpui_frontend) fn from_note(
        editor: WeakEntity<crate::gpui_frontend::note_editor::NoteEditor>,
        slug: String,
        host: AnyWindowHandle,
        native: NativeWindow,
        popout: bool,
        mount: utility_mount::MountReceipt,
        epoch: u64,
        fence: Fence,
    ) -> Self {
        Self {
            owner: Owner::Note(editor, slug),
            host,
            native,
            popout,
            mount,
            epoch,
            fence,
            token: DiagramSourceCopyOrigin::fresh(),
        }
    }

    pub(in crate::gpui_frontend) fn return_label(&self) -> &'static str {
        match self.owner {
            Owner::Note(..) => "Use source in Note",
            Owner::Studio(_) => "Use source in Markdown",
        }
    }

    pub(in crate::gpui_frontend) fn report(&self, error: String, cx: &mut App) {
        if !self.current(cx) {
            return;
        }
        match &self.owner {
            Owner::Studio(owner) => {
                let _ = owner.update(cx, |studio, cx| {
                    studio.message = Some(error);
                    cx.notify();
                });
            }
            Owner::Note(owner, _) => {
                let _ = owner.update(cx, |note, cx| note.report_diagram_error(error, cx));
            }
        }
    }

    pub(in crate::gpui_frontend) fn current(&self, cx: &App) -> bool {
        match &self.owner {
            Owner::Studio(owner) => owner
                .upgrade()
                .is_some_and(|studio| studio.read(cx).fence_origin_current(self, cx)),
            Owner::Note(owner, slug) => owner
                .upgrade()
                .is_some_and(|note| note.read(cx).note_fence_current(self, slug, cx)),
        }
    }

    pub(in crate::gpui_frontend) fn apply(
        &self,
        source: &str,
        window: &mut Window,
        app: &mut App,
    ) -> Result<bool, String> {
        match &self.owner {
            Owner::Studio(owner) => owner
                .update(app, |studio, cx| {
                    studio.apply_diagram_return(self, source, window, cx)
                })
                .unwrap_or_else(|_| Err("The original Markdown Studio is no longer open.".into())),
            Owner::Note(owner, slug) => owner
                .update(app, |note, cx| {
                    note.apply_note_diagram(self, slug, source, window, cx)
                })
                .unwrap_or_else(|_| Err("The original Note is no longer open.".into())),
        }
    }

    // The edit changes the fence revision, so the original source receipt can
    // no longer establish ownership here. Retain the host and mount checks.
    fn return_owner(&self, root: &RootWindow, cx: &App) -> Option<ReturnOwner> {
        if !self.mount.is_current() || root.restart_admission.is_fenced() {
            return None;
        }
        if !self.popout
            && (!root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
                || root.native_window != Some(self.native))
        {
            return None;
        }
        match &self.owner {
            Owner::Studio(owner) => {
                let studio = owner.upgrade()?;
                let view = studio.read(cx);
                (root.markdown_studio.as_ref() == Some(&studio)
                    && view.mounted(self.host.window_id(), self.popout)
                    && view.mount.matches(&self.mount)
                    && view.native == Some(self.native))
                    .then_some(ReturnOwner::Studio(studio))
            }
            Owner::Note(owner, _) => {
                let note = owner.upgrade()?;
                let view = note.read(cx);
                let key = view.floating_key();
                let mount = view.floating_mount_identity();
                let registered = root.note_editors.editor_by_window_key(key, cx).as_ref() == Some(&note);
                let presentation = view.presentation() == note_editor_host::Presentation::Popout;
                (registered
                    && presentation == self.popout
                    && view.host_window() == self.host
                    && view.native_window() == Some(self.native)
                    && (self.popout || root.floating_workspace.is_mounted(key, mount)))
                    .then_some(ReturnOwner::Note(note))
            }
        }
    }

    pub(in crate::gpui_frontend) fn reveal_after_apply(
        &self,
        root: &WeakEntity<RootWindow>,
        source: NativeWindow,
        app: &mut App,
    ) {
        #[cfg(not(windows))]
        {
            let _ = (root, source, app);
            return;
        }
        #[cfg(windows)]
        {
        let origin = self.clone();
        let _ = root.update(app, |root, cx| {
            if origin.return_owner(root, cx).is_none()
                || current_foreground_identity() != Some(source.identity)
            {
                return;
            }
            let visibility = root.root_visibility.clone();
            let admission = root.restart_admission.clone();
            let expected = visibility.request_revision.load(Ordering::Acquire);
            let mut revision = expected;
            let mut was_visible = true;
            let mut shown = origin.popout;
            if !origin.popout {
                let _ = visibility.claim_without_visibility_request(|| {
                    if visibility.request_revision.load(Ordering::Acquire) != expected
                        || current_foreground_identity() != Some(source.identity)
                        || !origin.mount.is_current()
                    {
                        return 0;
                    }
                    was_visible = visibility.visible.load(Ordering::Acquire);
                    revision = if was_visible { expected } else { visibility.set_visible(true).0 };
                    shown = set_native_window_visible(origin.native, true).is_ok();
                    if !shown && !was_visible {
                        visibility.set_visible(false);
                        let _ = set_native_window_visible(origin.native, false);
                    }
                    revision
                });
            }
            if !shown {
                return;
            }
            let guard = AtomicU64::new(1);
            let activated = current_foreground_identity() == Some(origin.native.identity)
                || activate_for_secondary_window_if(&guard, 1, origin.native, Some(source.identity), &|| {
                origin.mount.is_current() && !admission.is_fenced()
                    && visibility.request_revision.load(Ordering::Acquire) == revision
                    && (origin.popout || visibility.is_current(revision, true))
                });
            if !activated {
                if !origin.popout && !was_visible {
                    let _ = visibility.claim_without_visibility_request(|| {
                        if visibility.is_current(revision, true) {
                            visibility.set_visible(false);
                            let _ = set_native_window_visible(origin.native, false);
                        }
                        revision
                    });
                }
                return;
            }
            cx.spawn(async move |root, cx| {
                if current_foreground_identity() != Some(origin.native.identity)
                    || !origin.mount.is_current() || admission.is_fenced()
                {
                    if !origin.popout && !was_visible {
                        let _ = visibility.claim_without_visibility_request(|| {
                            if visibility.is_current(revision, true)
                                && current_foreground_identity() == Some(source.identity)
                            {
                                visibility.set_visible(false);
                                let _ = set_native_window_visible(origin.native, false);
                            }
                        });
                    }
                    return;
                }
                let _ = origin.host.update(cx, |_, window, app| {
                    if (!origin.popout && !visibility.is_current(revision, true))
                        || checked_native_window(window).ok().flatten() != Some(origin.native)
                        || !window.is_window_active() || window.has_active_dialog(app) || window.has_active_prompt()
                        || current_foreground_identity() != Some(origin.native.identity)
                    {
                        return;
                    }
                    let Ok(owner) = root.update(app, |root, cx| {
                        let owner = origin.return_owner(root, cx)?;
                        if !origin.popout {
                            match &owner {
                                ReturnOwner::Studio(_) => root.raise_markdown_studio_workspace(window, cx),
                                ReturnOwner::Note(note) => {
                                    let view = note.read(cx);
                                    root.raise_floating_workspace_window(
                                        view.floating_key(), view.floating_mount_identity(), window, cx,
                                    );
                                }
                            }
                        }
                        Some(owner)
                    }) else { return; };
                    match owner {
                        Some(ReturnOwner::Studio(studio)) => studio.update(app, |studio, cx| studio.focus_host(window, cx)),
                        Some(ReturnOwner::Note(note)) => note.update(app, |note, cx| note.focus_content(window, cx)),
                        None => {}
                    }
                });
            }).detach();
        });
        }
    }

    pub(in crate::gpui_frontend) fn copy(&self) -> Result<DiagramSourceCopy, DiagramDocumentError> {
        self.fence
            .preview
            .mermaid_fences()
            .get(self.fence.index)
            .ok_or(DiagramDocumentError::NoActiveDocument)?
            .to_diagram_source_copy()
            .map(|copy| copy.with_origin(self.token.clone()))
    }
}

impl Studio {
    pub(super) fn open_diagram_fence(
        &mut self,
        preview: Arc<MarkdownPreview>,
        fence: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.input_owner_current(window, cx)
            || self.busy()
            || self.pending()
            || self.source.read(cx).has_active_composition()
            || !self.sync_source(cx)
        {
            return;
        }
        let Some((native, document)) = self.native.zip(self.document.as_ref()) else {
            return;
        };
        let Some(revision) = document.revision() else {
            return;
        };
        if document.source() != Some(preview.source()) {
            self.message =
                Some("Wait for the current Markdown preview before opening a diagram.".into());
            cx.notify();
            return;
        }
        let origin = Origin {
            owner: Owner::Studio(cx.weak_entity()),
            host: self.host,
            native,
            popout: self.popout,
            mount: self.mount.clone(),
            epoch: self.document_epoch,
            fence: Fence {
                revision,
                path: document.path().map(std::path::Path::to_owned),
                preview,
                index: fence,
            },
            token: DiagramSourceCopyOrigin::fresh(),
        };
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                root.open_markdown_diagram(origin, window, cx)
            });
        });
    }

    fn fence_origin_current(&self, origin: &Origin, cx: &App) -> bool {
        let Some(document) = self.document.as_ref() else {
            return false;
        };
        let input = self.source.read(cx);
        self.mounted(origin.host.window_id(), origin.popout)
            && self.host == origin.host
            && self.native == Some(origin.native)
            && self.mount.matches(&origin.mount)
            && !self.busy()
            && !self.pending()
            && !self.admission.is_fenced()
            && self.document_epoch == origin.epoch
            && origin.fence.matches(document)
            && !input.has_active_composition()
            && input.value().as_str() == origin.fence.preview.source()
    }

    pub(in crate::gpui_frontend) fn apply_diagram_return(
        &mut self,
        origin: &Origin,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !self.fence_origin_current(origin, cx)
            || window.window_handle() != origin.host
            || checked_native_window(window).ok().flatten() != Some(origin.native)
            || window.has_active_dialog(cx)
        {
            return Err(
                "The original Mermaid block changed or its Markdown Studio host is unavailable."
                    .into(),
            );
        }
        let edit = origin
            .fence
            .prepare(source)
            .map_err(|error| error.to_string())?;
        let document = self.document.as_mut().ok_or("Markdown Studio is busy.")?;
        let applied = document
            .apply_prepared_edit(&edit)
            .map_err(|error| error.to_string())?;
        let changed = applied.source != origin.fence.preview.source();
        if changed {
            self.source.update(cx, |input, cx| {
                input.set_value(applied.source, window, cx);
                input.set_selected_range(applied.selection, cx);
            });
            self.mode = ViewMode::Edit;
            self.refresh_preview(cx);
            self.refresh_print_draft(cx);
        }
        self.message = Some(
            if changed {
                "Diagram source applied to its Mermaid block."
            } else {
                "The Mermaid source is already up to date."
            }
            .into(),
        );
        cx.notify();
        Ok(changed)
    }
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct Links {
    active: Option<Origin>,
    pending: Option<Origin>,
}

#[derive(Debug, PartialEq, Eq)]
enum PendingLink {
    Activate,
    Retain,
    Clear,
}

impl PendingLink {
    fn for_controller(
        token: &DiagramSourceCopyOrigin,
        document: &DiagramDocumentController,
    ) -> Self {
        if document.source_copy_origin() == Some(token) {
            Self::Activate
        } else if document.pending_source_copy_origin() == Some(token) {
            Self::Retain
        } else {
            Self::Clear
        }
    }
}

impl Links {
    pub(in crate::gpui_frontend) fn track(
        &mut self,
        origin: Origin,
        document: &DiagramDocumentController,
    ) {
        self.pending = Some(origin);
        self.reconcile(document);
    }

    pub(in crate::gpui_frontend) fn reconcile(&mut self, document: &DiagramDocumentController) {
        let active = document.source_copy_origin();
        if let Some(origin) = &self.pending {
            match PendingLink::for_controller(&origin.token, document) {
                PendingLink::Activate => self.active = self.pending.take(),
                PendingLink::Retain => {}
                PendingLink::Clear => self.pending = None,
            }
        }
        if self
            .active
            .as_ref()
            .is_some_and(|origin| active != Some(&origin.token))
        {
            self.active = None;
        }
    }

    pub(in crate::gpui_frontend) fn active(&self) -> Option<&Origin> {
        self.active.as_ref()
    }

    pub(in crate::gpui_frontend) fn consume(&mut self, token: &DiagramSourceCopyOrigin) {
        if self
            .active
            .as_ref()
            .is_some_and(|origin| &origin.token == token)
        {
            self.active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Fence, MarkdownDocument, MarkdownPreview, PendingLink};
    use multi_launcher::diagram::{
        DiagramDocumentController, DiagramSourceCopy, DiagramSourceCopyOrigin, TransitionDecision,
        TransitionOutcome,
    };
    use std::sync::Arc;

    const ORIGINAL: &str = "Before\r\n```mermaid\r\nflowchart TD\r\nA --> B\r\n```\r\nBetween\r\n```mermaid\r\nflowchart TD\r\nC --> D\r\n```\r\nAfter\r\n";

    fn second_fence() -> (MarkdownDocument, Fence) {
        let mut document = MarkdownDocument::new();
        document.replace_source(ORIGINAL).unwrap();
        let fence = Fence {
            revision: document.revision().unwrap(),
            path: None,
            preview: Arc::new(MarkdownPreview::analyze(ORIGINAL).unwrap()),
            index: 1,
        };
        (document, fence)
    }

    #[test]
    fn markdown_diagram_return_changes_only_the_selected_fence_in_one_undo() {
        let (mut document, fence) = second_fence();
        let undo_depth = document.undo_depth();
        assert!(fence.matches(&document));

        let edit = fence.prepare("flowchart LR\nE --> F").unwrap();
        let applied = document.apply_prepared_edit(&edit).unwrap();
        let expected = ORIGINAL.replace("flowchart TD\r\nC --> D", "flowchart LR\r\nE --> F");
        assert_eq!(applied.source, expected);
        assert_eq!(document.undo_depth(), undo_depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.source(), Some(ORIGINAL));
    }

    #[test]
    fn markdown_diagram_return_rejects_equal_source_at_a_new_revision() {
        let (mut document, fence) = second_fence();
        document.replace_source(&format!("{ORIGINAL}new")).unwrap();
        assert!(!fence.matches(&document));
        assert!(document.undo().unwrap());
        assert_eq!(document.source(), Some(ORIGINAL));
        assert!(!fence.matches(&document));
    }

    #[test]
    fn markdown_diagram_return_keeps_active_origin_when_new_copy_is_cancelled() {
        let active = DiagramSourceCopyOrigin::fresh();
        let pending = DiagramSourceCopyOrigin::fresh();
        let mut diagram = DiagramDocumentController::new();
        let first = DiagramSourceCopy::new("flowchart TD\nA --> B").unwrap();
        let second = DiagramSourceCopy::new("flowchart TD\nC --> D").unwrap();
        assert_eq!(
            diagram
                .request_source_copy(first.with_origin(active.clone()))
                .unwrap(),
            TransitionOutcome::Applied,
        );
        diagram.replace_source("flowchart TD\nA --> E").unwrap();
        assert_eq!(
            diagram
                .request_source_copy(second.with_origin(pending.clone()))
                .unwrap(),
            TransitionOutcome::DecisionRequired,
        );
        assert_eq!(
            PendingLink::for_controller(&pending, &diagram),
            PendingLink::Retain
        );
        assert_eq!(
            diagram.resolve_pending(TransitionDecision::Cancel).unwrap(),
            TransitionOutcome::Cancelled
        );
        assert_eq!(
            PendingLink::for_controller(&pending, &diagram),
            PendingLink::Clear
        );
        assert_eq!(diagram.source_copy_origin(), Some(&active));
    }
}
