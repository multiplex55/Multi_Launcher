//! Checked workspace source and the editable rows based on it.
use super::*;

pub(super) struct WorkspaceDraft {
    path: PathBuf,
    snapshot: Option<CheckedWorkspaceSnapshot>,
    rows: Vec<MmWorkspace>,
    revision: u64,
}

impl WorkspaceDraft {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, snapshot: None, rows: Vec::new(), revision: 0 }
    }
    pub(super) fn path(&self) -> &std::path::Path { &self.path }
    pub(super) fn snapshot(&self) -> Option<&CheckedWorkspaceSnapshot> { self.snapshot.as_ref() }
    pub(super) fn rows(&self) -> &[MmWorkspace] { &self.rows }
    pub(super) fn rows_mut(&mut self) -> &mut Vec<MmWorkspace> { &mut self.rows }
    pub(super) fn revision(&self) -> u64 { self.revision }
    pub(super) fn bump(&mut self) { self.revision = self.revision.wrapping_add(1); }
    pub(super) fn dirty(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| snapshot.workspaces() != self.rows.as_slice())
    }
    pub(super) fn loaded(&mut self, snapshot: CheckedWorkspaceSnapshot) {
        self.rows = snapshot.workspaces().to_vec();
        self.snapshot = Some(snapshot);
        self.bump();
    }
    pub(super) fn discard(&mut self) {
        discard_draft(&mut self.rows, self.snapshot.as_ref());
        self.bump();
    }
    /// Rebase the source after a successful CAS while preserving newer edits.
    pub(super) fn saved(&mut self, snapshot: CheckedWorkspaceSnapshot, revision: u64) -> bool {
        let unchanged = self.revision == revision;
        if unchanged { self.rows = snapshot.workspaces().to_vec(); }
        self.snapshot = Some(snapshot);
        unchanged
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
        let issued = draft.revision();
        let saved_rows = draft.rows().to_vec();
        draft.rows_mut()[0].name = "Newer".into();
        draft.bump();
        let committed = store::save_checked_workspaces(&source, &saved_rows, || true).unwrap();
        assert!(!draft.saved(committed.clone(), issued));
        assert_eq!(draft.rows()[0].name, "Newer");
        assert_eq!(draft.snapshot().unwrap().workspaces(), committed.workspaces());
        assert!(draft.dirty());
        let revision = draft.revision();
        assert!(draft.saved(committed, revision));
        assert!(!draft.dirty());
    }
}
