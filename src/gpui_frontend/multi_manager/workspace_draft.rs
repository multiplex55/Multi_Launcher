//! Checked workspace source and the editable rows based on it.
use super::*;
use std::{cell::{RefCell, RefMut}, rc::Rc};

pub(super) struct WorkspaceDraft {
    path: PathBuf,
    snapshot: Option<CheckedWorkspaceSnapshot>,
    rows: Arc<Vec<MmWorkspace>>,
    revision: u64,
    save_in_flight: Option<u64>,
}

/// Immutable source and rows for an admitted save. The UI may continue editing
/// while this request is running; completion rebases the current draft.
pub(super) struct WorkspaceSaveRequest {
    snapshot: CheckedWorkspaceSnapshot,
    rows: Vec<MmWorkspace>,
    revision: u64,
}

impl WorkspaceSaveRequest {
    pub(super) fn revision(&self) -> u64 { self.revision }

    pub(super) fn execute(self, current: impl Fn() -> bool) -> anyhow::Result<CheckedWorkspaceSnapshot> {
        store::save_checked_workspaces(&self.snapshot, &self.rows, current)
    }
}

impl WorkspaceDraft {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, snapshot: None, rows: Arc::new(Vec::new()), revision: 0, save_in_flight: None }
    }
    pub(super) fn path(&self) -> &std::path::Path { &self.path }
    pub(super) fn snapshot(&self) -> Option<&CheckedWorkspaceSnapshot> { self.snapshot.as_ref() }
    pub(super) fn rows(&self) -> &[MmWorkspace] { &self.rows }
    pub(super) fn rows_mut(&mut self) -> &mut Vec<MmWorkspace> { Arc::make_mut(&mut self.rows) }
    pub(super) fn revision(&self) -> u64 { self.revision }
    pub(super) fn bump(&mut self) { self.revision = self.revision.wrapping_add(1); }
    pub(super) fn dirty(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| snapshot.workspaces() != self.rows.as_slice())
    }
    pub(super) fn loaded(&mut self, snapshot: CheckedWorkspaceSnapshot) {
        self.save_in_flight = None;
        self.rows = Arc::new(snapshot.workspaces().to_vec());
        self.snapshot = Some(snapshot);
        self.bump();
    }
    pub(super) fn discard(&mut self) {
        self.save_in_flight = None;
        discard_draft(Arc::make_mut(&mut self.rows), self.snapshot.as_ref());
        self.bump();
    }
    pub(super) fn begin_save(&mut self) -> Option<WorkspaceSaveRequest> {
        if self.save_in_flight.is_some() || !self.dirty() { return None; }
        let request = WorkspaceSaveRequest {
            snapshot: self.snapshot.clone()?,
            rows: self.rows.as_ref().clone(),
            revision: self.revision,
        };
        self.save_in_flight = Some(request.revision);
        Some(request)
    }

    pub(super) fn finish_save(&mut self, revision: u64, snapshot: Option<CheckedWorkspaceSnapshot>) -> Option<bool> {
        if !self.save_current(revision) { return None; }
        self.save_in_flight = None;
        Some(snapshot.is_some_and(|snapshot| self.saved(snapshot, revision)))
    }
    pub(super) fn save_current(&self, revision: u64) -> bool {
        self.save_in_flight == Some(revision)
    }
    /// Rebase the source after a successful CAS while preserving newer edits.
    fn saved(&mut self, snapshot: CheckedWorkspaceSnapshot, revision: u64) -> bool {
        let unchanged = self.revision == revision;
        if unchanged { self.rows = Arc::new(snapshot.workspaces().to_vec()); }
        self.snapshot = Some(snapshot);
        unchanged
    }
}

/// The root retains the entity even when its workspace editor is absent. Its
/// handle is confined to the UI thread; workers receive immutable requests.
pub(in crate::gpui_frontend) struct WorkspaceDraftOwner {
    draft: WorkspaceDraftHandle,
}

impl WorkspaceDraftOwner {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { draft: WorkspaceDraftHandle(Rc::new(RefCell::new(WorkspaceDraft::new(path)))) }
    }

    pub(super) fn handle(&self) -> WorkspaceDraftHandle { self.draft.clone() }
    pub(in crate::gpui_frontend) fn blocks_close(&self) -> bool {
        let draft = self.draft.0.borrow();
        draft.dirty() || draft.save_in_flight.is_some()
    }
}

#[derive(Clone)]
pub(super) struct WorkspaceDraftHandle(Rc<RefCell<WorkspaceDraft>>);

impl WorkspaceDraftHandle {
    pub(super) fn path(&self) -> PathBuf { self.0.borrow().path.clone() }
    pub(super) fn has_snapshot(&self) -> bool { self.0.borrow().snapshot.is_some() }
    pub(super) fn snapshot(&self) -> Option<CheckedWorkspaceSnapshot> { self.0.borrow().snapshot.clone() }
    pub(super) fn rows(&self) -> Arc<Vec<MmWorkspace>> { self.0.borrow().rows.clone() }
    pub(super) fn rows_mut(&self) -> RefMut<'_, Vec<MmWorkspace>> {
        RefMut::map(self.0.borrow_mut(), WorkspaceDraft::rows_mut)
    }
    pub(super) fn revision(&self) -> u64 { self.0.borrow().revision() }
    pub(super) fn bump(&self) { self.0.borrow_mut().bump(); }
    pub(super) fn dirty(&self) -> bool { self.0.borrow().dirty() }
    pub(super) fn loaded(&self, snapshot: CheckedWorkspaceSnapshot) { self.0.borrow_mut().loaded(snapshot); }
    pub(super) fn discard(&self) { self.0.borrow_mut().discard(); }
    pub(super) fn begin_save(&self) -> Option<WorkspaceSaveRequest> { self.0.borrow_mut().begin_save() }
    pub(super) fn save_current(&self, revision: u64) -> bool { self.0.borrow().save_current(revision) }
    pub(super) fn finish_save(&self, revision: u64, snapshot: Option<CheckedWorkspaceSnapshot>) -> Option<bool> {
        self.0.borrow_mut().finish_save(revision, snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, CheckedWorkspaceSnapshot) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        let row = MmWorkspace { id: "one".into(), name: "One".into(), ..Default::default() };
        std::fs::write(&path, serde_json::to_vec(&[row]).unwrap()).unwrap();
        let snapshot = store::load_checked_workspaces(&path, || true).unwrap();
        (dir, snapshot)
    }

    #[::core::prelude::v1::test]
    fn load_discard_dirty_and_revision_wrap() {
        let (_dir, snapshot) = fixture();
        let mut draft = WorkspaceDraft::new(snapshot.path().to_owned());
        assert_eq!(draft.path(), snapshot.path());
        assert!(!draft.dirty());
        draft.revision = u64::MAX;
        draft.loaded(snapshot.clone());
        assert_eq!(draft.revision(), 0);
        draft.rows_mut()[0].name = "Changed".into();
        draft.bump();
        assert!(draft.dirty());
        draft.discard();
        assert_eq!(draft.rows(), snapshot.workspaces());
        assert_eq!(draft.revision(), 2);
        assert!(!draft.dirty());
    }

    #[::core::prelude::v1::test]
    fn save_completion_rebases_without_losing_newer_edits() {
        let (_dir, source) = fixture();
        let mut draft = WorkspaceDraft::new(source.path().to_owned());
        draft.loaded(source.clone());
        draft.rows_mut()[0].name = "Saved".into();
        draft.bump();
        let request = draft.begin_save().unwrap();
        let issued = request.revision();
        draft.rows_mut()[0].name = "Newer".into();
        draft.bump();
        assert!(draft.begin_save().is_none());
        let committed = request.execute(|| true).unwrap();
        assert_eq!(draft.finish_save(issued, Some(committed.clone())), Some(false));
        assert_eq!(draft.rows()[0].name, "Newer");
        assert_eq!(draft.snapshot().unwrap().workspaces(), committed.workspaces());
        assert!(draft.dirty());
        let request = draft.begin_save().unwrap();
        let revision = request.revision();
        let saved = request.execute(|| true).unwrap();
        assert_eq!(draft.finish_save(revision, Some(saved)), Some(true));
        assert!(!draft.dirty());
    }

    #[::core::prelude::v1::test]
    fn failed_request_releases_slot_and_discard_rejects_stale_completion() {
        let (_dir, source) = fixture();
        let mut draft = WorkspaceDraft::new(source.path().to_owned());
        draft.loaded(source.clone());
        draft.rows_mut()[0].name = "Changed".into();
        draft.bump();
        let request = draft.begin_save().unwrap();
        let revision = request.revision();
        assert!(request.execute(|| false).is_err());
        assert_eq!(draft.finish_save(revision, None), Some(false));
        assert!(draft.dirty());
        assert!(draft.begin_save().is_some());
        draft.discard();
        assert_eq!(draft.finish_save(revision, Some(source)), None);
        assert!(!draft.dirty());
    }

    #[::core::prelude::v1::test]
    fn retained_owner_and_reopened_editor_share_one_draft() {
        let (_dir, source) = fixture();
        let owner = WorkspaceDraftOwner::new(source.path().to_owned());
        let first_editor = owner.handle();
        first_editor.loaded(source);
        let before_edit = first_editor.rows();
        first_editor.rows_mut()[0].name = "Retained".into();
        first_editor.bump();
        let revision = first_editor.revision();
        drop(first_editor);

        assert!(owner.blocks_close());
        let later_editor = owner.handle();
        assert_eq!(later_editor.rows()[0].name, "Retained");
        assert_eq!(later_editor.revision(), revision);
        assert_eq!(before_edit[0].name, "One");
        later_editor.discard();
        assert!(!owner.blocks_close());
        assert_eq!(owner.handle().rows()[0].name, "One");
    }
}
