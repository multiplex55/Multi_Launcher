use crate::common::config_files::{ConfigFileSpec, resolve_config_path};
use crate::common::persistence::{LoadState, PersistenceError, load_json, save_json_atomic};
use crate::settings;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

const MAX_LAYOUT_FILE_BYTES: u64 = 16 * 1024 * 1024;

pub fn read_layout_file_bounded(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(file.metadata()?.is_file(), "Expected a layout file.");
    let mut bytes = Vec::new();
    file.take(MAX_LAYOUT_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= MAX_LAYOUT_FILE_BYTES, "Layout file is too large.");
    Ok(Some(bytes))
}

pub fn parse_import_layout(bytes: &[u8]) -> anyhow::Result<Layout> {
    if let Ok(layout) = serde_json::from_slice::<Layout>(bytes) { return Ok(layout); }
    let store: LayoutStore = serde_json::from_slice(bytes)?;
    anyhow::ensure!(store.layouts.len() == 1, "JSON must contain a single layout.");
    Ok(store.layouts.into_iter().next().unwrap())
}

/// Publish bytes only against the exact reviewed destination. Missing files are
/// created without replacing a file that appeared after review.
pub fn save_layout_file_checked(path: &Path, expected: Option<&[u8]>, bytes: &[u8], current: impl Fn() -> bool) -> anyhow::Result<()> {
    save_layout_file_checked_claimed(path, expected, bytes, current, || true)
}

pub fn save_layout_file_checked_claimed(path: &Path, expected: Option<&[u8]>, bytes: &[u8], current: impl Fn() -> bool,
    claim: impl Fn() -> bool) -> anyhow::Result<()> {
    use std::io::Write as _;
    let valid = || current() && read_layout_file_bounded(path).is_ok_and(|live| live.as_deref() == expected);
    let entered = std::cell::Cell::new(false);
    let commit = || valid() && (entered.get() || (claim() && { entered.set(true); true })) && valid();
    anyhow::ensure!(valid(), "Layout file changed or request was superseded.");
    if expected.is_some() {
        crate::common::atomic_file::save_atomic_if(path, bytes, commit)?;
    } else {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(bytes)?; staged.as_file().sync_all()?;
        anyhow::ensure!(commit(), "Layout file changed or request was superseded.");
        staged.persist_noclobber(path).map_err(|error| error.error)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportIdentity {
    #[cfg(windows)]
    Windows(crate::file_operations::NativeFileIdentity),
    #[cfg(unix)]
    Unix(u64, u64),
}

fn export_identity(file: &std::fs::File) -> anyhow::Result<ExportIdentity> {
    #[cfg(windows)]
    { Ok(ExportIdentity::Windows(crate::file_operations::native_file_identity(file)?)) }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok(ExportIdentity::Unix(meta.dev(), meta.ino()))
    }
    #[cfg(not(any(windows, unix)))]
    { let _ = file; anyhow::bail!("File identity is unavailable.") }
}

fn export_path_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    { a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() }
    #[cfg(not(windows))]
    { a == b }
}

fn open_export_directory(path: &Path) -> anyhow::Result<std::fs::File> {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).custom_flags(0x0200_0000).open(path)?
    };
    #[cfg(not(windows))]
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_dir(), "Export parent is not a directory.");
    Ok(file)
}

/// Retain open handles so the reviewed identities cannot be recycled during review.
#[derive(Clone)]
pub struct LayoutExportDestination {
    selected: PathBuf,
    resolved: PathBuf,
    parent_identity: ExportIdentity,
    _parent: std::sync::Arc<std::fs::File>,
    existing: Option<(ExportIdentity, std::sync::Arc<std::fs::File>, Vec<u8>)>,
}

impl LayoutExportDestination {
    pub fn path(&self) -> &Path { &self.selected }
    pub fn exists(&self) -> bool { self.existing.is_some() }

    fn current(&self) -> anyhow::Result<()> {
        use std::io::Read as _;
        let parent = self.selected.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let canonical = std::fs::canonicalize(parent)?;
        let resolved = canonical.join(self.selected.file_name().ok_or_else(|| anyhow::anyhow!("Missing export filename."))?);
        anyhow::ensure!(export_path_equal(&resolved, &self.resolved)
            && export_identity(&open_export_directory(&canonical)?)? == self.parent_identity,
            "Export parent changed.");
        match (&self.existing, std::fs::symlink_metadata(&self.selected)) {
            (None, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            (Some((identity, _, bytes)), Ok(meta)) if meta.is_file() && !meta.file_type().is_symlink() => {
                anyhow::ensure!(export_path_equal(&std::fs::canonicalize(&self.selected)?, &self.resolved), "Export destination was redirected.");
                let file = std::fs::File::open(&self.selected)?;
                anyhow::ensure!(export_identity(&file)? == *identity, "Export destination was replaced.");
                let mut actual = Vec::new();
                (&file).take(MAX_LAYOUT_FILE_BYTES + 1).read_to_end(&mut actual)?;
                anyhow::ensure!(actual == *bytes, "Export destination changed.");
                anyhow::ensure!(export_identity(&std::fs::File::open(&self.selected)?)? == *identity, "Export destination was replaced.");
                Ok(())
            }
            _ => anyhow::bail!("Export destination changed or is inaccessible."),
        }
    }

    fn ensure_not_live(&self, live: &Path) -> anyhow::Result<()> {
        // Resolve the parent even for missing files. Any uncertain identity or
        // inaccessible existing path fails closed.
        let parent = live.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let live_name = std::fs::canonicalize(parent)?.join(live.file_name().ok_or_else(|| anyhow::anyhow!("Missing live filename."))?);
        anyhow::ensure!(!export_path_equal(&self.resolved, &live_name), "Cannot export over the live layouts file.");
        match std::fs::File::open(live) {
            Ok(file) => {
                anyhow::ensure!(file.metadata()?.is_file(), "Live layouts path is not a file.");
                let live_id = export_identity(&file)?;
                if let Some((id, _, _)) = &self.existing {
                    anyhow::ensure!(*id != live_id, "Cannot export over the live layouts file.");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anyhow::ensure!(matches!(std::fs::symlink_metadata(live), Err(e) if e.kind() == std::io::ErrorKind::NotFound), "Cannot resolve live layouts file.");
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

pub fn review_layout_export_destination(path: &Path, live: &Path) -> anyhow::Result<LayoutExportDestination> {
    use std::io::Read as _;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent)?;
    let parent_file = open_export_directory(&parent)?;
    let parent_identity = export_identity(&parent_file)?;
    let resolved = parent.join(path.file_name().ok_or_else(|| anyhow::anyhow!("Missing export filename."))?);
    let existing = match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(meta.is_file() && !meta.file_type().is_symlink()
                && export_path_equal(&std::fs::canonicalize(path)?, &resolved), "Export destination was redirected.");
            let file = std::fs::File::open(path)?;
            let identity = export_identity(&file)?;
            let mut bytes = Vec::new();
            (&file).take(MAX_LAYOUT_FILE_BYTES + 1).read_to_end(&mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= MAX_LAYOUT_FILE_BYTES, "Layout file is too large.");
            Some((identity, std::sync::Arc::new(file), bytes))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let destination = LayoutExportDestination { selected: path.to_owned(), resolved, parent_identity,
        _parent: std::sync::Arc::new(parent_file), existing };
    destination.current()?;
    destination.ensure_not_live(live)?;
    Ok(destination)
}

pub fn save_layout_export_checked(destination: &LayoutExportDestination, live: &Path, bytes: &[u8],
    current: impl Fn() -> bool, claim: impl Fn() -> bool) -> anyhow::Result<()> {
    let expected = destination.existing.as_ref().map(|(_, _, bytes)| bytes.as_slice());
    save_layout_file_checked_claimed(&destination.resolved, expected, bytes,
        || current() && destination.current().is_ok() && destination.ensure_not_live(live).is_ok(), claim)
}

pub fn import_layout_new_checked(path: &Path, resolved: Option<&Path>, expected: Option<&[u8]>, mut layout: Layout,
    current: impl Fn() -> bool, claim: impl Fn() -> bool) -> anyhow::Result<(LayoutStore, Layout)> {
    let _transaction = layouts_transaction_guard();
    anyhow::ensure!(current(), "Layout import was superseded.");
    if let Some(resolved) = resolved { anyhow::ensure!(std::fs::canonicalize(path)? == resolved, "Layouts path changed."); }
    let bytes = read_layout_file_bounded(path)?;
    anyhow::ensure!(bytes.as_deref() == expected, "Layouts file changed.");
    let mut store = match bytes.as_deref().map(|b| decode_layouts_bytes(path, b)).transpose()? {
        Some(LoadState::Loaded(store)) => store, _ => LayoutStore::default(),
    };
    let base = layout.name.clone();
    let mut name = base.clone(); let mut n = 1usize;
    while store.layouts.iter().any(|l| l.name == name) {
        name = if n == 1 { format!("{base} (imported)") } else { format!("{base} (imported) {n}") };
        n = n.checked_add(1).ok_or_else(|| anyhow::anyhow!("Too many imported layouts."))?;
    }
    layout.name = name; store.layouts.push(layout.clone());
    let output = serde_json::to_vec_pretty(&store)?;
    save_layout_file_checked_claimed(path, expected, &output, || current() && resolved.is_none_or(|r| std::fs::canonicalize(path).is_ok_and(|p| p == r)), claim)?;
    bump_layouts_version();
    Ok((store, layout))
}

#[derive(Clone, Debug)]
pub enum CheckedLayoutEdit {
    Update(Layout),
    Duplicate(Layout),
    Rename(String),
    Remove { version: u32 },
}

/// Capture the bytes and normalized store from the same read.
pub fn read_layouts_bytes(path: &Path) -> Result<Option<Vec<u8>>, PersistenceError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(PersistenceError::Read { path: path.into(), source }),
    }
}

pub fn decode_layouts_bytes(path: &Path, bytes: &[u8]) -> Result<LoadState<LayoutStore>, PersistenceError> {
    if bytes.iter().all(u8::is_ascii_whitespace) { return Ok(LoadState::Empty); }
    let mut store: LayoutStore = serde_json::from_slice(bytes).map_err(|source|
        PersistenceError::MalformedJson { path: path.into(), source })?;
    normalize_store(&mut store);
    Ok(LoadState::Loaded(store))
}

/// Edit the latest store without replacing unrelated layouts.
pub fn edit_layout_checked(
    path: &Path, resolved: &Path, original: &Layout, edit: CheckedLayoutEdit,
    current: impl Fn() -> bool,
) -> anyhow::Result<(LayoutStore, Layout)> {
    edit_layout_checked_with(path, resolved, original, edit, current, || true, || {})
}

pub fn remove_layout_snapshot_checked(path: &Path, resolved: &Path, original: &Layout, version: u32,
    current: impl Fn() -> bool, claim: impl Fn() -> bool) -> anyhow::Result<()> {
    edit_layout_checked_with(path, resolved, original, CheckedLayoutEdit::Remove { version }, current, claim, || {}).map(|_| ())
}

fn edit_layout_checked_with(
    path: &Path, resolved: &Path, original: &Layout, edit: CheckedLayoutEdit,
    current: impl Fn() -> bool, claim: impl Fn() -> bool, after_capture: impl FnOnce(),
) -> anyhow::Result<(LayoutStore, Layout)> {
    let _transaction = layouts_transaction_guard();
    anyhow::ensure!(current(), "Layout edit was superseded.");
    anyhow::ensure!(std::fs::canonicalize(path)? == resolved, "Layouts path changed.");
    let bytes = std::fs::read(path)?;
    after_capture();
    anyhow::ensure!(!bytes.iter().all(u8::is_ascii_whitespace), "Layouts file is empty.");
    let mut store: LayoutStore = serde_json::from_slice(&bytes)?;
    normalize_store(&mut store);
    let indices: Vec<_> = store.layouts.iter().enumerate().filter(|(_, l)| l.name == original.name)
        .map(|(i, _)| i).collect();
    anyhow::ensure!(indices.len() == 1 && store.layouts[indices[0]] == *original, "Layout changed or is ambiguous.");
    let index = indices[0];
    let selected = match edit {
        CheckedLayoutEdit::Update(layout) => {
            anyhow::ensure!(layout.name == original.name, "Layout name changed.");
            store.layouts[index] = layout.clone();
            layout
        }
        CheckedLayoutEdit::Duplicate(mut layout) => {
            anyhow::ensure!(layout.name == original.name, "Layout name changed.");
            let base = layout.name.clone();
            let mut name = format!("{base} (copy)");
            let mut n = 2usize;
            while store.layouts.iter().any(|l| l.name == name) {
                name = format!("{base} (copy) {n}");
                n = n.checked_add(1).ok_or_else(|| anyhow::anyhow!("Too many copies."))?;
            }
            layout.name = name;
            layout.created_at = Some(chrono::Utc::now().to_rfc3339());
            store.layouts.push(layout.clone());
            layout
        }
        CheckedLayoutEdit::Rename(name) => {
            let name = name.trim();
            anyhow::ensure!(!name.is_empty(), "Layout name cannot be empty.");
            anyhow::ensure!(name != original.name, "Layout name is unchanged.");
            anyhow::ensure!(!store.layouts.iter().any(|l| l.name == name), "A layout with that name already exists.");
            store.layouts[index].name = name.to_owned();
            store.layouts[index].clone()
        }
        CheckedLayoutEdit::Remove { version } => {
            anyhow::ensure!(store.version == version, "Layouts version changed.");
            store.layouts.remove(index)
        }
    };
    let output = serde_json::to_vec_pretty(&store)?;
    let entered = std::cell::Cell::new(false);
    crate::common::atomic_file::save_atomic_if(path, &output, || {
        current() && std::fs::canonicalize(path).is_ok_and(|p| p == resolved)
            && std::fs::read(path).is_ok_and(|raw| raw == bytes)
            && (entered.get() || (claim() && { entered.set(true); true })) && current()
    })?;
    bump_layouts_version();
    Ok((store, selected))
}

pub const LAYOUTS_FILE: &str = "layouts.json";
pub const DEFAULT_LAYOUTS_TEMPLATE: &str = r#"{
  "version": 1,
  "layouts": []
}
"#;
pub const LAYOUTS_CONFIG: ConfigFileSpec<'static> =
    ConfigFileSpec::new("layouts", LAYOUTS_FILE, DEFAULT_LAYOUTS_TEMPLATE);

static LAYOUTS_VERSION: AtomicU64 = AtomicU64::new(0);
static LAYOUTS_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum LayoutCoordMode {
    #[default]
    MonitorWorkareaRelative,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum LayoutWindowState {
    #[default]
    Normal,
    Maximized,
    Minimized,
}

impl std::fmt::Display for LayoutWindowState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LayoutWindowState::Normal => write!(f, "normal"),
            LayoutWindowState::Maximized => write!(f, "maximized"),
            LayoutWindowState::Minimized => write!(f, "minimized"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LayoutOptions {
    #[serde(default)]
    pub coord_mode: LayoutCoordMode,
    #[serde(default)]
    pub launch_missing: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            coord_mode: LayoutCoordMode::MonitorWorkareaRelative,
            launch_missing: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LayoutStore {
    pub version: u32,
    #[serde(default)]
    pub layouts: Vec<Layout>,
}

impl Default for LayoutStore {
    fn default() -> Self {
        Self {
            version: 1,
            layouts: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Layout {
    pub name: String,
    #[serde(default)]
    pub windows: Vec<LayoutWindow>,
    #[serde(default)]
    pub launches: Vec<LayoutLaunch>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub options: LayoutOptions,
    #[serde(default)]
    pub ignore: Vec<LayoutMatch>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LayoutWindow {
    pub matcher: LayoutMatch,
    pub placement: LayoutPlacement,
    #[serde(default)]
    pub desktop: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub launch: Option<LayoutWindowLaunch>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LayoutMatch {
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub process: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LayoutPlacement {
    /// Rect defined as normalized fractions (0-1) of the monitor work area.
    pub rect: [f32; 4],
    #[serde(default)]
    pub monitor: Option<String>,
    #[serde(default)]
    pub state: LayoutWindowState,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LayoutWindowLaunch {
    pub kind: String,
    #[serde(default, alias = "cmd")]
    pub command: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LayoutLaunch {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

pub fn layouts_version() -> u64 {
    LAYOUTS_VERSION.load(Ordering::SeqCst)
}

pub fn bump_layouts_version() {
    LAYOUTS_VERSION.fetch_add(1, Ordering::SeqCst);
}

pub fn layouts_config_path() -> PathBuf {
    resolve_config_path(&settings::settings_path(), &LAYOUTS_CONFIG)
}

pub fn load_layouts(path: impl AsRef<Path>) -> anyhow::Result<LayoutStore> {
    let _transaction = layouts_transaction_guard();
    load_layouts_unlocked(path.as_ref()).map_err(Into::into)
}

pub fn load_layouts_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<LayoutStore>, PersistenceError> {
    load_json(path)
}

fn load_layouts_unlocked(path: &Path) -> Result<LayoutStore, PersistenceError> {
    load_layouts_plan(path).map(|(store, _)| store)
}

fn load_layouts_plan(path: &Path) -> Result<(LayoutStore, bool), PersistenceError> {
    let (loaded, migrated) = load_layouts_normalized_typed(path)?;
    let store = match loaded {
        LoadState::Missing | LoadState::Empty => LayoutStore::default(),
        LoadState::Loaded(store) => store,
    };
    Ok((store, migrated))
}

/// Read the same in-memory version normalization as the transactional loader,
/// retaining the file state without writing a migration.
pub fn load_layouts_normalized_typed(
    path: impl AsRef<Path>,
) -> Result<(LoadState<LayoutStore>, bool), PersistenceError> {
    let mut loaded = load_layouts_typed(path)?;
    let migrated = if let LoadState::Loaded(store) = &mut loaded { normalize_store(store) } else { false };
    Ok((loaded, migrated))
}

fn normalize_store(store: &mut LayoutStore) -> bool {
    if store.version == 0 { store.version = 1; true } else { false }
}

pub fn save_layouts(path: impl AsRef<Path>, store: &LayoutStore) -> anyhow::Result<()> {
    replace_layouts(path, store.clone()).map(|_| ())
}

pub fn replace_layouts(
    path: impl AsRef<Path>,
    replacement: LayoutStore,
) -> anyhow::Result<LayoutStore> {
    update_layouts(path, move |store| {
        *store = replacement;
        Ok(true)
    })
}

pub fn update_layouts(
    path: impl AsRef<Path>,
    mutate: impl FnOnce(&mut LayoutStore) -> anyhow::Result<bool>,
) -> anyhow::Result<LayoutStore> {
    update_layouts_with_save(path.as_ref(), mutate, |path, store| {
        save_json_atomic(path, store).map_err(Into::into)
    })
}

fn update_layouts_with_save(
    path: &Path,
    mutate: impl FnOnce(&mut LayoutStore) -> anyhow::Result<bool>,
    save: impl FnOnce(&Path, &LayoutStore) -> anyhow::Result<()>,
) -> anyhow::Result<LayoutStore> {
    let _transaction = layouts_transaction_guard();
    let (mut store, migrated) = load_layouts_plan(path)?;
    if mutate(&mut store)? || migrated {
        if store.version == 0 {
            store.version = 1;
        }
        save(path, &store)?;
        bump_layouts_version();
    }
    Ok(store)
}

fn layouts_transaction_guard() -> MutexGuard<'static, ()> {
    LAYOUTS_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn get_layout<'a>(store: &'a LayoutStore, name: &str) -> Option<&'a Layout> {
    store.layouts.iter().find(|layout| layout.name == name)
}

pub fn upsert_layout(store: &mut LayoutStore, layout: Layout) {
    if let Some(existing) = store
        .layouts
        .iter_mut()
        .find(|existing| existing.name == layout.name)
    {
        *existing = layout;
    } else {
        store.layouts.push(layout);
    }
}

pub fn remove_layout(store: &mut LayoutStore, name: &str) -> bool {
    let before = store.layouts.len();
    store.layouts.retain(|layout| layout.name != name);
    before != store.layouts.len()
}

pub fn list_layouts(store: &LayoutStore) -> Vec<String> {
    store
        .layouts
        .iter()
        .map(|layout| layout.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn import_parses_single_layout_or_single_store_and_preserves_metadata() {
        let single = br#"{"name":"Work","notes":"notes","created_at":"then","options":{"launch_missing":true}}"#;
        let parsed = parse_import_layout(single).unwrap();
        assert_eq!(parsed.notes, "notes"); assert_eq!(parsed.created_at.as_deref(), Some("then"));
        assert!(parsed.options.launch_missing);
        let store = serde_json::to_vec(&LayoutStore { version: 1, layouts: vec![parsed.clone()] }).unwrap();
        assert_eq!(parse_import_layout(&store).unwrap(), parsed);
        assert!(parse_import_layout(br#"{"version":1,"layouts":[]}"#).is_err());
        assert!(parse_import_layout(br#"{"version":1,"layouts":[{"name":"A"},{"name":"B"}]}"#).is_err());
        assert!(parse_import_layout(b"{bad").is_err());
    }

    #[::core::prelude::v1::test]
    fn import_new_chooses_unique_name_and_checks_exact_store_and_claim() {
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("layouts.json");
        let raw = br#"{"version":0,"layouts":[{"name":"Work"},{"name":"Work (imported)"}]}"#;
        std::fs::write(&path, raw).unwrap(); let resolved = std::fs::canonicalize(&path).unwrap();
        assert!(import_layout_new_checked(&path, Some(&resolved), Some(raw), layout("Work"), || true, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let claims = std::cell::Cell::new(0);
        let (store, added) = import_layout_new_checked(&path, Some(&resolved), Some(raw), layout("Work"), || true,
            || { claims.set(claims.get() + 1); true }).unwrap();
        assert_eq!(claims.get(), 1); assert_eq!(added.name, "Work (imported) 2"); assert_eq!(store.version, 1);
        assert!(import_layout_new_checked(&path, Some(&resolved), Some(raw), layout("Work"), || true, || panic!("stale claim")).is_err());
    }

    #[::core::prelude::v1::test]
    fn export_checks_missing_empty_overwrite_alias_and_claim() {
        let dir = tempfile::tempdir().unwrap(); let live = dir.path().join("layouts.json");
        let destination = dir.path().join("export.json");
        std::fs::write(&live, b"live").unwrap();
        let alias = dir.path().join("alias.json"); std::fs::hard_link(&live, &alias).unwrap();
        assert!(review_layout_export_destination(&alias, &live).is_err());
        assert!(review_layout_export_destination(&destination, &live).is_ok());
        assert!(save_layout_file_checked_claimed(&destination, None, b"new", || true, || false).is_err());
        assert!(!destination.exists());
        std::fs::write(&destination, b"").unwrap();
        assert!(save_layout_file_checked_claimed(&destination, None, b"new", || true, || panic!("stale claim")).is_err());
        save_layout_file_checked_claimed(&destination, Some(b""), b"new", || true, || true).unwrap();
        assert_eq!(std::fs::read(destination).unwrap(), b"new");
    }

    #[::core::prelude::v1::test]
    fn export_rejects_same_bytes_replacement_and_parent_redirect() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("output");
        std::fs::create_dir(&parent).unwrap();
        let live = dir.path().join("layouts.json");
        let path = parent.join("export.json");
        std::fs::write(&path, b"old").unwrap();
        let reviewed = review_layout_export_destination(&path, &live).unwrap();
        std::fs::rename(&path, parent.join("original.json")).unwrap();
        std::fs::write(&path, b"old").unwrap();
        assert!(save_layout_export_checked(&reviewed, &live, b"new", || true, || panic!("replaced")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");

        #[cfg(unix)]
        {
            let missing = parent.join("missing.json");
            let reviewed = review_layout_export_destination(&missing, &live).unwrap();
            std::fs::rename(&parent, dir.path().join("previous")).unwrap();
            std::fs::create_dir(&parent).unwrap();
            assert!(save_layout_export_checked(&reviewed, &live, b"new", || true, || panic!("redirected")).is_err());
            assert!(!missing.exists());
        }
    }

    #[::core::prelude::v1::test]
    fn export_fails_closed_on_uncertain_live_identity_and_rechecks_after_claim() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("layouts.json");
        let path = dir.path().join("export.json");
        std::fs::create_dir(&live).unwrap();
        assert!(review_layout_export_destination(&path, &live).is_err());
        std::fs::remove_dir(&live).unwrap();
        std::fs::write(&path, b"old").unwrap();
        let reviewed = review_layout_export_destination(&path, &live).unwrap();
        assert!(save_layout_export_checked(&reviewed, &live, b"new", || true, || {
            std::fs::rename(&path, dir.path().join("original")).unwrap();
            std::fs::write(&path, b"old").unwrap();
            true
        }).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
    }
    use std::sync::{Arc, Barrier};

    fn layout(name: &str) -> Layout {
        Layout {
            name: name.into(),
            windows: Vec::new(),
            launches: Vec::new(),
            created_at: None,
            notes: String::new(),
            options: LayoutOptions::default(),
            ignore: Vec::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn checked_edit_uses_captured_bytes_even_when_file_is_replaced_and_restored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let original_bytes = br#"{"version":0,"layouts":[{"name":"Work"},{"name":"Original sibling"}]}"#;
        let replacement = br#"{"version":1,"layouts":[{"name":"Work"},{"name":"Foreign sibling"}]}"#;
        std::fs::write(&path, original_bytes).unwrap();
        let resolved = std::fs::canonicalize(&path).unwrap();
        let calls = std::cell::Cell::new(0);
        let (store, _) = edit_layout_checked_with(&path, &resolved, &layout("Work"),
            CheckedLayoutEdit::Rename("Renamed".into()), || {
                let n = calls.get(); calls.set(n + 1);
                if n == 1 { std::fs::write(&path, original_bytes).unwrap(); }
                true
            }, || true, || { std::fs::write(&path, replacement).unwrap(); }).unwrap();
        assert_eq!(store.version, 1);
        assert_eq!(store.layouts[0].name, "Renamed");
        assert_eq!(store.layouts[1].name, "Original sibling");
        assert_eq!(load_layouts(&path).unwrap(), store);
    }

    #[::core::prelude::v1::test]
    fn checked_edit_preserves_empty_malformed_and_concurrently_replaced_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        std::fs::write(&path, b"  ").unwrap();
        let resolved = std::fs::canonicalize(&path).unwrap();
        for raw in [b"  ".as_slice(), b"{bad".as_slice()] {
            std::fs::write(&path, raw).unwrap();
            assert!(edit_layout_checked(&path, &resolved, &layout("Work"), CheckedLayoutEdit::Rename("New".into()), || true).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), raw);
        }
        std::fs::write(&path, br#"{"version":1,"layouts":[{"name":"Work"}]}"#).unwrap();
        let changed = b"external replacement";
        assert!(edit_layout_checked_with(&path, &resolved, &layout("Work"), CheckedLayoutEdit::Rename("New".into()),
            || true, || true, || { std::fs::write(&path, changed).unwrap(); }).is_err());
        assert_eq!(std::fs::read(path).unwrap(), changed);
    }

    #[::core::prelude::v1::test]
    fn checked_remove_claims_only_exact_target_and_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let raw = br#"{"version":0,"layouts":[{"name":"Work"},{"name":"Other","notes":"new"}]}"#;
        std::fs::write(&path, raw).unwrap();
        let resolved = std::fs::canonicalize(&path).unwrap();
        let original = layout("Work");
        assert!(remove_layout_snapshot_checked(&path, &resolved, &original, 2, || true, || panic!("stale version")).is_err());
        assert!(remove_layout_snapshot_checked(&path, &resolved, &original, 1, || true, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let claims = std::cell::Cell::new(0);
        remove_layout_snapshot_checked(&path, &resolved, &original, 1, || true, || { claims.set(claims.get() + 1); true }).unwrap();
        assert_eq!(claims.get(), 1);
        let store = load_layouts(&path).unwrap();
        assert_eq!(store.layouts.len(), 1);
        assert_eq!(store.layouts[0].name, "Other");
        assert_eq!(store.layouts[0].notes, "new");
        assert!(remove_layout_snapshot_checked(&path, &resolved, &original, 1, || true, || panic!("replay")).is_err());
    }

    #[test]
    fn typed_load_distinguishes_all_file_states() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert!(matches!(
            load_layouts_typed(&missing).unwrap(),
            LoadState::Missing
        ));
        assert_eq!(load_layouts(&missing).unwrap(), LayoutStore::default());

        let empty = directory.path().join("empty.json");
        std::fs::write(&empty, " \r\n").unwrap();
        assert!(matches!(
            load_layouts_typed(&empty).unwrap(),
            LoadState::Empty
        ));
        assert_eq!(load_layouts(&empty).unwrap(), LayoutStore::default());

        let valid = directory.path().join("valid.json");
        save_json_atomic(&valid, &LayoutStore::default()).unwrap();
        assert!(matches!(
            load_layouts_typed(&valid).unwrap(),
            LoadState::Loaded(_)
        ));

        let malformed = directory.path().join("malformed.json");
        std::fs::write(&malformed, b"{broken").unwrap();
        assert!(matches!(
            load_layouts_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_layouts_typed(directory.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
        assert!(
            update_layouts(directory.path(), |store| {
                upsert_layout(store, layout("rejected"));
                Ok(true)
            })
            .is_err()
        );
        assert!(directory.path().is_dir());
    }

    #[test]
    fn malformed_mutation_and_failed_save_retain_bytes_and_version() {
        let directory = tempfile::tempdir().unwrap();
        let malformed = directory.path().join("malformed.json");
        let original = b"{broken";
        std::fs::write(&malformed, original).unwrap();
        assert!(
            update_layouts(&malformed, |store| {
                upsert_layout(store, layout("new"));
                Ok(true)
            })
            .is_err()
        );
        assert_eq!(std::fs::read(&malformed).unwrap(), original);

        let valid = directory.path().join("valid.json");
        save_json_atomic(&valid, &LayoutStore::default()).unwrap();
        let before = std::fs::read(&valid).unwrap();
        let version = layouts_version();
        let result = update_layouts_with_save(
            &valid,
            |store| {
                upsert_layout(store, layout("new"));
                Ok(true)
            },
            |_path, _store| anyhow::bail!("injected save failure"),
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&valid).unwrap(), before);
        assert_eq!(layouts_version(), version);
    }

    #[test]
    fn concurrent_updates_initialize_parent_and_preserve_both_layouts() {
        let directory = tempfile::tempdir().unwrap();
        let path = Arc::new(directory.path().join("nested").join("layouts.json"));
        let barrier = Arc::new(Barrier::new(3));
        let mut threads = Vec::new();
        for name in ["left", "right"] {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                update_layouts(path.as_path(), |store| {
                    upsert_layout(store, layout(name));
                    Ok(true)
                })
            }));
        }
        barrier.wait();
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
        let store = load_layouts(path.as_path()).unwrap();
        assert!(get_layout(&store, "left").is_some());
        assert!(get_layout(&store, "right").is_some());
        let json = std::fs::read_to_string(path.as_path()).unwrap();
        assert!(json.contains("\n  \"version\""));
    }

    #[test]
    fn version_zero_is_normalized_and_persisted_on_update() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layouts.json");
        std::fs::write(&path, br#"{"version":0,"layouts":[]}"#).unwrap();
        let store = update_layouts(&path, |_| Ok(false)).unwrap();
        assert_eq!(store.version, 1);
        let persisted: LayoutStore = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(persisted.version, 1);
    }

    #[test]
    fn config_spec_remains_relative_to_the_settings_file() {
        let directory = tempfile::tempdir().unwrap();
        let settings_path = directory.path().join("settings.json");
        assert_eq!(
            resolve_config_path(&settings_path, &LAYOUTS_CONFIG),
            directory.path().join(LAYOUTS_FILE)
        );
    }

    #[test]
    fn legacy_layout_desktop_string_schema_is_unchanged() {
        let json = r#"{
            "version": 1,
            "layouts": [{
                "name": "legacy",
                "windows": [{
                    "matcher": {"process": "app.exe"},
                    "placement": {"rect": [0.0, 0.0, 1.0, 1.0]},
                    "desktop": "Work"
                }]
            }]
        }"#;
        let store: LayoutStore = serde_json::from_str(json).unwrap();
        assert_eq!(store.layouts[0].windows[0].desktop.as_deref(), Some("Work"));
        let serialized = serde_json::to_value(&store).unwrap();
        assert_eq!(serialized["layouts"][0]["windows"][0]["desktop"], "Work");
    }
}
