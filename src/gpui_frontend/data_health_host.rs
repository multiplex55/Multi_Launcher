//! Attached Data & Recovery. One service owns catalog construction, health,
//! snapshot listing and acknowledged next-launch staging.
use super::*;
mod recovery;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use multi_launcher::{
    commands::DataCommand,
    persistence::{
        DataRequestId, DataService, DataServiceCompletion, DataServiceFailure, DataServiceRequest,
        DataServiceResult, RecoveryCleanupError, SafeStartupDiagnostic, SnapshotRecord,
        StoreHealthReport,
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

/// Stock metadata, restricted to commands that this read-only host can deliver.
pub(super) struct HealthProvider;

fn is_health_action(action: &Action) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Data(DataCommand::Dialog | DataCommand::Health))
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
) -> bool {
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
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "data" && current_row(query, &result.action, enabled, capabilities)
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
        self.retire();
        self.lifetime.wake.close();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Health,
    Backups,
    Recovery,
    Diagnostics,
}

enum ReportAction {
    Select(Section),
    Refresh,
    RefreshSnapshots,
    SelectSnapshot(DataRequestId, String),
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
}

impl Report {
    fn open(&mut self) {
        self.scan.queue();
        self.snapshots.list.queue();
    }

    fn active(&self) -> Option<DataRequestId> {
        self.scan.active.or(self.snapshots.list.active)
    }

    fn busy(&self) -> bool {
        self.scan.busy() || self.snapshots.list.busy()
    }

    // Health and Diagnostics share a report. Backups and Recovery request a
    // current listing, coalescing with any existing deferred or active list.
    fn apply(&mut self, action: ReportAction) -> bool {
        match action {
            ReportAction::Select(section) => {
                self.section = section;
                if matches!(section, Section::Backups | Section::Recovery)
                    && self.snapshots.list.queue()
                {
                    self.snapshots.error = None;
                    return true;
                }
            }
            ReportAction::Refresh if self.section == Section::Health && !self.busy() => {
                self.error = None;
                return self.scan.queue();
            }
            ReportAction::RefreshSnapshots if self.section == Section::Backups && !self.busy() => {
                self.snapshots.error = None;
                return self.snapshots.list.queue();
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
        let (request, slot, error) = if self.scan.queued {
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
            Err(message) => *error = Some(message),
        }
    }

    fn accept(&mut self, mount: &MountReceipt, completion: DataServiceCompletion) -> bool {
        let id = completion.request_id;
        match completion.request {
            DataServiceRequest::ScanHealth if self.scan.settle(mount, id) => {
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
        view.report.section = Section::Health;
        if opening {
            view.report.open();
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
        if view.report.apply(action) {
            self.ensure_data_health_driver(cx);
        }
        cx.notify();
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
    for (id, section, label) in [
        ("data-section-health", Section::Health, "Storage Health"),
        ("data-section-backups", Section::Backups, "Backups"),
        ("data-section-recovery", Section::Recovery, "Recovery"),
        (
            "data-section-diagnostics",
            Section::Diagnostics,
            "Diagnostics",
        ),
    ] {
        let target = state.mount.clone();
        tabs = tabs.child(
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .selected(state.report.section == section)
                .disabled(root.data_health.staging())
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.apply_data_report_action(
                        &target,
                        ReportAction::Select(section),
                        window,
                        cx,
                    );
                })),
        );
    }
    let content = match state.report.section {
        Section::Health => data_health_view::render_storage_health(
            &state.report.rows,
            state.report.busy(),
            state.report.error.as_deref(),
            cx,
            cx.listener(move |root, _, window, cx| {
                root.apply_data_report_action(&refresh_receipt, ReportAction::Refresh, window, cx);
            }),
        ),
        Section::Backups => {
            let current = state.report.snapshots.published;
            let target = state.mount.clone();
            let owner = cx.weak_entity();
            data_backups_view::render_backups(
                &state.report.snapshots.rows,
                state.report.snapshots.selected.as_deref(),
                state.report.busy(),
                state.report.snapshots.error.as_deref(),
                cx,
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
            )
        }
        Section::Recovery => recovery::render(state, cx),
        Section::Diagnostics => data_health_view::render_diagnostics(
            &root.app_data_root,
            &root.data_health.startup_diagnostics,
            &state.report.rows,
            state.report.scan.busy(),
            state.report.error.is_some(),
            cx,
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
        ));
    Some(
        floating_workspace::floating_frame(
            "data-health-frame".into(),
            title_text,
            fitted,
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
    fn data_health_exact_stock_rows_exclude_backup_folder_and_stale_authority() {
        let rows = DataPlugin.search("data");
        assert_eq!(rows.len(), 4);
        let allowed = rows
            .iter()
            .filter(|row| current_row("data", row, None, None))
            .map(|row| row.action.as_str())
            .collect::<Vec<_>>();
        assert_eq!(allowed, ["data:dialog", "data:health"]);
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
