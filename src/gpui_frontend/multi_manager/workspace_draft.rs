//! Checked workspace source and the editable rows based on it.
use super::*;
use std::{cell::{RefCell, RefMut}, rc::Rc};

pub(super) struct WorkspaceDraft {
    path: PathBuf,
    snapshot: Option<CheckedWorkspaceSnapshot>,
    rows: Arc<Vec<MmWorkspace>>,
    revision: u64,
    save_in_flight: Option<u64>,
    load_in_flight: Option<u64>,
    load_epoch: u64,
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
        Self { path, snapshot: None, rows: Arc::new(Vec::new()), revision: 0, save_in_flight: None, load_in_flight: None, load_epoch: 0 }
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
        if !self.dirty() { return None; }
        self.begin_explicit_save()
    }

    fn begin_explicit_save(&mut self) -> Option<WorkspaceSaveRequest> {
        if self.busy() { return None; }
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
    fn busy(&self) -> bool { self.load_in_flight.is_some() || self.save_in_flight.is_some() }
    fn begin_load(&mut self) -> Option<u64> {
        if self.busy() { return None; }
        self.load_epoch = self.load_epoch.wrapping_add(1);
        self.load_in_flight = Some(self.load_epoch);
        Some(self.load_epoch)
    }
    fn finish_load(&mut self, epoch: u64) -> bool {
        if self.load_in_flight != Some(epoch) { return false; }
        self.load_in_flight = None;
        true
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
    background_lease: Option<Arc<AtomicBool>>,
    autosave_epoch: u64,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AutosaveDecision { Stop, Wait, Save }

impl WorkspaceDraftOwner {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { draft: WorkspaceDraftHandle(Rc::new(RefCell::new(WorkspaceDraft::new(path)))), background_lease: None, autosave_epoch: 0, error: None }
    }

    pub(super) fn handle(&self) -> WorkspaceDraftHandle { self.draft.clone() }
    pub(in crate::gpui_frontend) fn blocks_close(&self) -> bool {
        let draft = self.draft.0.borrow();
        draft.dirty() || draft.busy()
    }

    pub(super) fn busy(&self) -> bool { self.draft.busy() }
    pub(super) fn dirty(&self) -> bool { self.draft.dirty() }
    pub(super) fn revision(&self) -> u64 { self.draft.revision() }
    pub(super) fn discard_if_current(&mut self, revision: u64) -> bool {
        if self.draft.revision() != revision || !self.draft.dirty() || self.draft.busy() { return false; }
        self.autosave_epoch = self.autosave_epoch.wrapping_add(1);
        self.draft.discard();
        true
    }
    fn autosave_decision(&self, epoch: u64, enabled: bool) -> AutosaveDecision {
        if !enabled || self.autosave_epoch != epoch || !self.draft.dirty() { AutosaveDecision::Stop }
        else if self.draft.busy() { AutosaveDecision::Wait }
        else { AutosaveDecision::Save }
    }

    pub(super) fn start_background_load(&mut self, root: WeakEntity<RootWindow>, admission: Arc<RestartAdmission>, cx: &mut Context<Self>) -> bool {
        if self.draft.dirty() { return false; }
        let Some(permit) = admission.admit() else { return false; };
        let Some(epoch) = self.draft.begin_load() else { return false; };
        let path = self.draft.path();
        let lease = Arc::new(AtomicBool::new(true));
        self.background_lease = Some(lease.clone());
        let task = cx.background_executor().spawn(async move {
            let result = store::load_checked_workspaces(&path, || lease.load(Ordering::Acquire) && !admission.is_fenced());
            (permit, result)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let settled = weak.update(cx, |owner, cx| {
                if !owner.draft.finish_load(epoch) { return None; }
                owner.background_lease = None;
                match result {
                    Ok(snapshot) => { owner.draft.loaded(snapshot); owner.error = None; }
                    Err(error) => owner.error = Some(format!("Could not load workspaces: {error:#}")),
                }
                cx.notify();
                Some(owner.error.clone())
            });
            drop(permit);
            if let Ok(Some(error)) = settled {
                let _ = root.update(cx, |root, cx| {
                    let query = root.query.read(cx).value().to_string();
                    if super::super::virtual_desktop_search::workspace_query(&query) {
                        if let Some(error) = error { root.launcher_search_error = Some(error); cx.notify(); }
                        else { root.refresh_virtual_desktop_workspace_query(cx); }
                    }
                });
            }
        }).detach();
        true
    }

    pub(super) fn start_background_save(&mut self, root: WeakEntity<RootWindow>, admission: Arc<RestartAdmission>, continuation: MultiManagerSaveContinuation, cx: &mut Context<Self>) -> bool {
        let Some(permit) = admission.admit() else { return false; };
        let Some(request) = self.draft.begin_save() else { return false; };
        let revision = request.revision();
        let lease = Arc::new(AtomicBool::new(true));
        self.background_lease = Some(lease.clone());
        let task = cx.background_executor().spawn(async move {
            let result = request.execute(|| lease.load(Ordering::Acquire) && !admission.is_fenced());
            (permit, result)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let outcome = weak.update(cx, |owner, cx| {
                owner.background_lease = None;
                let outcome = match result {
                    Ok(snapshot) => { owner.draft.finish_save(revision, Some(snapshot))?; owner.error = None; Ok(()) }
                    Err(error) => {
                        owner.draft.finish_save(revision, None)?;
                        let message = format!("Could not save workspaces: {error:#}");
                        owner.error = Some(message.clone());
                        Err(message)
                    }
                };
                cx.notify();
                Some(outcome)
            });
            drop(permit);
            if let Ok(Some(outcome)) = outcome {
                let _ = root.update(cx, |root, cx| {
                    root.refresh_virtual_desktop_workspace_query(cx);
                    match outcome {
                    Ok(()) => match continuation {
                        MultiManagerSaveContinuation::Quit => root.request_quit(cx),
                        MultiManagerSaveContinuation::Restart { context, expected_drafts, settings } => root.resume_restart_after_multi_manager_save(context, expected_drafts, settings, cx),
                        MultiManagerSaveContinuation::Automatic => {},
                    },
                    Err(message) => {
                        let settings = match &continuation { MultiManagerSaveContinuation::Restart { settings, .. } => settings.as_ref(), _ => None };
                        root.finish_multi_manager_restart_save_failure(settings, Some(message), cx);
                    }
                    }
                });
            }
        }).detach();
        true
    }

    pub(super) fn schedule_background_autosave(&mut self, root: WeakEntity<RootWindow>, admission: Arc<RestartAdmission>, cx: &mut Context<Self>) {
        self.autosave_epoch = self.autosave_epoch.wrapping_add(1);
        let epoch = self.autosave_epoch;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let current = root.update(cx, |root, cx| {
                    root.search_catalog.multi_manager_settings.auto_save && root.hidden_multi_manager_draft_allowed(cx)
                }).unwrap_or(false);
                if !current || admission.is_fenced() { break; }
                let retry = weak.update(cx, |owner, cx| {
                    match owner.autosave_decision(epoch, current) {
                        AutosaveDecision::Stop => false,
                        AutosaveDecision::Wait => true,
                        AutosaveDecision::Save => {
                            owner.start_background_save(root.clone(), admission.clone(), MultiManagerSaveContinuation::Automatic, cx);
                            false
                        }
                    }
                }).unwrap_or(false);
                if !retry { break; }
            }
        }).detach();
    }
}

impl Drop for WorkspaceDraftOwner {
    fn drop(&mut self) {
        if let Some(lease) = &self.background_lease { lease.store(false, Ordering::Release); }
    }
}

#[derive(Clone)]
pub(super) struct WorkspaceDraftHandle(Rc<RefCell<WorkspaceDraft>>);

impl WorkspaceDraftHandle {
    pub(super) fn busy(&self) -> bool { self.0.borrow().busy() }
    pub(super) fn begin_load(&self) -> Option<u64> { self.0.borrow_mut().begin_load() }
    pub(super) fn finish_load(&self, epoch: u64) -> bool { self.0.borrow_mut().finish_load(epoch) }
    pub(super) fn path(&self) -> PathBuf { self.0.borrow().path.clone() }
    pub(super) fn has_snapshot(&self) -> bool { self.0.borrow().snapshot.is_some() }
    pub(super) fn snapshot(&self) -> Option<CheckedWorkspaceSnapshot> { self.0.borrow().snapshot.clone() }
    pub(super) fn rows(&self) -> Arc<Vec<MmWorkspace>> { self.0.borrow().rows.clone() }
    pub(super) fn rows_mut(&self) -> RefMut<'_, Vec<MmWorkspace>> {
        RefMut::map(self.0.borrow_mut(), WorkspaceDraft::rows_mut)
    }
    pub(super) fn stage_desktop_binding(&self, id: &str, binding: Option<multi_launcher::virtual_desktop::VirtualDesktopBinding>) -> Result<bool, String> {
        let mut draft = self.0.borrow_mut();
        if draft.busy() { return Err("Workspace draft is busy".into()); }
        let mut matches = draft.rows.iter().enumerate().filter(|(_, row)| row.id == id).map(|(index, _)| index);
        let index = matches.next().ok_or("Workspace not found")?;
        if matches.next().is_some() { return Err("Ambiguous workspace ID".into()); }
        if draft.rows[index].virtual_desktop == binding { return Ok(false); }
        draft.rows_mut()[index].virtual_desktop = binding;
        Ok(true)
    }
    pub(super) fn revision(&self) -> u64 { self.0.borrow().revision() }
    pub(super) fn bump(&self) { self.0.borrow_mut().bump(); }
    pub(super) fn dirty(&self) -> bool { self.0.borrow().dirty() }
    pub(super) fn loaded(&self, snapshot: CheckedWorkspaceSnapshot) { self.0.borrow_mut().loaded(snapshot); }
    pub(super) fn discard(&self) { self.0.borrow_mut().discard(); }
    pub(super) fn begin_save(&self) -> Option<WorkspaceSaveRequest> { self.0.borrow_mut().begin_save() }
    pub(super) fn begin_explicit_save(&self) -> Option<WorkspaceSaveRequest> { self.0.borrow_mut().begin_explicit_save() }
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
    fn multi_manager_explicit_search_save_accepts_clean_but_not_busy_or_stale_sources() {
        let (_dir, source) = fixture();
        let mut draft = WorkspaceDraft::new(source.path().to_owned());
        assert!(draft.begin_explicit_save().is_none());
        draft.loaded(source.clone());
        assert!(draft.begin_save().is_none());
        let load = draft.begin_load().unwrap();
        assert!(draft.begin_explicit_save().is_none());
        assert!(draft.finish_load(load));
        let save = draft.begin_explicit_save().unwrap();
        assert!(draft.begin_explicit_save().is_none());
        let revision = save.revision();
        let committed = save.execute(|| true).unwrap();
        assert_eq!(draft.finish_save(revision, Some(committed)), Some(true));
        assert!(!draft.dirty());
        let stale = draft.begin_explicit_save().unwrap();
        std::fs::write(source.path(), b"[]").unwrap();
        assert!(stale.execute(|| true).is_err());
        assert_eq!(std::fs::read(source.path()).unwrap(), b"[]");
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

    #[::core::prelude::v1::test]
    fn retained_background_load_and_save_share_the_visible_slot() {
        let (_dir, source) = fixture();
        let owner = WorkspaceDraftOwner::new(source.path().to_owned());
        let hidden = owner.handle();
        let load = hidden.begin_load().unwrap();
        let editor = owner.handle();
        assert!(owner.blocks_close());
        assert!(editor.begin_load().is_none());
        assert!(editor.begin_save().is_none());
        assert!(hidden.finish_load(load));
        hidden.loaded(store::load_checked_workspaces(&hidden.path(), || true).unwrap());
        assert!(!owner.blocks_close());
        hidden.rows_mut()[0].name = "Background".into();
        hidden.bump();
        let save = hidden.begin_save().unwrap();
        assert!(owner.blocks_close());
        assert!(editor.begin_load().is_none());
        let revision = save.revision();
        let result = save.execute(|| true).unwrap();
        assert_eq!(hidden.finish_save(revision, Some(result)), Some(true));
        assert!(!owner.blocks_close());
        assert_eq!(editor.rows()[0].name, "Background");
        assert!(!editor.finish_load(load));
    }

    #[::core::prelude::v1::test]
    fn hidden_autosave_checks_setting_epoch_and_pending_lane() {
        let (_dir, source) = fixture();
        let mut owner = WorkspaceDraftOwner::new(source.path().to_owned());
        let draft = owner.handle();
        draft.loaded(source);
        draft.rows_mut()[0].name = "Dirty".into();
        draft.bump();
        assert_eq!(owner.autosave_decision(0, false), AutosaveDecision::Stop);
        assert_eq!(owner.autosave_decision(0, true), AutosaveDecision::Save);
        owner.autosave_epoch = 1;
        assert_eq!(owner.autosave_decision(0, true), AutosaveDecision::Stop);
        let request = draft.begin_save().unwrap();
        assert_eq!(owner.autosave_decision(1, true), AutosaveDecision::Wait);
        let revision = request.revision();
        assert!(request.execute(|| false).is_err());
        draft.finish_save(revision, None);
        assert_eq!(owner.autosave_decision(1, true), AutosaveDecision::Save);
    }

    #[::core::prelude::v1::test]
    fn hidden_discard_requires_exact_dirty_revision_and_idle_lane() {
        let (_dir, source) = fixture();
        let mut owner = WorkspaceDraftOwner::new(source.path().to_owned());
        let handle = owner.handle();
        handle.loaded(source);
        handle.rows_mut()[0].name = "Changed".into();
        handle.bump();
        let observed = handle.revision();
        handle.rows_mut()[0].name = "Newer".into();
        handle.bump();
        assert!(!owner.discard_if_current(observed));
        let revision = handle.revision();
        let save = handle.begin_save().unwrap();
        assert!(!owner.discard_if_current(revision));
        assert!(save.execute(|| false).is_err());
        handle.finish_save(revision, None);
        assert!(owner.discard_if_current(revision));
        assert_eq!(handle.rows()[0].name, "One");
        assert!(!owner.blocks_close());
    }

    #[::core::prelude::v1::test]
    fn hidden_binding_stages_only_exact_workspace_and_preserves_siblings() {
        let (_dir, source) = fixture();
        let owner = WorkspaceDraftOwner::new(source.path().to_owned());
        let handle = owner.handle();
        handle.loaded(source.clone());
        handle.rows_mut().push(MmWorkspace { id: "second".into(), name: "Unsaved sibling".into(), ..Default::default() });
        handle.bump();
        let binding = multi_launcher::virtual_desktop::VirtualDesktopBinding { id: multi_launcher::virtual_desktop::VirtualDesktopId::parse("00000001-0000-0000-0000-000000000000").unwrap(), cached_name: Some("Desk".into()) };
        assert_eq!(handle.stage_desktop_binding("one", Some(binding.clone())), Ok(true));
        handle.bump();
        assert_eq!(owner.handle().rows()[0].virtual_desktop, Some(binding));
        assert_eq!(owner.handle().rows()[1].name, "Unsaved sibling");
        assert!(multi_launcher::multi_manager::store::checked_workspace_source_is_current(&source));
        assert_eq!(handle.stage_desktop_binding("one", None), Ok(true));
        handle.bump();
        handle.rows_mut().push(MmWorkspace { id: "one".into(), ..Default::default() });
        assert!(handle.stage_desktop_binding("one", None).is_err());
    }
}
