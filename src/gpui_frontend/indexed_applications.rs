//! One-shot, cancellable stock application index and checked row admission.
use super::RootWindow;
use gpui_kit::Context;
use multi_launcher::{
    actions::{Action, search::CachedSearchEntry},
    common::query::ActionFilterMetadata,
    indexer::coordinator::{IndexConfig, IndexCoordinator},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Reading,
    Scanning,
}

struct Operation {
    epoch: u64,
    phase: Phase,
    config: Option<IndexConfig>,
    cancelled: Arc<AtomicBool>,
    coordinator: Arc<Mutex<Option<Arc<IndexCoordinator>>>>,
}
impl Operation {
    fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
        let coordinator = self
            .coordinator
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(coordinator) = coordinator {
            let _ = coordinator.shutdown();
        }
    }
}

#[derive(Default)]
pub(super) struct Owner {
    retired: bool,
    next_epoch: u64,
    active: Option<Operation>,
    pub status: Option<String>,
    pub snapshot: Option<Identity>,
}

#[derive(Clone)]
pub(super) struct LaunchAuthority {
    pub roots: Vec<std::path::PathBuf>,
    current: Arc<AtomicBool>,
}
impl LaunchAuthority {
    pub(super) fn is_current(&self) -> bool {
        self.current.load(Ordering::Acquire)
    }
}

pub(super) struct Identity {
    pub generation: u64,
    pub roots: Vec<std::path::PathBuf>,
    pub raw_actions: Arc<Vec<Action>>,
    pub authority: Arc<AtomicBool>,
}

impl Identity {
    pub fn admits(
        &self,
        generation: u64,
        index: usize,
        actions: &[Action],
        action: &Action,
    ) -> bool {
        self.authority.load(Ordering::Acquire)
            && self.generation == generation
            && actions.get(index) == Some(action)
    }
}

pub(super) fn admitted_result(
    result: &super::LauncherSearchResult,
    identity: Option<&Identity>,
    indexed_actions: &[Action],
) -> Option<LaunchAuthority> {
    let super::LauncherResultOrigin::Indexed { generation, index } = &result.origin else {
        return None;
    };
    let identity = identity?;
    identity
        .admits(*generation, *index, indexed_actions, &result.action)
        .then(|| LaunchAuthority {
            roots: identity.roots.clone(),
            current: identity.authority.clone(),
        })
}

pub(super) struct Snapshot {
    pub config: IndexConfig,
    pub generation: u64,
    pub roots: Vec<std::path::PathBuf>,
    pub actions: Vec<Action>,
    pub raw_actions: Arc<Vec<Action>>,
    pub cached: Vec<CachedSearchEntry>,
    pub metadata: Vec<ActionFilterMetadata>,
    pub completion_index: fst::Map<Vec<u8>>,
}

impl Owner {
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    fn begin(&mut self, phase: Phase, config: Option<IndexConfig>) -> Option<u64> {
        if self.retired || self.active.is_some() {
            return None;
        }
        self.next_epoch = self.next_epoch.checked_add(1)?;
        let epoch = self.next_epoch;
        self.active = Some(Operation {
            epoch,
            phase,
            config,
            cancelled: Arc::new(AtomicBool::new(false)),
            coordinator: Arc::new(Mutex::new(None)),
        });
        Some(epoch)
    }

    fn matches(&self, epoch: u64, phase: Phase, config: Option<&IndexConfig>) -> bool {
        !self.retired
            && self.active.as_ref().is_some_and(|operation| {
                operation.epoch == epoch
                    && operation.phase == phase
                    && operation.config.as_ref() == config
                    && !operation.cancelled.load(Ordering::Acquire)
            })
    }

    fn finish(&mut self, epoch: u64) {
        if self
            .active
            .as_ref()
            .is_some_and(|operation| operation.epoch == epoch)
        {
            if let Some(operation) = self.active.take() {
                operation.stop();
            }
        }
    }

    fn revoke_snapshot(&mut self) {
        if let Some(identity) = self.snapshot.take() {
            identity.authority.store(false, Ordering::Release);
        }
    }

    pub fn retire(&mut self) {
        self.retired = true;
        if let Some(operation) = self.active.take() {
            operation.stop();
        }
        self.revoke_snapshot();
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.retire();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexedKind {
    Executable,
    Shortcut,
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndexedTarget<'a> {
    dos: &'a str,
    kind: IndexedKind,
}

#[cfg(windows)]
fn ordinary_target(target: &str) -> Option<IndexedTarget<'_>> {
    let dos = target.strip_prefix(r"\\?\")?;
    let path = std::path::Path::new(dos);
    if !multi_launcher::actions::exec::ordinary_local_path_is_admissible(path) {
        return None;
    }
    let kind = if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        IndexedKind::Executable
    } else if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
    {
        IndexedKind::Shortcut
    } else if super::external_launch::document_extension_supported(dos) {
        IndexedKind::Document
    } else {
        return None;
    };
    Some(IndexedTarget { dos, kind })
}
#[cfg(not(windows))]
fn ordinary_target(_: &str) -> Option<IndexedTarget<'_>> {
    None
}

fn root_contains(root: &std::path::Path, target: &std::path::Path) -> bool {
    target
        .strip_prefix(root)
        .is_ok_and(|tail| !tail.as_os_str().is_empty())
}

pub(super) fn row_matches(action: &Action, roots: &[std::path::PathBuf]) -> bool {
    if action.args.is_some() || action.action != action.desc {
        return false;
    }
    let Some(target) = ordinary_target(&action.action) else {
        return false;
    };
    roots
        .iter()
        .any(|root| root_contains(root, std::path::Path::new(target.dos)))
}

pub(super) fn supported_shape(action: &Action) -> bool {
    action.args.is_none() && action.action == action.desc && ordinary_target(&action.action).is_some()
}

#[cfg(windows)]
pub(super) fn checked_launch_with(
    action: &Action,
    roots: &[std::path::PathBuf],
    is_current: impl Fn() -> bool,
    launch_executable: impl FnOnce(&str) -> anyhow::Result<()>,
    launch_shortcut: impl FnOnce(&str) -> anyhow::Result<()>,
    launch_document: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(is_current(), "Indexed application is no longer current");
    anyhow::ensure!(
        row_matches(action, roots),
        "Invalid indexed application target"
    );
    let target = ordinary_target(&action.action)
        .ok_or_else(|| anyhow::anyhow!("Invalid indexed application path"))?;
    multi_launcher::actions::exec::checked_local_file(std::path::Path::new(target.dos))?;
    anyhow::ensure!(is_current(), "Indexed application is no longer current");
    match target.kind {
        IndexedKind::Executable => launch_executable(&action.action),
        IndexedKind::Shortcut => launch_shortcut(target.dos),
        IndexedKind::Document => launch_document(target.dos),
    }
}

#[cfg(not(windows))]
pub(super) fn checked_launch_with(
    _: &Action,
    _: &[std::path::PathBuf],
    _: impl Fn() -> bool,
    _: impl FnOnce(&str) -> anyhow::Result<()>,
    _: impl FnOnce(&str) -> anyhow::Result<()>,
    _: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::bail!("Indexed applications require Windows")
}

#[cfg(any(windows, test))]
fn submit_index(coordinator: &IndexCoordinator, config: IndexConfig, activity: &multi_launcher::activity::ActivityCenter) -> Result<u64, multi_launcher::indexer::coordinator::CoordinatorError> {
    coordinator.submit_with_activity(config, activity)
}

fn scan(
    config: IndexConfig,
    cancelled: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<Arc<IndexCoordinator>>>>,
    activity: multi_launcher::activity::ActivityCenter,
) -> anyhow::Result<Snapshot> {
    #[cfg(not(windows))]
    {
        let _ = (config, cancelled, slot, activity);
        anyhow::bail!("Indexed applications require Windows")
    }
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        for root in config.roots() {
            if cancelled.load(Ordering::Acquire) {
                anyhow::bail!("Index retired");
            }
            let path = std::path::Path::new(root);
            multi_launcher::actions::exec::checked_local_directory(path)?;
            let canonical = std::fs::canonicalize(path)?;
            let text = canonical
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Invalid index root"))?;
            let dos = text.strip_prefix(r"\\?\").unwrap_or(text);
            if !multi_launcher::actions::exec::ordinary_local_path_is_admissible(
                std::path::Path::new(dos),
            ) {
                anyhow::bail!("Invalid local index root");
            }
            roots.push(std::path::PathBuf::from(dos));
        }
        let coordinator = Arc::new(IndexCoordinator::new()?);
        {
            let mut guard = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if cancelled.load(Ordering::Acquire) {
                anyhow::bail!("Index retired");
            }
            *guard = Some(coordinator.clone());
        }
        let generation = submit_index(&coordinator, config.clone(), &activity)?;
        let _ = coordinator.wait_for_completion(generation)?;
        let receipt = coordinator
            .take_result()
            .ok_or_else(|| anyhow::anyhow!("Index result unavailable"))?;
        coordinator.validate_acknowledged_result(generation, &config)?;
        anyhow::ensure!(
            receipt.generation() == generation && receipt.config() == &config,
            "Stale index result"
        );
        let mut actions = Vec::new();
        let mut cached = Vec::new();
        let mut metadata = Vec::new();
        let raw_actions = receipt
            .outcome()
            .as_ref()
            .map_err(|failure| anyhow::anyhow!("{}", failure.message()))?
            .clone();
        for action in raw_actions.iter() {
            anyhow::ensure!(!cancelled.load(Ordering::Acquire), "Index retired");
            if !row_matches(action, &roots) {
                continue;
            }
            let Some(path) = ordinary_target(&action.action) else {
                continue;
            };
            anyhow::ensure!(!cancelled.load(Ordering::Acquire), "Index retired");
            if multi_launcher::actions::exec::checked_local_file(std::path::Path::new(path.dos))
                .is_err()
            {
                continue;
            }
            anyhow::ensure!(!cancelled.load(Ordering::Acquire), "Index retired");
            cached.push(CachedSearchEntry::from_action(action));
            metadata.push(ActionFilterMetadata::from_action(action));
            actions.push(action.clone());
        }
        anyhow::ensure!(!cancelled.load(Ordering::Acquire), "Index retired");
        let completion_index = multi_launcher::completion::build_index(&[], &actions);
        anyhow::ensure!(!cancelled.load(Ordering::Acquire), "Index retired");
        let _ = coordinator.shutdown();
        Ok(Snapshot {
            config,
            generation,
            roots,
            actions,
            raw_actions,
            cached,
            metadata,
            completion_index,
        })
    }
}

fn query_needs_refresh(query: &str) -> bool {
    query.trim().is_empty() || multi_launcher::actions::search::parse_app_prefix(query).is_some()
}

impl RootWindow {
    pub(super) fn start_application_index(&mut self, cx: &mut Context<Self>) {
        let config = self.search_catalog.index_config.clone();
        if config.roots().is_empty() {
            self.indexed_applications.status = Some("No index paths configured.".into());
            return;
        }
        let Some(epoch) = self
            .indexed_applications
            .begin(Phase::Scanning, Some(config.clone()))
        else {
            return;
        };
        self.indexed_applications.status = Some("Scanning application index…".into());
        self.scan_application_index(epoch, config, cx);
    }

    pub(super) fn reload_application_index(&mut self, cx: &mut Context<Self>) {
        if !self.settings_editor.open
            || self.settings_search.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.settings_actions.as_ref().is_some_and(|view| view.read(cx).busy())
            || self.restart_admission.is_fenced()
        {
            return;
        }
        let Some(epoch) = self.indexed_applications.begin(Phase::Reading, None) else {
            return;
        };
        self.indexed_applications.status = Some("Reading index settings…".into());
        let path = self.settings_path.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::settings::Settings::read_current(path).map(|settings| {
                IndexConfig::new(
                    settings.index_paths.unwrap_or_default(),
                    settings.max_indexed_items,
                )
            })
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |root, cx| {
                if !root
                    .indexed_applications
                    .matches(epoch, Phase::Reading, None)
                {
                    return;
                }
                if root.restart_admission.is_fenced() {
                    root.indexed_applications.finish(epoch);
                    root.indexed_applications.status = Some("Index reload cancelled.".into());
                    cx.notify();
                    return;
                }
                let config = match result {
                    Ok(config) => config,
                    Err(error) => {
                        root.indexed_applications.finish(epoch);
                        root.indexed_applications.status =
                            Some(format!("Could not read index settings: {error:#}"));
                        cx.notify();
                        return;
                    }
                };
                if config != root.search_catalog.index_config {
                    root.indexed_applications.revoke_snapshot();
                    root.omni_search.retire();
                    root.search_catalog.clear_index();
                    if !config.roots().is_empty() { root.rebuild_omni_catalog(cx); }
                    root.search_catalog.index_config = config.clone();
                    if !config.roots().is_empty() {
                        root.refresh_after_application_index(cx);
                    }
                }
                if config.roots().is_empty() {
                    root.indexed_applications.revoke_snapshot();
                    root.omni_search.retire();
                    root.search_catalog.clear_index();
                    root.rebuild_omni_catalog(cx);
                    root.app_editor.set_index(epoch, Arc::new(Vec::new()));
                    root.indexed_applications.finish(epoch);
                    root.indexed_applications.status = Some("No index paths configured.".into());
                    root.refresh_after_application_index(cx);
                    cx.notify();
                    return;
                }
                if let Some(operation) = root.indexed_applications.active.as_mut() {
                    operation.phase = Phase::Scanning;
                    operation.config = Some(config.clone());
                }
                root.indexed_applications.status = Some("Scanning application index…".into());
                root.scan_application_index(epoch, config, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_after_application_index(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        self.search_completion
            .reset_for_query(&self.search_catalog, &query);
        if query_needs_refresh(&query) {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
    }

    fn scan_application_index(&mut self, epoch: u64, config: IndexConfig, cx: &mut Context<Self>) {
        let Some(operation) = self.indexed_applications.active.as_ref() else {
            return;
        };
        let cancelled = operation.cancelled.clone();
        let slot = operation.coordinator.clone();
        let scan_config = config.clone();
        let activity = self.activity_center.clone();
        let task = cx
            .background_executor()
            .spawn(async move { scan(scan_config, cancelled, slot, activity) });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |root, cx| {
                if !root
                    .indexed_applications
                    .matches(epoch, Phase::Scanning, Some(&config))
                {
                    return;
                }
                if root.restart_admission.is_fenced() {
                    root.indexed_applications.finish(epoch);
                    root.indexed_applications.status = Some("Index reload cancelled.".into());
                    cx.notify();
                    return;
                }
                root.indexed_applications.finish(epoch);
                match result {
                    Ok(mut snapshot)
                        if snapshot.config == config
                            && config == root.search_catalog.index_config =>
                    {
                        // Coordinator generations restart for each scan; the application epoch does not.
                        snapshot.generation = epoch;
                        root.indexed_applications.revoke_snapshot();
                        root.omni_search.retire();
                        let identity = root.search_catalog.install_index(snapshot);
                        let count = identity.raw_actions.len();
                        root.app_editor
                            .set_index(identity.generation, identity.raw_actions.clone());
                        root.indexed_applications.snapshot = Some(identity);
                        root.rebuild_omni_catalog(cx);
                        root.indexed_applications.status = Some(format!("Indexed {count} items."));
                        root.refresh_after_application_index(cx);
                    }
                    Ok(_) => {
                        root.indexed_applications.status =
                            Some("Index result was superseded.".into())
                    }
                    Err(error) if matches!(error.downcast_ref::<multi_launcher::indexer::coordinator::CoordinatorError>(),
                        Some(multi_launcher::indexer::coordinator::CoordinatorError::Cancelled(_))) => {
                        root.indexed_applications.status = Some("Index scan cancelled.".into());
                    }
                    Err(error) => {
                        root.indexed_applications.status =
                            Some(format!("Could not scan application index: {error:#}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{checked_launch_with, ordinary_target, root_contains, row_matches};
    use multi_launcher::actions::Action;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, atomic::AtomicBool};

    #[::core::prelude::v1::test]
    fn index_submission_publishes_to_shared_activity() {
        use multi_launcher::activity::{ActivityCenter, ActivityOperation, ActivityOwner};
        use multi_launcher::indexer::coordinator::{IndexConfig, IndexCoordinator};
        let center = ActivityCenter::new();
        let coordinator = IndexCoordinator::new().unwrap();
        let generation = super::submit_index(&coordinator, IndexConfig::new(Vec::new(), None), &center).unwrap();
        assert!(center.snapshot().rows.iter().any(|row| row.key.owner() == ActivityOwner::Indexing
            && row.key.incarnation().get() == generation && row.operation == ActivityOperation::IndexActions));
    }

    fn row(path: &str) -> Action {
        Action {
            label: "Tool.exe".into(),
            desc: path.into(),
            action: path.into(),
            args: None,
        }
    }

    #[test]
    fn reload_epochs_fence_stale_phases_and_revoke_old_authority() {
        use super::{Identity, Owner, Phase};
        use multi_launcher::indexer::coordinator::IndexConfig;
        use std::sync::atomic::Ordering;
        let config = IndexConfig::new(vec![r"C:\Apps".into()], Some(8));
        let flag = Arc::new(AtomicBool::new(true));
        let mut owner = Owner::default();
        owner.snapshot = Some(Identity {
            generation: 1,
            roots: Vec::new(),
            raw_actions: Arc::new(Vec::new()),
            authority: flag.clone(),
        });
        let first = owner.begin(Phase::Reading, None).unwrap();
        assert!(owner.matches(first, Phase::Reading, None));
        assert!(owner.begin(Phase::Reading, None).is_none());
        // A failed read or same-configuration scan does not revoke the accepted index.
        owner.finish(first);
        assert!(flag.load(Ordering::Acquire));
        let second = owner.begin(Phase::Scanning, Some(config.clone())).unwrap();
        assert_ne!(first, second);
        assert!(!owner.matches(first, Phase::Scanning, Some(&config)));
        assert!(!owner.matches(second, Phase::Reading, None));
        assert!(owner.matches(second, Phase::Scanning, Some(&config)));
        owner.finish(second);
        assert!(flag.load(Ordering::Acquire));
        // A changed/empty configuration or successful replacement retires queued effects.
        owner.revoke_snapshot();
        assert!(!flag.load(Ordering::Acquire));
        owner.retire();
        assert!(owner.begin(Phase::Reading, None).is_none());
    }

    #[test]
    fn revoked_index_authority_stops_effect_after_file_validation() {
        use std::cell::Cell;
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let root_text = root.to_str().unwrap();
        let root_dos = PathBuf::from(root_text.strip_prefix(r"\\?\").unwrap_or(root_text));
        let file = temp.path().join("Tool.exe");
        std::fs::write(&file, b"fixture").unwrap();
        let canonical = std::fs::canonicalize(file).unwrap();
        let action = row(canonical.to_str().unwrap());
        let checks = Cell::new(0);
        assert!(
            checked_launch_with(
                &action,
                &[root_dos],
                || {
                    checks.set(checks.get() + 1);
                    checks.get() == 1
                },
                |_| panic!("revoked executable launched"),
                |_| panic!("shortcut launched"),
                |_| panic!("document launched")
            )
            .is_err()
        );
        assert_eq!(checks.get(), 2);
    }

    #[test]
    fn index_publication_refreshes_only_blank_and_app_queries() {
        assert!(super::query_needs_refresh(""));
        assert!(super::query_needs_refresh(" \t"));
        assert!(super::query_needs_refresh("app"));
        assert!(super::query_needs_refresh("APP editor"));
        assert!(!super::query_needs_refresh("a"));
        assert!(!super::query_needs_refresh("= 6 * 7"));
        assert!(!super::query_needs_refresh("app\teditor"));
    }

    #[test]
    fn indexed_identity_rejects_stale_generation_and_replaced_row() {
        let identity = super::Identity {
            generation: 4,
            roots: Vec::new(),
            raw_actions: Arc::new(Vec::new()),
            authority: Arc::new(AtomicBool::new(true)),
        };
        let first = row(r"C:\Apps\Tool.exe");
        let replacement = row(r"C:\Apps\Other.exe");
        assert!(identity.admits(4, 0, &[first.clone()], &first));
        assert!(!identity.admits(3, 0, &[first.clone()], &first));
        assert!(!identity.admits(4, 0, &[replacement], &first));
        assert!(!identity.admits(4, 1, &[first.clone()], &first));
    }

    #[test]
    fn indexed_paths_are_local_verbatim_executables_with_component_membership() {
        let roots = vec![PathBuf::from(r"C:\Apps")];
        let admitted = row(r"\\?\C:\Apps\Tool.exe");
        assert!(row_matches(&admitted, &roots));
        assert!(!root_contains(
            Path::new(r"C:\Apps"),
            Path::new(r"C:\AppsOther\Tool.exe")
        ));
        assert!(!row_matches(&row(r"\\?\UNC\server\share\Tool.exe"), &roots));
        assert!(!row_matches(&row(r"C:\Apps\Tool.lnk"), &roots));
        assert!(row_matches(&row(r"\\?\C:\Apps\Tool.lnk"), &roots));
        assert!(row_matches(&row(r"\\?\C:\Apps\Tool.txt"), &roots));
        assert!(row_matches(&row(r"\\?\C:\Apps\.txt"), &roots));
        assert!(!row_matches(&row(r"\\?\C:\Apps\Tool.bat"), &roots));
        assert!(!row_matches(&row(r"C:\Apps\Tool.exe"), &roots));
        assert!(ordinary_target(r"\\?\C:\Apps\..\Tool.exe").is_none());
        let mut with_args = admitted;
        with_args.args = Some(String::new());
        assert!(!row_matches(&with_args, &roots));
    }

    #[test]
    fn indexed_document_uses_checked_dos_association_and_rejects_missing_or_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let root_text = root.to_str().unwrap();
        let root_dos = PathBuf::from(root_text.strip_prefix(r"\\?\").unwrap_or(root_text));
        let file = temp.path().join(".txt");
        std::fs::write(&file, b"fixture").unwrap();
        let canonical = std::fs::canonicalize(&file).unwrap();
        let action = row(canonical.to_str().unwrap());
        let expected = action.action.strip_prefix(r"\\?\").unwrap().to_owned();
        let mut calls = Vec::new();
        checked_launch_with(
            &action,
            &[root_dos.clone()],
            || true,
            |_| panic!("document dispatched as executable"),
            |_| panic!("document dispatched as shortcut"),
            |path| {
                calls.push(path.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, [expected]);
        assert!(action.action.starts_with(r"\\?\"));
        assert_eq!(action.action, action.desc);
        std::fs::remove_file(&file).unwrap();
        assert!(
            checked_launch_with(
                &action,
                &[root_dos.clone()],
                || true,
                |_| panic!("missing executable"),
                |_| panic!("missing shortcut"),
                |_| panic!("missing document"),
            )
            .is_err()
        );
        std::fs::create_dir(&file).unwrap();
        assert!(
            checked_launch_with(
                &action,
                &[root_dos],
                || true,
                |_| panic!("directory executable"),
                |_| panic!("directory shortcut"),
                |_| panic!("directory document"),
            )
            .is_err()
        );
    }

    #[test]
    fn indexed_shortcut_uses_checked_dos_projection_and_rejects_missing_or_directory() {
        let temp = tempfile::tempdir().unwrap();
        let canonical_root = std::fs::canonicalize(temp.path()).unwrap();
        let root_text = canonical_root.to_str().unwrap();
        let root_dos = PathBuf::from(root_text.strip_prefix(r"\\?\").unwrap_or(root_text));
        let file = temp.path().join("App.lnk");
        std::fs::write(&file, b"fixture only").unwrap();
        let canonical = std::fs::canonicalize(&file).unwrap();
        let action = row(canonical.to_str().unwrap());
        let expected = action.action.strip_prefix(r"\\?\").unwrap().to_owned();
        let mut calls = Vec::new();
        checked_launch_with(
            &action,
            &[root_dos.clone()],
            || true,
            |_| panic!("shortcut dispatched as executable"),
            |path| {
                calls.push(path.to_owned());
                Ok(())
            },
            |_| panic!("shortcut dispatched as document"),
        )
        .unwrap();
        assert_eq!(calls, [expected]);
        std::fs::remove_file(&file).unwrap();
        assert!(
            checked_launch_with(
                &action,
                &[root_dos.clone()],
                || true,
                |_| panic!("missing executable"),
                |_| panic!("missing shortcut"),
                |_| panic!("missing document"),
            )
            .is_err()
        );
        std::fs::create_dir(&file).unwrap();
        assert!(
            checked_launch_with(
                &action,
                &[root_dos],
                || true,
                |_| panic!("directory executable"),
                |_| panic!("directory shortcut"),
                |_| panic!("directory document"),
            )
            .is_err()
        );
    }

    #[test]
    fn indexed_checked_launch_revalidates_and_forwards_original_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let root_dos = PathBuf::from(
            root.to_str()
                .unwrap()
                .strip_prefix(r"\\?\")
                .unwrap_or(root.to_str().unwrap()),
        );
        let file = temp.path().join("Tool.exe");
        std::fs::write(&file, b"fixture").unwrap();
        let canonical = std::fs::canonicalize(&file).unwrap();
        let action = row(canonical.to_str().unwrap());
        let mut calls = Vec::new();
        checked_launch_with(
            &action,
            &[root_dos.clone()],
            || true,
            |target| {
                calls.push(target.to_owned());
                Ok(())
            },
            |_| panic!("executable dispatched as shortcut"),
            |_| panic!("executable dispatched as document"),
        )
        .unwrap();
        assert_eq!(calls, [action.action.clone()]);
        std::fs::remove_file(file).unwrap();
        assert!(
            checked_launch_with(
                &action,
                &[root_dos],
                || true,
                |_| panic!("stale indexed file launched"),
                |_| panic!("stale shortcut launched"),
                |_| panic!("stale document launched")
            )
            .is_err()
        );
    }
}
