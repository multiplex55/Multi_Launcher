use anyhow::Context;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::Arc;

mod checked_clear;
pub use checked_clear::{
    CheckedTempClear, CheckedTempClearOutcome, clear_checked_tempfiles_with_effect,
    prepare_checked_tempfile_clear_if,
};

#[cfg(windows)]
type FileIdentity = (crate::file_operations::NativeFileIdentity, u64);
#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(not(any(windows, unix)))]
type FileIdentity = ();

fn file_identity(file: &std::fs::File) -> Option<FileIdentity> {
    #[cfg(windows)]
    { use std::os::windows::fs::MetadataExt; Some((crate::file_operations::native_file_identity(file).ok()?, file.metadata().ok()?.creation_time())) }
    #[cfg(unix)]
    { use std::os::unix::fs::MetadataExt; let metadata = file.metadata().ok()?; Some((metadata.dev(), metadata.ino())) }
    #[cfg(not(any(windows, unix)))]
    { let _ = file; None }
}

fn prepare_directory_chain<N, E>(root: N, parts: &[std::ffi::OsString], current: &dyn Fn() -> bool,
    mut open: impl FnMut(&N, &std::ffi::OsStr) -> Result<N, E>,
    missing: impl Fn(&E) -> bool,
    mut create: impl FnMut(&[N], usize, &std::ffi::OsStr) -> anyhow::Result<N>,
) -> anyhow::Result<Vec<N>> {
    let mut held = vec![root];
    for (index, part) in parts.iter().enumerate() {
        anyhow::ensure!(current(), "Temp directory open superseded");
        let child = match open(held.last().unwrap(), part) {
            Ok(child) => child,
            Err(error) if missing(&error) => {
                anyhow::ensure!(current(), "Temp directory open superseded");
                create(&held, index, part)?
            }
            Err(_) => anyhow::bail!("Temp directory unavailable"),
        };
        held.push(child);
    }
    Ok(held)
}

/// Open the configured temp directory using held, no-reparse relative directory handles.
/// Missing directories may remain after a later cancellation or Shell failure.
#[cfg(windows)]
pub fn open_directory_checked(current: impl Fn() -> bool, before_effect: impl Fn() -> bool) -> anyhow::Result<()> {
    open_directory_checked_with(&crate::plugins::tempfile::storage_dir(), &crate::plugins::tempfile::storage_dir, &current, &before_effect,
        |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), guard))
}

/// Open the captured stock directory, claiming preparation and Shell entry separately.
#[cfg(windows)]
pub fn open_directory_scoped(
    configured: &Path, current: &dyn Fn() -> bool, prepare: &dyn Fn() -> bool, shell: &dyn Fn() -> bool,
) -> anyhow::Result<()> {
    open_directory_checked_with_claims(configured, &crate::plugins::tempfile::storage_dir, current, prepare, shell,
        |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), guard))
}

#[cfg(not(windows))]
pub fn open_directory_scoped(
    _configured: &Path, _current: &dyn Fn() -> bool, _prepare: &dyn Fn() -> bool, _shell: &dyn Fn() -> bool,
) -> anyhow::Result<()> {
    anyhow::bail!("Checked temp directory open requires Windows")
}

#[cfg(windows)]
fn open_directory_checked_with(configured: &Path, configured_now: &dyn Fn() -> PathBuf, current: &dyn Fn() -> bool, before_effect: &dyn Fn() -> bool,
    launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>) -> anyhow::Result<()> {
    open_directory_checked_with_claims(configured, configured_now, current, &|| true, before_effect, launch)
}

#[cfg(windows)]
fn open_directory_checked_with_claims(configured: &Path, configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool, prepare: &dyn Fn() -> bool, before_effect: &dyn Fn() -> bool,
    launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>) -> anyhow::Result<()> {
    use crate::archive::transfer_native::{split_local_absolute_path, is_missing_relative_leaf, TransferDirectory};
    let absolute = std::path::absolute(configured)?;
    anyhow::ensure!(crate::actions::exec::ordinary_local_path_is_admissible(&absolute), "Temp directory path is not an ordinary local path");
    let (root_path, parts) = split_local_absolute_path(&absolute).map_err(|e| anyhow::anyhow!("Invalid temp directory: {e:?}"))?;
    anyhow::ensure!(current(), "Temp directory open superseded");
    let root = TransferDirectory::open_root(&root_path).map_err(|e| anyhow::anyhow!("Temp directory unavailable: {e:?}"))?;
    let source_current = || current() && std::path::absolute(configured_now()).ok().as_deref() == Some(absolute.as_path());
    let prepared = std::cell::Cell::new(false);
    let held = prepare_directory_chain(root, &parts, &source_current, |parent, part| parent.open_child(part), is_missing_relative_leaf,
        |held, index, part| {
            let parent = held.last().unwrap();
            let writable = if index == 0 {
                TransferDirectory::open_create_directory_root(&root_path)
            } else {
                held[index - 1].open_create_directory_child(&parts[index - 1])
            }.map_err(|e| anyhow::anyhow!("Temp directory cannot be prepared: {e:?}"))?;
            anyhow::ensure!(writable.identity() == parent.identity() && writable.verify_identity().is_ok(), "Temp directory changed");
            anyhow::ensure!(source_current(), "Temp directory open superseded");
            if !prepared.get() {
                anyhow::ensure!(prepare() && source_current(), "Temp directory preparation superseded");
                prepared.set(true);
            }
            writable.create_directory_if(part, &source_current).map_err(|e| anyhow::anyhow!("Temp directory cannot be created: {:?}", e.error))
        })?;
    let guard = || {
        if !source_current() { return false; }
        let Ok(mut observed) = TransferDirectory::open_root(&root_path) else { return false; };
        if observed.identity() != held[0].identity() || held[0].verify_identity().is_err() { return false; }
        for (index, part) in parts.iter().enumerate() {
            let Ok(next) = observed.open_child(part) else { return false; };
            if next.identity() != held[index + 1].identity() || held[index + 1].verify_identity().is_err() { return false; }
            observed = next;
        }
        crate::actions::exec::checked_local_directory(&absolute).is_ok() && source_current()
    };
    anyhow::ensure!(guard(), "Temp directory changed or was superseded");
    launch(&absolute, &|| guard() && before_effect())
}

#[cfg(not(windows))]
pub fn open_directory_checked(_current: impl Fn() -> bool, _before_effect: impl Fn() -> bool) -> anyhow::Result<()> {
    anyhow::bail!("Checked temp directory open requires Windows")
}

/// A stock list row bound to the exact file observed during the background scan.
#[derive(Clone)]
pub struct ListedTempFile {
    pub action: crate::actions::Action,
    path: PathBuf,
    file_identity: FileIdentity,
    root_path: PathBuf,
    root_identity: FileIdentity,
    root_resolved: PathBuf,
    operation: ListedOperation,
    #[cfg(unix)]
    _root_hold: Arc<std::fs::File>,
    #[cfg(unix)]
    _file_hold: Arc<std::fs::File>,
    #[cfg(windows)]
    resolved_path: PathBuf,
}

impl ListedTempFile {
    /// Compare two scan receipts without touching storage. A refreshed control
    /// can retain keyboard focus only for the same operation and observed file.
    pub fn same_listing_target(&self, other: &Self) -> bool {
        self.action == other.action
            && self.operation == other.operation
            && self.path == other.path
            && self.file_identity == other.file_identity
            && self.root_path == other.root_path
            && self.root_identity == other.root_identity
            && self.root_resolved == other.root_resolved
            && {
                #[cfg(windows)]
                { self.resolved_path == other.resolved_path }
                #[cfg(not(windows))]
                { true }
            }
    }

    /// Prove this is the exact stock Search open row for the observed file.
    pub fn is_search_open(&self) -> bool {
        matches!(self.operation, ListedOperation::Open) && self.action == crate::plugins::tempfile::list_action(&self.path)
    }

    /// Derive the stock Remove action from this exact observed Search file.
    /// The native file and directory identities remain bound to the receipt.
    pub fn search_remove(&self) -> Option<Self> {
        if !self.is_search_open() {
            return None;
        }
        let mut row = self.clone();
        row.action = crate::plugins::tempfile::remove_action(&row.path);
        row.operation = ListedOperation::Remove;
        Some(row)
    }

    pub(crate) fn is_dashboard_open(&self) -> bool {
        matches!(self.operation, ListedOperation::Open)
            && self.action == dashboard_open_action(
                &self.path,
                &dashboard_alias_for(&self.path).unwrap_or_else(|| dashboard_file_name(&self.path)),
            )
    }
}

#[derive(Clone, PartialEq, Eq)]
enum ListedOperation { Open, Remove, Alias(String) }

enum ListProjection {
    SearchList(String),
    SearchRemove(String),
    SearchAlias(String, String),
    Dashboard,
}

impl ListProjection {
    fn matches(&self, path: &Path) -> bool {
        // The stock store lists all regular files. Identity and directory
        // confinement are checked separately during the scan.
        let search_name = || path.file_name()?.to_str();
        match self {
            Self::SearchList(filter) | Self::SearchRemove(filter) => {
                search_name().is_some_and(|name| name.to_lowercase().contains(filter))
            }
            Self::SearchAlias(file, _) => search_name().is_some_and(|name| name == file),
            Self::Dashboard => true,
        }
    }
}

/// Dashboard presentation and both receipts for a single observed file.
pub struct ListedDashboardTempFile {
    open: ListedTempFile,
    remove: ListedTempFile,
    file_name: String,
    display_name: String,
}

impl ListedDashboardTempFile {
    /// Returns Open, Remove, the file name, and the displayed alias or file name.
    pub fn into_parts(self) -> (ListedTempFile, ListedTempFile, String, String) {
        (self.open, self.remove, self.file_name, self.display_name)
    }
}

/// List regular Dashboard files and bind both actions to the same observed file
/// and directory identities. This scan does not create missing storage.
pub fn list_dashboard_checked_in(
    dir: &Path,
    current: impl Fn() -> bool,
) -> anyhow::Result<Vec<ListedDashboardTempFile>> {
    let rows = scan_checked_in(dir, ListProjection::Dashboard, &current, false)?.rows;
    let rows = rows
        .into_iter()
        .map(|mut open| {
            let file_name = dashboard_file_name(&open.path);
            let display_name = dashboard_alias_for(&open.path).unwrap_or_else(|| file_name.clone());
            let mut remove = open.clone();
            remove.operation = ListedOperation::Remove;
            remove.action = dashboard_remove_action(&open.path, &display_name);
            open.action = dashboard_open_action(&open.path, &display_name);
            ListedDashboardTempFile { open, remove, file_name, display_name }
        })
        .collect();
    anyhow::ensure!(current(), "Temp file search was superseded");
    Ok(rows)
}

pub(crate) fn dashboard_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub(crate) fn dashboard_open_action(path: &Path, name: &str) -> crate::actions::Action {
    crate::actions::Action {
        label: format!("Open {name}"),
        desc: "Tempfile".into(),
        action: format!("tempfile:open:{}", path.to_string_lossy()),
        args: None,
    }
}

pub(crate) fn dashboard_remove_action(path: &Path, name: &str) -> crate::actions::Action {
    let mut action = crate::plugins::tempfile::remove_action(path);
    action.label = format!("Remove {name}");
    action
}

pub(crate) fn dashboard_alias_for(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let remainder = stem.strip_prefix("temp_")?;
    if remainder.is_empty() {
        return None;
    }
    if remainder.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let alias = if let Some((base, suffix)) = remainder.rsplit_once('_') {
        if !base.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            base
        } else {
            remainder
        }
    } else {
        remainder
    };
    Some(alias.to_string())
}

/// Scan without creating a missing storage directory. The caller owns query
/// generation and can revoke the scan between entries.
pub fn list_checked_in(dir: &Path, query: &str, current: impl Fn() -> bool) -> anyhow::Result<Vec<ListedTempFile>> {
    Ok(list_checked_with_completeness(dir, query, current, false)?.rows)
}

/// The ordinary checked rows and whether any matching entry was uncertain.
/// A consumer which must rank the complete candidate set can withhold an
/// automatic effect while the ordinary best-effort rows remain available.
pub struct CheckedList {
    pub rows: Vec<ListedTempFile>,
    pub complete: bool,
}

pub fn list_checked_with_evidence_in(dir: &Path, query: &str, current: impl Fn() -> bool) -> anyhow::Result<CheckedList> {
    list_checked_with_completeness(dir, query, current, false)
}

/// A terminal search must distinguish an empty directory from entries that
/// could not be inspected safely.
pub fn list_complete_checked_in(dir: &Path, query: &str, current: impl Fn() -> bool) -> anyhow::Result<Vec<ListedTempFile>> {
    Ok(list_checked_with_completeness(dir, query, current, true)?.rows)
}

fn list_checked_with_completeness(dir: &Path, query: &str, current: impl Fn() -> bool, require_complete: bool) -> anyhow::Result<CheckedList> {
    let projection = if let Some(filter) = crate::plugins::tempfile::remove_filter(query) {
        ListProjection::SearchRemove(filter)
    } else if let Some((file, alias)) = crate::plugins::tempfile::alias_parts(query) {
        ListProjection::SearchAlias(file.to_owned(), alias.to_owned())
    } else if let Some(filter) = crate::plugins::tempfile::list_filter(query) {
        ListProjection::SearchList(filter)
    } else { return Ok(CheckedList { rows: Vec::new(), complete: true }); };
    scan_checked_in(dir, projection, &current, require_complete)
}

fn scan_checked_in(dir: &Path, projection: ListProjection, current: &dyn Fn() -> bool, require_complete: bool) -> anyhow::Result<CheckedList> {
    anyhow::ensure!(current(), "Temp file search was superseded");
    let metadata = match std::fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(CheckedList { rows: Vec::new(), complete: true }),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(metadata.file_type().is_dir() && !is_reparse(&metadata), "Temp file storage is not a regular directory");
    #[cfg(unix)]
    let root_file = Arc::new(open_storage_root(dir, true)?);
    #[cfg(not(unix))]
    let root_file = open_storage_root(dir, true)?;
    let root_identity = file_identity(&root_file).ok_or_else(|| anyhow::anyhow!("Could not identify temporary file storage"))?;
    #[cfg(windows)]
    let canonical = crate::file_operations::final_path_for_handle_verbatim(&root_file)?;
    #[cfg(not(windows))]
    let canonical = std::fs::canonicalize(dir)?;
    anyhow::ensure!(root_matches(dir, root_identity, &canonical), "Temp file storage changed during search");
    let scan_guard = open_storage_root(dir, false)?;
    anyhow::ensure!(file_identity(&scan_guard) == Some(root_identity), "Temp file storage changed during search");
    let mut rows = Vec::new();
    let mut complete = true;
    macro_rules! uncertain_entry {
        () => {{
            anyhow::ensure!(!require_complete, "Could not verify a matching temporary file");
            complete = false;
            continue;
        }};
    }
    for entry in std::fs::read_dir(&canonical)? {
        anyhow::ensure!(current(), "Temp file search was superseded");
        anyhow::ensure!(root_matches(dir, root_identity, &canonical), "Temp file storage changed during search");
        let entry = entry?;
        let path = dir.join(entry.file_name());
        if !projection.matches(&path) { continue; }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else { uncertain_entry!(); };
        if !metadata.file_type().is_file() || is_reparse(&metadata) { continue; }
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().access_mode(0x80).share_mode(0x1 | 0x2 | 0x4).custom_flags(0x00200000).open(&path)
        };
        #[cfg(not(windows))]
        let file = std::fs::File::open(&path);
        let Ok(file) = file else { uncertain_entry!(); };
        let Ok(opened) = file.metadata() else { uncertain_entry!(); };
        if !opened.is_file() || is_reparse(&opened) { uncertain_entry!(); }
        #[cfg(windows)]
        let resolved_path = match crate::file_operations::final_path_for_handle_verbatim(&file) {
            Ok(path) => path,
            Err(_) => { uncertain_entry!(); },
        };
        #[cfg(windows)]
        if resolved_path.parent() != Some(canonical.as_path()) { uncertain_entry!(); }
        // A file swapped or redirected during enumeration is not a candidate.
        let Ok(resolved) = std::fs::canonicalize(&path) else { uncertain_entry!(); };
        #[cfg(windows)]
        if resolved.parent() != Some(canonical.as_path()) { uncertain_entry!(); }
        #[cfg(not(windows))]
        if resolved.parent() != Some(canonical.as_path()) { uncertain_entry!(); }
        let Some(identity) = file_identity(&file) else { uncertain_entry!(); };
        #[cfg(windows)]
        if open_published_guard(&path, Some(identity.0)).is_none() { uncertain_entry!(); }
        #[cfg(not(windows))]
        if !same_published_file(&file, &path) { uncertain_entry!(); }
        let (action, operation) = match &projection {
            ListProjection::SearchList(_) | ListProjection::Dashboard => (crate::plugins::tempfile::list_action(&path), ListedOperation::Open),
            ListProjection::SearchRemove(_) => (crate::plugins::tempfile::remove_action(&path), ListedOperation::Remove),
            ListProjection::SearchAlias(file, alias) => (crate::plugins::tempfile::alias_action(&path, file, alias), ListedOperation::Alias(alias.clone())),
        };
        rows.push(ListedTempFile { action, operation, path, file_identity: identity, root_path: dir.to_owned(), root_identity, root_resolved: canonical.clone(), #[cfg(windows)] resolved_path, #[cfg(unix)] _root_hold: root_file.clone(), #[cfg(unix)] _file_hold: Arc::new(file) });
        if matches!(projection, ListProjection::SearchAlias(..)) { break; }
    }
    anyhow::ensure!(current(), "Temp file search was superseded");
    anyhow::ensure!(root_matches(dir, root_identity, &canonical), "Temp file storage changed during search");
    drop(scan_guard);
    Ok(CheckedList { rows, complete })
}

fn open_storage_root(path: &Path, share_delete: bool) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().access_mode(0x80 | if share_delete { 0 } else { 0x1 }).share_mode(0x1 | 0x2 | if share_delete { 0x4 } else { 0 })
            .custom_flags(0x02000000 | 0x00200000).open(path)?
    };
    #[cfg(not(windows))]
    let file = { let _ = share_delete; std::fs::File::open(path)? };
    let metadata = file.metadata()?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Temp file storage is not a regular directory"));
    }
    Ok(file)
}

fn root_matches(path: &Path, expected: FileIdentity, resolved: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else { return false; };
    if !metadata.file_type().is_dir() || is_reparse(&metadata) { return false; }
    let Ok(current) = open_storage_root(path, true) else { return false; };
    if file_identity(&current) != Some(expected) { return false; }
    #[cfg(windows)]
    { crate::file_operations::final_path_for_handle_verbatim(&current).ok().as_deref() == Some(resolved) }
    #[cfg(not(windows))]
    { std::fs::canonicalize(path).ok().as_deref() == Some(resolved) }
}

fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    { use std::os::windows::fs::MetadataExt; metadata.file_attributes() & 0x400 != 0 }
    #[cfg(not(windows))]
    { metadata.file_type().is_symlink() }
}

pub fn open_listed_if_current(row: &ListedTempFile, current: impl Fn() -> bool) -> anyhow::Result<CreateAndOpenOutcome> {
    anyhow::ensure!(matches!(row.operation, ListedOperation::Open), "Not a temporary file Open row");
    open_listed_with_effect(row, current, || true)
}

pub fn open_listed_with_effect(row: &ListedTempFile, current: impl Fn() -> bool, before_effect: impl Fn() -> bool) -> anyhow::Result<CreateAndOpenOutcome> {
    anyhow::ensure!(matches!(row.operation, ListedOperation::Open), "Not a temporary file Open row");
    open_listed_with(row, &current, |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), || guard() && before_effect()))
}

/// Rename the exact file behind a checked list row using the stock alias rules.
/// The list receipt remains the authority; no path is reconstructed from UI text.
pub fn alias_listed_with_effect(row: &ListedTempFile, alias: &str, current: impl Fn() -> bool, before_effect: impl Fn() -> bool) -> anyhow::Result<()> {
    anyhow::ensure!(matches!(row.operation, ListedOperation::Open), "Not a temporary file list row");
    crate::plugins::tempfile::validate_alias(alias)?;
    let mut mutation = row.clone();
    mutation.operation = ListedOperation::Alias(alias.to_owned());
    mutate_listed_with_effect(&mutation, current, before_effect)
}

/// Rename or remove exactly the observed object using its opened native handle.
#[cfg(windows)]
pub fn mutate_listed_with_effect(row: &ListedTempFile, current: impl Fn() -> bool, before_effect: impl Fn() -> bool) -> anyhow::Result<()> {
    use std::path::{Component, Prefix};
    let target = match &row.operation {
        ListedOperation::Open => anyhow::bail!("Not a temporary file mutation row"),
        ListedOperation::Remove => None,
        ListedOperation::Alias(alias) => {
            let alias = crate::plugins::tempfile::validate_alias(alias)?;
            let extension = row.path.extension().and_then(|value| value.to_str()).unwrap_or("txt");
            Some(row.root_resolved.join(format!("temp_{alias}.{extension}")))
        }
    };
    let drive = match row.root_resolved.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() { Prefix::VerbatimDisk(drive) | Prefix::Disk(drive) => drive, _ => anyhow::bail!("Temporary file mutation requires a local drive path") },
        _ => anyhow::bail!("Temporary file mutation requires a local drive path"),
    };
    let drive_root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // The stack array is a NUL-terminated drive root and remains live for the call.
    let drive_type = unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(drive_root.as_ptr())) };
    anyhow::ensure!(matches!(drive_type, 2 | 3 | 5 | 6), "Temporary file mutation requires an available local drive");
    anyhow::ensure!(current(), "Temporary file request was superseded");
    let root = open_storage_root(&row.root_path, false)?;
    anyhow::ensure!(file_identity(&root) == Some(row.root_identity) && root_matches(&row.root_path, row.root_identity, &row.root_resolved), "Temporary file storage changed");
    let file = crate::file_operations::open_tempfile_mutation_file(&row.resolved_path)?;
    anyhow::ensure!(file_identity(&file) == Some(row.file_identity)
        && crate::file_operations::final_path_for_handle_verbatim(&file).ok().as_ref() == Some(&row.resolved_path)
        && row.resolved_path.parent() == Some(row.root_resolved.as_path()), "Temporary file changed");
    let same_name = target.as_ref().is_some_and(|target| target == &row.resolved_path);
    let target_vacant = || -> anyhow::Result<()> {
        if let Some(target) = target.as_ref().filter(|_| !same_name) {
            match std::fs::symlink_metadata(target) {
                Ok(_) => anyhow::bail!("Temporary file alias target already exists"),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    };
    target_vacant()?;
    anyhow::ensure!(root_matches(&row.root_path, row.root_identity, &row.root_resolved) && current() && before_effect(), "Temporary file request was superseded");
    target_vacant()?;
    anyhow::ensure!(root_matches(&row.root_path, row.root_identity, &row.root_resolved) && current(), "Temporary file request was superseded");
    match target {
        Some(_) if same_name => {},
        Some(target) => crate::file_operations::rename_open_file_no_replace_to_path(&file, &target)?,
        None => crate::file_operations::delete_open_file(&file)?,
    }
    drop(file);
    drop(root);
    Ok(())
}

#[cfg(not(windows))]
pub fn mutate_listed_with_effect(_: &ListedTempFile, _: impl Fn() -> bool, _: impl Fn() -> bool) -> anyhow::Result<()> {
    anyhow::bail!("Checked temporary file mutation requires Windows")
}

fn open_listed_with(row: &ListedTempFile, current: &dyn Fn() -> bool, launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>) -> anyhow::Result<CreateAndOpenOutcome> {
    let held_root = open_storage_root(&row.root_path, false).ok().filter(|held| file_identity(held) == Some(row.root_identity));
    #[cfg(windows)]
    let held_file = open_published_guard(&row.path, Some(row.file_identity.0)).filter(|file| file_identity(file) == Some(row.file_identity));
    #[cfg(not(windows))]
    let held_file = std::fs::File::open(&row.path).ok().filter(|file| file_identity(file) == Some(row.file_identity));
    let same_original = || {
        if held_root.is_none() || held_file.is_none() || !root_matches(&row.root_path, row.root_identity, &row.root_resolved) { return false; }
        let Ok(metadata) = std::fs::symlink_metadata(&row.path) else { return false; };
        if !metadata.file_type().is_file() || is_reparse(&metadata) { return false; }
        #[cfg(windows)]
        {
            let Some(file) = open_published_guard(&row.path, Some(row.file_identity.0)) else { return false; };
            file_identity(&file) == Some(row.file_identity)
                && crate::file_operations::final_path_for_handle_verbatim(&file).ok().as_ref() == Some(&row.resolved_path)
        }
        #[cfg(not(windows))]
        { std::fs::File::open(&row.path).ok().is_some_and(|file| file_identity(&file) == Some(row.file_identity)) }
    };
    if !current() { return Ok(CreateAndOpenOutcome::Published { path: row.path.clone(), reason: PublishedReason::Superseded }); }
    if !same_original() { return Ok(CreateAndOpenOutcome::Published { path: row.path.clone(), reason: PublishedReason::Changed }); }
    #[cfg(windows)]
    let shell_path = shell_path_from_resolved(&row.resolved_path);
    #[cfg(not(windows))]
    let shell_path = row.path.clone();
    let reason = std::cell::Cell::new(None);
    let result = launch(&shell_path, &|| {
        if !current() { reason.set(Some(PublishedReason::Superseded)); return false; }
        if !same_original() { reason.set(Some(PublishedReason::Changed)); return false; }
        #[cfg(windows)]
        if open_published_guard(&shell_path, Some(row.file_identity.0)).is_none_or(|file| file_identity(&file) != Some(row.file_identity)) {
            reason.set(Some(PublishedReason::Changed)); return false;
        }
        if !current() { reason.set(Some(PublishedReason::Superseded)); return false; }
        true
    });
    Ok(match result {
        Ok(()) => CreateAndOpenOutcome::Opened(row.path.clone()),
        Err(_) => CreateAndOpenOutcome::Published { path: row.path.clone(), reason: reason.get().unwrap_or(PublishedReason::OpenFailed) },
    })
}

/// Publication succeeds independently from the operating-system association.
pub enum CreateAndOpenOutcome {
    Opened(PathBuf),
    Published { path: PathBuf, reason: PublishedReason },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedReason {
    Superseded,
    Changed,
    OpenFailed,
}

/// Create one complete file, then open only that exact published object.
pub fn create_and_open_checked(
    alias: &str,
    contents: &str,
    current: impl Fn() -> bool,
) -> anyhow::Result<CreateAndOpenOutcome> {
    let created = crate::plugins::tempfile::create_named_file_checked(alias, contents, &current)?;
    Ok(open_created_with(created, &current, |path, guard| {
        crate::actions::exec::launch_association_if_current(path.as_os_str(), guard)
    }))
}

/// Create once and claim the checked association only at native entry.
pub fn create_immediate_and_open_with_effect(
    alias: Option<&str>, current: impl Fn() -> bool, claim: impl Fn() -> bool,
) -> anyhow::Result<CreateAndOpenOutcome> {
    let created = crate::plugins::tempfile::create_empty_file_checked(alias, &current)?;
    let superseded = std::cell::Cell::new(false);
    let outcome = open_created_with(created, &current, |path, guard| {
        crate::actions::exec::launch_association_if_current(path.as_os_str(), || {
            if !guard() { return false; }
            if !claim() || !current() { superseded.set(true); return false; }
            true
        })
    });
    Ok(match outcome {
        CreateAndOpenOutcome::Published { path, reason: PublishedReason::OpenFailed } if superseded.get() =>
            CreateAndOpenOutcome::Published { path, reason: PublishedReason::Superseded },
        outcome => outcome,
    })
}

/// Publish in the captured stock directory, then independently claim Shell entry.
/// A later refusal leaves the published file in place and returns its path.
pub fn create_scoped_and_open_with_claims(
    alias: Option<&str>, configured: &Path, current: &dyn Fn() -> bool,
    write: &dyn Fn() -> bool, shell: &dyn Fn() -> bool,
) -> anyhow::Result<CreateAndOpenOutcome> {
    create_and_open_scoped_with(
        || crate::plugins::tempfile::create_empty_file_scoped(alias, configured, current, write),
        current, shell,
        |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), guard),
    )
}

fn create_and_open_scoped_with(
    create: impl FnOnce() -> anyhow::Result<crate::plugins::tempfile::CreatedTempFile>,
    current: &dyn Fn() -> bool, shell: &dyn Fn() -> bool,
    launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<CreateAndOpenOutcome> {
    let created = create()?;
    let superseded = std::cell::Cell::new(false);
    let outcome = open_created_with(created, current, |path, guard| {
        launch(path, &|| {
            if !guard() { return false; }
            if !shell() || !current() { superseded.set(true); return false; }
            true
        })
    });
    Ok(match outcome {
        CreateAndOpenOutcome::Published { path, reason: PublishedReason::OpenFailed } if superseded.get() =>
            CreateAndOpenOutcome::Published { path, reason: PublishedReason::Superseded },
        outcome => outcome,
    })
}

pub(super) fn open_created_with(
    created: crate::plugins::tempfile::CreatedTempFile,
    current: &dyn Fn() -> bool,
    launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> CreateAndOpenOutcome {
    let path = created.path;
    #[cfg(windows)]
    let expected_identity = file_identity(&created.file);
    #[cfg(windows)]
    let launch_path = created.resolved_path;
    #[cfg(windows)]
    drop(created.file);
    #[cfg(windows)]
    let matches_path = |candidate: &Path| {
        open_published_guard(candidate, expected_identity.map(|identity| identity.0))
            .is_some_and(|file| file_identity(&file) == expected_identity && expected_identity.is_some())
    };
    #[cfg(windows)]
    let held = open_published_guard(&launch_path, expected_identity.map(|identity| identity.0))
        .filter(|file| file_identity(file) == expected_identity && expected_identity.is_some());
    #[cfg(not(windows))]
    let matches_path = |candidate: &Path| same_published_file(&created.file, candidate);
    #[cfg(not(windows))]
    let launch_path = path.clone();
    #[cfg(windows)]
    let shell_path = shell_path_from_resolved(&launch_path);
    #[cfg(not(windows))]
    let shell_path = launch_path.clone();
    let actual_path = || if matches_path(&path) { path.clone() } else { shell_path.clone() };
    let same_file = || {
        #[cfg(windows)]
        if held.is_none() { return false; }
        matches_path(&path) && matches_path(&launch_path) && matches_path(&shell_path)
    };
    if !current() { return CreateAndOpenOutcome::Published { path: actual_path(), reason: PublishedReason::Superseded }; }
    if !same_file() { return CreateAndOpenOutcome::Published { path: actual_path(), reason: PublishedReason::Changed }; }
    let reason = std::cell::Cell::new(None);
    let result = launch(&shell_path, &|| {
        if !current() { reason.set(Some(PublishedReason::Superseded)); return false; }
        if !same_file() { reason.set(Some(PublishedReason::Changed)); return false; }
        if !current() { reason.set(Some(PublishedReason::Superseded)); return false; }
        true
    });
    match result {
        Ok(()) => CreateAndOpenOutcome::Opened(actual_path()),
        Err(_) => CreateAndOpenOutcome::Published { path: actual_path(), reason: reason.get().unwrap_or(PublishedReason::OpenFailed) },
    }
}

#[cfg(windows)]
fn shell_path_from_resolved(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
    let output = if units.starts_with(&unc) {
        let mut result = vec![b'\\' as u16, b'\\' as u16];
        result.extend_from_slice(&units[unc.len()..]);
        result
    } else if units.starts_with(&verbatim) && units.get(verbatim.len() + 1) == Some(&(b':' as u16)) {
        units[verbatim.len()..].to_vec()
    } else { units };
    PathBuf::from(std::ffi::OsString::from_wide(&output))
}

#[cfg(windows)]
fn open_published_guard(
    path: &Path,
    expected: Option<crate::file_operations::NativeFileIdentity>,
) -> Option<std::fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let expected = expected?;
    let file = std::fs::OpenOptions::new().read(true)
        .share_mode(0x1 | 0x2)
        .custom_flags(0x00200000)
        .open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0
        || crate::file_operations::native_file_identity(&file).ok()? != expected {
        return None;
    }
    Some(file)
}

#[cfg(not(windows))]
fn same_published_file(original: &std::fs::File, path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else { return false; };
    if !metadata.file_type().is_file() { return false; }
    let Ok(current) = std::fs::File::open(path) else { return false; };
    same_file_identity(original, &current)
}

#[cfg(unix)]
fn same_file_identity(original: &std::fs::File, current: &std::fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (original.metadata(), current.metadata()) {
        (Ok(first), Ok(second)) => first.dev() == second.dev() && first.ino() == second.ino(),
        _ => false,
    }
}

#[cfg(not(any(windows, unix)))]
fn same_file_identity(_: &std::fs::File, _: &std::fs::File) -> bool { false }

pub fn new(alias: Option<&str>) -> anyhow::Result<()> {
    let path = if let Some(a) = alias {
        crate::plugins::tempfile::create_named_file(a, "")?
    } else {
        crate::plugins::tempfile::create_file()?
    };
    open::that(&path)?;
    Ok(())
}

pub fn open_dir() -> anyhow::Result<()> {
    let dir = crate::plugins::tempfile::storage_dir();
    std::fs::create_dir_all(&dir)?;
    open::that(dir)?;
    Ok(())
}

pub fn open_file(path: &str) -> anyhow::Result<()> {
    open::that(Path::new(path))?;
    Ok(())
}

pub fn clear() -> anyhow::Result<()> {
    crate::plugins::tempfile::clear_files()?;
    Ok(())
}

pub fn remove(path: &str) -> anyhow::Result<()> {
    crate::plugins::tempfile::remove_file(Path::new(path))?;
    Ok(())
}

pub fn set_alias(path: &str, alias: &str) -> anyhow::Result<()> {
    crate::plugins::tempfile::set_alias(Path::new(path), alias)
        .context("failed to rename tempfile")?;
    Ok(())
}

#[cfg(test)]
mod checked_creation_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn scoped_create_and_shell_claims_are_independent_and_keep_published_bytes() {
        use std::cell::Cell;
        let root = tempfile::tempdir().unwrap();
        let writes = Cell::new(0);
        let shells = Cell::new(0);
        let live = Cell::new(true);
        let create = || {
            writes.set(writes.get() + 1);
            crate::plugins::tempfile::create_named_file_in(root.path(), "owned", "retained", &|| live.get())
        };
        let outcome = create_and_open_scoped_with(create, &|| live.get(), &|| {
            shells.set(shells.get() + 1); false
        }, |_, guard| {
            assert!(!guard());
            anyhow::bail!("refused before Shell")
        }).unwrap();
        let CreateAndOpenOutcome::Published { path, reason: PublishedReason::Superseded } = outcome else { panic!("expected retained file") };
        assert_eq!(std::fs::read(path).unwrap(), b"retained");
        assert_eq!(writes.get(), 1);
        assert_eq!(shells.get(), 1);

        let outcome = create_and_open_scoped_with(|| {
            let created = create()?;
            live.set(false);
            Ok(created)
        }, &|| live.get(), &|| { shells.set(shells.get() + 1); true }, |_, _| panic!("revoked file launched")).unwrap();
        let CreateAndOpenOutcome::Published { path, reason: PublishedReason::Superseded } = outcome else { panic!("expected retained file") };
        assert_eq!(std::fs::read(path).unwrap(), b"retained");
        assert_eq!(shells.get(), 1);
        assert!(create_and_open_scoped_with(|| anyhow::bail!("write refused"), &|| true, &|| panic!("unpublished file claimed"),
            |_, _| panic!("unpublished file launched")).is_err());

        live.set(true);
        let outcome = create_and_open_scoped_with(create, &|| live.get(), &|| {
            shells.set(shells.get() + 1); true
        }, |_, guard| { anyhow::ensure!(guard(), "refused"); Ok(()) }).unwrap();
        let CreateAndOpenOutcome::Opened(path) = outcome else { panic!("expected opened file") };
        assert_eq!(std::fs::read(path).unwrap(), b"retained");
        assert_eq!(shells.get(), 2);
    }

    #[test]
    fn complete_scan_distinguishes_clean_empty_from_disappearing_match() {
        let root = tempfile::tempdir().unwrap();
        assert!(list_complete_checked_in(root.path(), "tmp list", || true).unwrap().is_empty());
        let empty = list_checked_with_evidence_in(root.path(), "tmp list", || true).unwrap();
        assert!(empty.complete && empty.rows.is_empty());
        let path = root.path().join("matching.txt");
        std::fs::write(&path, "content").unwrap();
        let calls = std::cell::Cell::new(0);
        let result = list_complete_checked_in(root.path(), "tmp list", || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 { std::fs::remove_file(&path).unwrap(); }
            true
        });
        assert!(result.is_err());
        std::fs::write(&path, "content").unwrap();
        calls.set(0);
        let legacy = list_checked_in(root.path(), "tmp list", || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 { std::fs::remove_file(&path).unwrap(); }
            true
        });
        assert!(legacy.unwrap().is_empty());
        std::fs::write(&path, "content").unwrap();
        calls.set(0);
        let evidence = list_checked_with_evidence_in(root.path(), "tmp list", || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 { std::fs::remove_file(&path).unwrap(); }
            true
        }).unwrap();
        assert!(!evidence.complete && evidence.rows.is_empty());
    }

    #[test]
    fn listed_files_match_stock_unicode_without_creating_missing_directory() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        assert!(list_checked_in(&missing, "tmp list", || true).unwrap().is_empty());
        assert!(!missing.exists());
        std::fs::write(root.path().join("Café.txt"), b"one").unwrap();
        std::fs::write(root.path().join("other.md"), b"two").unwrap();
        std::fs::create_dir(root.path().join("dir.txt")).unwrap();
        let rows = list_checked_in(root.path(), "TMP LIST CAFÉ", || true).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, crate::plugins::tempfile::list_action(&root.path().join("Café.txt")));
        assert!(list_checked_in(root.path(), "tmp list", || false).is_err());
    }

    #[test]
    fn search_remove_retains_the_observed_file_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observed.txt");
        std::fs::write(&path, b"fixture").unwrap();
        let open = list_checked_in(dir.path(), "tmp list observed", || true).unwrap().remove(0);
        let remove = open.search_remove().unwrap();
        assert_eq!(remove.action, crate::plugins::tempfile::remove_action(&path));
        assert_eq!(remove.path, open.path);
        assert_eq!(remove.file_identity, open.file_identity);
        assert_eq!(remove.root_identity, open.root_identity);
        assert_eq!(remove.root_resolved, open.root_resolved);
        assert!(matches!(remove.operation, ListedOperation::Remove));
        assert!(remove.search_remove().is_none());
        assert!(open.is_search_open());
        assert!(path.exists());
    }

    #[test]
    fn search_lists_removes_and_aliases_all_regular_file_extensions() {
        let root = tempfile::tempdir().unwrap();
        let markdown = root.path().join("Café.md");
        let log = root.path().join("trace.LOG");
        let plain = root.path().join("README");
        std::fs::write(&markdown, b"markdown").unwrap();
        std::fs::write(&log, b"log").unwrap();
        std::fs::write(&plain, b"plain").unwrap();
        std::fs::create_dir(root.path().join("folder.md")).unwrap();

        let rows = list_complete_checked_in(root.path(), "tmp list", || true).unwrap();
        let mut names: Vec<_> = rows.iter().map(|row| row.action.label.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Café.md", "README", "trace.LOG"]);
        assert!(rows.iter().all(ListedTempFile::is_search_open));
        let filtered = list_checked_in(root.path(), "tmp list .log", || true).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].action, crate::plugins::tempfile::list_action(&log));

        let removed = list_checked_in(root.path(), "tmp rm CAFÉ", || true).unwrap();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].action, crate::plugins::tempfile::remove_action(&markdown));
        assert!(matches!(removed[0].operation, ListedOperation::Remove));
        let renamed = list_checked_in(root.path(), "tmp alias Café.md new name", || true).unwrap();
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].action, crate::plugins::tempfile::alias_action(&markdown, "Café.md", "new name"));
        assert!(matches!(&renamed[0].operation, ListedOperation::Alias(alias) if alias == "new name"));
        assert!(list_checked_in(root.path(), "tmp alias café.md new name", || true).unwrap().is_empty());
        let extensionless = list_checked_in(root.path(), "tmp alias README plain", || true).unwrap();
        assert_eq!(extensionless.len(), 1);
        assert_eq!(extensionless[0].path, plain);
    }

    #[cfg(windows)]
    #[test]
    fn checked_non_text_alias_and_remove_preserve_extension_and_siblings() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("Café.md");
        let sibling = root.path().join("other.log");
        let target = root.path().join("temp_new name.md");
        std::fs::write(&original, b"exact").unwrap();
        std::fs::write(&sibling, b"sibling").unwrap();
        let row = list_checked_in(root.path(), "tmp alias Café.md new name", || true).unwrap().remove(0);
        assert!(mutate_listed_with_effect(&row, || true, || false).is_err());
        mutate_listed_with_effect(&row, || true, || true).unwrap();
        assert!(!original.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"exact");
        let row = list_checked_in(root.path(), "tmp rm new name", || true).unwrap().remove(0);
        mutate_listed_with_effect(&row, || true, || true).unwrap();
        assert!(!target.exists());
        assert_eq!(std::fs::read(&sibling).unwrap(), b"sibling");
    }

    #[test]
    fn dashboard_tempfile_list_pairs_same_identity_and_uses_stock_display_name() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        assert!(list_dashboard_checked_in(&missing, || true).unwrap().is_empty());
        assert!(!missing.exists());
        let path = root.path().join("temp_Café_12.md");
        std::fs::write(&path, b"file").unwrap();
        std::fs::create_dir(root.path().join("skip.txt")).unwrap();
        let search = list_checked_in(root.path(), "tmp list", || true).unwrap();
        assert_eq!(search.len(), 1);
        assert_eq!(search[0].action, crate::plugins::tempfile::list_action(&path));
        assert!(list_dashboard_checked_in(root.path(), || false).is_err());
        let mut rows = list_dashboard_checked_in(root.path(), || true).unwrap();
        assert_eq!(rows.len(), 1);
        let (open, remove, file_name, display_name) = rows.remove(0).into_parts();
        assert_eq!(file_name, "temp_Café_12.md");
        assert_eq!(display_name, "Café");
        assert_eq!(open.action.label, "Open Café");
        assert_eq!(remove.action.label, "Remove Café");
        assert!(matches!(open.operation, ListedOperation::Open));
        assert!(matches!(remove.operation, ListedOperation::Remove));
        assert_eq!(open.path, path);
        assert_eq!(remove.path, open.path);
        assert_eq!(remove.file_identity, open.file_identity);
        assert_eq!(remove.root_identity, open.root_identity);
        assert!(!open.same_listing_target(&remove));
        let (rescanned, _, _, _) = list_dashboard_checked_in(root.path(), || true).unwrap().remove(0).into_parts();
        assert!(open.same_listing_target(&rescanned));
        assert_eq!(dashboard_alias_for(Path::new("temp_120.txt")), None);
        assert_eq!(dashboard_alias_for(Path::new("temp_Café_12x.txt")).as_deref(), Some("Café_12x"));
        assert_eq!(dashboard_alias_for(Path::new("Temp_Café_12.txt")), None);
    }

    #[cfg(windows)]
    #[test]
    fn dashboard_tempfile_pair_rejects_replacement_and_removes_only_fresh_identity() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("temp_Café.md");
        let sibling = root.path().join("other.txt");
        std::fs::write(&path, b"original").unwrap();
        std::fs::write(&sibling, b"sibling").unwrap();
        let pair = || {
            list_dashboard_checked_in(root.path(), || true)
                .unwrap()
                .into_iter()
                .map(ListedDashboardTempFile::into_parts)
                .find(|(_, _, name, _)| name == "temp_Café.md")
                .unwrap()
        };
        let (open, remove, _, _) = pair();
        let moved = root.path().join("retained.md");
        std::fs::rename(&path, &moved).unwrap();
        std::fs::write(&path, b"replacement").unwrap();
        let result = open_listed_with(&open, &|| true, |_, _| panic!("replacement must not launch")).unwrap();
        assert!(matches!(result, CreateAndOpenOutcome::Published { reason: PublishedReason::Changed, .. }));
        assert!(mutate_listed_with_effect(&remove, || true, || panic!("replacement must not claim mutation")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        let (fresh_open, fresh_remove, _, _) = pair();
        assert!(!open.same_listing_target(&fresh_open));
        assert!(!remove.same_listing_target(&fresh_remove));
        mutate_listed_with_effect(&fresh_remove, || true, || true).unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read(&moved).unwrap(), b"original");
        assert_eq!(std::fs::read(&sibling).unwrap(), b"sibling");
    }

    #[test]
    fn listed_file_association_checks_exact_identity_and_current_authority() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("owned.txt");
        std::fs::write(&path, b"original").unwrap();
        let row = list_checked_in(root.path(), "tmp list", || true).unwrap().remove(0);
        let calls = std::cell::Cell::new(0);
        let outcome = open_listed_with(&row, &|| true, |_, guard| {
            calls.set(calls.get() + 1);
            assert!(guard());
            Ok(())
        }).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Opened(_)));
        assert_eq!(calls.get(), 1);
        let active = std::cell::Cell::new(true);
        let outcome = open_listed_with(&row, &|| active.get(), |_, guard| {
            active.set(false);
            assert!(!guard());
            anyhow::bail!("revoked during association")
        }).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Superseded, .. }));
        let moved = root.path().join("moved.txt");
        std::fs::rename(&path, moved).unwrap();
        std::fs::write(&path, b"replacement").unwrap();
        let outcome = open_listed_with(&row, &|| true, |_, _| panic!("replacement must not launch")).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Changed, .. }));
        let outcome = open_listed_with(&row, &|| false, |_, _| panic!("revoked request must not launch")).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Superseded, .. }));
    }

    #[test]
    fn listed_file_rejects_replaced_storage_root() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("storage");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("owned.txt"), b"original").unwrap();
        let row = list_checked_in(&root, "tmp list", || true).unwrap().remove(0);
        std::fs::rename(&root, base.path().join("moved")).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("owned.txt"), b"replacement").unwrap();
        let fresh = list_checked_in(&root, "tmp list", || true).unwrap().remove(0);
        assert!(!row.same_listing_target(&fresh));
        let outcome = open_listed_with(&row, &|| true, |_, _| panic!("replacement root must not launch")).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Changed, .. }));
    }

    #[cfg(windows)]
    #[test]
    fn checked_alias_and_remove_preserve_siblings_and_refuse_collision() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("Café.txt");
        let sibling = root.path().join("other.txt");
        let target = root.path().join("temp_new name.txt");
        std::fs::write(&original, b"exact").unwrap();
        std::fs::write(&sibling, b"sibling").unwrap();
        let row = list_checked_in(root.path(), "tmp alias Café.txt new name", || true).unwrap().remove(0);
        let result = mutate_listed_with_effect(&row, || true, || {
            std::fs::write(&target, b"foreign").unwrap(); true
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"foreign");
        assert_eq!(std::fs::read(&original).unwrap(), b"exact");
        std::fs::remove_file(&target).unwrap();
        assert!(mutate_listed_with_effect(&row, || true, || false).is_err());
        assert!(original.exists());
        mutate_listed_with_effect(&row, || true, || true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"exact");
        assert!(!original.exists());
        let row = list_checked_in(root.path(), "tmp rm new name", || true).unwrap().remove(0);
        mutate_listed_with_effect(&row, || true, || true).unwrap();
        assert!(!target.exists());
        assert_eq!(std::fs::read(&sibling).unwrap(), b"sibling");
    }

    #[cfg(windows)]
    #[test]
    fn listed_open_receipt_alias_preserves_unicode_and_rejects_collision_and_revocation() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("Café report.txt");
        let target = root.path().join("temp_雪 alias.txt");
        std::fs::write(&original, b"exact bytes").unwrap();
        let row = list_checked_in(root.path(), "tmp list Café", || true).unwrap().remove(0);
        let claims = std::cell::Cell::new(0);
        assert!(alias_listed_with_effect(&row, "雪 alias", || false, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        std::fs::write(&target, b"other").unwrap();
        assert!(alias_listed_with_effect(&row, "雪 alias", || true, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        assert_eq!(std::fs::read(&target).unwrap(), b"other");
        assert_eq!(std::fs::read(&original).unwrap(), b"exact bytes");
        std::fs::remove_file(&target).unwrap();
        alias_listed_with_effect(&row, "雪 alias", || true, || { claims.set(claims.get() + 1); true }).unwrap();
        assert_eq!(claims.get(), 1);
        assert_eq!(std::fs::read(&target).unwrap(), b"exact bytes");
        assert!(!original.exists());
        assert!(alias_listed_with_effect(&row, "later", || true, || true).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn checked_mutation_rejects_replaced_file_and_root() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("storage");
        std::fs::create_dir(&root).unwrap();
        let path = root.join("owned.txt");
        std::fs::write(&path, b"original").unwrap();
        let row = list_checked_in(&root, "tmp rm owned", || true).unwrap().remove(0);
        std::fs::rename(&path, root.join("moved.txt")).unwrap();
        std::fs::write(&path, b"replacement").unwrap();
        assert!(mutate_listed_with_effect(&row, || true, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        std::fs::rename(&root, base.path().join("old")).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("owned.txt"), b"other").unwrap();
        assert!(mutate_listed_with_effect(&row, || true, || true).is_err());
        assert_eq!(std::fs::read(root.join("owned.txt")).unwrap(), b"other");
    }

    #[cfg(windows)]
    #[test]
    fn checked_alias_refuses_hard_link_and_same_name_is_guarded_noop() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("temp_owned.txt");
        let target = root.path().join("temp_other.txt");
        std::fs::write(&source, b"owned").unwrap();
        std::fs::hard_link(&source, &target).unwrap();
        let row = list_checked_in(root.path(), "tmp alias temp_owned.txt other", || true).unwrap().remove(0);
        let calls = std::cell::Cell::new(0);
        assert!(mutate_listed_with_effect(&row, || true, || { calls.set(calls.get() + 1); true }).is_err());
        assert_eq!(calls.get(), 0);
        assert_eq!(std::fs::read(&source).unwrap(), b"owned");
        let same = list_checked_in(root.path(), "tmp alias temp_owned.txt owned", || true).unwrap().remove(0);
        assert!(mutate_listed_with_effect(&same, || false, || { calls.set(calls.get() + 1); true }).is_err());
        assert_eq!(calls.get(), 0);
        mutate_listed_with_effect(&same, || true, || { calls.set(calls.get() + 1); true }).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(std::fs::read(&source).unwrap(), b"owned");
    }

    #[cfg(windows)]
    #[test]
    fn checked_alias_rejects_hard_link_created_during_effect_claim() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("owned.txt");
        let target = root.path().join("temp_late.txt");
        std::fs::write(&source, b"original").unwrap();
        let row = list_checked_in(root.path(), "tmp alias owned.txt late", || true).unwrap().remove(0);
        let claims = std::cell::Cell::new(0);
        let result = mutate_listed_with_effect(&row, || true, || {
            claims.set(claims.get() + 1);
            std::fs::hard_link(&source, &target).unwrap();
            true
        });
        assert!(result.is_err());
        assert_eq!(claims.get(), 1);
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
    }

    #[cfg(windows)]
    #[test]
    fn checked_alias_rechecks_authority_after_effect_claim() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("owned.txt");
        std::fs::write(&source, b"original").unwrap();
        let row = list_checked_in(root.path(), "tmp alias owned.txt later", || true).unwrap().remove(0);
        let current = std::cell::Cell::new(true);
        let claims = std::cell::Cell::new(0);
        let result = mutate_listed_with_effect(&row, || current.get(), || {
            claims.set(claims.get() + 1);
            current.set(false);
            true
        });
        assert!(result.is_err());
        assert_eq!(claims.get(), 1);
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        assert!(!root.path().join("temp_later.txt").exists());
    }

    #[cfg(windows)]
    #[test]
    fn checked_mutation_accepts_a_relative_storage_directory() {
        let root = tempfile::tempdir_in(".").unwrap();
        let relative = Path::new(root.path().file_name().unwrap());
        assert!(relative.is_relative());
        assert_eq!(std::fs::canonicalize(relative).unwrap(), std::fs::canonicalize(root.path()).unwrap());
        let source = relative.join("owned.txt");
        std::fs::write(&source, b"owned").unwrap();
        let row = list_checked_in(relative, "tmp rm owned", || true).unwrap().remove(0);
        mutate_listed_with_effect(&row, || true, || true).unwrap();
        assert!(!source.exists());
    }

    #[cfg(windows)]
    #[test]
    fn listed_association_pins_root_only_until_callback_settles() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("storage");
        let moved = base.path().join("moved");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("owned.txt"), b"original").unwrap();
        let row = list_checked_in(&root, "tmp list", || true).unwrap().remove(0);
        let outcome = open_listed_with(&row, &|| true, |_, guard| {
            assert!(guard());
            assert!(std::fs::rename(&root, &moved).is_err());
            Ok(())
        }).unwrap();
        assert!(matches!(outcome, CreateAndOpenOutcome::Opened(_)));
        std::fs::rename(&root, &moved).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn listed_files_exclude_symbolic_links() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("owned.txt"), b"data").unwrap();
        std::os::unix::fs::symlink(root.path().join("owned.txt"), root.path().join("alias.txt")).unwrap();
        let rows = list_checked_in(root.path(), "tmp list", || true).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action.label, "owned.txt");
    }

    fn owned_file(root: &Path) -> crate::plugins::tempfile::CreatedTempFile {
        let path = root.join("owned.txt");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"owned").unwrap();
        file.flush().unwrap();
        crate::plugins::tempfile::CreatedTempFile {
            #[cfg(windows)]
            resolved_path: path.clone(),
            path, file
        }
    }

    #[cfg(windows)]
    #[test]
    fn shell_projection_keeps_drive_and_unc_targets() {
        assert_eq!(shell_path_from_resolved(Path::new(r"\\?\C:\tmp\é.txt")), PathBuf::from(r"C:\tmp\é.txt"));
        assert_eq!(shell_path_from_resolved(Path::new(r"\\?\UNC\server\share\é.txt")), PathBuf::from(r"\\server\share\é.txt"));
    }

    #[cfg(windows)]
    #[test]
    fn created_open_rejects_configured_path_mismatch_and_reports_published_path() {
        let root = tempfile::tempdir().unwrap();
        let mut created = owned_file(root.path());
        let actual = created.resolved_path.clone();
        let foreign = root.path().join("foreign.txt");
        std::fs::write(&foreign, b"foreign").unwrap();
        created.path = foreign.clone();
        let result = open_created_with(created, &|| true, |_, _| panic!("mismatched path must not launch"));
        let CreateAndOpenOutcome::Published { path, reason } = result else { panic!("expected retained file") };
        assert_eq!(reason, PublishedReason::Changed);
        assert_eq!(path, actual);
        assert_eq!(std::fs::read(path).unwrap(), b"owned");
        assert_eq!(std::fs::read(foreign).unwrap(), b"foreign");
    }

    #[test]
    fn published_file_survives_failed_or_revoked_open() {
        let root = tempfile::tempdir().unwrap();
        let created = owned_file(root.path());
        let outcome = open_created_with(created, &|| true, |_, guard| {
            assert!(guard());
            anyhow::bail!("injected association failure")
        });
        let CreateAndOpenOutcome::Published { path, reason } = outcome else { panic!("expected retained file") };
        assert_eq!(reason, PublishedReason::OpenFailed);
        assert_eq!(std::fs::read(path).unwrap(), b"owned");

        let created = owned_file(root.path());
        let outcome = open_created_with(created, &|| false, |_, _| panic!("revoked request launched"));
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Superseded, .. }));
    }

    #[test]
    fn association_guard_refuses_a_replaced_published_file() {
        let root = tempfile::tempdir().unwrap();
        let created = owned_file(root.path());
        let outcome = open_created_with(created, &|| true, |path, guard| {
            #[cfg(windows)]
            {
                assert!(std::fs::rename(path, root.path().join("moved.txt")).is_err());
                assert!(guard());
                anyhow::bail!("guard retained the object")
            }
            #[cfg(not(windows))]
            std::fs::rename(path, root.path().join("moved.txt")).unwrap();
            #[cfg(not(windows))]
            std::fs::write(path, b"replacement").unwrap();
            #[cfg(not(windows))]
            {
                assert!(!guard());
                anyhow::bail!("guard rejected replacement")
            }
        });
        #[cfg(not(windows))]
        {
            assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::Changed, .. }));
            assert_eq!(std::fs::read(root.path().join("owned.txt")).unwrap(), b"replacement");
            assert_eq!(std::fs::read(root.path().join("moved.txt")).unwrap(), b"owned");
        }
        #[cfg(windows)]
        assert!(matches!(outcome, CreateAndOpenOutcome::Published { reason: PublishedReason::OpenFailed, .. }));
    }
}

#[cfg(test)]
mod checked_directory_open_tests {
    #[test]
    fn checked_directory_chain_creates_only_missing_and_rejects_stale_or_unsafe() {
        use std::{cell::Cell, ffi::OsString};
        let parts = vec![OsString::from("existing"), OsString::from("missing")];
        let creates = Cell::new(0);
        let held = super::prepare_directory_chain(0, &parts, &|| true,
            |parent, _| if *parent == 0 { Ok(1) } else { Err("missing") },
            |error| *error == "missing", |_, _, _| { creates.set(creates.get() + 1); Ok(2) }).unwrap();
        assert_eq!(held, vec![0, 1, 2]); assert_eq!(creates.get(), 1);
        for unsafe_kind in ["reparse", "wrong type"] {
            assert!(super::prepare_directory_chain(0, &parts, &|| true,
                |_, _| Err::<i32, _>(unsafe_kind), |error| *error == "missing",
                |_, _, _| panic!("unsafe entry created")).is_err());
        }
        assert!(super::prepare_directory_chain(0, &parts, &|| false,
            |_, _| Ok::<_, &str>(1), |_| false, |_, _, _| panic!("stale entry created")).is_err());
    }
}

#[cfg(all(test, windows))]
mod checked_open_directory_windows_tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[test]
    fn scoped_directory_preparation_and_shell_are_separately_claimed() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("missing").join("child");
        let prepares = AtomicUsize::new(0);
        let shells = AtomicUsize::new(0);
        assert!(super::open_directory_checked_with_claims(&path, &|| path.clone(), &|| true,
            &|| { prepares.fetch_add(1, Ordering::SeqCst); false },
            &|| { shells.fetch_add(1, Ordering::SeqCst); true }, |_, _| panic!("refused preparation launched")).is_err());
        assert!(!path.exists());
        assert_eq!(prepares.load(Ordering::SeqCst), 1);
        assert_eq!(shells.load(Ordering::SeqCst), 0);
        assert!(super::open_directory_checked_with_claims(&path, &|| path.clone(), &|| true,
            &|| { prepares.fetch_add(1, Ordering::SeqCst); true },
            &|| { shells.fetch_add(1, Ordering::SeqCst); false }, |_, guard| {
                assert!(!guard()); anyhow::bail!("refused Shell")
            }).is_err());
        assert!(path.is_dir());
        assert_eq!(prepares.load(Ordering::SeqCst), 2);
        assert_eq!(shells.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn checked_open_directory_owns_nested_and_rejects_changed_path() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Unicode-é").join("child");
        let claims = AtomicUsize::new(0);
        for _ in 0..2 {
            super::open_directory_checked_with(&path, &|| path.clone(), &|| true,
                &|| { claims.fetch_add(1, Ordering::SeqCst); true },
                |actual, guard| { assert_eq!(actual, std::path::absolute(&path).unwrap()); assert!(guard()); Ok(()) }).unwrap();
        }
        assert_eq!(claims.load(Ordering::SeqCst), 2);
        let occupied = root.path().join("file"); std::fs::write(&occupied, "x").unwrap();
        assert!(super::open_directory_checked_with(&occupied.join("child"), &|| occupied.join("child"), &|| true, &|| true, |_, _| panic!("file launched")).is_err());
        let stale = root.path().join("other");
        assert!(super::open_directory_checked_with(&path, &|| stale.clone(), &|| true, &|| true, |_, _| panic!("stale launched")).is_err());
        let live = AtomicBool::new(true);
        super::open_directory_checked_with(&path, &|| path.clone(), &|| live.load(Ordering::Acquire),
            &|| { claims.fetch_add(1, Ordering::SeqCst); true },
            |_, guard| { live.store(false, Ordering::Release); assert!(!guard()); Ok(()) }).unwrap();
        assert_eq!(claims.load(Ordering::SeqCst), 2);
    }
}
