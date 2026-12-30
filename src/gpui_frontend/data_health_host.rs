//! Attached Data & Recovery. One service owns catalog construction, health,
//! snapshot listing and acknowledged next-launch staging.
use super::*;
mod diagnostics_copy;
pub(super) mod jump;
mod recovery;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use multi_launcher::{
    commands::{CommandBus, DataCommand, LauncherRunPreferences},
    persistence::{
        DataRequestId, DataService, DataServiceCompletion, DataServiceFailure, DataServiceRequest,
        DataServiceResult, PersistentStoreId, RecoveryCleanupError, SafeStartupDiagnostic,
        SnapshotRecord, StoreHealthReport, StoreOpenTarget, store_open_targets,
    },
    plugin::Plugin,
    plugins::data::DataPlugin,
    settings::Settings,
};
use utility_mount::{MountOwner, MountReceipt};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::DataHealth;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 760.,
    height: 560.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.,
    height: 220.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

static NEXT_DATA_FOLDER_NOTIFICATION_ID: AtomicU64 = AtomicU64::new(1 << 62);

/// Stock metadata for the Data workflows.
pub(super) struct HealthProvider;

fn is_health_action(action: &Action) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Data(DataCommand::Dialog | DataCommand::Health | DataCommand::Backup | DataCommand::OpenFolder))
        )
}

impl Plugin for HealthProvider {
    fn name(&self) -> &str {
        DataPlugin.name()
    }
    fn description(&self) -> &str {
        DataPlugin.description()
    }
    fn capabilities(&self) -> &[&str] {
        DataPlugin.capabilities()
    }
    fn query_prefixes(&self) -> &[&str] {
        DataPlugin.query_prefixes()
    }
    fn commands(&self) -> Vec<Action> {
        DataPlugin
            .commands()
            .into_iter()
            .filter(is_health_action)
            .collect()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        DataPlugin
            .search(query)
            .into_iter()
            .filter(is_health_action)
            .collect()
    }
}

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    is_health_action(action)
        && search_providers::search_routed(
            [&HealthProvider as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "data" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<DataCommand> {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return None;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return None;
    };
    if provider != "data" || !current_row(query, &result.action, enabled, capabilities) {
        return None;
    }
    match parse_action(&result.action).ok()? {
        Command::Data(command) => Some(command),
        _ => None,
    }
}

#[derive(Clone, Default)]
pub(super) struct Lifetime {
    driver: Rc<RefCell<Option<gpui::Task<()>>>>,
    wake: Arc<HashWakeSignal>,
}
impl Lifetime {
    pub(super) fn shutdown(&self) -> Option<gpui::Task<()>> {
        self.wake.close();
        self.driver.borrow_mut().take()
    }
}

type CleanupJob = Box<dyn FnOnce() -> Result<(), RecoveryCleanupError> + Send>;

fn open_data_folder_with(
    path: &std::path::Path,
    current: &dyn Fn() -> bool,
    claim: impl Fn() -> bool,
    launch: impl FnOnce(&std::path::Path, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(current(), "Data Folder request is no longer current");
    anyhow::ensure!(path.is_dir(), "The application data folder is unavailable");
    launch(path, &mut || current() && path.is_dir() && claim())
}

fn open_dialog_target_with(
    target: &StoreOpenTarget,
    current: &dyn Fn() -> bool,
    claim: impl Fn() -> bool,
    launch: impl FnOnce(&std::path::Path, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    match target {
        StoreOpenTarget::Folder(path) => open_data_folder_with(path, current, claim, launch),
        StoreOpenTarget::File(path) => {
            anyhow::ensure!(current() && path.is_file(), "Store file is unavailable");
            launch(path, &mut || current() && path.is_file() && claim())
        }
    }
}

fn folder_focus_current(active: bool, focus_current: bool, entered: bool, succeeded: bool, foreground_departed: bool) -> bool {
    if active { focus_current } else { entered && succeeded && foreground_departed }
}

fn folder_visibility_pending(visibility: &RootVisibility) -> bool {
    #[cfg(windows)]
    { visibility.has_current_visibility_request() }
    #[cfg(not(windows))]
    { let _ = visibility; false }
}

#[derive(Default)]
struct Scan {
    queued: bool,
    active: Option<DataRequestId>,
}
impl Scan {
    fn busy(&self) -> bool {
        self.queued || self.active.is_some()
    }
    fn queue(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        self.queued = true;
        true
    }
    fn settle(&mut self, mount: &MountReceipt, id: DataRequestId) -> bool {
        if !mount.is_current() || self.active != Some(id) {
            return false;
        }
        self.active = None;
        true
    }
}

#[derive(Default)]
struct StageRetirement {
    stage: Option<recovery::Stage>,
    failure: Option<String>,
}

impl StageRetirement {
    fn finish(&mut self, result: Result<(), RecoveryCleanupError>) -> Result<(), String> {
        if let Some(message) = &self.failure {
            return Err(message.clone());
        }
        match result {
            Ok(()) => {
                self.stage.take();
                Ok(())
            }
            Err(RecoveryCleanupError::PublicationFailed) => {
                // The atomic move failed, so the previous pending action is still
                // authoritative. Stop automatic Quit but allow a fresh attempt.
                self.stage.take();
                Err(RecoveryCleanupError::PublicationFailed.to_string())
            }
            Err(error) => {
                let message = format!(
                    "Recovery completion could not be verified. Restart and new recovery requests are blocked. Check the pending recovery in the application data folder. {error}"
                );
                if self.stage.is_some() {
                    self.failure = Some(message.clone());
                }
                Err(message)
            }
        }
    }
}

pub(super) struct Host {
    owner: MountOwner,
    lifetime: Lifetime,
    settings: Box<Settings>,
    startup_diagnostics: Vec<SafeStartupDiagnostic>,
    // The driver holds the other reference and always drains it off the UI thread.
    service: Rc<RefCell<Option<DataService>>>,
    retiring: bool,
    retiring_stage: Rc<RefCell<StageRetirement>>,
    exit_requested: bool,
    folder_guard: Option<external_launch::OmniGuard>,
    pub(super) view: Option<PanelView>,
}
impl Host {
    pub(super) fn new(
        lifetime: Lifetime,
        settings: Box<Settings>,
        startup_diagnostics: Vec<SafeStartupDiagnostic>,
    ) -> Self {
        Self {
            owner: MountOwner::default(),
            lifetime,
            settings,
            startup_diagnostics,
            service: Rc::default(),
            retiring: false,
            retiring_stage: Rc::default(),
            exit_requested: false,
            folder_guard: None,
            view: None,
        }
    }
    pub(super) fn staging(&self) -> bool {
        self.view
            .as_ref()
            .is_some_and(|view| view.recovery.stage.is_some())
            || self.retiring_stage.borrow().stage.is_some()
    }

    pub(super) fn cleanup_failure(&self) -> Option<String> {
        self.retiring_stage.borrow().failure.clone()
    }

    fn defer_quit(&mut self) -> Result<bool, String> {
        if let Some(message) = self.cleanup_failure() {
            return Err(message);
        }
        if !self.staging() {
            return Ok(false);
        }
        self.exit_requested = true;
        self.retire();
        Ok(true)
    }

    fn cancel_stage(&mut self) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let Some(stage) = view.recovery.revoke(|id| {
            if let Some(service) = self.service.borrow().as_ref() {
                service.cancel(id);
            }
        }) else {
            return;
        };
        self.retiring_stage.borrow_mut().stage = Some(stage);
        self.retiring = true;
        self.lifetime.wake.notify();
    }

    pub(super) fn retire(&mut self) {
        if let Some(view) = self.view.as_mut() {
            view.report.copy.invalidate();
            view.report.pending_open = None;
        }
        self.owner.retire();
        self.cancel_stage();
        if let Some(id) = self.view.take().and_then(|view| view.report.active())
            && let Some(service) = self.service.borrow().as_ref()
        {
            service.cancel(id);
            // A coalesced request joining an already canceled active operation
            // would never be published. Drain that worker before reopening.
            self.retiring = true;
            self.lifetime.wake.notify();
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if let Some(guard) = self.folder_guard.take() {
            guard.lease.store(false, Ordering::Release);
            guard.effect_gate.revoke_pending();
        }
        self.retire();
        self.lifetime.wake.close();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Health,
    Backups,
    Recovery,
    Diagnostics,
}

enum ReportAction {
    Select(Section),
    Refresh,
    CreateBackup,
    OpenFolder,
    CopyDiagnostics(u64),
    OpenStore(DataRequestId, PersistentStoreId, StoreOpenTarget),
    RefreshSnapshots,
    SelectSnapshot(DataRequestId, String),
}

// The attached dialog owns its effect independently of Search generations.
// Leaving the section or retiring the mount drops this authority immediately.
#[derive(Default)]
struct DialogOpen {
    gate: Arc<external_launch::EffectGate>,
}

impl Drop for DialogOpen {
    fn drop(&mut self) {
        self.gate.revoke_pending();
    }
}

#[derive(Default)]
struct Snapshots {
    list: Scan,
    published: Option<DataRequestId>,
    selected: Option<String>,
    rows: Rc<[SnapshotRecord]>,
    error: Option<String>,
}

impl Snapshots {
    fn install(&mut self, request: DataRequestId, rows: Vec<SnapshotRecord>) {
        if !self
            .selected
            .as_ref()
            .is_some_and(|id| rows.iter().any(|row| row.manifest.snapshot_id == *id))
        {
            self.selected = rows.first().map(|row| row.manifest.snapshot_id.clone());
        }
        self.rows = rows.into();
        self.published = Some(request);
        self.error = None;
    }
}

#[derive(Default)]
struct Report {
    section: Section,
    scan: Scan,
    error: Option<String>,
    health_published: Option<DataRequestId>,
    rows: Rc<[StoreHealthReport]>,
    snapshots: Snapshots,
    backup: Scan,
    backup_summary: Option<String>,
    diagnostic_backup: Option<String>,
    copy: diagnostics_copy::CopyState,
    pending_open: Option<DialogOpen>,
    open_failed: bool,
}

impl Report {
    fn open(&mut self) {
        self.scan.queue();
        self.snapshots.list.queue();
    }

    fn active(&self) -> Option<DataRequestId> {
        self.backup.active.or(self.scan.active).or(self.snapshots.list.active)
    }

    fn busy(&self) -> bool {
        self.backup.busy() || self.scan.busy() || self.snapshots.list.busy()
    }

    // Only an explicit stock backup activation can queue a write.
    fn request_backup(&mut self) -> bool {
        if !self.backup.queue() {
            return false;
        }
        self.select_section(Section::Backups);
        self.backup_summary = Some("Creating backup…".into());
        self.diagnostic_backup = Some("Creating backup…".into());
        true
    }

    fn select_section(&mut self, section: Section) {
        if section != self.section {
            self.copy.invalidate();
            self.pending_open = None;
            self.open_failed = false;
        }
        self.section = section;
    }

    fn begin_folder(&mut self) -> Option<Arc<external_launch::EffectGate>> {
        if self.section != Section::Diagnostics {
            return None;
        }
        Some(self.begin_open())
    }

    fn begin_open(&mut self) -> Arc<external_launch::EffectGate> {
        self.open_failed = false;
        self.pending_open.insert(DialogOpen::default()).gate.clone()
    }

    fn begin_store_open(
        &mut self,
        request: DataRequestId,
        id: PersistentStoreId,
        target: &StoreOpenTarget,
    ) -> Option<Arc<external_launch::EffectGate>> {
        if self.section != Section::Health || self.health_published != Some(request)
            || self.scan.busy() || self.error.is_some()
        {
            return None;
        }
        let mut rows = self.rows.iter().filter(|row| row.id == id);
        let row = rows.next()?;
        if rows.next().is_some()
            || !store_open_targets(row)
                .iter()
                .any(|candidate| match (candidate, target) {
                    (StoreOpenTarget::File(a), StoreOpenTarget::File(b))
                    | (StoreOpenTarget::Folder(a), StoreOpenTarget::Folder(b)) => {
                        a.as_os_str() == b.as_os_str()
                    }
                    _ => false,
                })
        {
            return None;
        }
        Some(self.begin_open())
    }

    fn retire_store_open(&mut self) {
        if self.section == Section::Health {
            self.pending_open = None;
            self.open_failed = false;
        }
    }

    // Health and Diagnostics share a report. Backups and Recovery request a
    // current listing, coalescing with any existing deferred or active list.
    fn apply(&mut self, action: ReportAction) -> bool {
        match action {
            ReportAction::Select(section) => {
                self.select_section(section);
                if matches!(section, Section::Backups | Section::Recovery)
                    && self.snapshots.list.queue()
                {
                    self.snapshots.error = None;
                    return true;
                }
            }
            ReportAction::Refresh if self.section == Section::Health && !self.busy() => {
                self.retire_store_open();
                self.error = None;
                return self.scan.queue();
            }
            ReportAction::RefreshSnapshots if self.section == Section::Backups && !self.busy() => {
                self.snapshots.error = None;
                return self.snapshots.list.queue();
            }
            ReportAction::CreateBackup if self.section == Section::Backups && !self.busy() => {
                return self.request_backup();
            }
            ReportAction::SelectSnapshot(request, id)
                if self.section == Section::Backups
                    && self.snapshots.published == Some(request)
                    && self
                        .snapshots
                        .rows
                        .iter()
                        .any(|row| row.manifest.snapshot_id == id) =>
            {
                self.snapshots.selected = Some(id);
            }
            _ => {}
        }
        false
    }

    // DataService has one replaceable pending slot. Never submit a second
    // operation until the exact active completion has been consumed.
    fn submit_next(
        &mut self,
        submit: impl FnOnce(DataServiceRequest) -> Result<DataRequestId, String>,
    ) {
        if self.active().is_some() {
            return;
        }
        let creating_backup = self.backup.queued;
        let (request, slot, error) = if creating_backup {
            (
                DataServiceRequest::CreateSnapshot,
                &mut self.backup,
                &mut self.backup_summary,
            )
        } else if self.scan.queued {
            (
                DataServiceRequest::ScanHealth,
                &mut self.scan,
                &mut self.error,
            )
        } else if self.snapshots.list.queued {
            (
                DataServiceRequest::ListSnapshots,
                &mut self.snapshots.list,
                &mut self.snapshots.error,
            )
        } else {
            return;
        };
        slot.queued = false;
        match submit(request) {
            Ok(id) => slot.active = Some(id),
            Err(message) => {
                self.copy.invalidate();
                if creating_backup {
                    self.diagnostic_backup = Some("Backup failed.".into());
                }
                *error = Some(message);
            }
        }
    }

    fn accept(&mut self, mount: &MountReceipt, completion: DataServiceCompletion) -> bool {
        let id = completion.request_id;
        match completion.request {
            DataServiceRequest::CreateSnapshot if self.backup.settle(mount, id) => {
                self.copy.invalidate();
                self.diagnostic_backup = Some("Backup failed.".into());
                match completion.result {
                    Ok(DataServiceResult::Snapshot(snapshot)) => {
                        self.diagnostic_backup = Some(format!(
                            "Backup finished with status {:?}", snapshot.manifest.status
                        ));
                        let mut summary = format!(
                            "Backup {} finished with status {:?}",
                            snapshot.manifest.snapshot_id, snapshot.manifest.status
                        );
                        if let Some(warning) = snapshot.retention_warning {
                            summary.push_str(&format!(". {warning}"));
                        }
                        self.backup_summary = Some(summary);
                        self.retire_store_open();
                        self.scan.queue();
                        self.snapshots.list.queue();
                    }
                    Err(DataServiceFailure::Operation(error)) => {
                        self.backup_summary = Some(format!("Backup failed: {error}"));
                    }
                    Err(DataServiceFailure::Panicked) => {
                        self.backup_summary = Some("Backup worker failed.".into());
                    }
                    Ok(_) => self.backup_summary = Some("Unexpected backup response.".into()),
                }
            }
            DataServiceRequest::ScanHealth if self.scan.settle(mount, id) => {
                self.copy.invalidate();
                self.retire_store_open();
                match completion.result {
                    Ok(DataServiceResult::Health(rows)) => {
                        self.rows = rows.into();
                        self.health_published = Some(id);
                        self.error = None;
                    }
                    Err(DataServiceFailure::Operation(error)) => self.error = Some(error),
                    Err(DataServiceFailure::Panicked) => {
                        self.error = Some("Storage Health worker failed.".into())
                    }
                    Ok(_) => self.error = Some("Unexpected Storage Health response.".into()),
                }
            }
            DataServiceRequest::ListSnapshots if self.snapshots.list.settle(mount, id) => {
                self.copy.invalidate();
                match completion.result {
                    Ok(DataServiceResult::Snapshots(rows)) => self.snapshots.install(id, rows),
                    Err(_) => {
                        self.snapshots.error =
                            Some("Could not list backup snapshots. Try Refresh list.".into())
                    }
                    Ok(_) => self.snapshots.error = Some("Unexpected backup list response.".into()),
                }
            }
            _ => return false,
        }
        true
    }
}

pub(super) struct PanelView {
    mount: MountReceipt,
    host: WindowId,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    report: Report,
    recovery: recovery::ReviewState,
    jump: jump::State,
}
impl PanelView {
    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }
}

fn drain_service(mut service: DataService) -> CleanupJob {
    Box::new(move || service.shutdown_checked())
}
impl RootWindow {
    pub(super) fn revoke_data_folder(&mut self) {
        if let Some(view) = self.data_health.view.as_mut() {
            view.report.copy.invalidate();
            view.report.pending_open = None;
        }
        if let Some(guard) = self.data_health.folder_guard.take() {
            guard.lease.store(false, Ordering::Release);
            guard.effect_gate.revoke_pending();
        }
    }

    pub(super) fn activate_data(
        &mut self,
        command: DataCommand,
        action: Action,
        source: ActivationSource,
        generation: u64,
        index: usize,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(result) = self.launcher_results.resolve_result(generation, index, &query) else {
            return;
        };
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "data")
            || self.query.read(cx).value().as_str() != query
            || result.action != action
            || !current_row(&query, &action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "data")
            || parse_action(&action).ok() != Some(Command::Data(command.clone()))
            || self.restart_admission.is_fenced()
        {
            return;
        }
        match command {
            DataCommand::Dialog | DataCommand::Health => self.open_data_health(window, cx),
            DataCommand::Backup => {
                if self.data_health.staging() || self.data_health.cleanup_failure().is_some() || !self.data_health_allowed()
                    || !self.data_health_host_current(window, cx)
                {
                    return;
                }
                self.open_data_health(window, cx);
                if let Some(view) = self.data_health.view.as_mut()
                    && view.host == window.window_handle().window_id()
                    && view.mount.is_current()
                    && view.mount().is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
                    && view.report.request_backup()
                {
                    self.ensure_data_health_driver(cx);
                    let settings = &self.external_launch_preferences;
                    if settings.enable_toasts {
                        let duration = settings.toast_duration;
                        let ticket = NEXT_DATA_FOLDER_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
                        self.external_notification(ticket, 0, "Backup requested".into(), false, duration, window, cx);
                    }
                    cx.notify();
                }
            }
            DataCommand::OpenFolder => {
                self.start_checked_data_folder(action, source, generation, index, query, window, cx)
            }
            _ => {}
        }
    }

    fn start_checked_data_folder(
        &mut self,
        action: Action,
        source: ActivationSource,
        generation: u64,
        index: usize,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) = window.focused(cx) else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.data_health_host_current(window, cx) || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            || folder_visibility_pending(&self.root_visibility) {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.revoke_data_folder();
        let epoch = self.claim_search_command_epoch();
        let gate = Arc::new(external_launch::EffectGate::default());
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: gate.clone(), visibility: self.root_visibility.clone(), revision, native,
            admission: self.restart_admission.clone(),
        };
        self.data_health.folder_guard = Some(guard.clone());
        let blur_gate = gate.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| { blur_gate.revoke_pending(); });
        let activation_gate = gate.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { activation_gate.revoke_pending(); }
        });
        let generation_signal = self.launcher_results.generation_signal.clone();
        let epoch_signal = self.search_command_epoch_signal.clone();
        let worker_guard = guard.clone();
        let path = self.app_data_root.path().to_owned();
        let settings = self.external_launch_preferences.clone();
        let preferences = LauncherRunPreferences {
            clear_query_after_run: settings.clear_query_after_run,
            hide_after_run: settings.hide_after_run,
            refocus: self.panel_stack.is_empty() && self.floating_workspace.mounted_order().is_empty(),
        };
        let worker_action = action.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                generation_signal.load(Ordering::Acquire) == generation
                    && epoch_signal.load(Ordering::Acquire) == epoch
                    && worker_guard.current()
                    && !folder_visibility_pending(&worker_guard.visibility)
            };
            let result = open_data_folder_with(
                &path,
                &current,
                || worker_guard.effect_gate.claim(&current),
                |path, claim| {
                    multi_launcher::actions::exec::launch_association_if_current(path, claim)
                },
            );
            if !current() && !worker_guard.effect_gate.is_entered() {
                return None;
            }
            Some(CommandBus.complete_checked_data_folder(
                &worker_action,
                source,
                preferences,
                result,
            ))
        });
        let root = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _guards = (blur, activation, permit);
            let work = task.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let current = guard.lease.load(Ordering::Acquire)
                        && root.native_window.is_some_and(|native| native.identity == guard.native.identity)
                        && native_window_is_valid(guard.native)
                        && root.root_window.is_some_and(|host| {
                            host.window_id() == window.window_handle().window_id()
                        })
                        && root.root_visibility.visible.load(Ordering::Acquire)
                        && !folder_visibility_pending(&root.root_visibility)
                        && !root.restart_admission.is_fenced()
                        && root.data_health_allowed()
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                        && !root.root_menu_or_dialog_open(&window.context_stack())
                        && root.search_command_epoch == epoch
                        && root.launcher_results.resolve_result(generation, index, &query)
                            .is_some_and(|row| row.action == action)
                        && root.query.read(cx).value().as_str() == query
                        && root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                        && folder_focus_current(
                            window.is_window_active(),
                            root.external_owner_is_current(Some(&focus), window, cx),
                            guard.effect_gate.is_entered(),
                            work.as_ref().is_some_and(Result::is_ok),
                            current_foreground_identity().is_some_and(|foreground| foreground != guard.native.identity),
                        );
                    if root.data_health.folder_guard.as_ref().is_some_and(|live| Arc::ptr_eq(&live.lease, &guard.lease)) {
                        root.data_health.folder_guard.take();
                    }
                    if !current { return; }
                    let Some(work) = work else { return; };
                    let ticket = NEXT_DATA_FOLDER_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
                    match work {
                        Err(error) => {
                            if settings.show_inline_errors { root.launcher_search_error = Some(format!("Failed: {error}")); }
                            if settings.enable_toasts && settings.show_error_toasts {
                                root.external_notification(ticket, 0, format!("Failed: {error}"), true, settings.toast_duration, window, cx);
                            }
                        }
                        Ok(outcome) => {
                            if outcome.focus && window.is_window_active()
                                && root.panel_stack.is_empty() && root.floating_workspace.mounted_order().is_empty()
                            {
                                root.query.focus_handle(cx).focus(window, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        }).detach();
    }
    pub(super) fn defer_data_recovery_quit(&mut self, cx: &mut Context<Self>) -> bool {
        match self.data_health.defer_quit() {
            Ok(false) => return false,
            Ok(true) => {
                self.floating_workspace.unmount(KEY);
            }
            Err(message) => self.restart_status = Some(message),
        }
        cx.notify();
        true
    }

    fn data_health_allowed(&self) -> bool {
        self.enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains("data"))
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "data")
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "data",
            )
    }
    pub(super) fn revoke_data_health(&mut self, cx: &mut Context<Self>) {
        if self.data_health.view.is_some() && !self.data_health_allowed() {
            self.data_health.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
        }
    }
    fn ensure_data_health_driver(&mut self, cx: &mut Context<Self>) {
        let wake = self.data_health.lifetime.wake.clone();
        if self.data_health.lifetime.driver.borrow().is_none() {
            let service = self.data_health.service.clone();
            let retiring_stage = self.data_health.retiring_stage.clone();
            let restart_failure = self.restart_failure.clone();
            let signal = wake.clone();
            let driver = cx.spawn(async move |root, cx| {
                while signal.wait().await {
                    let Ok(retired) = root.update(cx, |root, cx| {
                        if std::mem::take(&mut root.data_health.retiring) {
                            return service.borrow_mut().take().map(drain_service);
                        }
                        root.poll_data_health(cx);
                        None
                    }) else {
                        break;
                    };
                    if let Some(retired) = retired {
                        let result = cx
                            .background_executor()
                            .spawn(async move { retired() })
                            .await;
                        let result = retiring_stage.borrow_mut().finish(result);
                        let _ = root.update(cx, |root, cx| {
                            cx.notify();
                            let exiting = std::mem::take(&mut root.data_health.exit_requested);
                            if let Err(message) = result {
                                root.restart_status = Some(message);
                            } else if exiting {
                                root.request_quit(cx);
                            }
                        });
                        signal.notify();
                    }
                }
                let last = service.borrow_mut().take();
                if let Some(last) = last {
                    let drain = drain_service(last);
                    let result = cx.background_executor().spawn(async move { drain() }).await;
                    if let Err(error) = retiring_stage.borrow_mut().finish(result) {
                        *restart_failure.borrow_mut() = Some(error);
                    }
                }
                if let Some(error) = &retiring_stage.borrow().failure {
                    *restart_failure.borrow_mut() = Some(error.clone());
                }
            });
            self.data_health
                .lifetime
                .driver
                .borrow_mut()
                .replace(driver);
        }
        wake.notify();
    }

    fn poll_data_health(&mut self, cx: &mut Context<Self>) {
        if self.data_health.cleanup_failure().is_some() {
            return;
        }
        if !self.data_health_allowed() || self.restart_admission.is_fenced() {
            self.data_health.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
            return;
        }
        if self.data_health.view.as_ref().is_some_and(|view| {
            view.recovery
                .stage
                .as_ref()
                .is_some_and(|stage| !stage.owner_current(self, view))
        }) {
            self.data_health.retire();
            self.floating_workspace.unmount(KEY);
            cx.notify();
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if self
            .root_window
            .is_none_or(|host| host.window_id() != view.host)
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
        {
            return;
        }
        let mut slot = self.data_health.service.borrow_mut();
        if let Some(service) = slot.as_ref() {
            let mut revoke = false;
            if let Some(prepared) = service.take_recovery_for_review() {
                revoke =
                    !view
                        .recovery
                        .authorize(&view.mount, &view.report, prepared, |prepared| {
                            self.restart_admission
                                .claim_if_unfenced(|| service.acknowledge_recovery(prepared))
                                .unwrap_or(false)
                        });
                cx.notify();
            }
            for completion in service.drain_results_for_review() {
                if matches!(completion.request, DataServiceRequest::StageRecovery(_)) {
                    revoke |= !view.recovery.settle(&view.mount, &view.report, completion);
                    cx.notify();
                } else if view.report.accept(&view.mount, completion) {
                    cx.notify();
                }
            }
            if revoke {
                drop(slot);
                self.data_health.cancel_stage();
                return;
            }
        }
        if !view.report.busy() || view.report.active().is_some() {
            return;
        }
        let wake = self.data_health.lifetime.wake.clone();
        view.report.submit_next(|request| {
            let _permit = self
                .restart_admission
                .admit()
                .ok_or_else(|| "Data & Recovery is unavailable during restart.".to_owned())?;
            if slot.is_none() {
                let signal = wake.clone();
                *slot = Some(
                    DataService::start_lazy(
                        self.app_data_root.clone(),
                        self.data_health.settings.as_ref().clone(),
                        move || signal.notify(),
                    )
                    .map_err(|error| format!("Could not start Data & Recovery: {error}"))?,
                );
            }
            let service = slot
                .as_ref()
                .ok_or_else(|| "Data & Recovery is unavailable.".to_owned())?;
            service
                .submit(request)
                .map(|submission| submission.request_id)
                .map_err(|error| {
                    self.data_health.retiring = true;
                    wake.notify();
                    format!("Could not request Data & Recovery: {error:?}")
                })
        });
        if view.report.busy() && view.report.active().is_none() {
            // A startup/submission failure must not strand another deferred read.
            wake.notify();
        }
        cx.notify();
    }
    fn data_health_host_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.floating_workspace_host_is_current()
            && self
                .root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }
    pub(super) fn open_data_health(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(message) = self.data_health.cleanup_failure() {
            self.restart_status = Some(message);
            cx.notify();
            return;
        }
        if self.data_health.staging()
            || !self.data_health_allowed()
            || !self.data_health_host_current(window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        self.launcher_search_error = None;
        let opening = self.data_health.view.is_none();
        let view = self.data_health.view.get_or_insert_with(|| PanelView {
            mount: self.data_health.owner.attach(),
            host: window.window_handle().window_id(),
            focus: cx.focus_handle().tab_stop(true),
            resize_focus: cx.focus_handle(),
            report: Report::default(),
            recovery: recovery::ReviewState::default(),
            jump: jump::State::default(),
        });
        let Some(mount) = view.mount() else {
            return;
        };
        if view.host != window.window_handle().window_id() {
            return;
        }
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        view.focus.focus(window, cx);
        view.report.select_section(Section::Health);
        if opening {
            view.report.open();
            self.seed_attached_utility_size(KEY, cx);
            self.ensure_data_health_driver(cx);
        }
        cx.notify();
    }
    fn apply_data_report_action(
        &mut self,
        receipt: &MountReceipt,
        action: ReportAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data_health.staging()
            || !self.data_health_allowed()
            || !self.data_health_host_current(window, cx)
            || self.restart_admission.is_fenced()
            || self.floating_workspace.focused_window() != Some(KEY)
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if !view.mount.matches(receipt)
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !view.owns_focus(window, cx)
        {
            return;
        }
        match action {
            ReportAction::CopyDiagnostics(revision) => {
                self.copy_diagnostics(receipt, revision, window, cx);
            }
            ReportAction::OpenFolder => {
                let Some(gate) = view.report.begin_folder() else { return; };
                let target = StoreOpenTarget::Folder(self.app_data_root.path().to_owned());
                self.open_dialog_target(receipt, target, gate, window, cx);
            }
            ReportAction::OpenStore(request, id, target) => {
                let Some(gate) = view.report.begin_store_open(request, id, &target) else { return; };
                self.open_dialog_target(receipt, target, gate, window, cx);
            }
            other => {
                if view.report.apply(other) {
                    self.ensure_data_health_driver(cx);
                }
            }
        }
        cx.notify();
    }
    fn open_dialog_target(
        &mut self,
        receipt: &MountReceipt,
        target: StoreOpenTarget,
        gate: Arc<external_launch::EffectGate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) = window.focused(cx) else { return; };
        let Some(native) = self.native_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(view) = self.data_health.view.as_mut() else { return; };
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: gate.clone(),
            visibility: self.root_visibility.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        if !guard.current() || folder_visibility_pending(&guard.visibility) {
            view.report.pending_open = None;
            return;
        }
        let blur_guard = guard.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| {
            blur_guard.lease.store(false, Ordering::Release);
            blur_guard.effect_gate.revoke_pending();
        });
        let activation_guard = guard.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation_guard.lease.store(false, Ordering::Release);
                activation_guard.effect_gate.revoke_pending();
            }
        });
        let worker = guard.clone();
        let worker_mount = receipt.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_mount.is_current()
                    && worker.current()
                    && !folder_visibility_pending(&worker.visibility)
            };
            open_dialog_target_with(
                &target,
                &current,
                || worker.effect_gate.claim(&current),
                |path, claim| {
                    multi_launcher::actions::exec::launch_association_if_current(path, claim)
                },
            )
        });
        let receipt = receipt.clone();
        let host = window.window_handle();
        cx.spawn(async move |root, cx| {
            let _guards = (blur, activation, permit);
            let result = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let show_error = result.is_err()
                        && receipt.is_current()
                        && guard.current()
                        && root.native_window.is_some_and(|live| live.identity == guard.native.identity)
                        && !folder_visibility_pending(&guard.visibility)
                        && root.data_health_allowed()
                        && root.data_health_host_current(window, cx)
                        && root.floating_workspace.focused_window() == Some(KEY)
                        && focus.is_focused(window);
                    let Some(view) = root.data_health.view.as_mut() else { return; };
                    if view.mount.matches(&receipt)
                        && view.report.pending_open.as_ref().is_some_and(|live| Arc::ptr_eq(&live.gate, &gate))
                    {
                        view.report.pending_open = None;
                        if show_error {
                            view.report.open_failed = true;
                            cx.notify();
                        }
                    }
                });
            });
        }).detach();
    }

    pub(super) fn focus_data_health(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.data_health.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if resize {
                view.resize_focus.focus(window, cx);
            } else if !view.owns_focus(window, cx) {
                view.focus.focus(window, cx);
            }
        }
    }
    fn close_data_health(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.data_health.view.as_ref() else {
            return false;
        };

        if !receipt.is_current()
            || !view.mount.matches(receipt)
            || view.host != window.window_handle().window_id()
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.data_health.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_data_health_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.data_health.view.as_ref() else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_data_health(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let (jump, publisher) = jump::prepare(root, cx)?;
    let state = root.data_health.view.as_ref()?;
    let receipt = state.mount.clone();
    let refresh_receipt = receipt.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Data & Recovery";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("data-health-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("data-health-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("data-health-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_data_health(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("data-health-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("DataHealthResize")
        .child(Label::new("↘").id("data-health-resize-label"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let mut tabs = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .px_2()
        .pt_2()
        .pb_1()
        .border_b_1()
        .border_color(appearance::to_hsla(palette.control_border));
    for (order, (id, section, label)) in [
        ("data-section-health", Section::Health, "Storage Health"),
        ("data-section-backups", Section::Backups, "Backups"),
        ("data-section-recovery", Section::Recovery, "Recovery"),
        (
            "data-section-diagnostics",
            Section::Diagnostics,
            "Diagnostics",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let target = state.mount.clone();
        let button = Button::new(id)
            .label(label)
            .small()
            .ghost()
            .selected(state.report.section == section)
            .disabled(root.data_health.staging())
            .on_click(cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(&target, ReportAction::Select(section), window, cx);
            }));
        tabs = tabs.child(jump.button(
            button,
            jump::Control::Section(section),
            label,
            order as u64,
            !root.data_health.staging(),
            cx,
        ));
    }
    let published = state.report.health_published;
    let store_receipt = state.mount.clone();
    let copy_receipt = state.mount.clone();
    let copy_revision = state.report.copy.revision;
    let store_owner = cx.weak_entity();
    let content = match state.report.section {
        Section::Health => data_health_view::render_storage_health(
            &state.report.rows,
            state.report.busy(),
            state.report.error.as_deref(),
            published.is_some() && !state.report.scan.busy() && state.report.error.is_none(),
            state.report.open_failed,
            &jump,
            cx,
            cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(&refresh_receipt, ReportAction::Refresh, window, cx);
            }),
            move |id, target, window, app| {
                if let Some(request) = published {
                    let _ = store_owner.update(app, |root, cx| {
                        root.apply_data_report_action(
                            &store_receipt,
                            ReportAction::OpenStore(request, id, target),
                            window,
                            cx,
                        );
                    });
                }
            },
        ),
        Section::Backups => {
            let current = state.report.snapshots.published;
            let create_receipt = state.mount.clone();
            let target = state.mount.clone();
            let owner = cx.weak_entity();
            let list = data_backups_view::render_backups(
                &state.report.snapshots.rows,
                state.report.snapshots.selected.as_deref(),
                state.report.busy(),
                state.report.snapshots.error.as_deref(),
                &jump,
                cx,
                cx.listener(move |root, _, window, cx| {
                    root.apply_data_report_action(&create_receipt, ReportAction::CreateBackup, window, cx);
                }),
                cx.listener(move |root, _, window, cx| {
                    root.apply_data_report_action(
                        &refresh_receipt,
                        ReportAction::RefreshSnapshots,
                        window,
                        cx,
                    );
                }),
                move |id, window, cx| {
                    if let Some(generation) = current {
                        let _ = owner.update(cx, |root, cx| {
                            root.apply_data_report_action(
                                &target,
                                ReportAction::SelectSnapshot(generation, id),
                                window,
                                cx,
                            )
                        });
                    }
                },
            );
            div()
                .flex()
                .flex_col()
                .size_full()
                .children(
                    state
                        .report
                        .backup_summary
                        .as_ref()
                        .map(|summary| Label::new(summary.clone()).id("data-backup-summary")),
                )
                .child(list)
                .into_any_element()
        }
        Section::Recovery => recovery::render(state, &jump, cx),
        Section::Diagnostics => data_health_view::render_diagnostics(
            &root.app_data_root,
            &root.data_health.startup_diagnostics,
            &state.report.rows,
            state.report.diagnostic_backup.as_deref(),
            state.recovery.diagnostic_status(),
            state.report.scan.busy(),
            state.report.error.is_some(),
            &jump,
            cx,
            state.report.open_failed,
            cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(&refresh_receipt, ReportAction::OpenFolder, window, cx);
            }),
            state.report.copy.pending(),
            state.report.copy.feedback,
            cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(
                    &copy_receipt, ReportAction::CopyDiagnostics(copy_revision), window, cx,
                );
            }),
        ),
    };
    let body = div()
        .relative()
        .flex_col()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .id("data-health-workspace")
        .role(Role::Group)
        .aria_label("Data & Recovery")
        .track_focus(&state.focus)
        .child(tabs)
        .children(
            root.data_health
                .cleanup_failure()
                .map(|message| Label::new(message).id("data-recovery-cleanup-failure")),
        )
        .child(div().flex_1().min_h_0().min_w_0().child(content))
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ))
        .children(publisher);
    Some(
        floating_workspace::floating_frame(
            "data-health-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("DataHealthPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        DataPlugin, DataRequestId, DataServiceCompletion, DataServiceRequest, DataServiceResult,
        MountOwner, Plugin, Report, ReportAction, Scan, Section, current_row,
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn quick_tool_click_uses_current_data_openers() {
        use super::super::{ActivationSource, LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult};
        use super::{current_activation, DataCommand};
        let enabled = HashSet::from(["data".into()]);
        let disabled = HashMap::from([("data".into(), Vec::new())]);
        let actions = DataPlugin.search("data");
        for (action, expected) in actions.into_iter().take(2).zip([DataCommand::Dialog, DataCommand::Health]) {
            let result = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("data".into()),
                display_label: None, hide_description: false };
            let click = |result: &LauncherSearchResult, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
                current_activation(LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click, "data", result, enabled, caps)
            };
            assert_eq!(click(&result, Some(&enabled), None), Some(expected));
            assert_eq!(click(&result, Some(&HashSet::new()), None), None);
            assert_eq!(click(&result, Some(&enabled), Some(&disabled)), None);
            let mut saved = result.clone();
            saved.origin = LauncherResultOrigin::Saved;
            assert_eq!(click(&saved, Some(&enabled), None), None);
        }
    }

    #[test]
    fn folder_completion_accepts_only_owned_focus_or_successful_entered_shell_handoff() {
        use super::folder_focus_current;
        assert!(folder_focus_current(true, true, false, false, false));
        assert!(!folder_focus_current(true, false, true, true, true));
        assert!(folder_focus_current(false, false, true, true, true));
        assert!(!folder_focus_current(false, false, false, true, true));
        assert!(!folder_focus_current(false, false, true, false, true));
        assert!(!folder_focus_current(false, false, true, true, false));
    }

    #[test]
    fn data_health_dialog_backup_requires_idle_backups_and_queues_once() {
        let mut report = Report::default();
        assert!(!report.apply(ReportAction::CreateBackup));
        assert!(report.apply(ReportAction::Select(Section::Backups)));
        assert!(!report.apply(ReportAction::CreateBackup));
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::ListSnapshots);
            Ok(DataRequestId(10))
        });
        assert!(!report.apply(ReportAction::CreateBackup));
        let owner = MountOwner::default();
        assert!(report.accept(&owner.attach(), DataServiceCompletion {
            request_id: DataRequestId(10),
            request: DataServiceRequest::ListSnapshots,
            result: Ok(DataServiceResult::Snapshots(Vec::new())),
        }));
        assert!(report.apply(ReportAction::CreateBackup));
        assert!(!report.apply(ReportAction::CreateBackup));
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::CreateSnapshot);
            Ok(DataRequestId(11))
        });
        assert!(!report.apply(ReportAction::CreateBackup));
        report.submit_next(|_| panic!("duplicate dialog backup"));
    }

    #[test]
    fn data_health_store_open_requires_exact_report_row_and_target() {
        use multi_launcher::persistence::{
            BackupPolicy, PersistentStoreId, StoreCriticality, StoreHealth, StoreHealthReport,
            StoreKind, StoreOpenTarget, StoreOwnership, StorePrivacy,
        };
        let id = PersistentStoreId::Settings;
        let request = DataRequestId(21);
        let row = StoreHealthReport {
            id,
            label: "Settings",
            path: "profile/settings.json".into(),
            kind: StoreKind::File,
            parent_exists: true,
            restore_eligible: false,
            reset_eligible: false,
            criticality: StoreCriticality::Critical,
            ownership: StoreOwnership::External,
            backup_policy: BackupPolicy::Include,
            privacy: StorePrivacy::UserContent,
            externally_configured: true,
            health: StoreHealth::Healthy,
        };
        let file = StoreOpenTarget::File(row.path.clone());
        let folder = StoreOpenTarget::Folder("profile".into());
        let mut report = Report {
            health_published: Some(request),
            rows: vec![row.clone()].into(),
            ..Report::default()
        };
        assert!(report.begin_store_open(DataRequestId(20), id, &file).is_none());
        assert!(report.begin_store_open(request, PersistentStoreId::Actions, &file).is_none());
        for wrong in [
            StoreOpenTarget::Folder(row.path.clone()),
            StoreOpenTarget::File("profile/./settings.json".into()),
        ] {
            assert!(report.begin_store_open(request, id, &wrong).is_none());
        }
        let first = report.begin_store_open(request, id, &file).unwrap();
        let second = report.begin_store_open(request, id, &folder).unwrap();
        assert!(!first.claim(|| true));
        assert!(report.apply(ReportAction::Refresh));
        assert!(!second.claim(|| true));
        assert!(report.begin_store_open(request, id, &file).is_none());
        let owner = MountOwner::default();
        let next = DataRequestId(22);
        report.submit_next(|_| Ok(next));
        let missing = StoreHealthReport { health: StoreHealth::Missing, ..row };
        assert!(report.accept(&owner.attach(), DataServiceCompletion {
            request_id: next,
            request: DataServiceRequest::ScanHealth,
            result: Ok(DataServiceResult::Health(vec![missing])),
        }));
        assert!(report.begin_store_open(request, id, &folder).is_none());
        assert!(report.begin_store_open(next, id, &file).is_none());
        let parent = report.begin_store_open(next, id, &folder).unwrap();
        report.apply(ReportAction::Select(Section::Diagnostics));
        assert!(!parent.claim(|| true));
        assert!(report.begin_store_open(next, id, &folder).is_none());
    }

    #[test]
    fn data_health_store_open_rechecks_kind_and_authority_before_claim() {
        use super::{StoreOpenTarget, open_dialog_target_with};
        use std::cell::Cell;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fixture");
        std::fs::write(&path, b"fixture").unwrap();
        for wrong in [
            StoreOpenTarget::File(temp.path().into()),
            StoreOpenTarget::Folder(path.clone()),
            StoreOpenTarget::File(temp.path().join("missing")),
        ] {
            assert!(open_dialog_target_with(&wrong, &|| true, || true, |_, _| panic!("wrong kind")).is_err());
        }
        let file = StoreOpenTarget::File(path.clone());
        let live = Cell::new(true);
        open_dialog_target_with(&file, &|| live.get(), || panic!("stale"), |_, claim| {
            live.set(false);
            assert!(!claim());
            Ok(())
        }).unwrap();
        open_dialog_target_with(&file, &|| true, || panic!("replaced"), |resolved, claim| {
            assert_eq!(resolved, path);
            std::fs::remove_file(resolved)?;
            std::fs::create_dir(resolved)?;
            assert!(!claim());
            Ok(())
        }).unwrap();
    }

    #[test]
    fn data_health_dialog_folder_is_one_shot_and_revoked_on_replacement_tab_or_close() {
        let mut report = Report::default();
        report.open();
        assert!(report.begin_folder().is_none());
        report.apply(ReportAction::Select(Section::Diagnostics));
        let replaced = report.begin_folder().unwrap();
        let current = report.begin_folder().unwrap();
        assert!(!replaced.claim(|| true));
        assert!(current.claim(|| true));
        assert!(!current.claim(|| true));
        let departed = report.begin_folder().unwrap();
        report.apply(ReportAction::Select(Section::Health));
        report.apply(ReportAction::Select(Section::Diagnostics));
        assert!(!departed.claim(|| true));
        let closed = report.begin_folder().unwrap();
        drop(report);
        assert!(!closed.claim(|| true));
    }

    #[test]
    fn explicit_backup_is_serialized_and_only_its_current_completion_refreshes() {
        use multi_launcher::persistence::{BackupEngine, DataServiceFailure, PersistenceCatalog};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::settings::Settings;

        let temp = tempfile::tempdir().unwrap();
        let settings_path = temp.path().join("settings.json");
        std::fs::write(&settings_path, b"{}").unwrap();
        let root = AppDataRoot::from_settings_path(&settings_path).unwrap();
        let mut settings = Settings::default();
        settings.dashboard.config_path = Some(temp.path().join("dashboard.json").display().to_string());
        let catalog = PersistenceCatalog::new(&root, &settings);
        let engine = BackupEngine::new(&root, &catalog);
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        report.open();
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::ScanHealth);
            Ok(DataRequestId(1))
        });
        assert!(report.request_backup());
        assert!(!report.request_backup());
        report.submit_next(|_| panic!("read is active"));
        assert!(report.accept(&mount, DataServiceCompletion {
            request_id: DataRequestId(1), request: DataServiceRequest::ScanHealth,
            result: Ok(DataServiceResult::Health(Vec::new())),
        }));
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::CreateSnapshot);
            Ok(DataRequestId(2))
        });
        let completion = |id, result| DataServiceCompletion {
            request_id: DataRequestId(id), request: DataServiceRequest::CreateSnapshot, result,
        };
        assert!(!report.accept(&mount, completion(3, Err(DataServiceFailure::Panicked))));
        let mut snapshot = engine.create_snapshot().unwrap();
        snapshot.retention_warning = Some("private retention warning".into());
        let expected_status = format!("Backup finished with status {:?}", snapshot.manifest.status);
        assert!(report.accept(&mount, completion(2, Ok(DataServiceResult::Snapshot(snapshot)))));
        assert!(report.backup_summary.as_deref().unwrap().contains("finished"));
        assert_eq!(report.diagnostic_backup.as_deref(), Some(expected_status.as_str()));
        assert!(report.scan.queued && report.snapshots.list.queued);
        assert!(report.request_backup());
        report.submit_next(|_| Ok(DataRequestId(4)));
        assert!(report.accept(&mount, completion(4, Err(DataServiceFailure::Operation("fixture failure".into())))));
        assert!(report.backup_summary.as_deref().unwrap().contains("fixture failure"));
        assert_eq!(report.diagnostic_backup.as_deref(), Some("Backup failed."));
        assert!(report.request_backup());
        report.submit_next(|_| Ok(DataRequestId(5)));
        owner.retire();
        assert!(!report.accept(&mount, completion(5, Err(DataServiceFailure::Panicked))));
        assert_eq!(std::fs::read(settings_path).unwrap().as_slice(), b"{}");
    }

    #[test]
    fn data_folder_checks_current_path_and_effect_claim_without_shell() {
        use super::open_data_folder_with;
        use std::cell::Cell;
        let temp = tempfile::tempdir().unwrap();
        let current = Cell::new(true);
        let claimed = Cell::new(false);
        let result = open_data_folder_with(temp.path(), &|| current.get(), || {
            claimed.set(true);
            true
        }, |path, claim| {
            assert_eq!(path, temp.path());
            current.set(false);
            anyhow::ensure!(claim(), "retired");
            Ok(())
        });
        assert!(result.is_err());
        assert!(!claimed.get());
        assert!(open_data_folder_with(temp.path(), &|| false, || true, |_, _| panic!("stale" )).is_err());
        assert!(open_data_folder_with(&temp.path().join("missing"), &|| true, || true, |_, _| panic!("missing")).is_err());
        assert!(open_data_folder_with(temp.path(), &|| true, || true, |_, claim| {
            anyhow::ensure!(claim(), "claim denied");
            Ok(())
        }).is_ok());
        assert!(open_data_folder_with(temp.path(), &|| true, || false, |_, claim| {
            anyhow::ensure!(claim(), "claim denied");
            Ok(())
        }).is_err());
    }
    #[test]
    fn data_health_exact_stock_rows_reject_stale_and_disabled_authority() {
        let rows = DataPlugin.search("data");
        assert_eq!(rows.len(), 4);
        let allowed = rows
            .iter()
            .filter(|row| current_row("data", row, None, None))
            .map(|row| row.action.as_str())
            .collect::<Vec<_>>();
        assert_eq!(allowed, ["data:dialog", "data:health", "data:backup", "data:folder"]);
        assert!(current_row("data backup", &rows[2], None, None));
        assert!(current_row("data folder", &rows[3], None, None));
        assert!(!current_row("data folder", &rows[2], None, None));
        assert!(!current_row("data backup", &rows[2], Some(&HashSet::new()), None));
        assert!(!current_row("data folder", &rows[3], None, Some(&HashMap::from([("data".into(), vec![])]))));
        let health = &rows[1];
        assert!(current_row("DATA HEALTH !id:unrelated", health, None, None));
        assert!(!current_row(
            "data health !id:data:health",
            health,
            None,
            None
        ));
        assert!(!current_row("data health", &rows[0], None, None));
        assert!(!current_row(
            "data health",
            health,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_row(
            "data health",
            health,
            None,
            Some(&HashMap::from([("data".into(), vec![])]))
        ));
        let mut forged = health.clone();
        forged.label = "data backup".into();
        assert!(!current_row("data health", &forged, None, None));
    }

    #[test]
    fn data_health_diagnostics_round_trip_reuses_the_current_scan_and_rejects_stale_mounts() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        assert!(report.apply(ReportAction::Refresh));
        report.scan.queued = false;
        report.scan.active = Some(DataRequestId(4));
        assert!(!report.apply(ReportAction::Select(Section::Diagnostics)));
        assert_eq!(report.section, Section::Diagnostics);
        assert_eq!(report.scan.active, Some(DataRequestId(4)));
        assert!(report.scan.settle(&mount, DataRequestId(4)));
        assert!(!report.apply(ReportAction::Refresh));
        assert!(!report.apply(ReportAction::Select(Section::Health)));
        assert_eq!(report.section, Section::Health);
        assert!(!report.scan.busy());
        report.scan.active = Some(DataRequestId(5));
        owner.retire();
        assert!(!report.scan.settle(&mount, DataRequestId(5)));
    }

    #[test]
    fn data_health_backups_serialize_open_reads_and_reject_mismatched_completions() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        report.open();
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::ScanHealth);
            Ok(DataRequestId(1))
        });
        assert!(!report.apply(ReportAction::Select(Section::Backups)));
        assert!(!report.apply(ReportAction::RefreshSnapshots));
        report.submit_next(|_| panic!("Health must finish first"));
        let listed = |id| DataServiceCompletion {
            request_id: DataRequestId(id),
            request: DataServiceRequest::ListSnapshots,
            result: Ok(DataServiceResult::Snapshots(Vec::new())),
        };
        assert!(!report.accept(&mount, listed(1)));
        assert_eq!(report.active(), Some(DataRequestId(1)));
        assert!(report.accept(
            &mount,
            DataServiceCompletion {
                request_id: DataRequestId(1),
                request: DataServiceRequest::ScanHealth,
                result: Ok(DataServiceResult::Health(Vec::new())),
            }
        ));
        report.submit_next(|request| {
            assert_eq!(request, DataServiceRequest::ListSnapshots);
            Ok(DataRequestId(2))
        });
        assert!(!report.apply(ReportAction::Select(Section::Backups)));
        assert!(!report.accept(&mount, listed(1)));
        assert!(report.accept(&mount, listed(2)));
        assert!(!report.accept(&mount, listed(2)));
        assert!(!report.busy());
        assert!(report.apply(ReportAction::Select(Section::Backups)));
        report.submit_next(|_| Ok(DataRequestId(3)));
        owner.retire();
        assert!(!report.accept(&mount, listed(3)));
        assert_eq!(report.snapshots.published, Some(DataRequestId(2)));
    }

    #[test]
    fn data_health_backups_engine_order_refresh_and_exact_selection_fallback() {
        use multi_launcher::persistence::{BackupEngine, PersistenceCatalog, SnapshotClock};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::settings::Settings;
        struct Clock(u128);
        impl SnapshotClock for Clock {
            fn created_unix_millis(&self) -> u128 {
                self.0
            }
            fn base_id(&self) -> String {
                format!("owned-backup-{}", self.0)
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let settings_path = temp.path().join("settings.json");
        std::fs::write(&settings_path, b"{}").unwrap();
        let root = AppDataRoot::from_settings_path(&settings_path).unwrap();
        let mut settings = Settings::default();
        settings.dashboard.config_path =
            Some(temp.path().join("dashboard.json").display().to_string());
        let catalog = PersistenceCatalog::new(&root, &settings);
        let engine = BackupEngine::new(&root, &catalog);
        let older = engine.create_snapshot_with_clock(&Clock(1)).unwrap();
        let newer = engine.create_snapshot_with_clock(&Clock(2)).unwrap();
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = Report::default();
        let list = |report: &mut Report, id, rows| {
            report.submit_next(|request| {
                assert_eq!(request, DataServiceRequest::ListSnapshots);
                Ok(DataRequestId(id))
            });
            assert!(report.accept(
                &mount,
                DataServiceCompletion {
                    request_id: DataRequestId(id),
                    request: DataServiceRequest::ListSnapshots,
                    result: Ok(DataServiceResult::Snapshots(rows)),
                }
            ));
        };
        assert!(report.apply(ReportAction::Select(Section::Backups)));
        list(&mut report, 1, engine.list_snapshots().unwrap());
        assert_eq!(
            report.snapshots.selected.as_ref(),
            Some(&newer.manifest.snapshot_id)
        );
        report.apply(ReportAction::SelectSnapshot(
            DataRequestId(1),
            older.manifest.snapshot_id.clone(),
        ));
        engine.create_snapshot_with_clock(&Clock(3)).unwrap();
        assert!(report.apply(ReportAction::RefreshSnapshots));
        let refreshed = engine.list_snapshots().unwrap();
        list(&mut report, 2, refreshed.clone());
        report.apply(ReportAction::SelectSnapshot(
            DataRequestId(1),
            newer.manifest.snapshot_id.clone(),
        ));
        report.apply(ReportAction::SelectSnapshot(
            DataRequestId(2),
            "unknown".into(),
        ));
        assert_eq!(
            report.snapshots.selected.as_ref(),
            Some(&older.manifest.snapshot_id)
        );
        assert!(report.apply(ReportAction::RefreshSnapshots));
        list(&mut report, 3, refreshed[..2].to_vec());
        assert_eq!(report.snapshots.selected.as_deref(), Some("owned-backup-3"));
        assert!(report.apply(ReportAction::RefreshSnapshots));
        list(&mut report, 4, Vec::new());
        assert_eq!(report.snapshots.selected, None);
        assert_eq!(std::fs::read(&settings_path).unwrap().as_slice(), b"{}");
    }

    #[test]
    fn data_health_scan_coalesces_and_settles_once_for_exact_live_mount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut scan = Scan::default();
        assert!(scan.queue());
        assert!(!scan.queue());
        scan.queued = false;
        scan.active = Some(DataRequestId(2));
        assert!(!scan.queue());
        assert!(!scan.settle(&mount, DataRequestId(1)));
        assert!(scan.settle(&mount, DataRequestId(2)));
        assert!(!scan.settle(&mount, DataRequestId(2)));
        scan.active = Some(DataRequestId(3));
        owner.retire();
        let _replacement = owner.attach();
        assert!(!scan.settle(&mount, DataRequestId(3)));
    }
}
