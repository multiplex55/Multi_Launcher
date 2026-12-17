//! Filesystem watching and external-change arbitration for diff views.
//!
//! The types in this module deliberately do not depend on egui.  `WatchSet`
//! adapts `notify`, while `EventCoalescer` and `ExternalDocument` can be driven
//! by fake events in deterministic tests.

use crate::diff::text_file::{FileIdentity, LoadedTextFile, load_text_file};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

/// Recursive invalidation for an accepted read-only Folder comparison.
/// Notifications are collapsed to an epoch because refresh scans both roots.
pub struct FolderWatch(WatchRegistration);

struct WatchRegistration {
    watcher: Option<RecommendedWatcher>,
    changes: Arc<WatchChanges>,
    stopped: Receiver<()>,
}

#[derive(Default)]
struct WatchChanges {
    revision: AtomicU64,
    failed: AtomicBool,
}

impl FolderWatch {
    pub(crate) fn start(roots: &super::folder_runtime::FolderRoots) -> Result<Self, String> {
        roots.recheck()?;
        let recursive: BTreeSet<_> = roots.paths.iter().cloned().collect();
        let parents = roots
            .paths
            .iter()
            .filter_map(|root| root.parent())
            .filter(|parent| !recursive.iter().any(|root| parent.starts_with(root)))
            .map(Path::to_owned)
            .collect();
        let watch = WatchRegistration::new(recursive, parents, BTreeSet::new())?;
        roots.recheck()?;
        Ok(Self(watch))
    }

    pub fn revision(&self) -> u64 {
        self.0.revision()
    }

    pub fn failed(&self) -> bool {
        self.0.failed()
    }

    pub fn close_and_wait(self, timeout: Duration) -> bool {
        self.0.close_and_wait(timeout)
    }
}

impl WatchRegistration {
    fn new(
        recursive: BTreeSet<PathBuf>,
        parents: BTreeSet<PathBuf>,
        files: BTreeSet<PathBuf>,
    ) -> Result<Self, String> {
        let changes = Arc::new(WatchChanges::default());
        let receiver = Arc::clone(&changes);
        let watched_roots = recursive.clone();
        let (lifetime, stopped) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let _keep_until_backend_retires = &lifetime;
            match event {
                Ok(event)
                    if !matches!(
                        event.kind,
                        notify::EventKind::Access(_)
                            | notify::EventKind::Modify(notify::event::ModifyKind::Metadata(
                                notify::event::MetadataKind::AccessTime
                            ))
                    ) && (event.paths.is_empty()
                        || event.paths.iter().any(|path| {
                            watched_roots.iter().any(|root| path.starts_with(root))
                                || files.contains(&normalize_absolute(path))
                        })) =>
                {
                    receiver.revision.fetch_add(1, Ordering::Release);
                }
                Ok(_) => {}
                Err(_) => receiver.failed.store(true, Ordering::Release),
            }
        })
        .map_err(|error| error.to_string())?;
        for root in recursive {
            watcher
                .watch(&root, RecursiveMode::Recursive)
                .map_err(|error| error.to_string())?;
        }
        for parent in parents {
            watcher
                .watch(&parent, RecursiveMode::NonRecursive)
                .map_err(|error| error.to_string())?;
        }
        Ok(Self {
            watcher: Some(watcher),
            changes,
            stopped,
        })
    }

    pub fn revision(&self) -> u64 {
        self.changes.revision.load(Ordering::Acquire)
    }

    pub fn failed(&self) -> bool {
        self.changes.failed.load(Ordering::Acquire)
    }

    /// For background callers that need to verify the backend retired.
    pub fn close_and_wait(mut self, timeout: Duration) -> bool {
        drop(self.watcher.take());
        matches!(
            self.stopped.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        )
    }
}

/// Invalidation for an ordered file comparison. Parent registrations survive
/// atomic editor saves that replace a watched file with a new filesystem entry.
pub struct FilePairWatch(WatchRegistration);

impl FilePairWatch {
    pub fn start<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Result<Self, String> {
        let files: BTreeSet<_> = paths.into_iter().map(normalize_absolute).collect();
        if files.is_empty() {
            return Err("Expected at least one comparison file.".into());
        }
        let parents = files
            .iter()
            .filter_map(|path| path.parent())
            .map(Path::to_owned)
            .collect();
        WatchRegistration::new(BTreeSet::new(), parents, files).map(Self)
    }

    pub fn revision(&self) -> u64 {
        self.0.revision()
    }

    pub fn failed(&self) -> bool {
        self.0.failed()
    }

    pub fn close_and_wait(self, timeout: Duration) -> bool {
        self.0.close_and_wait(timeout)
    }
}

impl Drop for WatchRegistration {
    fn drop(&mut self) {
        // notify may wait for its backend thread during teardown.
        if let Some(watcher) = self.watcher.take() {
            std::thread::spawn(move || drop(watcher));
        }
    }
}

/// Ephemeral, per-view watch controller.  It is intentionally not part of any
/// serde model: owning this value owns (and, on drop, cancels) the OS watcher.
pub struct ViewWatchRuntime {
    pub tag: WatchTag,
    watcher: Option<WatchSet>,
    coalescer: EventCoalescer,
    kind: ViewWatchKind,
}

#[derive(Debug, Clone)]
enum ViewWatchKind {
    Folder {
        left: PathBuf,
        right: PathBuf,
    },
    Text(Box<TextWatch>),
    Binary {
        left: Option<PathBuf>,
        right: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
struct TextWatch {
    left: Option<ExternalDocument>,
    right: Option<ExternalDocument>,
}

#[derive(Debug)]
pub enum ViewWatchAction {
    FolderChanged {
        root: PathBuf,
        subtree: PathBuf,
    },
    TextReload {
        side: crate::diff::model::DiffSide,
        loaded: LoadedTextFile,
    },
    TextConflict {
        side: crate::diff::model::DiffSide,
        path: PathBuf,
    },
    BinaryRefresh,
}

impl ViewWatchRuntime {
    const DEBOUNCE: Duration = Duration::from_millis(120);

    pub fn folder(tag: WatchTag, left: PathBuf, right: PathBuf) -> Self {
        let watcher = WatchSet::roots(tag, [left.clone(), right.clone()]).ok();
        Self {
            tag,
            watcher,
            coalescer: EventCoalescer::new(Self::DEBOUNCE),
            kind: ViewWatchKind::Folder {
                left: normalize_absolute(&left),
                right: normalize_absolute(&right),
            },
        }
    }
    pub fn text(tag: WatchTag, left: Option<PathBuf>, right: Option<PathBuf>) -> Self {
        let paths = left.iter().chain(right.iter()).cloned().collect::<Vec<_>>();
        let watcher = (!paths.is_empty())
            .then(|| WatchSet::files(tag, paths).ok())
            .flatten();
        let document = |path: Option<PathBuf>| {
            path.map(|p| ExternalDocument::new(p.clone(), stat_identity(&p).ok(), 0, tag))
        };
        Self {
            tag,
            watcher,
            coalescer: EventCoalescer::new(Self::DEBOUNCE),
            kind: ViewWatchKind::Text(Box::new(TextWatch {
                left: document(left),
                right: document(right),
            })),
        }
    }
    pub fn binary(tag: WatchTag, left: Option<PathBuf>, right: Option<PathBuf>) -> Self {
        let paths = left.iter().chain(right.iter()).cloned().collect::<Vec<_>>();
        let watcher = (!paths.is_empty())
            .then(|| WatchSet::files(tag, paths).ok())
            .flatten();
        Self {
            tag,
            watcher,
            coalescer: EventCoalescer::new(Self::DEBOUNCE),
            kind: ViewWatchKind::Binary {
                left: left.map(|p| normalize_absolute(&p)),
                right: right.map(|p| normalize_absolute(&p)),
            },
        }
    }
    /// Deterministic test/back-end injection boundary.
    ///
    /// The first injected event detaches the live OS watcher. Otherwise a real
    /// notification for the same test write can arrive during `poll`, extend
    /// the coalescing deadline, and make an injected-clock test nondeterministic.
    /// Production code never calls this method.
    pub fn inject(&mut self, now: Instant, event: WatchEvent) {
        self.watcher = None;
        self.coalescer.push(now, event);
    }
    pub fn poll(&mut self, now: Instant, dirty: [bool; 2]) -> Vec<ViewWatchAction> {
        if let Some(watcher) = &self.watcher {
            for event in watcher.try_events().into_iter().flatten() {
                self.coalescer.push(now, event);
            }
        }
        let events = self.coalescer.drain_ready(now, self.tag);
        let mut out = Vec::new();
        for event in events {
            match &mut self.kind {
                ViewWatchKind::Folder { left, right } => {
                    if &event.identity_path != left && &event.identity_path != right {
                        continue;
                    }
                    if let Some(subtree) = affected_subtree(&event.identity_path, &event.paths) {
                        out.push(ViewWatchAction::FolderChanged {
                            root: event.identity_path,
                            subtree,
                        });
                    }
                }
                ViewWatchKind::Text(text) => {
                    let TextWatch { left, right } = text.as_mut();
                    for (index, document) in [left, right].into_iter().enumerate() {
                        let Some(document) = document else { continue };
                        if event.identity_path != document.path {
                            continue;
                        }
                        document.dirty = dirty[index];
                        let side = if index == 0 {
                            crate::diff::model::DiffSide::Left
                        } else {
                            crate::diff::model::DiffSide::Right
                        };
                        if let Some(ticket) = document.observe() {
                            match ExternalDocument::load(&ticket) {
                                Ok(loaded) if document.accept_reload(&ticket, &loaded) => {
                                    out.push(ViewWatchAction::TextReload { side, loaded })
                                }
                                Err(error) => {
                                    document.state = ExternalState::Missing(error.to_string())
                                }
                                _ => {}
                            }
                        } else if document.state == ExternalState::Conflict {
                            out.push(ViewWatchAction::TextConflict {
                                side,
                                path: document.path.clone(),
                            });
                        }
                    }
                }
                ViewWatchKind::Binary { left, right } => {
                    if left.as_ref() == Some(&event.identity_path)
                        || right.as_ref() == Some(&event.identity_path)
                    {
                        out.push(ViewWatchAction::BinaryRefresh);
                    }
                }
            }
        }
        out
    }
    pub fn resolve_text_conflict(
        &mut self,
        side: crate::diff::model::DiffSide,
        reload: bool,
    ) -> Option<LoadedTextFile> {
        let ViewWatchKind::Text(text) = &mut self.kind else {
            return None;
        };
        let TextWatch { left, right } = text.as_mut();
        let document = match side {
            crate::diff::model::DiffSide::Left => left,
            crate::diff::model::DiffSide::Right => right,
        }
        .as_mut()?;
        if !reload {
            document.keep_buffer();
            return None;
        }
        let loaded = load_text_file(&document.path).ok()?;
        document.dirty = false;
        document.identity = Some(loaded.identity.clone());
        document.revision = document.revision.wrapping_add(1);
        document.state = ExternalState::Current;
        Some(loaded)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WatchTag {
    pub workspace: u64,
    pub view: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchScope {
    File,
    Root,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub tag: WatchTag,
    /// The watched file, or the recursive root (never a transient spelling
    /// supplied by a backend).
    pub identity_path: PathBuf,
    pub paths: Vec<PathBuf>,
    pub scope: WatchScope,
}

/// Owns exactly one backend watcher for a view. Dropping or replacing it tears
/// down all registrations, preventing old sessions from delivering events.
pub struct WatchSet {
    watcher: RecommendedWatcher,
    receiver: Receiver<notify::Result<Event>>,
    tag: WatchTag,
    registrations: Vec<(PathBuf, WatchScope)>,
}
impl WatchSet {
    pub fn files(tag: WatchTag, paths: impl IntoIterator<Item = PathBuf>) -> notify::Result<Self> {
        Self::new(tag, paths.into_iter().map(|p| (p, WatchScope::File)))
    }
    pub fn roots(tag: WatchTag, roots: impl IntoIterator<Item = PathBuf>) -> notify::Result<Self> {
        Self::new(tag, roots.into_iter().map(|p| (p, WatchScope::Root)))
    }
    fn new(
        tag: WatchTag,
        values: impl IntoIterator<Item = (PathBuf, WatchScope)>,
    ) -> notify::Result<Self> {
        let (tx, receiver) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |e| {
            let _ = tx.send(e);
        })?;
        let mut registrations = Vec::new();
        for (path, scope) in values {
            let path = normalize_absolute(&path);
            watcher.watch(
                &path,
                if scope == WatchScope::Root {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                },
            )?;
            registrations.push((path, scope));
        }
        Ok(Self {
            watcher,
            receiver,
            tag,
            registrations,
        })
    }
    pub fn tag(&self) -> WatchTag {
        self.tag
    }
    pub fn try_events(&self) -> Vec<notify::Result<WatchEvent>> {
        self.receiver
            .try_iter()
            .map(|result| result.map(|event| self.map_event(event)))
            .collect()
    }
    fn map_event(&self, event: Event) -> WatchEvent {
        let normalized: Vec<_> = event.paths.iter().map(|p| normalize_absolute(p)).collect();
        let registration = self
            .registrations
            .iter()
            .find(|(watched, scope)| {
                *scope == WatchScope::File && normalized.iter().any(|p| p == watched)
            })
            .or_else(|| {
                self.registrations
                    .iter()
                    .find(|(watched, scope)| match scope {
                        WatchScope::File => normalized
                            .iter()
                            .any(|p| p == watched || p.parent() == watched.parent()),
                        WatchScope::Root => normalized.iter().any(|p| p.starts_with(watched)),
                    })
            })
            .or_else(|| self.registrations.first());
        let (identity_path, scope) = registration
            .cloned()
            .unwrap_or((PathBuf::new(), WatchScope::File));
        let paths = normalized
            .into_iter()
            .filter(|p| match scope {
                WatchScope::File => p == &identity_path,
                WatchScope::Root => p.starts_with(&identity_path),
            })
            .collect();
        WatchEvent {
            tag: self.tag,
            identity_path,
            paths,
            scope,
        }
    }
}
impl Drop for WatchSet {
    fn drop(&mut self) {
        for (p, _) in &self.registrations {
            let _ = self.watcher.unwatch(p);
        }
    }
}

#[derive(Debug)]
pub struct EventCoalescer {
    delay: Duration,
    pending: HashMap<(WatchTag, PathBuf), Pending>,
}
#[derive(Debug)]
struct Pending {
    deadline: Instant,
    scope: WatchScope,
    paths: BTreeSet<PathBuf>,
}
impl EventCoalescer {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            pending: HashMap::new(),
        }
    }
    pub fn push(&mut self, now: Instant, event: WatchEvent) {
        let p = self
            .pending
            .entry((event.tag, event.identity_path))
            .or_insert_with(|| Pending {
                deadline: now + self.delay,
                scope: event.scope,
                paths: BTreeSet::new(),
            });
        p.deadline = now + self.delay;
        p.paths.extend(event.paths);
    }
    pub fn drain_ready(&mut self, now: Instant, current: WatchTag) -> Vec<WatchEvent> {
        let keys: Vec<_> = self
            .pending
            .iter()
            .filter(|((tag, _), p)| *tag != current || p.deadline <= now)
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter()
            .filter_map(|key| {
                let pending = self.pending.remove(&key)?;
                if key.0 != current {
                    return None;
                }
                Some(WatchEvent {
                    tag: key.0,
                    identity_path: key.1,
                    paths: pending.paths.into_iter().collect(),
                    scope: pending.scope,
                })
            })
            .collect()
    }
    pub fn clear(&mut self) {
        self.pending.clear();
    }
}

/// Returns the smallest relative subtree containing all affected paths.
pub fn affected_subtree(root: &Path, paths: &[PathBuf]) -> Option<PathBuf> {
    let mut rels = paths
        .iter()
        .filter_map(|p| p.strip_prefix(root).ok())
        .map(|p| {
            if p.extension().is_some() {
                p.parent().unwrap_or(Path::new(""))
            } else {
                p
            }
        })
        .map(Path::to_path_buf);
    let first = rels.next()?;
    Some(rels.fold(first, common_ancestor))
}
fn common_ancestor(a: PathBuf, b: PathBuf) -> PathBuf {
    a.components()
        .zip(b.components())
        .take_while(|(x, y)| x == y)
        .fold(PathBuf::new(), |mut p, (c, _)| {
            p.push(c.as_os_str());
            p
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalState {
    Current,
    Reloading,
    Conflict,
    Missing(String),
}
#[derive(Debug, Clone)]
pub struct ReloadTicket {
    pub revision: u64,
    pub path: PathBuf,
    pub tag: WatchTag,
}
#[derive(Debug, Clone)]
pub struct ExternalDocument {
    pub path: PathBuf,
    pub identity: Option<FileIdentity>,
    pub revision: u64,
    pub dirty: bool,
    pub state: ExternalState,
    own_save: Option<FileIdentity>,
    pub tag: WatchTag,
}
impl ExternalDocument {
    pub fn new(
        path: PathBuf,
        identity: Option<FileIdentity>,
        revision: u64,
        tag: WatchTag,
    ) -> Self {
        Self {
            path: normalize_absolute(&path),
            identity,
            revision,
            dirty: false,
            state: ExternalState::Current,
            own_save: None,
            tag,
        }
    }
    pub fn record_save(&mut self, identity: FileIdentity) {
        self.identity = Some(identity.clone());
        self.own_save = Some(identity);
        self.dirty = false;
        self.state = ExternalState::Current;
    }
    /// Re-stats after every event. Only the exact identity produced by our save
    /// is suppressed; elapsed time is intentionally irrelevant.
    pub fn observe(&mut self) -> Option<ReloadTicket> {
        match stat_identity(&self.path) {
            Ok(now) if self.own_save.as_ref() == Some(&now) => {
                self.own_save = None;
                self.identity = Some(now);
                None
            }
            Ok(now) if self.identity.as_ref() == Some(&now) => None,
            Ok(_) if self.dirty => {
                self.state = ExternalState::Conflict;
                None
            }
            Ok(_) => {
                self.state = ExternalState::Reloading;
                Some(self.ticket())
            }
            Err(e) => {
                self.state = ExternalState::Missing(e.to_string());
                None
            }
        }
    }
    pub fn ticket(&self) -> ReloadTicket {
        ReloadTicket {
            revision: self.revision,
            path: self.path.clone(),
            tag: self.tag,
        }
    }
    pub fn accept_reload(&mut self, ticket: &ReloadTicket, loaded: &LoadedTextFile) -> bool {
        if ticket.revision != self.revision
            || ticket.path != self.path
            || ticket.tag != self.tag
            || self.dirty
        {
            return false;
        }
        self.identity = Some(loaded.identity.clone());
        self.state = ExternalState::Current;
        true
    }
    pub fn keep_buffer(&mut self) {
        self.state = ExternalState::Conflict;
    }
    pub fn change_context(&mut self, path: PathBuf, tag: WatchTag) {
        self.path = normalize_absolute(&path);
        self.tag = tag;
        self.own_save = None;
        self.state = ExternalState::Current;
    }
    pub fn load(ticket: &ReloadTicket) -> io::Result<LoadedTextFile> {
        load_text_file(&ticket.path)
    }
}
pub fn stat_identity(path: &Path) -> io::Result<FileIdentity> {
    let m = fs::metadata(path)?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(FileIdentity {
        size: m.len(),
        modified: m.modified().ok(),
        #[cfg(unix)]
        device: m.dev(),
        #[cfg(unix)]
        inode: m.ino(),
    })
}
fn normalize_absolute(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for c in absolute.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(c.as_os_str()),
        }
    }
    out
}
