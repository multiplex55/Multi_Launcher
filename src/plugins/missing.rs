use crate::actions::Action;
use crate::common::persistence::LoadState;
use crate::plugin::{Plugin, PluginSearchUpdates};
use crate::plugins::bookmarks::{BOOKMARKS_FILE, load_bookmarks_typed};
use crate::plugins::fav::{FAV_FILE, load_favs_typed};
use crate::plugins::folders::{FOLDERS_FILE, default_folders, load_folders_typed};
use crate::target_repair::{TargetInspection, inspect_target};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use url::Url;

const REFRESH_TTL: Duration = Duration::from_secs(5);
const SOURCE: &str = "missing";

#[derive(Clone, Default)]
pub(crate) struct MissingScanInputs {
    state: Arc<Mutex<CustomActionInput>>,
}

#[derive(Clone, Default)]
struct CustomActionInput {
    revision: u64,
    actions: Arc<Vec<Action>>,
}

impl MissingScanInputs {
    pub(crate) fn replace_custom_actions(&self, actions: Arc<Vec<Action>>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.actions.as_slice() == actions.as_slice() {
            return;
        }
        state.revision = state.revision.wrapping_add(1).max(1);
        state.actions = actions;
    }

    fn snapshot(&self) -> CustomActionInput {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn is_current(&self, revision: u64) -> bool {
        self.state
            .lock()
            .map(|state| state.revision == revision)
            .unwrap_or(false)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MissingRowSource {
    Custom { index: usize },
    Maintenance(MissingMaintenance),
    Diagnostic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MissingMaintenance {
    Folder(super::folders::FolderEntry),
    Favorite(super::fav::FavoriteRowTarget),
    Bookmark(super::bookmarks::BookmarkEntry),
}

impl MissingMaintenance {
    pub fn description(&self) -> String {
        match self {
            Self::Folder(entry) => format!("Folder: {}", entry.path),
            Self::Favorite(target) => {
                let entry = target.entry();
                format!("Favorite: {}\n{}", entry.label, entry.args.as_deref().unwrap_or(&entry.action))
            }
            Self::Bookmark(entry) => format!("Bookmark: {}", entry.url),
        }
    }

    /// The reviewed record, never the display command, selects the store row.
    pub fn remove(&self, root: &Path, current: impl Fn() -> bool) -> anyhow::Result<()> {
        use super::{bookmarks, fav, folders};
        let store = |name: &str| root.join(name).into_os_string().into_string()
            .map_err(|_| anyhow::anyhow!("The saved-entry store path is not Unicode."));
        let still_missing = |path: &str| current()
            && matches!(inspect_target(path), TargetInspection::Missing) && current();
        match self {
            Self::Folder(entry) => {
                folders::checked_folder_update(&store(FOLDERS_FILE)?, entry,
                    folders::CheckedFolderMutation::Remove, || still_missing(&entry.path))?;
            }
            Self::Favorite(target) => {
                let entry = target.entry();
                fav::remove_missing_favorite(&store(FAV_FILE)?, target,
                    || still_missing(entry.args.as_deref().unwrap_or(&entry.action)))?;
            }
            Self::Bookmark(entry) => {
                bookmarks::checked_bookmark_update(&store(BOOKMARKS_FILE)?, entry,
                    bookmarks::CheckedBookmarkMutation::Remove, || current() && Url::parse(&entry.url).is_err())?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingRow {
    pub action: Action,
    pub source: MissingRowSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MissingStatus { Checking, Unavailable, Ready, Uncertain, NoIssues }

#[derive(Clone)]
pub struct MissingProjection {
    pub status: MissingStatus,
    pub rows: Vec<MissingRow>,
    pub custom_actions: Arc<Vec<Action>>,
    revision: u64,
    ticket: u64,
}

#[derive(Clone)]
struct ScanCache {
    input_revision: u64,
    created: Instant,
    projection: Arc<MissingProjection>,
}

#[derive(Default)]
struct RuntimeState {
    active_ticket: Option<u64>,
    cache: Option<ScanCache>,
    terminal: bool,
}

enum ScanCommand {
    Scan {
        ticket: u64,
        input: CustomActionInput,
    },
    Shutdown,
}

/// Missing-target discovery is explicitly requested and performed away from
/// the search/UI thread. The provider itself only reads a last-good result and
/// reports a normal refresh ticket while the worker is active.
pub struct MissingPlugin {
    updates: Arc<PluginSearchUpdates>,
    inputs: MissingScanInputs,
    state: Arc<Mutex<RuntimeState>>,
    sender: Option<SyncSender<ScanCommand>>,
    worker: Option<JoinHandle<()>>,
    reaper: Option<crate::thread_reaper::ReapPermit>,
    cancelled: Arc<AtomicBool>,
}

impl Default for MissingPlugin {
    fn default() -> Self {
        Self::new(
            Arc::new(PluginSearchUpdates::default()),
            MissingScanInputs::default(),
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        )
    }
}

impl MissingPlugin {
    pub(crate) fn new(
        updates: Arc<PluginSearchUpdates>,
        inputs: MissingScanInputs,
        root: PathBuf,
    ) -> Self {
        Self::new_with_actions_validation(updates, inputs, root, false)
    }

    fn new_with_actions_validation(
        updates: Arc<PluginSearchUpdates>, inputs: MissingScanInputs, root: PathBuf, validate_actions: bool,
    ) -> Self {
        let state = Arc::new(Mutex::new(RuntimeState::default()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let Ok(reaper) = crate::thread_reaper::reserve() else {
            return Self {
                updates,
                inputs,
                state: Arc::new(Mutex::new(RuntimeState {
                    terminal: true,
                    ..RuntimeState::default()
                })),
                sender: None,
                worker: None,
                reaper: None,
                cancelled,
            };
        };
        let (sender, receiver) = sync_channel(1);
        let worker_state = Arc::clone(&state);
        let worker_inputs = inputs.clone();
        let worker_updates = Arc::clone(&updates);
        let worker_cancelled = Arc::clone(&cancelled);
        let notifier = reaper.completion_notifier();
        let worker = thread::Builder::new()
            .name("missing-target-scan".into())
            .spawn(move || {
                let _completion_notifier = notifier;
                run_scans(
                    receiver,
                    worker_state,
                    worker_inputs,
                    worker_updates,
                    worker_cancelled,
                    root,
                    validate_actions,
                );
            });
        match worker {
            Ok(worker) => Self {
                updates,
                inputs,
                state,
                sender: Some(sender),
                worker: Some(worker),
                reaper: Some(reaper),
                cancelled,
            },
            Err(_) => Self {
                updates,
                inputs,
                state: Arc::new(Mutex::new(RuntimeState {
                    terminal: true,
                    ..RuntimeState::default()
                })),
                sender: None,
                worker: None,
                reaper: None,
                cancelled,
            },
        }
    }

    fn explicit_scan_query(query: &str) -> bool {
        query.trim().eq_ignore_ascii_case("check missing")
    }

    fn partial_query(query: &str) -> bool {
        let query = query.trim();
        let prefix = "check missing";
        !query.is_empty()
            && query.len() < prefix.len()
            && prefix.starts_with(&query.to_ascii_lowercase())
    }

    fn schedule_scan(&self) -> Vec<Action> {
        let input = self.inputs.snapshot();
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.terminal {
            return vec![status_action(
                "Missing-target checks are unavailable right now.",
                "missing:status:unavailable",
            )];
        }
        if let Some(cache) = state.cache.as_ref()
            && cache.input_revision == input.revision
            && cache.created.elapsed() < REFRESH_TTL
            && state.active_ticket.is_none()
        {
            return cache.projection.rows.iter().map(|row| row.action.clone()).collect();
        }

        let ticket = self.updates.schedule_or_join(SOURCE);
        crate::plugin::record_search_refresh_ticket(SOURCE, ticket.id);
        if ticket.start {
            state.active_ticket = Some(ticket.id);
            let command = ScanCommand::Scan {
                ticket: ticket.id,
                input,
            };
            let send_result = self.sender.as_ref().map(|sender| sender.try_send(command));
            if !matches!(send_result, Some(Ok(()))) {
                state.active_ticket = None;
                state.terminal = true;
                self.updates.cancel_ticket(SOURCE, ticket.id);
                return vec![status_action(
                    "Missing-target checks are unavailable right now.",
                    "missing:status:unavailable",
                )];
            }
        } else {
            state.active_ticket.get_or_insert(ticket.id);
        }
        vec![status_action(
            "Checking saved targets…",
            "missing:status:checking",
        )]
    }
}

/// Frontend adapter over the same ticketed worker used by the stock plugin.
pub struct MissingFrontend {
    plugin: MissingPlugin,
}

impl MissingFrontend {
    pub fn new(root: &crate::platform::app_data::AppDataRoot, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(wake);
        let plugin = MissingPlugin::new_with_actions_validation(updates, MissingScanInputs::default(), root.path().to_path_buf(), true);
        Self { plugin }
    }

    /// Request only the complete maintenance query. Scanning stays on the existing worker.
    pub fn request(&self, query: &str, custom_actions: Arc<Vec<Action>>) -> Option<Arc<MissingProjection>> {
        if !MissingPlugin::explicit_scan_query(query) { return None; }
        self.plugin.inputs.replace_custom_actions(custom_actions.clone());
        let input = self.plugin.inputs.snapshot();
        let actions = self.plugin.schedule_scan();
        let state = self.plugin.state.lock().ok()?;
        if !state.terminal && state.active_ticket.is_none() {
            if let Some(cache) = &state.cache
                && cache.input_revision == input.revision && cache.created.elapsed() < REFRESH_TTL {
                return Some(cache.projection.clone());
            }
        }
        let status = if state.terminal { MissingStatus::Unavailable } else { MissingStatus::Checking };
        Some(Arc::new(MissingProjection {
            status,
            rows: actions.into_iter().map(diagnostic_row).collect(),
            custom_actions,
            revision: input.revision,
            ticket: state.active_ticket.unwrap_or(0),
        }))
    }

    /// A completed projection authorizes only its exact still-current scan and full input snapshot.
    pub fn is_current(&self, projection: &Arc<MissingProjection>, actions: &[Action]) -> bool {
        if projection.custom_actions.as_slice() != actions || !self.plugin.inputs.is_current(projection.revision) { return false; }
        self.plugin.state.lock().ok().is_some_and(|state| {
            !state.terminal && state.active_ticket.is_none() && state.cache.as_ref().is_some_and(|cache| {
                cache.created.elapsed() < REFRESH_TTL && cache.projection.ticket == projection.ticket
                    && Arc::ptr_eq(&cache.projection, projection)
            })
        })
    }

    /// Retire only the completed scan that supplied a stale finding.
    pub fn invalidate(&self, projection: &Arc<MissingProjection>) -> bool {
        let Ok(mut state) = self.plugin.state.lock() else { return false; };
        if state.cache.as_ref().is_some_and(|cache| Arc::ptr_eq(&cache.projection, projection)) {
            state.cache = None;
            true
        } else { false }
    }
}

impl Drop for MissingPlugin {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        let active = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.active_ticket.take());
        if let Some(ticket) = active {
            self.updates.cancel_ticket(SOURCE, ticket);
        }
        if let Some(sender) = self.sender.take() {
            let _ = sender.try_send(ScanCommand::Shutdown);
            drop(sender);
        }
        if let (Some(worker), Some(reaper)) = (self.worker.take(), self.reaper.take())
            && let Err(error) = reaper.reap(worker)
        {
            tracing::error!(%error, "missing-target scan join supervision failed");
        }
    }
}

impl Plugin for MissingPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        if Self::partial_query(query) {
            return vec![status_action(
                "Type “check missing” to inspect saved targets.",
                "missing:status:complete-query",
            )];
        }
        if Self::explicit_scan_query(query) {
            return self.schedule_scan();
        }
        Vec::new()
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Check saved entries for missing targets"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![command_action()]
    }
}

pub fn command_action() -> Action {
    Action { label: "check missing".into(), desc: "Maintenance".into(), action: "query:check missing".into(), args: None }
}

fn run_scans(
    receiver: Receiver<ScanCommand>,
    state: Arc<Mutex<RuntimeState>>,
    inputs: MissingScanInputs,
    updates: Arc<PluginSearchUpdates>,
    cancelled: Arc<AtomicBool>,
    root: PathBuf,
    validate_actions: bool,
) {
    while let Ok(command) = receiver.recv() {
        let ScanCommand::Scan { ticket, input } = command else {
            break;
        };
        if cancelled.load(Ordering::Acquire) {
            updates.cancel_ticket(SOURCE, ticket);
            break;
        }
        let mut result = scan_saved_entries(&root, &input.actions, &cancelled);
        if validate_actions && !canonical_actions_match(&root, &input.actions) {
            result.rows.retain(|row| !matches!(row.source, MissingRowSource::Custom { .. }));
            if result.status == MissingStatus::NoIssues { result.rows.clear(); }
            result.status = MissingStatus::Uncertain;
            if !result.rows.iter().any(|row| row.action.action == "missing:status:uncertain") {
                result.rows.push(diagnostic_row(status_action("Some saved targets could not be checked. Refresh after resolving access issues.", "missing:status:uncertain")));
            }
        }
        if cancelled.load(Ordering::Acquire) {
            updates.cancel_ticket(SOURCE, ticket);
            break;
        }
        if !inputs.is_current(input.revision) {
            if let Ok(mut state) = state.lock()
                && state.active_ticket == Some(ticket)
            {
                state.active_ticket = None;
            }
            updates.cancel_ticket(SOURCE, ticket);
            continue;
        }
        if let Ok(mut worker_state) = state.lock()
            && worker_state.active_ticket == Some(ticket)
        {
            worker_state.cache = Some(ScanCache {
                input_revision: input.revision,
                created: Instant::now(),
                projection: Arc::new(MissingProjection {
                    status: result.status,
                    rows: result.rows,
                    custom_actions: input.actions.clone(),
                    revision: input.revision,
                    ticket,
                }),
            });
            worker_state.active_ticket = None;
        }
        updates.publish_ticket(SOURCE, ticket);
    }
    if let Ok(mut state) = state.lock() {
        state.terminal = true;
    }
}

fn canonical_actions_match(root: &Path, expected: &[Action]) -> bool {
    match crate::actions::load_actions_typed(root.join("actions.json")) {
        Ok(LoadState::Loaded(rows)) => rows == expected,
        Ok(LoadState::Missing | LoadState::Empty) => expected.is_empty(),
        Err(_) => false,
    }
}

struct ScanOutput { rows: Vec<MissingRow>, status: MissingStatus }

fn scan_saved_entries(
    root: &Path,
    custom_actions: &[Action],
    cancelled: &AtomicBool,
) -> ScanOutput {
    let mut results = Vec::new();
    let mut uncertain = false;
    let folder_path = root.join(FOLDERS_FILE);
    let folders = match load_folders_typed(&folder_path) {
        Ok(LoadState::Loaded(folders)) => folders,
        Ok(LoadState::Missing | LoadState::Empty) => default_folders(),
        Err(_) => {
            uncertain = true;
            Vec::new()
        }
    };
    for folder in folders {
        if cancelled.load(Ordering::Acquire) {
            return ScanOutput { rows: Vec::new(), status: MissingStatus::Unavailable };
        }
        match inspect_target(&folder.path) {
            TargetInspection::Missing => {
                let display_name = folder.alias.as_deref().unwrap_or(&folder.label);
                results.push(diagnostic_row(Action {
                    label: display_name.to_owned(),
                    desc: folder.path.clone(),
                    action: folder.path.clone(),
                    args: None,
                }));
                results.push(MissingRow { source: MissingRowSource::Maintenance(MissingMaintenance::Folder(folder.clone())), action: Action {
                    label: format!("Remove missing folder {}", folder.path),
                    desc: "Maintenance".into(),
                    action: format!("folder:remove:{}", folder.path),
                    args: None,
                }});
            }
            TargetInspection::UnknownUnavailable | TargetInspection::NotFilesystem => {
                uncertain = true;
            }
            TargetInspection::Available(_) => {}
        }
    }

    let favorites_path = root.join(FAV_FILE);
    match load_favs_typed(&favorites_path) {
        Ok(LoadState::Loaded(favorites)) => {
            for (index, favorite) in favorites.iter().enumerate() {
                if cancelled.load(Ordering::Acquire) {
                    return ScanOutput { rows: Vec::new(), status: MissingStatus::Unavailable };
                }
                let path = favorite.args.as_deref().unwrap_or(&favorite.action);
                if !Path::new(path).is_absolute() {
                    continue;
                }
                match inspect_target(path) {
                    TargetInspection::Missing => {
                        let target = super::fav::FavoriteRowTarget::unique_label(index, favorite);
                        results.push(MissingRow { source: MissingRowSource::Maintenance(MissingMaintenance::Favorite(target)), action: Action {
                        label: format!("Remove missing fav {}", favorite.label),
                        desc: "Maintenance".into(),
                        action: format!("fav:remove:{}", favorite.label),
                        args: None,
                        }});
                    }
                    TargetInspection::UnknownUnavailable => uncertain = true,
                    TargetInspection::Available(_) | TargetInspection::NotFilesystem => {}
                }
            }
        }
        Ok(LoadState::Missing | LoadState::Empty) => {}
        Err(_) => uncertain = true,
    }

    let bookmarks_path = root.join(BOOKMARKS_FILE);
    match load_bookmarks_typed(&bookmarks_path) {
        Ok(LoadState::Loaded(bookmarks)) => {
            for bookmark in bookmarks {
                if Url::parse(&bookmark.url).is_err() {
                    results.push(MissingRow { source: MissingRowSource::Maintenance(MissingMaintenance::Bookmark(bookmark.clone())), action: Action {
                        label: format!("Remove invalid bookmark {}", bookmark.url),
                        desc: "Maintenance".into(),
                        action: format!("bookmark:remove:{}", bookmark.url),
                        args: None,
                    }});
                }
            }
        }
        Ok(LoadState::Missing | LoadState::Empty) => {}
        Err(_) => uncertain = true,
    }

    for (index, action) in custom_actions.iter().enumerate() {
        if cancelled.load(Ordering::Acquire) {
            return ScanOutput { rows: Vec::new(), status: MissingStatus::Unavailable };
        }
        if !Path::new(&action.action).is_absolute() {
            continue;
        }
        match inspect_target(&action.action) {
            TargetInspection::Missing => results.push(MissingRow { action: action.clone(), source: MissingRowSource::Custom { index } }),
            TargetInspection::UnknownUnavailable => uncertain = true,
            TargetInspection::Available(_) | TargetInspection::NotFilesystem => {}
        }
    }

    let status = if uncertain {
        results.push(diagnostic_row(status_action(
            "Some saved targets could not be checked. Refresh after resolving access issues.",
            "missing:status:uncertain",
        )));
        MissingStatus::Uncertain
    } else if results.is_empty() {
        results.push(diagnostic_row(status_action(
            "No missing entries were found.",
            "missing:status:complete",
        )));
        MissingStatus::NoIssues
    } else {
        MissingStatus::Ready
    };
    ScanOutput { rows: results, status }
}

fn diagnostic_row(action: Action) -> MissingRow {
    MissingRow { action, source: MissingRowSource::Diagnostic }
}

fn status_action(label: &str, action: &str) -> Action {
    Action {
        label: label.to_owned(),
        desc: "Maintenance".into(),
        action: action.to_owned(),
        args: None,
    }
}

/// Informational maintenance rows are never launch targets, even when a
/// caller activates one through a legacy action boundary.
pub(crate) fn is_status_action(action: &str) -> bool {
    matches!(
        action,
        "missing:status:checking"
            | "missing:status:uncertain"
            | "missing:status:unavailable"
            | "missing:status:complete-query"
            | "missing:status:complete"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_action(path: &Path, label: &str) -> Action {
        Action {
            label: label.to_owned(),
            desc: "Saved target".into(),
            action: path.to_string_lossy().into_owned(),
            args: Some("--kept exactly".into()),
        }
    }

    #[test]
    fn missing_maintenance_removes_only_reviewed_records_and_rechecks_targets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let folder = root.join("absent-directory");
        let file = root.join("absent-document.txt");
        let folders = root.join(FOLDERS_FILE);
        let favorites = root.join(FAV_FILE);
        let bookmarks = root.join(BOOKMARKS_FILE);
        let write = |path: &Path, value: serde_json::Value| std::fs::write(path, value.to_string()).unwrap();
        let original_folder = serde_json::json!({"label":"Docs", "path":folder, "alias":"Old"});
        let original_fav = serde_json::json!({"label":"Document", "action":"reader", "args":file});
        let original_bookmark = serde_json::json!({"url":"not a URL", "alias":"Example"});
        write(&folders, serde_json::json!([original_folder]));
        write(&favorites, serde_json::json!([original_fav]));
        write(&bookmarks, serde_json::json!([original_bookmark]));
        let scan = scan_saved_entries(root, &[], &AtomicBool::new(false));
        assert!(matches!(scan.rows[0].source, MissingRowSource::Diagnostic));
        let targets = scan.rows.iter().filter_map(|row| match &row.source {
            MissingRowSource::Maintenance(target) => Some(target),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(targets.len(), 3);
        for (target, path) in targets.iter().zip([&folders, &favorites, &bookmarks]) {
            let before = std::fs::read(path).unwrap();
            assert!(target.remove(root, || false).is_err());
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, "restored").unwrap();
        assert!(targets[0].remove(root, || true).is_err());
        assert!(targets[1].remove(root, || true).is_err());
        assert!(folder.is_dir());
        assert_eq!(std::fs::read(&file).unwrap(), b"restored");
        std::fs::remove_dir(&folder).unwrap();
        std::fs::remove_file(&file).unwrap();
        let before = std::fs::read(&favorites).unwrap();
        let checks = std::cell::Cell::new(0);
        assert!(targets[1].remove(root, || {
            checks.set(checks.get() + 1);
            checks.get() <= 2
        }).is_err());
        assert_eq!(std::fs::read(&favorites).unwrap(), before);
        write(&folders, serde_json::json!([original_folder, original_folder]));
        write(&favorites, serde_json::json!([original_fav, {"label":"DOCUMENT","action":"other"}]));
        write(&bookmarks, serde_json::json!([{"url":"not a URL", "alias":"Changed"}]));
        for (target, path) in targets.iter().zip([&folders, &favorites, &bookmarks]) {
            let before = std::fs::read(path).unwrap();
            assert!(target.remove(root, || true).is_err());
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        write(&folders, serde_json::json!([original_folder]));
        write(&favorites, serde_json::json!([original_fav]));
        write(&bookmarks, serde_json::json!([original_bookmark]));
        for (target, path) in targets.iter().zip([&folders, &favorites, &bookmarks]) {
            target.remove(root, || true).unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap(), serde_json::json!([]));
        }
    }

    #[test]
    fn frontend_projection_preserves_custom_provenance_and_rejects_stale_input() {
        let dir = tempfile::tempdir().unwrap();
        for file in [BOOKMARKS_FILE, FAV_FILE, FOLDERS_FILE] {
            std::fs::write(dir.path().join(file), "[]").unwrap();
        }
        let root = crate::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let missing = saved_action(&dir.path().join("missing.exe"), "Exact app");
        let actions = Arc::new(vec![missing.clone(), missing.clone()]);
        std::fs::write(dir.path().join("actions.json"), serde_json::to_vec(actions.as_ref()).unwrap()).unwrap();
        let (wake, received) = std::sync::mpsc::channel();
        let frontend = MissingFrontend::new(&root, Arc::new(move || { let _ = wake.send(()); }));
        assert!(frontend.request("check missing extra", actions.clone()).is_none());
        assert!(matches!(frontend.request("check missing", actions.clone()).unwrap().status, MissingStatus::Checking | MissingStatus::Ready));
        received.recv_timeout(Duration::from_secs(5)).expect("scan publishes wake");
        let completed = frontend.request("check missing", actions.clone()).unwrap();
        assert_eq!(completed.status, MissingStatus::Ready);
        assert!(frontend.is_current(&completed, &actions));
        assert_eq!(completed.rows.iter().filter(|row| matches!(row.source, MissingRowSource::Custom { .. })).count(), 2);
        assert_eq!(completed.rows[0].action, missing);
        assert_eq!(completed.rows[0].source, MissingRowSource::Custom { index: 0 });
        assert_eq!(completed.rows[1].source, MissingRowSource::Custom { index: 1 });
        assert_eq!(completed.rows[0].action.args.as_deref(), Some("--kept exactly"));
        assert!(frontend.invalidate(&completed));
        assert!(!frontend.invalidate(&completed));
        assert!(!frontend.is_current(&completed, &actions));
        let changed = Arc::new(vec![saved_action(&dir.path().join("other.exe"), "New")]);
        let _ = frontend.request("check missing", changed.clone());
        assert!(!frontend.is_current(&completed, &actions));
        assert!(!frontend.is_current(&completed, &changed));
    }

    #[test]
    fn scan_status_distinguishes_empty_and_uncertain_sources() {
        let dir = tempfile::tempdir().unwrap();
        for file in [BOOKMARKS_FILE, FAV_FILE, FOLDERS_FILE] {
            std::fs::write(dir.path().join(file), "[]").unwrap();
        }
        let cancelled = AtomicBool::new(false);
        let clean = scan_saved_entries(dir.path(), &[], &cancelled);
        assert_eq!(clean.status, MissingStatus::NoIssues);
        std::fs::write(dir.path().join(BOOKMARKS_FILE), "[broken").unwrap();
        let uncertain = scan_saved_entries(dir.path(), &[], &cancelled);
        assert_eq!(uncertain.status, MissingStatus::Uncertain);
        assert!(uncertain.rows.iter().any(|row| row.action.action == "missing:status:uncertain"));
    }

    #[test]
    fn canonical_actions_guard_rejects_malformed_and_external_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actions.json");
        let action = saved_action(&dir.path().join("missing.exe"), "Exact");
        assert!(canonical_actions_match(dir.path(), &[]));
        assert!(!canonical_actions_match(dir.path(), std::slice::from_ref(&action)));
        std::fs::write(&path, serde_json::to_vec(&[action.clone()]).unwrap()).unwrap();
        assert!(canonical_actions_match(dir.path(), std::slice::from_ref(&action)));
        let mut changed = action.clone(); changed.args = Some("changed".into());
        assert!(!canonical_actions_match(dir.path(), &[changed]));
        std::fs::write(&path, b"[broken").unwrap();
        assert!(!canonical_actions_match(dir.path(), &[]));
    }

    #[test]
    fn explicit_maintenance_query_is_async_and_returns_exact_missing_custom_record() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("not-created.exe");
        std::fs::write(dir.path().join(BOOKMARKS_FILE), "[]").unwrap();
        std::fs::write(dir.path().join(FAV_FILE), "[]").unwrap();
        std::fs::write(dir.path().join(FOLDERS_FILE), "[]").unwrap();
        let updates = Arc::new(PluginSearchUpdates::default());
        let inputs = MissingScanInputs::default();
        let expected = saved_action(&missing, "Keep full record");
        inputs.replace_custom_actions(Arc::new(vec![expected.clone()]));
        let plugin = MissingPlugin::new(Arc::clone(&updates), inputs, dir.path().to_path_buf());

        let partial = plugin.search("check miss");
        assert_eq!(partial[0].action, "missing:status:complete-query");
        assert_eq!(updates.active_ticket(SOURCE), None);

        let first = plugin.search("check missing");
        assert_eq!(first[0].action, "missing:status:checking");
        let ticket = updates
            .active_ticket(SOURCE)
            .expect("explicit query schedules scan");
        assert!(!updates.ticket_resolved(SOURCE, ticket));

        let mut completed = None;
        for _ in 0..20_000 {
            let found = plugin.search("check missing");
            if found.iter().any(|action| action == &expected) {
                completed = Some(found);
                break;
            }
            thread::yield_now();
        }
        let completed = completed.expect("worker publishes the missing custom record");
        assert!(completed.iter().any(|action| action == &expected));
        assert!(updates.ticket_resolved(SOURCE, ticket));
    }

    #[test]
    fn maintenance_query_requires_the_complete_command_before_scanning() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(BOOKMARKS_FILE), "[]").unwrap();
        std::fs::write(dir.path().join(FAV_FILE), "[]").unwrap();
        std::fs::write(dir.path().join(FOLDERS_FILE), "[]").unwrap();
        let updates = Arc::new(PluginSearchUpdates::default());
        let plugin = MissingPlugin::new(
            Arc::clone(&updates),
            MissingScanInputs::default(),
            dir.path().to_path_buf(),
        );

        assert_eq!(
            plugin.search("check missing anything"),
            Vec::<Action>::new(),
            "extending the command must not repeat filesystem inspection"
        );
        assert_eq!(updates.active_ticket(SOURCE), None);
        assert_eq!(
            plugin.search(" CHECK MISSING ")[0].action,
            "missing:status:checking"
        );
    }
}
