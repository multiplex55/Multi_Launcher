use crate::actions::Action;
use crate::common::json_watch::{JsonWatcher, watch_json};
use crate::common::persistence::{LoadState, PersistenceError, load_json, save_json_atomic};
use crate::plugin::Plugin;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const FOLDERS_FILE: &str = "folders.json";
static FOLDERS_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));
static LIVE_FOLDERS: Lazy<super::live_snapshot::LiveSnapshotRegistry<FolderEntry>> =
    Lazy::new(super::live_snapshot::LiveSnapshotRegistry::new);
static FOLDERS_VERSION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn folders_version() -> u64 {
    FOLDERS_VERSION.load(Ordering::SeqCst)
}

fn bump_folders_version() {
    FOLDERS_VERSION.fetch_add(1, Ordering::SeqCst);
}

/// Resolve a displayed folder result to the current full owner record.
///
/// Legacy search rows contain only a display label and path. Repair needs the
/// complete saved record and rejects rows that are ambiguous or no longer
/// match the live folder snapshot.
pub fn repair_target_for_result(
    action: &Action,
) -> Result<crate::target_repair::SelectedTarget, &'static str> {
    if action.args.is_some() || action.action != action.desc {
        return Err("The folder result is no longer available for repair.");
    }
    let before = folders_version();
    let entries = LIVE_FOLDERS
        .snapshot(FOLDERS_FILE)
        .ok_or("The folder list is unavailable; refresh it before repairing.")?;
    let after = folders_version();
    if before != after {
        return Err("The folder list changed; refresh it before repairing.");
    }
    let mut matches = entries.into_iter().enumerate().filter(|(_, entry)| {
        entry.path == action.action
            && entry.alias.as_deref().unwrap_or(&entry.label) == action.label
    });
    let (index, entry) = matches
        .next()
        .ok_or("The folder result is stale; refresh it before repairing.")?;
    if matches.next().is_some() {
        return Err("This folder result is ambiguous; select it from the folder list.");
    }
    Ok(crate::target_repair::SelectedTarget::folder_at_version(
        entry, index, after,
    ))
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub label: String,
    pub path: String,
    #[serde(default)]
    pub alias: Option<String>,
}

pub(crate) const PICKER_MAX_ENTRIES: usize = 4096;
pub(crate) const PICKER_MAX_BYTES: usize = 1024 * 1024;

pub(crate) fn picker_within_limits(count: usize, mut lengths: impl Iterator<Item = usize>) -> bool {
    count <= PICKER_MAX_ENTRIES
        && lengths
            .try_fold(0usize, |total, length| total.checked_add(length))
            .is_some_and(|bytes| bytes <= PICKER_MAX_BYTES)
}

pub(crate) fn folder_picker_within_limits(entries: &[FolderEntry]) -> bool {
    picker_within_limits(
        entries.len(),
        entries.iter().flat_map(|entry| {
            [
                entry.label.len(),
                entry.path.len(),
                entry.alias.as_ref().map_or(0, String::len),
            ]
        }),
    )
}

#[derive(Clone)]
pub struct SavedFoldersSnapshot {
    path: std::path::PathBuf,
    pub(crate) version: u64,
    pub(crate) entries: Arc<Vec<FolderEntry>>,
}

impl SavedFoldersSnapshot {
    pub fn entries(&self) -> &[FolderEntry] {
        &self.entries
    }

    pub fn version(&self) -> u64 {
        self.version
    }
}

fn bounded_picker_entries(entries: &[FolderEntry]) -> anyhow::Result<Vec<FolderEntry>> {
    if !folder_picker_within_limits(entries) {
        anyhow::bail!("Saved folders exceed the picker limit");
    }
    Ok(entries.to_vec())
}

/// Capture a coherent, bounded view of the folder owner's last-good state.
pub fn saved_folders_snapshot(path: &str) -> anyhow::Result<SavedFoldersSnapshot> {
    {
        let _transaction = folders_transaction_guard();
        if let Some(live) = LIVE_FOLDERS.get_existing(path) {
            let entries = live
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return Ok(SavedFoldersSnapshot {
                path: super::live_snapshot::normalized_path(Path::new(path)),
                version: folders_version(),
                entries: Arc::new(bounded_picker_entries(&entries)?),
            });
        }
    }
    // Read admission precedes the transaction, matching folder writers' lock order.
    let _permit = crate::common::repair_watch::require_persisted_read(Path::new(path))?;
    let _transaction = folders_transaction_guard();
    let entries = if let Some(live) = LIVE_FOLDERS.get_existing(path) {
        let entries = live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        bounded_picker_entries(&entries)?
    } else {
        let entries = match load_folders_typed_unfenced(path)? {
            LoadState::Missing | LoadState::Empty => default_folders(),
            LoadState::Loaded(entries) => entries,
        };
        bounded_picker_entries(&entries)?
    };
    Ok(SavedFoldersSnapshot {
        path: super::live_snapshot::normalized_path(Path::new(path)),
        version: folders_version(),
        entries: Arc::new(entries),
    })
}

pub fn revalidate_saved_folder(
    path: &str,
    snapshot: &SavedFoldersSnapshot,
    index: usize,
) -> anyhow::Result<FolderEntry> {
    if snapshot.path != super::live_snapshot::normalized_path(Path::new(path)) {
        anyhow::bail!("Saved folder store changed; refresh the picker");
    }
    let current = saved_folders_snapshot(path)?;
    let selected = snapshot
        .entries
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("Saved folder is unavailable"))?;
    if current.version != snapshot.version || current.entries.get(index) != Some(selected) {
        anyhow::bail!("Saved folders changed; refresh the picker");
    }
    Ok(selected.clone())
}

/// Return a set of default commonly used folders.
pub fn default_folders() -> Vec<FolderEntry> {
    let mut out = Vec::new();
    if let Some(p) = dirs_next::home_dir() {
        out.push(FolderEntry {
            label: "Home".into(),
            path: p.to_string_lossy().into(),
            alias: None,
        });
    }
    if let Some(p) = dirs_next::download_dir() {
        out.push(FolderEntry {
            label: "Downloads".into(),
            path: p.to_string_lossy().into(),
            alias: None,
        });
    }
    if let Some(p) = dirs_next::desktop_dir() {
        out.push(FolderEntry {
            label: "Desktop".into(),
            path: p.to_string_lossy().into(),
            alias: None,
        });
    }
    if let Some(p) = dirs_next::document_dir() {
        out.push(FolderEntry {
            label: "Documents".into(),
            path: p.to_string_lossy().into(),
            alias: None,
        });
    }
    out
}

/// Load folder entries from `path` or return the defaults if the file is empty.
pub fn load_folders(path: &str) -> anyhow::Result<Vec<FolderEntry>> {
    match load_folders_typed(path)? {
        LoadState::Missing | LoadState::Empty => Ok(default_folders()),
        LoadState::Loaded(folders) => Ok(folders),
    }
}

pub fn load_folders_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<FolderEntry>>, PersistenceError> {
    let path = path.as_ref();
    let _permit = crate::common::repair_watch::require_persisted_read(path)?;
    load_folders_typed_unfenced(path)
}

pub(crate) fn load_folders_typed_unfenced(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<FolderEntry>>, PersistenceError> {
    load_json(path)
}

/// Save `folders` to `path` in JSON format.
pub fn save_folders(path: &str, folders: &[FolderEntry]) -> anyhow::Result<()> {
    let replacement = folders.to_vec();
    update_folders(path, move |current| {
        *current = replacement;
        Ok(true)
    })
    .map(|_| ())
}

pub fn update_folders(
    path: &str,
    mutate: impl FnOnce(&mut Vec<FolderEntry>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<FolderEntry>> {
    let _permit = crate::common::repair_watch::require_path_read(Path::new(path))?;
    let _transaction = folders_transaction_guard();
    let mut folders = match load_folders_typed_unfenced(path)? {
        LoadState::Missing | LoadState::Empty => default_folders(),
        LoadState::Loaded(folders) => folders,
    };
    if mutate(&mut folders)? {
        save_json_atomic(path, &folders)?;
        LIVE_FOLDERS.publish(path, &folders);
        bump_folders_version();
    }
    Ok(folders)
}

pub(crate) fn folders_transaction_guard() -> MutexGuard<'static, ()> {
    FOLDERS_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Publish a folder snapshot after a coordinated persistence operation has
/// committed. Callers must hold `folders_transaction_guard` while writing and
/// publish only after all related stores have reached their final state.
pub(crate) fn publish_repaired_folders(path: &str, folders: &[FolderEntry]) {
    LIVE_FOLDERS.publish(path, folders);
    bump_folders_version();
}

/// Append a folder path to the list stored at `path`.
///
/// Returns an error if the folder does not exist.
pub fn append_folder(path: &str, folder: &str) -> anyhow::Result<()> {
    if !std::path::Path::new(folder).exists() {
        anyhow::bail!("folder does not exist: {folder}");
    }

    let folder = folder.to_owned();
    update_folders(path, move |list| {
        if list.iter().any(|entry| entry.path == folder) {
            return Ok(false);
        }
        let label = std::path::Path::new(&folder)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.clone());
        list.push(FolderEntry {
            label,
            path: folder,
            alias: None,
        });
        Ok(true)
    })?;
    Ok(())
}

/// Read the unique complete record represented by a current folder Search row.
/// Ambiguous legacy rows cannot authorize a mutation.
pub fn checked_folder_search_entry(path: &str, action: &Action, removing: bool) -> anyhow::Result<FolderEntry> {
    let entries = load_folders(path)?;
    let mut matches = entries.iter().filter(|entry| {
        let expected = if removing {
            Action { label: format!("Remove folder {} ({})", entry.label, entry.path), desc: entry.path.clone(),
                action: format!("folder:remove:{}", entry.path), args: None }
        } else {
            let (label, desc, target) = folder_search_row(entry);
            Action { label: label.to_owned(), desc: desc.to_owned(), action: target.to_owned(), args: None }
        };
        expected == *action
    });
    let entry = matches.next().ok_or_else(|| anyhow::anyhow!("Folder result is stale; refresh Search."))?;
    if matches.next().is_some() { anyhow::bail!("Folder result is ambiguous; resolve duplicate entries first."); }
    if entries.iter().filter(|other| other.path == entry.path).count() != 1 {
        anyhow::bail!("Folder path is ambiguous; resolve duplicate entries first.");
    }
    Ok(entry.clone())
}

fn checked_folder_mutate(
    path: &str,
    current: impl Fn() -> bool,
    prepublish: impl Fn() -> bool,
    mutate: impl FnOnce(&mut Vec<FolderEntry>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<FolderEntry>> {
    use std::cell::Cell;
    use std::io::ErrorKind;
    let path = Path::new(path);
    let _permit = crate::common::repair_watch::require_path_read(path)?;
    let _transaction = folders_transaction_guard();
    let read = || -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    };
    anyhow::ensure!(current(), "Folder operation was superseded.");
    let observed = read()?;
    let mut entries = match observed.as_deref() {
        None => default_folders(),
        Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => default_folders(),
        Some(bytes) => serde_json::from_slice::<Vec<FolderEntry>>(bytes)?,
    };
    if !mutate(&mut entries)? {
        anyhow::ensure!(current() && read()? == observed && current(), "Folder store changed or the operation was superseded; refresh and retry.");
        anyhow::ensure!(prepublish(), "Folder is no longer a directory; choose it again.");
        return Ok(entries);
    }
    let bytes = serde_json::to_vec_pretty(&entries)?;
    let rejected = Cell::new(None);
    let result = crate::common::atomic_file::save_atomic_if(path, &bytes, || {
        if !current() || !read().is_ok_and(|latest| latest == observed) || !current() {
            rejected.set(Some("Folder store changed or the operation was superseded; refresh and retry.")); return false;
        }
        if !prepublish() { rejected.set(Some("Folder is no longer a directory; choose it again.")); return false; }
        if !current() { rejected.set(Some("Folder operation was superseded.")); return false; }
        true
    });
    if let Some(reason) = rejected.get() { anyhow::bail!(reason); }
    result?;
    LIVE_FOLDERS.publish(path.to_string_lossy().as_ref(), &entries);
    bump_folders_version();
    Ok(entries)
}

/// A checked folder record mutation.
pub enum CheckedFolderMutation { SetAlias(String), Remove }

/// Atomically mutate one unchanged, unambiguous canonical folder record.
pub fn checked_folder_update(path: &str, expected: &FolderEntry, mutation: CheckedFolderMutation, current: impl Fn() -> bool) -> anyhow::Result<Vec<FolderEntry>> {
    let expected = expected.clone();
    checked_folder_mutate(path, current, || true, move |entries| {
        let mut matching = entries.iter().enumerate().filter(|(_, entry)| entry.path == expected.path);
        let (index, entry) = matching.next().ok_or_else(|| anyhow::anyhow!("Folder was removed; refresh Search."))?;
        if matching.next().is_some() || *entry != expected { anyhow::bail!("Folder changed or is ambiguous; refresh Search."); }
        let alias = match mutation { CheckedFolderMutation::Remove => { entries.remove(index); return Ok(true); }, CheckedFolderMutation::SetAlias(alias) => alias };
        let replacement = (!alias.is_empty()).then_some(alias);
        if entries[index].alias == replacement { return Ok(false); }
        entries[index].alias = replacement; Ok(true)
    })
}

/// Add a real directory without silently accepting a stale non-directory target.
pub fn checked_add_folder(path: &str, folder: &str, current: impl Fn() -> bool) -> anyhow::Result<Vec<FolderEntry>> {
    let folder = folder.to_owned();
    let publish_folder = folder.clone();
    checked_folder_mutate(path, current, || Path::new(&publish_folder).is_dir(), move |entries| {
        if !Path::new(&folder).is_dir() { anyhow::bail!("Folder does not exist or is not a directory: {folder}"); }
        if entries.iter().any(|entry| entry.path == folder) { return Ok(false); }
        let label = Path::new(&folder).file_name().and_then(|name| name.to_str()).unwrap_or(&folder).to_owned();
        entries.push(FolderEntry { label, path: folder, alias: None }); Ok(true)
    })
}

/// Remove a folder entry matching `folder` from the file at `path`.
pub fn remove_folder(path: &str, folder: &str) -> anyhow::Result<()> {
    let folder = folder.to_owned();
    update_folders(path, move |list| {
        let Some(pos) = list.iter().position(|entry| entry.path == folder) else {
            return Ok(false);
        };
        list.remove(pos);
        Ok(true)
    })?;
    Ok(())
}

/// Set or clear the alias for a folder entry.
pub fn set_alias(path: &str, folder: &str, alias: &str) -> anyhow::Result<()> {
    let folder = folder.to_owned();
    let alias = alias.to_owned();
    update_folders(path, move |list| {
        let Some(item) = list.iter_mut().find(|entry| entry.path == folder) else {
            return Ok(false);
        };
        let updated = if alias.is_empty() { None } else { Some(alias) };
        if item.alias == updated {
            return Ok(false);
        }
        item.alias = updated;
        Ok(true)
    })?;
    Ok(())
}

pub struct FoldersPlugin {
    path: String,
    matcher: SkimMatcherV2,
    data: Arc<Mutex<Vec<FolderEntry>>>,
    #[allow(dead_code)]
    watcher: Option<JsonWatcher>,
}

impl FoldersPlugin {
    /// Return the one live record with this exact path. Duplicate paths cannot
    /// authorize authoring, even when their displayed labels differ.
    pub fn unique_search_target(&self, path: &str) -> Option<FolderEntry> {
        let entries = self.data.lock().ok()?;
        unique_folder_target(&entries, path)
    }

    /// Capture the backing records and the read-only results under one lock.
    /// Mutating pseudo-rows have no association authority.
    pub fn search_with_folder_page(&self, query: &str) -> (Vec<Action>, Option<Arc<[FolderEntry]>>) {
        let parsed = parse_folder_query(query);
        if !matches!(parsed, FolderQuery::List(_)) {
            return (self.search(query), None);
        }
        let Ok(entries) = self.data.lock() else {
            return (Vec::new(), None);
        };
        let rows = project_folder_query(parsed, &entries, &self.matcher);
        let page = (!rows.is_empty()).then(|| Arc::from(entries.as_slice()));
        (rows, page)
    }

    /// Snapshot current aliases for the requested Search targets.
    pub fn search_aliases_lc(
        &self,
        targets: &std::collections::HashSet<&str>,
    ) -> std::collections::HashMap<String, Option<String>> {
        self.data
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| targets.contains(entry.path.as_str()))
                    .map(|entry| {
                        (
                            entry.path.clone(),
                            entry.alias.as_ref().map(|alias| alias.to_lowercase()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Snapshot aliased row identities for Search presentation.
    pub fn aliased_search_rows(
        &self,
    ) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
        let mut aliases =
            std::collections::HashMap::<String, std::collections::HashSet<String>>::new();
        if let Ok(entries) = self.data.lock() {
            for entry in entries.iter() {
                if let Some(alias) = &entry.alias {
                    aliases
                        .entry(entry.path.clone())
                        .or_default()
                        .insert(alias.clone());
                }
            }
        }
        aliases
    }

    /// Create a new folders plugin.
    pub fn new() -> Self {
        Self::new_for_path(FOLDERS_FILE)
    }

    fn new_for_path(path: &str) -> Self {
        Self::new_for_path_with_wake(path, None)
    }

    /// Reuse the canonical watcher while notifying a retained frontend of valid reloads.
    pub fn new_with_wake(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::new_for_path_with_wake(FOLDERS_FILE, Some(wake))
    }

    /// Use the watched folder owner with an explicit store path.
    pub fn new_for_path_with_wake(path: &str, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let data = {
            let _transaction = folders_transaction_guard();
            let startup = match load_folders(path) {
                Ok(folders) => Some(folders),
                Err(error) => {
                    tracing::error!(%error, "folder startup retained invalid persisted file");
                    None
                }
            };
            LIVE_FOLDERS.get_or_create(path, startup)
        };
        let data_clone = data.clone();
        let path = path.to_string();
        let watcher = watch_json(&path, {
            let path = path.clone();
            move || {
                match reload_folder_snapshot(&path, &data_clone) {
                    Ok(true) => { if let Some(wake) = &wake { wake(); } }
                    Ok(false) => {}
                    Err(error) => tracing::error!(%error, "invalid folder reload retained last-good state"),
                }
            }
        })
        .ok();
        Self {
            path,
            matcher: SkimMatcherV2::default(),
            data,
            watcher,
        }
    }

    /// Refresh the shared last-good snapshot without replacing its watcher.
    pub fn refresh_from_persisted(&self) -> anyhow::Result<bool> {
        let _permit = crate::common::repair_watch::require_persisted_read(Path::new(&self.path))?;
        reload_folder_snapshot(&self.path, &self.data)
    }
}

fn unique_folder_target(entries: &[FolderEntry], path: &str) -> Option<FolderEntry> {
    let mut matches = entries.iter().filter(|entry| entry.path == path);
    let entry = matches.next()?;
    matches.next().is_none().then(|| entry.clone())
}

// Parsing is separate so the live provider does not acquire its data lock for
// Add or an unrelated prefix, as those queries do not need a snapshot.
#[derive(Clone, Copy)]
enum FolderQuery<'a> {
    Add(&'a str),
    Remove(&'a str),
    List(&'a str),
    Rejected,
}

fn parse_folder_query(query: &str) -> FolderQuery<'_> {
    if query.trim().eq_ignore_ascii_case("f rm") { return FolderQuery::Remove(""); }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "f add ") {
        let path = rest.trim();
        if !path.is_empty() {
            return FolderQuery::Add(path);
        }
    }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "f rm ") {
        return FolderQuery::Remove(rest.trim());
    }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "f list") {
        return FolderQuery::List(rest.trim());
    }
    match crate::common::strip_prefix_ci(query, "f") {
        Some(rest) => FolderQuery::List(rest.trim()),
        None => FolderQuery::Rejected,
    }
}

fn add_folder_action(path: &str) -> Action {
    Action {
        label: format!("Add folder {path}"),
        desc: "Folder".into(),
        action: format!("folder:add:{path}"),
        args: None,
    }
}

fn folder_search_row(entry: &FolderEntry) -> (&str, &str, &str) {
    (
        entry.alias.as_deref().unwrap_or(&entry.label),
        &entry.path,
        &entry.path,
    )
}

/// Check the full read-only Search row against the currently persisted data.
pub fn folder_search_result_is_current(path: &str, action: &Action) -> anyhow::Result<bool> {
    Ok(load_folders(path)?.iter().any(|entry| {
        let (label, desc, target) = folder_search_row(entry);
        action.label == label
            && action.desc == desc
            && action.action == target
            && action.args.is_none()
    }))
}

fn project_folder_query(
    query: FolderQuery<'_>,
    entries: &[FolderEntry],
    matcher: &SkimMatcherV2,
) -> Vec<Action> {
    let (filter, remove) = match query {
        FolderQuery::Add(path) => return vec![add_folder_action(path)],
        FolderQuery::Rejected => return Vec::new(),
        FolderQuery::Remove(filter) => (filter, true),
        FolderQuery::List(filter) => (filter, false),
    };
    entries
        .iter()
        .filter(|f| {
            matcher.fuzzy_match(&f.label, filter).is_some()
                || matcher.fuzzy_match(&f.path, filter).is_some()
                || f.alias
                    .as_ref()
                    .map(|a| matcher.fuzzy_match(a, filter).is_some())
                    .unwrap_or(false)
        })
        .map(|f| {
            if remove {
                Action {
                    label: format!("Remove folder {} ({})", f.label, f.path),
                    desc: f.path.clone(),
                    action: format!("folder:remove:{}", f.path),
                    args: None,
                }
            } else {
                let (label, desc, target) = folder_search_row(f);
                Action {
                    label: label.to_owned(),
                    desc: desc.to_owned(),
                    action: target.to_owned(),
                    args: None,
                }
            }
        })
        .collect()
}

/// Project a folder query against borrowed entries in provider order.
pub(crate) fn query_folder_entries(query: &str, entries: &[FolderEntry]) -> Vec<Action> {
    project_folder_query(
        parse_folder_query(query),
        entries,
        &SkimMatcherV2::default(),
    )
}

fn reload_folder_snapshot(path: &str, data: &Arc<Mutex<Vec<FolderEntry>>>) -> anyhow::Result<bool> {
    let _transaction = folders_transaction_guard();
    let folders = match load_folders_typed_unfenced(path)? {
        LoadState::Missing => anyhow::bail!("folders file was removed; retaining last-good state"),
        LoadState::Empty => default_folders(),
        LoadState::Loaded(folders) => folders,
    };
    if let Ok(mut current) = data.lock()
        && *current != folders
    {
        *current = folders;
        bump_folders_version();
        return Ok(true);
    }
    Ok(false)
}

impl Default for FoldersPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for FoldersPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let query = parse_folder_query(query);
        match query {
            FolderQuery::Add(path) => vec![add_folder_action(path)],
            FolderQuery::Rejected => Vec::new(),
            FolderQuery::List(_) | FolderQuery::Remove(_) => {
                let guard = match self.data.lock() {
                    Ok(g) => g,
                    Err(_) => return Vec::new(),
                };
                project_folder_query(query, &guard, &self.matcher)
            }
        }
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Search and manage favourite folders (prefix: `f`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search", "show_full_path"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "f".into(),
                desc: "Folder".into(),
                action: "query:f ".into(),
                args: None,
            },
            Action {
                label: "f list".into(),
                desc: "Folder".into(),
                action: "query:f list ".into(),
                args: None,
            },
            Action {
                label: "f add".into(),
                desc: "Folder".into(),
                action: "query:f add ".into(),
                args: None,
            },
            Action {
                label: "f rm".into(),
                desc: "Folder".into(),
                action: "query:f rm ".into(),
                args: None,
            },
        ]
    }

    fn query_prefixes(&self) -> &[&str] {
        &["f"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    static TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    fn folder(label: &str, path: &str, alias: Option<&str>) -> FolderEntry {
        FolderEntry {
            label: label.into(),
            path: path.into(),
            alias: alias.map(str::to_owned),
        }
    }

    #[test]
    fn checked_authoring_requires_exact_unique_current_record() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("folders.json"); let store = store.to_str().unwrap();
        let target = dir.path().join("owned"); std::fs::create_dir(&target).unwrap();
        let path = target.to_str().unwrap();
        checked_add_folder(store, path, || true).unwrap();
        let entries = load_folders(store).unwrap();
        let entry = entries.iter().find(|entry| entry.path == path).unwrap().clone();
        let row = query_folder_entries("f rm", std::slice::from_ref(&entry)).remove(0);
        assert_eq!(checked_folder_search_entry(store, &row, true).unwrap(), entry);
        checked_folder_update(store, &entry, CheckedFolderMutation::SetAlias("alias".into()), || true).unwrap();
        let committed = std::fs::read(store).unwrap();
        assert!(checked_folder_update(store, &entry, CheckedFolderMutation::Remove, || true).is_err());
        assert_eq!(std::fs::read(store).unwrap(), committed);
        let current = load_folders(store).unwrap().into_iter().find(|row| row.path == path).unwrap();
        update_folders(store, |rows| { rows.push(current.clone()); Ok(true) }).unwrap();
        let duplicate = std::fs::read(store).unwrap();
        assert!(checked_folder_update(store, &current, CheckedFolderMutation::Remove, || true).is_err());
        assert_eq!(std::fs::read(store).unwrap(), duplicate);
        update_folders(store, |rows| { rows.pop(); Ok(true) }).unwrap();
        checked_folder_update(store, &current, CheckedFolderMutation::Remove, || true).unwrap();
        assert!(!load_folders(store).unwrap().iter().any(|row| row.path == path));
        assert!(target.is_dir());
        assert!(checked_add_folder(store, store, || true).is_err());
    }

    #[test]
    fn checked_authoring_rejects_external_change_at_commit() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.json"); let store = path.to_str().unwrap();
        let entry = folder("One", "fixture", None);
        save_folders(store, &[entry.clone()]).unwrap();
        let replacement = serde_json::to_vec_pretty(&vec![folder("External", "other", None)]).unwrap();
        let calls = std::cell::Cell::new(0);
        let result = checked_folder_update(store, &entry, CheckedFolderMutation::Remove, || {
            let next = calls.get() + 1; calls.set(next);
            if next == 2 { std::fs::write(&path, &replacement).unwrap(); }
            true
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), replacement);
    }

    #[test]
    fn bare_remove_routes_without_stealing_similar_folder_queries() {
        let entries = vec![folder("rmfoo", "owned", None)];
        assert!(query_folder_entries("f rm", &entries)[0].action.starts_with("folder:remove:"));
        assert_eq!(query_folder_entries("f rmfoo", &entries)[0].action, "owned");
    }

    #[test]
    fn search_alias_snapshot_tracks_current_live_folder_rows() {
        let data = Arc::new(Mutex::new(vec![folder(
            "Work Documents",
            r"C:\other",
            Some("Old"),
        )]));
        let plugin = FoldersPlugin {
            path: String::new(),
            matcher: SkimMatcherV2::default(),
            data: Arc::clone(&data),
            watcher: None,
        };
        let targets = std::collections::HashSet::from([r"C:\other"]);
        assert_eq!(
            plugin.search_aliases_lc(&targets).get(r"C:\other"),
            Some(&Some("old".into()))
        );
        data.lock().unwrap()[0].alias = Some("Work".into());
        let aliases = plugin.search_aliases_lc(&targets);
        assert_eq!(aliases.get(r"C:\other"), Some(&Some("work".into())));
        let row = query_folder_entries("f list work", &data.lock().unwrap())[0].clone();
        let cached = crate::actions::search::CachedSearchEntry::from_action(&row);
        assert_eq!(
            crate::actions::search::score_provider_candidate(
                &row,
                &cached,
                "f list work",
                "work",
                true,
                false,
                &plugin.matcher,
                1.0,
                &aliases,
                &std::collections::HashMap::new(),
            ),
            Some(1.0)
        );
    }

    #[test]
    fn folder_query_projection_preserves_order_alias_paths_and_commands() {
        let entries = vec![
            folder("Atlas", r"C:\shared\atlas", Some("First alias")),
            folder("Birch", r"C:\shared\birch", Some("Second alias")),
        ];
        let plugin = FoldersPlugin {
            path: String::new(),
            matcher: SkimMatcherV2::default(),
            data: Arc::new(Mutex::new(entries.clone())),
            watcher: None,
        };
        for query in [
            "f list shared",
            "F first alias",
            "f rm shared",
            r"f add  C:\new  ",
            "other",
            "f add ",
        ] {
            let borrowed = query_folder_entries(query, &entries);
            let live = plugin.search(query);
            let (captured, page) = plugin.search_with_folder_page(query);
            assert_eq!(captured, live);
            if matches!(parse_folder_query(query), FolderQuery::List(_)) && !live.is_empty() {
                assert_eq!(page.as_deref(), Some(entries.as_slice()));
            } else {
                assert!(page.is_none());
            }
            let fields = |actions: Vec<Action>| {
                actions
                    .into_iter()
                    .map(|a| (a.label, a.desc, a.action, a.args))
                    .collect::<Vec<_>>()
            };
            assert_eq!(fields(borrowed), fields(live), "{query}");
        }
        let listed = query_folder_entries("f list shared", &entries);
        assert_eq!(
            listed
                .iter()
                .map(|a| (&*a.label, &*a.action))
                .collect::<Vec<_>>(),
            vec![
                ("First alias", r"C:\shared\atlas"),
                ("Second alias", r"C:\shared\birch")
            ]
        );
        let alias = query_folder_entries("f first alias", &entries);
        assert_eq!(alias[0].action, r"C:\shared\atlas");
        let removed = query_folder_entries("f rm shared", &entries);
        assert_eq!(removed[0].label, r"Remove folder Atlas (C:\shared\atlas)");
        assert_eq!(removed[0].action, r"folder:remove:C:\shared\atlas");
        assert_eq!(
            query_folder_entries(r"f add  C:\new  ", &entries)[0].action,
            r"folder:add:C:\new"
        );
    }

    #[test]
    fn saved_folder_picker_bounds_and_revalidates_live_and_fallback_records() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picker.json");
        let path = path.to_str().unwrap();
        let entries = vec![
            folder("Same", r"C:\one", Some("alias")),
            folder("Same", r"C:\two", None),
        ];
        std::fs::write(path, serde_json::to_vec(&entries).unwrap()).unwrap();
        let fallback = saved_folders_snapshot(path).unwrap();
        let other = directory.path().join("other.json");
        std::fs::write(&other, serde_json::to_vec(&entries).unwrap()).unwrap();
        assert!(revalidate_saved_folder(other.to_str().unwrap(), &fallback, 0).is_err());
        assert_eq!(
            revalidate_saved_folder(path, &fallback, 1).unwrap(),
            entries[1]
        );
        std::fs::write(path, serde_json::to_vec(&entries[..1]).unwrap()).unwrap();
        assert!(revalidate_saved_folder(path, &fallback, 1).is_err());
        save_folders(path, &entries).unwrap();
        let live = saved_folders_snapshot(path).unwrap();
        std::fs::write(path, "invalid").unwrap();
        assert_eq!(*saved_folders_snapshot(path).unwrap().entries, entries);
        assert_eq!(revalidate_saved_folder(path, &live, 0).unwrap(), entries[0]);
        assert!(
            bounded_picker_entries(&vec![folder("x", "y", None); PICKER_MAX_ENTRIES + 1]).is_err()
        );
        assert!(
            bounded_picker_entries(&[folder("x", &"y".repeat(PICKER_MAX_BYTES), None)]).is_err()
        );
    }

    #[test]
    fn current_folder_search_row_uses_exact_persisted_projection() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("folders.json");
        let path = path.to_str().unwrap();
        if let Some(default) = default_folders().first() {
            let default_row =
                query_folder_entries("f list", std::slice::from_ref(default))[0].clone();
            assert!(folder_search_result_is_current(path, &default_row).unwrap());
        }
        let entry = folder("Folder", r"C:\folder.exe", Some("Alias"));
        std::fs::write(path, serde_json::to_vec(&vec![entry.clone()]).unwrap()).unwrap();
        let row = query_folder_entries("f list", &[entry])[0].clone();
        assert!(folder_search_result_is_current(path, &row).unwrap());
        for changed in [
            Action {
                label: "changed".into(),
                ..row.clone()
            },
            Action {
                desc: "changed".into(),
                ..row.clone()
            },
            Action {
                action: "changed".into(),
                ..row.clone()
            },
            Action {
                args: Some(String::new()),
                ..row.clone()
            },
        ] {
            assert!(!folder_search_result_is_current(path, &changed).unwrap());
        }
        std::fs::write(path, "[]").unwrap();
        assert!(!folder_search_result_is_current(path, &row).unwrap());
        std::fs::write(path, "{broken").unwrap();
        assert!(folder_search_result_is_current(path, &row).is_err());
        assert!(folder_search_result_is_current(directory.path().to_str().unwrap(), &row).is_err());
    }

    #[test]
    fn typed_load_preserves_missing_empty_valid_malformed_and_unreadable() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert_eq!(load_folders_typed(&missing).unwrap(), LoadState::Missing);
        assert_eq!(
            load_folders(missing.to_str().unwrap()).unwrap(),
            default_folders()
        );

        let empty = directory.path().join("empty.json");
        std::fs::write(&empty, " \r\n\t").unwrap();
        assert_eq!(load_folders_typed(&empty).unwrap(), LoadState::Empty);
        assert_eq!(
            load_folders(empty.to_str().unwrap()).unwrap(),
            default_folders()
        );

        let valid = directory.path().join("valid.json");
        let expected = vec![folder("One", "C:\\one", Some("first"))];
        std::fs::write(&valid, serde_json::to_vec(&expected).unwrap()).unwrap();
        assert_eq!(
            load_folders_typed(&valid).unwrap(),
            LoadState::Loaded(expected.clone())
        );
        let saved = directory.path().join("saved.json");
        save_folders(saved.to_str().unwrap(), &expected).unwrap();
        assert_eq!(
            std::fs::read_to_string(saved).unwrap(),
            serde_json::to_string_pretty(&expected).unwrap()
        );

        let malformed = directory.path().join("malformed.json");
        std::fs::write(&malformed, "{broken").unwrap();
        assert!(matches!(
            load_folders_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_folders_typed(directory.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
    }

    #[test]
    fn malformed_file_rejects_add_remove_and_alias_without_changing_bytes() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("folders.json");
        let candidate = directory.path().join("candidate");
        std::fs::create_dir(&candidate).unwrap();
        let invalid = b"not folder JSON";
        std::fs::write(&path, invalid).unwrap();
        let path = path.to_str().unwrap();
        let candidate = candidate.to_str().unwrap();

        assert!(append_folder(path, candidate).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
        assert!(remove_folder(path, candidate).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
        assert!(set_alias(path, candidate, "alias").is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
    }

    #[test]
    fn concurrent_adds_both_survive() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let first_folder = directory.path().join("first");
        let second_folder = directory.path().join("second");
        std::fs::create_dir(&first_folder).unwrap();
        std::fs::create_dir(&second_folder).unwrap();
        let path = Arc::new(
            directory
                .path()
                .join("folders.json")
                .to_string_lossy()
                .into_owned(),
        );
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let path = Arc::clone(&path);
            let folder = first_folder.to_string_lossy().into_owned();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_folder(&path, &folder).unwrap();
            })
        };
        let second = {
            let path = Arc::clone(&path);
            let folder = second_folder.to_string_lossy().into_owned();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_folder(&path, &folder).unwrap();
            })
        };

        barrier.wait();
        first.join().unwrap();
        second.join().unwrap();
        let committed = load_folders(&path).unwrap();
        assert!(
            committed
                .iter()
                .any(|entry| entry.path == first_folder.to_string_lossy())
        );
        assert!(
            committed
                .iter()
                .any(|entry| entry.path == second_folder.to_string_lossy())
        );
    }

    #[test]
    fn invalid_reload_retains_last_good_then_valid_reload_recovers() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("folders.json");
        let initial = vec![folder("Initial", "C:\\initial", None)];
        let data = Arc::new(Mutex::new(initial.clone()));
        std::fs::write(&path, "invalid").unwrap();

        assert!(reload_folder_snapshot(path.to_str().unwrap(), &data).is_err());
        assert_eq!(*data.lock().unwrap(), initial);

        std::fs::remove_file(&path).unwrap();
        assert!(reload_folder_snapshot(path.to_str().unwrap(), &data).is_err());
        assert_eq!(*data.lock().unwrap(), initial);

        let recovered = vec![folder("Recovered", "C:\\recovered", Some("Recovered"))];
        std::fs::write(&path, serde_json::to_vec_pretty(&recovered).unwrap()).unwrap();
        assert!(reload_folder_snapshot(path.to_str().unwrap(), &data).unwrap());
        assert!(!reload_folder_snapshot(path.to_str().unwrap(), &data).unwrap());
        assert_eq!(*data.lock().unwrap(), recovered);
    }

    #[test]
    fn committed_mutation_is_visible_to_all_instances_without_watcher_delivery() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("folders.json");
        let folder_path = directory.path().join("immediate-folder");
        std::fs::create_dir(&folder_path).unwrap();
        let store = store.to_str().unwrap();
        save_folders(store, &[]).unwrap();
        let first = FoldersPlugin::new_for_path(store);
        let second = FoldersPlugin::new_for_path(store);

        append_folder(store, folder_path.to_str().unwrap()).unwrap();

        for plugin in [&first, &second] {
            assert!(
                plugin
                    .search("f immediate-folder")
                    .iter()
                    .any(|action| { action.action == folder_path.to_string_lossy() })
            );
        }
    }
}
