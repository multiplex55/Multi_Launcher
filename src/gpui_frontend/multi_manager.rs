//! Retained, inactive MultiManager workspace authoring.
use super::*;
use gpui_kit::component::ActiveTheme as _;
use super::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
mod capture_queue;
mod desktops;
mod hotkey_edit;
mod member_edit;
mod member_geometry;
mod titles;
mod workspace_draft;
pub(super) use workspace_draft::WorkspaceDraftOwner;

#[derive(Clone, Debug)]
pub(super) struct WorkspaceBindingBasis {
    pub(super) owner: EntityId,
    pub(super) revision: u64,
    pub(super) snapshot: Arc<CheckedWorkspaceSnapshot>,
    pub(super) rows: Arc<Vec<MmWorkspace>>,
}

impl PartialEq for WorkspaceBindingBasis {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner && self.revision == other.revision && self.rows == other.rows
            && self.snapshot.path() == other.snapshot.path() && self.snapshot.source() == other.snapshot.source()
    }
}
impl Eq for WorkspaceBindingBasis {}
use multi_launcher::multi_manager::checked;
use multi_launcher::multi_manager::{
    model::{MmBindingStatus, MmWorkspace, PendingCaptureAction, new_workspace_id},
    state,
    store::{self, CheckedWorkspaceSnapshot},
};

#[derive(Clone)]
struct PlacementOverlay {
    index: usize,
    revision: u64,
    expected: MmWorkspace,
    source: OverlaySource,
}

enum PlacementRequest {
    Single { overlay: PlacementOverlay, destination: checked::Destination },
    Member {
        placement: checked::MemberPlacement,
        startup_owner: Option<Arc<super::multi_manager_auto::Owner>>,
        restored_row: Option<usize>,
    },
    AllHome { rows: Vec<checked::BindingRowReceipt>, startup_owners: Vec<Arc<super::multi_manager_auto::Owner>>, binding_source: Option<checked::CheckedBindingSource> },
}

#[derive(Clone)]
enum OverlaySource {
    Reconnect(checked::ReconnectedWorkspace),
    Catalog(Arc<checked::ReconnectCatalogPlan>),
    Startup(Arc<checked::ReconnectCatalogPlan>, Arc<super::multi_manager_auto::Owner>),
    Restore(Arc<checked::RestorePlan>),
}

#[derive(Clone, Copy)]
enum WorkspaceLoad {
    Open,
    Reload,
}

impl WorkspaceLoad {
    fn success_notice(self, current: bool, loaded: bool, bindings_loaded: bool, restore_ok: bool) -> Option<&'static str> {
        (matches!(self, Self::Reload) && current && loaded && bindings_loaded && restore_ok)
            .then_some("Reloaded MultiManager workspaces")
    }
}

// A matching attempt always releases its busy state, but only its current
// Search origin may consume the delayed sources and restore plan.
fn finish_workspace_load<T>(
    pending: &mut bool, loading: &mut bool, origin_current: bool, result: T,
) -> Option<T> {
    *pending = false;
    *loading = false;
    origin_current.then_some(result)
}

enum ReloadOrigin {
    Search,
    Toolbar,
}
impl PlacementOverlay {
    fn member_binding_status(&self, member: usize) -> Option<MmBindingStatus> {
        match &self.source {
            OverlaySource::Reconnect(plan) => plan.workspace.windows.get(member).map(|window| window.binding_status),
            OverlaySource::Catalog(plan) | OverlaySource::Startup(plan, _) => plan.rows().iter()
                .find(|row| row.index == self.index)?
                .workspace.windows.get(member).map(|window| window.binding_status),
            OverlaySource::Restore(plan) => plan.rows().iter()
                .find(|row| row.index() == self.index)?
                .member_binding_status(member),
        }
    }

    fn member_native(&self, member: usize) -> Option<multi_launcher::window_catalog::WindowNativeIdentity> {
        match &self.source {
                OverlaySource::Reconnect(plan) => plan.identities.get(&member).map(|id| id.native),
                OverlaySource::Catalog(plan) | OverlaySource::Startup(plan, _) => plan
                    .rows()
                    .iter()
                    .find(|row| row.index == self.index)
                    .and_then(|row| row.identities.get(&member))
                    .map(|id| id.native),
                OverlaySource::Restore(plan) => plan
                    .rows()
                    .iter()
                    .find(|row| row.index() == self.index)
                    .and_then(|row| row.member_native_identity(member)),
        }
    }

    fn bound_count(&self) -> usize {
        match &self.source {
            OverlaySource::Reconnect(value) => value.identities.len(),
            OverlaySource::Catalog(plan) | OverlaySource::Startup(plan, _) => plan.rows().iter().find(|row| row.index == self.index).map_or(0, |row| row.identities.len()),
            OverlaySource::Restore(plan) => plan
                .rows()
                .iter()
                .find(|row| row.index() == self.index)
                .map_or(0, |row| row.bound_count()),
        }
    }
}

fn overlay_current(
    overlay: &PlacementOverlay,
    index: usize,
    expected: &MmWorkspace,
    revision: u64,
) -> bool {
    overlay.index == index && overlay.revision == revision && &overlay.expected == expected
        && match &overlay.source { OverlaySource::Startup(_, owner) => owner.is_current(), _ => true }
}

fn reopen_snapshot(
    previous: Option<CheckedWorkspaceSnapshot>,
    loaded: CheckedWorkspaceSnapshot,
) -> CheckedWorkspaceSnapshot {
    // Legacy stores synthesize IDs during decode. Reuse their session identity
    // only after a fresh read establishes the exact same committed preimage.
    previous.filter(|old| old.path() == loaded.path() && old.source() == loaded.source()).unwrap_or(loaded)
}

fn resume_binding(
    mut overlay: PlacementOverlay,
    snapshot: &CheckedWorkspaceSnapshot,
    bindings: Option<&checked::CheckedBindingSource>,
    revision: u64,
) -> Option<PlacementOverlay> {
    if snapshot.workspaces().get(overlay.index) != Some(&overlay.expected) { return None; }
    match &overlay.source {
        OverlaySource::Catalog(plan) if plan.matches_snapshot(snapshot) => {}
        OverlaySource::Restore(plan) if plan.matches_snapshot(snapshot) && plan.matches_binding_source(bindings?) => {}
        _ => return None,
    }
    overlay.revision = revision;
    Some(overlay)
}

fn select_overlay<'a>(
    overlays: &'a [PlacementOverlay],
    index: usize,
    expected: &MmWorkspace,
    revision: u64,
) -> Option<&'a PlacementOverlay> {
    overlays.iter().rev().find(|overlay| {
        overlay_current(overlay, index, expected, revision) && overlay.bound_count() != 0
    })
}

fn binding_receipts(
    snapshot: &CheckedWorkspaceSnapshot,
    binding_source: Option<&checked::CheckedBindingSource>,
    rows: &[MmWorkspace],
    overlays: &[PlacementOverlay],
    revision: u64,
) -> Option<(Vec<checked::BindingRowReceipt>, Vec<Arc<super::multi_manager_auto::Owner>>)> {
    let mut receipts = Vec::new();
    let mut startup_owners = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let Some(overlay) = select_overlay(overlays, index, row, revision) else { continue; };
        let receipt = match &overlay.source {
            OverlaySource::Reconnect(reconnected) => checked::BindingRowReceipt::from_reconnected(snapshot, index, reconnected),
            OverlaySource::Catalog(plan) if plan.matches_raw_source(snapshot) => checked::BindingRowReceipt::from_catalog(plan, index),
            OverlaySource::Startup(plan, owner) if owner.is_current() && plan.matches_raw_source(snapshot) => {
                startup_owners.push(owner.clone());
                checked::BindingRowReceipt::from_catalog(plan, index)
            }
            OverlaySource::Restore(plan) => checked::BindingRowReceipt::from_restore(plan, binding_source?, index),
            _ => None,
        }?;
        receipts.push(receipt);
    }
    (!receipts.is_empty()).then_some((receipts, startup_owners))
}

fn replace_restore_entries<T>(
    entries: &mut Vec<T>,
    replacements: impl IntoIterator<Item = T>,
    is_restore: impl Fn(&T) -> bool,
) {
    entries.retain(|entry| !is_restore(entry));
    entries.extend(replacements);
}

fn restore_busy(pending: bool, loading: bool, has_restore: bool) -> bool {
    pending && (!loading || has_restore)
}

fn overlay_has_live_identity(
    overlays: &[PlacementOverlay],
    rows: &[MmWorkspace],
    revision: u64,
    identity: multi_launcher::window_catalog::WindowNativeIdentity,
    is_live: impl Fn(multi_launcher::window_catalog::WindowNativeIdentity) -> bool,
) -> bool {
    overlays.iter().any(|overlay| {
        rows.get(overlay.index)
            .is_some_and(|row| overlay_current(overlay, overlay.index, row, revision))
            && match &overlay.source {
                OverlaySource::Reconnect(value) => value
                    .identities
                    .values()
                    .any(|item| item.native == identity && is_live(item.native)),
                OverlaySource::Catalog(plan) | OverlaySource::Startup(plan, _) => plan.rows().iter().find(|row| row.index == overlay.index).is_some_and(|row| row.identities.values().any(|item| item.native == identity && is_live(identity))),
                OverlaySource::Restore(plan) => plan
                    .rows()
                    .iter()
                    .find(|row| row.index() == overlay.index)
                    .is_some_and(|row| row.has_identity(identity) && is_live(identity)),
            }
    })
}

fn focus_out_revokes(started: bool, launcher_foreground: bool) -> bool {
    !started || launcher_foreground
}

const TITLE_HEIGHT: f32 = 42.0;

pub(super) const WAIT: &str = "Save or discard the MultiManager workspace or paths draft before closing.";
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 352.0,
    height: 420.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 352.0,
    height: 300.0,
};

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("MultiManager"))
        && multi_launcher::settings::provider_search_capability_enabled(
            capabilities,
            "MultiManager",
        )
        && action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::MultiManager(
                multi_launcher::commands::MultiManagerCommand::Open
                    | multi_launcher::commands::MultiManagerCommand::RestoreBindings
                    | multi_launcher::commands::MultiManagerCommand::Settings
                    | multi_launcher::commands::MultiManagerCommand::Reconnect
                    | multi_launcher::commands::MultiManagerCommand::RecaptureAll
                    | multi_launcher::commands::MultiManagerCommand::Save
                    | multi_launcher::commands::MultiManagerCommand::Reload
                    | multi_launcher::commands::MultiManagerCommand::SaveBindings
                    | multi_launcher::commands::MultiManagerCommand::SendAllHome
            ))
        )
        && super::search_providers::search_routed(
            [&multi_launcher::plugins::multi_manager::MultiManagerPlugin as &dyn multi_launcher::plugin::Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "MultiManager" && row == *action)
}

fn row_current(
    rows: &[MmWorkspace],
    index: usize,
    expected: &MmWorkspace,
    issued: u64,
    current: u64,
) -> bool {
    issued == current && rows.get(index) == Some(expected)
}

// Overrides are exceptions to Expand All, so only their indices move.
fn swap_disclosures(overrides: &mut HashSet<usize>, from: usize, to: usize) {
    let moved = overrides.remove(&from);
    if overrides.remove(&to) {
        overrides.insert(from);
    }
    if moved {
        overrides.insert(to);
    }
}

fn remove_disclosure(overrides: &mut HashSet<usize>, deleted: usize) {
    *overrides = overrides.iter().copied()
        .filter(|&index| index != deleted)
        .map(|index| if index > deleted { index - 1 } else { index })
        .collect();
}

fn attempt_current(
    issued: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    attempt: u64,
    current_attempt: u64,
) -> bool {
    issued.is_current() && issued.matches(current) && attempt == current_attempt
}

fn discard_draft(rows: &mut Vec<MmWorkspace>, snapshot: Option<&CheckedWorkspaceSnapshot>) {
    *rows = snapshot.map_or_else(Vec::new, |snapshot| snapshot.workspaces().to_vec());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkspaceOperationKind {
    RestoreBindings,
    CatalogReconnect,
    RecaptureAll,
    Save,
    Reload,
    SaveBindings,
    SendAllHome,
}

impl WorkspaceOperationKind {
    fn uses_launcher_focus(self, dirty: bool) -> bool {
        match self {
            Self::RecaptureAll => false,
            Self::Reload => !dirty,
            Self::Save | Self::RestoreBindings | Self::CatalogReconnect | Self::SaveBindings | Self::SendAllHome => true,
        }
    }

    fn requires_clean_workspace(self) -> bool {
        matches!(self, Self::RestoreBindings | Self::CatalogReconnect)
    }
}

pub(super) fn workspace_operation(action: &Action) -> Option<WorkspaceOperationKind> {
    if action.args.is_some() { return None; }
    match parse_action(action).ok()? {
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::RestoreBindings) => Some(WorkspaceOperationKind::RestoreBindings),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::Reconnect) => Some(WorkspaceOperationKind::CatalogReconnect),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::RecaptureAll) => Some(WorkspaceOperationKind::RecaptureAll),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::Save) => Some(WorkspaceOperationKind::Save),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::Reload) => Some(WorkspaceOperationKind::Reload),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::SaveBindings) => Some(WorkspaceOperationKind::SaveBindings),
        Command::MultiManager(multi_launcher::commands::MultiManagerCommand::SendAllHome) => Some(WorkspaceOperationKind::SendAllHome),
        _ => None,
    }
}

enum RestoreOrigin {
    Search {
        // Search reconnect and restore operate on the retained workspace
        // without requiring an editor to be mounted or taking its focus.
        launcher_focus: Option<FocusHandle>,
        query: String,
        action: Action,
        generation: u64,
        index: usize,
    },
    Toolbar,
}

struct RestoreIntent {
    kind: WorkspaceOperationKind,
    origin: RestoreOrigin,
    visibility_revision: u64,
    native: NativeWindow,
    mount: utility_mount::MountReceipt,
    lease: Arc<AtomicBool>,
    permit: Option<EffectPermit>,
    validated: bool,
}

impl RestoreOrigin {
    fn launcher_focus(&self) -> Option<&FocusHandle> {
        match self {
            Self::Search { launcher_focus, .. } => launcher_focus.as_ref(),
            Self::Toolbar => None,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Review {
    Delete {
        index: usize,
        expected: MmWorkspace,
        revision: u64,
    },
    DeleteMember {
        index: usize,
        member: usize,
        expected: Arc<MmWorkspace>,
        revision: u64,
    },
    Reload,
    Close,
}

enum WorkspaceSave<'a> {
    Manual(&'a mut Window),
    Search(&'a mut Window, FocusHandle),
    Automatic,
    Quit,
    Restart {
        context: RestartContext,
        expected_drafts: RestartDrafts,
        settings: Option<settings_host::SettingsRestartRequest>,
    },
}

enum MultiManagerSaveContinuation {
    Automatic,
    Quit,
    Restart {
        context: RestartContext,
        expected_drafts: RestartDrafts,
        settings: Option<settings_host::SettingsRestartRequest>,
    },
}

pub(super) struct MultiManagerView {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    title_close_focus: FocusHandle,
    collapse_focus: FocusHandle,
    collapsed: bool,
    resize_focus: FocusHandle,
    snapshot_focus: FocusHandle,
    all_home_focus: FocusHandle,
    review_cancel: FocusHandle,
    floating_body_scroll: ScrollHandle,
    workspace_draft: workspace_draft::WorkspaceDraftHandle,
    bindings_path: PathBuf,
    settings_path: PathBuf,
    settings_paths: multi_launcher::settings::MultiManagerPaths,
    pub(super) auto_save: bool,
    workspace_ready: bool,
    binding_source: Option<checked::CheckedBindingSource>,
    reconnected_bindings: std::collections::BTreeMap<usize, checked::BindingRowReceipt>,
    binding_error: Option<String>,
    attempt: u64,
    pending: bool,
    loading: bool,
    restore_intent: Option<RestoreIntent>,
    restore_lease: Option<Arc<AtomicBool>>,
    rename: Option<(usize, MmWorkspace, u64)>,
    geometry_binding: Option<member_geometry::GeometryBinding>,
    display_bindings: Option<member_geometry::DisplayBindings>,
    hotkey_edit: Option<hotkey_edit::Draft>,
    hotkey_edit_epoch: u64,
    member_edit: Option<member_edit::MemberDraft>,
    member_edit_epoch: u64,
    member_autosave_pending: bool,
    name: Entity<InputState>,
    _name_sub: Subscription,
    review: Option<Review>,
    review_epoch: u64,
    rename_epoch: u64,
    expansion_overrides: HashSet<usize>,
    all_expanded: bool,
    desktops: desktops::Catalog,
    titles: titles::LiveTitles,
    message: Option<String>,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
    operation_lease: Option<Arc<AtomicBool>>,
    capture_slot: Option<multi_launcher::multi_manager::capture::CaptureCancel>,
    recapture_queue: Option<capture_queue::RecaptureQueue>,
    capture_identities: Vec<multi_launcher::window_catalog::WindowNativeIdentity>,
    overlays: Vec<PlacementOverlay>,
    overlay_revision: u64,
    auto: Arc<super::multi_manager_auto::Owner>,
}

#[derive(Clone, Copy)]
enum CaptureTarget {
    One,
    Multiple,
    Member(usize),
}

impl CaptureTarget {
    fn member(self) -> Option<usize> {
        match self {
            Self::Member(index) => Some(index),
            Self::One | Self::Multiple => None,
        }
    }
}

impl MultiManagerView {
    fn retire_auto_reconnect(&mut self) {
        self.geometry_binding = None;
        self.display_bindings = None;
        self.auto.retire();
        self.overlays.retain(|overlay| !matches!(&overlay.source, OverlaySource::Startup(_, _)));
        self.overlay_revision = self.overlay_revision.wrapping_add(1);
    }
    pub(super) fn revoke_operation(&mut self) {
        self.revoke_restore();
        if let Some(lease) = &self.operation_lease {
            lease.store(false, Ordering::Release);
        }
        if let Some(cancel) = &self.capture_slot {
            cancel.cancel();
        }
    }

    pub(super) fn cancel_capture(&mut self) {
        if self.capture_slot.is_some() {
            self.revoke_operation();
        }
    }

    fn capture_available(&self, cx: &App) -> bool {
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.plugin_membership_pending != Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
                && !root.plugin_membership_uncertain
                && root.enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains("MultiManager"))
                && multi_launcher::settings::provider_search_capability_enabled(
                    root.enabled_capabilities.as_ref(),
                    "MultiManager",
                )
        })
    }

    fn capture_window(
        &mut self,
        index: usize,
        expected: &MmWorkspace,
        revision: u64,
        target: CaptureTarget,
        continuing_session: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let member = target.member();
        let multiple = matches!(target, CaptureTarget::Multiple);
        if self.pending
            || !self.capture_available(cx)
            || if continuing_session {
                !self.open || !self.mount.is_current()
                    || self.host.window_id() != window.window_handle().window_id()
                    || window.has_active_dialog(cx)
            } else {
                !self.current(window, cx)
            }
            || !row_current(&self.workspace_draft.rows(), index, expected, revision, self.workspace_draft.revision())
            || expected.id.is_empty()
            || expected.disabled
            || member.is_some_and(|member| expected.windows.get(member).is_none())
            || !expected.valid
            || self.workspace_draft.rows().iter().filter(|row| row.id == expected.id).count() != 1
        {
            return;
        }
        let Some(snapshot) = self.workspace_draft.snapshot() else {
            return;
        };
        let Some(native) = self.native else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let ignore_launcher = root.read(cx).search_catalog.multi_manager_settings
            .ignore_launcher_window_on_capture;
        let Some(permit) = self.admission.admit() else {
            return;
        };
        if !continuing_session {
            self.focus.focus(window, cx);
        }
        let queue_label = self.recapture_queue.as_ref().and_then(|queue| {
            let entry = expected.windows.get(member?)?;
            Some(queue.progress_label(&expected.name, entry.display_label()))
        });
        let queued = queue_label.is_some();
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let lease = Arc::new(AtomicBool::new(true));
        self.operation_lease = Some(lease.clone());
        let cheap_mount = self.mount.clone();
        let cheap_visibility = self.visibility.clone();
        let cheap_revision = cheap_visibility.request_revision.load(Ordering::Acquire);
        let cheap_admission = self.admission.clone();
        let cheap_lease = lease.clone();
        let cancel = multi_launcher::multi_manager::capture::CaptureCancel::with_authority(
            Arc::new(move || {
                cheap_mount.is_current()
                    && !cheap_admission.is_fenced()
                    && cheap_lease.load(Ordering::Acquire)
                    && json_utility::native_host_current(
                        &cheap_visibility,
                        cheap_revision,
                        Some(native),
                        false,
                    )
            }),
        );
        self.capture_slot = Some(cancel.clone());
        let local = lease.clone();
        let local_cancel = cancel.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            if current_foreground_identity() == Some(native.identity) {
                local.store(false, Ordering::Release);
                local_cancel.cancel();
            }
        }));
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let host_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let expected = expected.clone();
        let issued_lease = lease.clone();
        self.message = Some(match &queue_label {
            Some(label) => format!("{label}. Preparing capture…").into(),
            None => "Preparing capture…".into(),
        });
        let readiness = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let signal = Arc::new(HashWakeSignal::default());
        let ready_receipt = receipt.clone();
        let ready_lease = issued_lease.clone();
        let ready_state = readiness.clone();
        let ready_signal = signal.clone();
        cx.spawn(async move |weak, cx| {
            while ready_signal.wait().await {
                let state = ready_state.load(Ordering::Acquire);
                if state == 2 { break; }
                if weak.update(cx, |view, cx| {
                    if attempt_current(&ready_receipt, &view.mount, attempt, view.attempt)
                        && view.capture_slot.is_some() && ready_lease.load(Ordering::Acquire) {
                        view.message = Some(match (&queue_label, state) {
                            (Some(label), 1) => format!(
                                "{label}. Focus the replacement and press Enter. Press S to skip or Escape to stop."
                            ).into(),
                            (Some(label), _) => format!("{label}. Preparing capture…").into(),
                            (None, 1) if multiple => {
                                "Focus each window and press Enter. Press Escape to finish.".into()
                            }
                            (None, 1) => {
                                "Focus a window and press Enter to capture it. Press Escape or Cancel to stop.".into()
                            }
                            (None, _) => "Preparing capture…".into(),
                        });
                        cx.notify();
                    }
                }).is_err() { break; }
            }
        }).detach();
        let task = cx.background_executor().spawn(async move {
            let result = (|| {
                let current = || {
                    worker_receipt.is_current()
                        && !admission.is_fenced()
                        && lease.load(Ordering::Acquire)
                        && store::checked_workspace_source_is_current(&snapshot)
                        && worker_receipt.is_current()
                        && !admission.is_fenced()
                        && lease.load(Ordering::Acquire)
                        && json_utility::native_host_current(
                            &visibility,
                            host_revision,
                            Some(native),
                            false,
                        )
                };
                for _ in 0..3 {
                    if !current() {
                        return Err("Capture was superseded.".to_string());
                    }
                    let session =
                        multi_launcher::multi_manager::capture::start_capture_session_with_wake(
                            Arc::new(|| {}),
                            cancel.clone(),
                            if queued {
                                multi_launcher::multi_manager::capture::CaptureMode::HookRequiredWithSkip
                            } else {
                                multi_launcher::multi_manager::capture::CaptureMode::HookRequired
                            },
                        )
                        .map_err(|error| match error {
                            multi_launcher::multi_manager::capture::CaptureStartError::Busy => "Another capture session is already active.",
                            multi_launcher::multi_manager::capture::CaptureStartError::Cancelled => "Capture cancelled.",
                            multi_launcher::multi_manager::capture::CaptureStartError::NativeUnavailable => "Capture keyboard hook is unavailable.",
                        }.to_string())?;
                    if !lease.load(Ordering::Acquire) {
                        session.cancel();
                    }
                    readiness.store(1, Ordering::Release);
                    signal.notify();
                    let event = session.wait();
                    readiness.store(0, Ordering::Release);
                    signal.notify();
                    if !current() {
                        return Err("Capture was superseded.".to_string());
                    }
                    let Some(event) = event else {
                        return Err("Capture cancelled.".to_string());
                    };
                    match event.action {
                        multi_launcher::multi_manager::win::CaptureKeyAction::Confirm => {}
                        multi_launcher::multi_manager::win::CaptureKeyAction::Skip if queued => return Ok(None),
                        multi_launcher::multi_manager::win::CaptureKeyAction::Cancel if multiple => return Ok(None),
                        _ => return Err("Capture cancelled.".to_string()),
                    }
                    if let (Some(window), Some(identity)) = (event.captured, event.identity) {
                        if (!ignore_launcher || multi_launcher::multi_manager::capture::launcher_capture_match_reason(
                            Some(native.identity.hwnd), &window,
                        ).is_none())
                            && multi_launcher::window_catalog::native_window_identity(window.hwnd)
                                .as_ref()
                                == Some(&identity)
                            && current()
                        {
                            return Ok(Some((window, identity)));
                        }
                    }
                }
                Err("No eligible window was captured. Try again.".to_string())
            })();
            readiness.store(2, Ordering::Release);
            signal.notify();
            (permit, result)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let advance = weak.update(cx, |view, cx| {
                if !attempt_current(&receipt, &view.mount, attempt, view.attempt) { return false; }
                view.pending = false;
                view.operation_lease = None;
                view.capture_slot = None;
                view.focus_guard = None;
                if !issued_lease.load(Ordering::Acquire) || view.admission.is_fenced()
                    || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                    || !json_utility::native_host_current(&view.visibility, host_revision, Some(native), false) {
                    view.message = Some("Capture cancelled or superseded.".into());
                    view.recapture_queue = None;
                    view.settle_wait(cx); cx.notify(); return false;
                }
                let mut advance = queued || multiple;
                match result {
                    Ok(Some((captured, identity))) if multi_launcher::window_catalog::native_window_identity(captured.hwnd).as_ref() == Some(&identity) => {
                        let mut shadow = view.workspace_draft.rows().to_vec();
                        for row in &mut shadow { for window in &mut row.windows { window.hwnd = 0; window.binding_verified = false; } }
                        let duplicate = view.workspace_draft.rows().iter().enumerate().any(|(row_index, row)| {
                            row.windows.iter().enumerate().any(|(member_index, _)| {
                                (row_index != index || member != Some(member_index))
                                    && view.member_native(row_index, row, member_index) == Some(identity)
                            })
                        }) || (member.is_none()
                            && overlay_has_live_identity(&view.overlays, &view.workspace_draft.rows(), view.workspace_draft.revision(), identity, |native| {
                                multi_launcher::window_catalog::native_window_identity(native.hwnd) == Some(native)
                            }));
                        let workspace_id = expected.id.clone();
                        let action = match target {
                            CaptureTarget::Member(window_index) => PendingCaptureAction::RecaptureWindow { workspace_id, window_index },
                            CaptureTarget::One => PendingCaptureAction::CaptureOneWindow { workspace_id },
                            CaptureTarget::Multiple => PendingCaptureAction::CaptureMultipleWindows { workspace_id },
                        };
                        if !duplicate
                            && multi_launcher::multi_manager::apply_capture::apply_capture_to_workspaces(
                                &mut shadow, &action, captured,
                            ) == multi_launcher::multi_manager::apply_capture::ApplyCaptureResult::Applied
                        {
                            let windows = &mut shadow[index].windows;
                            if let Some(member) = member {
                                view.workspace_draft.rows_mut()[index].windows[member] = std::mem::take(&mut windows[member]);
                            } else if let Some(window) = windows.pop() {
                                view.workspace_draft.rows_mut()[index].windows.push(window);
                            }
                            view.capture_identities.retain(|old| old.hwnd != identity.hwnd);
                            view.capture_identities.push(identity);
                            view.overlays.clear();
                            view.workspace_edited(cx);
                            view.message = Some(if member.is_some() {
                                "Window recaptured. Save to keep the workspace change."
                            } else {
                                "Window captured. Save to keep the workspace change."
                            }.into());
                        } else {
                            view.message = Some("That window is already captured.".into());
                        }
                    }
                    Ok(None) if multiple => {
                        advance = false;
                        view.message = Some("Multi-capture finished.".into());
                    }
                    Ok(None) => view.message = Some("Skipped window.".into()),
                    Ok(Some(_)) => {
                        advance = false;
                        view.message = Some("The captured window changed before it could be added.".into());
                    }
                    Err(error) => {
                        advance = false;
                        view.message = Some(error);
                    }
                }
                if !advance {
                    view.recapture_queue = None;
                    view.settle_wait(cx);
                }
                cx.notify();
                advance
            }).unwrap_or(false);
            drop(permit);
            if advance {
                let delivered = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if receipt.is_current() && receipt.matches(&view.mount)
                            && !view.admission.is_fenced()
                            && json_utility::native_host_current(&view.visibility, host_revision, Some(native), false)
                        {
                            if multiple {
                                if let Some(row) = view.workspace_draft.rows().get(index).cloned() {
                                    view.capture_window(index, &row, view.workspace_draft.revision(), target, true, window, cx);
                                }
                                if !view.pending {
                                    view.message = Some("Multi-capture stopped.".into());
                                    view.settle_wait(cx);
                                    cx.notify();
                                }
                            } else {
                                view.advance_recapture_queue(window, cx);
                            }
                        } else {
                            view.recapture_queue = None;
                            view.settle_wait(cx);
                            cx.notify();
                        }
                    });
                });
                if delivered.is_err() {
                    let _ = weak.update(cx, |view, cx| {
                        view.recapture_queue = None;
                        view.settle_wait(cx);
                        cx.notify();
                    });
                }
            }
        }).detach();
        cx.notify();
    }

    fn move_windows(
        &mut self,
        index: usize,
        expected: &MmWorkspace,
        revision: u64,
        destination: checked::Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending
            || self.dirty()
            || !self.current(window, cx)
            || !row_current(&self.workspace_draft.rows(), index, expected, revision, self.workspace_draft.revision())
        {
            return;
        }
        let Some(overlay) = select_overlay(&self.overlays, index, expected, revision).cloned() else { return; };
        self.place_windows(PlacementRequest::Single { overlay, destination }, window, cx);
    }

    fn move_all_home(&mut self, launcher_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if launcher_focus.is_none() && !self.current(window, cx) { return; }
        let restore_basis = self.workspace_draft.rows().iter().enumerate().find_map(|(index, row)| {
            let overlay = select_overlay(&self.overlays, index, row, self.workspace_draft.revision())?;
            match &overlay.source { OverlaySource::Restore(plan) => Some(plan.binding_source()), _ => None }
        });
        let Some((rows, startup_owners)) = self.placement_receipts(restore_basis.as_ref()) else {
            self.message = Some("No current checked windows are available; reconnect or restore first.".into());
            if launcher_focus.is_some() { self.search_feedback(true, cx); }
            cx.notify();
            return;
        };
        self.place_windows_from(PlacementRequest::AllHome { rows, startup_owners, binding_source: restore_basis }, launcher_focus, window, cx);
    }

    fn place_windows(&mut self, request: PlacementRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.place_windows_from(request, None, window, cx);
    }

    fn place_windows_from(&mut self, request: PlacementRequest, launcher_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.workspace_draft.snapshot() else {
            return;
        };
        let Some(native) = self.native else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        if launcher_focus.is_none() { self.focus.focus(window, cx); }
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let lease = Arc::new(AtomicBool::new(true));
        self.operation_lease = Some(lease.clone());
        let started = Arc::new(AtomicBool::new(false));
        let from_search = launcher_focus.is_some();
        if from_search { self.restore_lease = Some(lease.clone()); }
        let blur = lease.clone();
        let blur_started = started.clone();
        self.focus_guard = Some(cx.on_focus_out(launcher_focus.as_ref().unwrap_or(&self.focus), window, move |_, _, _, _| {
            if focus_out_revokes(
                blur_started.load(Ordering::Acquire),
                current_foreground_identity() == Some(native.identity),
            ) {
                blur.store(false, Ordering::Release);
            }
        }));
        let active = lease.clone();
        let active_started = started.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() && !active_started.load(Ordering::Acquire) {
                active.store(false, Ordering::Release);
            }
        }));
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let visibility = self.visibility.clone();
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let issuer = multi_launcher::window_catalog::WindowNativeIdentity {
            hwnd: native.identity.hwnd,
            pid: native.identity.process_id,
            tid: native.identity.thread_id,
        };
        let placement_snapshot = snapshot.clone();
        let bulk = matches!(&request, PlacementRequest::AllHome { .. });
        let startup_owners = match &request {
            PlacementRequest::Single { overlay, .. } => match &overlay.source { OverlaySource::Startup(_, owner) => vec![owner.clone()], _ => Vec::new() },
            PlacementRequest::Member { startup_owner, .. } => startup_owner.iter().cloned().collect(),
            PlacementRequest::AllHome { startup_owners, .. } => startup_owners.clone(),
        };
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
            worker_receipt.is_current()
                && startup_owners.iter().all(|owner| owner.is_current())
                && !admission.is_fenced()
                && lease.load(Ordering::Acquire)
                && (bulk || store::checked_workspace_source_is_current(&snapshot))
                && worker_receipt.is_current()
                && startup_owners.iter().all(|owner| owner.is_current())
                && !admission.is_fenced()
                && lease.load(Ordering::Acquire)
                && json_utility::native_host_current(
                    &visibility,
                    host_revision,
                    Some(native),
                    false,
                )
        });
        let restore_placement = match &request { PlacementRequest::Single { overlay, .. } if matches!(&overlay.source, OverlaySource::Restore(_)) => Some(overlay.index), PlacementRequest::Member { restored_row, .. } => *restored_row, _ => None };
        let task = cx.background_executor().spawn(async move {
            let mut backend = checked::NativePlacement {
                effect_started: started,
            };
            let report = match request {
                PlacementRequest::Member { placement, .. } => {
                    checked::place_member_checked(placement, issuer, current, &mut backend)
                }
                PlacementRequest::AllHome { rows, binding_source, .. } => checked::place_all_home_checked(&placement_snapshot, binding_source.as_ref(), &rows, issuer, current, &mut backend),
                PlacementRequest::Single { overlay, destination } => match overlay.source {
                OverlaySource::Reconnect(ref reconnect) => {
                    checked::place_checked(reconnect, issuer, destination, current, &mut backend)
                }
                OverlaySource::Catalog(plan) | OverlaySource::Startup(plan, _) => checked::place_catalog_checked(plan, overlay.index, issuer, destination, current, &mut backend),
                OverlaySource::Restore(plan) => checked::place_restored_checked(
                    plan,
                    overlay.index,
                    issuer,
                    destination,
                    current,
                    &mut backend,
                ),
                },
            };
            (permit, report)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, report) = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !attempt_current(&receipt, &view.mount, attempt, view.attempt) {
                    return;
                }
                view.pending = false;
                view.operation_lease = None;
                view.focus_guard = None;
                view.activation_guard = None;
                if report.error.is_some() && let Some(index) = restore_placement {
                    view.geometry_binding = None;
                    view.display_bindings = None;
                    view.overlays.retain(|item| {
                        item.index != index || !matches!(&item.source, OverlaySource::Restore(_))
                    });
                }
                let failed = report.error.is_some();
                view.message = Some(match report.error {
                    Some(error) => format!(
                        "Moved {} window(s), skipped {}: {error}",
                        report.moved, report.skipped
                    ),
                    None => format!(
                        "Moved {} window(s), skipped {}.",
                        report.moved, report.skipped
                    ),
                });
                if from_search {
                    view.restore_lease = None;
                    view.search_feedback(failed, cx);
                }
                view.settle_wait(cx);
                cx.notify();
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }
    fn reconnect(
        &mut self,
        index: usize,
        expected: &MmWorkspace,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending
            || self.dirty()
            || !self.current(window, cx)
            || !row_current(&self.workspace_draft.rows(), index, expected, revision, self.workspace_draft.revision())
        {
            return;
        }
        let Some(snapshot) = self.workspace_draft.snapshot() else {
            return;
        };
        let Some(native) = self.native else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.retire_auto_reconnect();
        self.focus.focus(window, cx);
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let lease = Arc::new(AtomicBool::new(true));
        self.operation_lease = Some(lease.clone());
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let visibility = self.visibility.clone();
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let rows = self.workspace_draft.rows().to_vec();
        let snapshot_worker = snapshot.clone();
        let issued_lease = lease.clone();
        let expected = expected.clone();
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            let result = checked::reconnect_checked(
                &rows,
                index,
                || {
                    worker_receipt.is_current()
                        && !admission.is_fenced()
                        && lease.load(Ordering::Acquire)
                        && store::checked_workspace_source_is_current(&snapshot_worker)
                        && worker_receipt.is_current()
                        && !admission.is_fenced()
                        && lease.load(Ordering::Acquire)
                        && json_utility::native_host_current(
                            &visibility,
                            host_revision,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity)
                },
                &checked::NativeReconnect,
            );
            (permit, result)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let delivered = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if !attempt_current(&receipt, &view.mount, attempt, view.attempt) {
                        return;
                    }
                    view.pending = false;
                    view.operation_lease = None;
                    view.focus_guard = None;
                    view.activation_guard = None;
                    if !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                        || view.dirty()
                        || !issued_lease.load(Ordering::Acquire)
                        || !json_utility::native_host_current(
                            &view.visibility,
                            host_revision,
                            Some(native),
                            false,
                        )
                        || !view.current(window, cx)
                    {
                        view.settle_wait(cx);
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(reconnect) => {
                            let count = reconnect.identities.len();
                            view.reconnected_bindings.remove(&index);
                            let binding = if count > 0 {
                                checked::BindingRowReceipt::from_reconnected(&snapshot, index, &reconnect)
                            } else {
                                None
                            };
                            view.overlays.retain(|item| {
                                item.index != index
                                    || !matches!(&item.source, OverlaySource::Reconnect(_))
                            });
                            view.overlays.push(PlacementOverlay {
                                index,
                                revision,
                                expected,
                                source: OverlaySource::Reconnect(reconnect),
                            });
                            view.message = Some(format!("Reconnected {count} window(s)."));
                            if let Some(binding) = binding {
                                view.reconnected_bindings.insert(index, binding);
                                if view.auto_save {
                                    view.save_reconnected_bindings(MultiManagerSaveContinuation::Automatic, cx);
                                }
                            }
                        }
                        Err(error) => {
                            view.message = Some(format!("Could not reconnect: {error:#}"))
                        }
                    }
                    view.settle_wait(cx);
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = weak.update(cx, |view, cx| {
                    if attempt_current(&receipt, &view.mount, attempt, view.attempt) {
                        view.pending = false;
                        view.operation_lease = None;
                        view.focus_guard = None;
                        view.activation_guard = None;
                        view.message = Some(
                            "Reconnect finished after the launcher became unavailable.".into(),
                        );
                        view.settle_wait(cx);
                        cx.notify();
                    }
                });
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        settings: &multi_launcher::settings::MultiManagerSettings,
        settings_path: &std::path::Path,
        auto: Arc<super::multi_manager_auto::Owner>,
        workspace_draft: workspace_draft::WorkspaceDraftHandle,
        open: bool,
    ) -> Self {
        let base = settings_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let bindings_path = state::resolve_relative_to(base, &settings.bindings_path);
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Workspace name"));
        let name_sub = cx.subscribe(&name, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut view = Self {
            open,
            root,
            host: window.window_handle(),
            native,
            visibility,
            admission,
            owner,
            mount,
            focus: cx.focus_handle(),
            title_close_focus: cx.focus_handle(),
            collapse_focus: cx.focus_handle(),
            collapsed: false,
            resize_focus: cx.focus_handle(),
            snapshot_focus: cx.focus_handle(),
            all_home_focus: cx.focus_handle(),
            review_cancel: cx.focus_handle(),
            floating_body_scroll: ScrollHandle::new(),
            workspace_draft,
            bindings_path,
            settings_path: settings_path.to_owned(),
            auto_save: settings.auto_save,
            settings_paths: multi_launcher::settings::MultiManagerPaths {
                workspaces: settings.workspaces_path.clone(),
                bindings: settings.bindings_path.clone(),
            },
            workspace_ready: false,
            binding_source: None,
            reconnected_bindings: Default::default(),
            binding_error: None,
            attempt: 0,
            pending: false,
            loading: false,
            restore_intent: None,
            restore_lease: None,
            rename: None,
            geometry_binding: None,
            display_bindings: None,
            hotkey_edit: None,
            hotkey_edit_epoch: 0,
            member_edit: None,
            member_edit_epoch: 0,
            member_autosave_pending: false,
            name,
            _name_sub: name_sub,
            review: None,
            review_epoch: 0,
            rename_epoch: 0,
            expansion_overrides: HashSet::new(),
            all_expanded: false,
            desktops: desktops::Catalog::default(),
            titles: titles::LiveTitles::default(),
            message: None,
            focus_guard: None,
            activation_guard: None,
            operation_lease: None,
            capture_slot: None,
            recapture_queue: None,
            capture_identities: Vec::new(),
            overlays: Vec::new(),
            overlay_revision: 0,
            auto,
        };
        view.load_workspaces(WorkspaceLoad::Open, cx);
        view
    }
    fn editing(&self) -> bool { self.rename.is_some() || self.member_edit.is_some() || self.hotkey_edit.is_some() }
    fn dirty(&self) -> bool {
        self.workspace_draft.dirty()
    }
    fn adopt_auto_reconnect(&mut self, cx: &mut Context<Self>) {
        if !self.mount.is_current() || self.admission.is_fenced()
            || self.pending || self.dirty() || self.editing() || self.review.is_some()
        {
            return;
        }
        let Some(plan) = self.auto.plan() else {
            if let Some(error) = self.auto.error() {
                self.message = Some(error);
                cx.notify();
            }
            return;
        };
        let Some(snapshot) = self.workspace_draft.snapshot() else { return; };
        if !plan.matches_raw_source(&snapshot) { return; }
        let rows = plan.rows().iter().filter_map(|row| {
            self.workspace_draft.rows().get(row.index).cloned().map(|expected| PlacementOverlay {
                index: row.index,
                revision: self.workspace_draft.revision(),
                expected,
                source: OverlaySource::Startup(plan.clone(), self.auto.clone()),
            })
        }).collect::<Vec<_>>();
        replace_restore_entries(&mut self.overlays, rows, |old| {
            matches!(&old.source, OverlaySource::Startup(_, _))
        });
        self.overlay_revision = self.overlay_revision.wrapping_add(1);
        if plan.outcome == checked::ReconnectCatalogOutcome::NoMatch {
            self.message = Some("Automatic reconnect found no matching windows.".into());
        }
        cx.notify();
    }
    fn adopt_pending_auto_after_edit(&mut self, cx: &mut Context<Self>) {
        if !self.overlays.iter().any(|overlay| matches!(&overlay.source, OverlaySource::Startup(_, _))) {
            self.adopt_auto_reconnect(cx);
        }
    }
    pub(super) fn blocks_close(&self) -> bool {
        self.pending || self.dirty() || (self.open
            && self.mount.is_current()
            && (self.editing() || self.review.is_some()))
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }
    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open && self.mount.is_current() && self.floating_mount_identity() == mount
    }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.title_close_focus.is_focused(window)
            || self.collapse_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn pane_focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }
    pub(super) fn floating_body_scroll_handle(&self) -> ScrollHandle {
        self.floating_body_scroll.clone()
    }
    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }
    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.is_some() {
            self.review_cancel.focus(window, cx);
        } else if let Some(draft) = &self.member_edit {
            draft.inputs[0].focus_handle(cx).focus(window, cx);
        } else if let Some(draft) = &self.hotkey_edit {
            draft.focus(window, cx);
        } else if self.rename.is_some() {
            self.name.focus_handle(cx).focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_content(window, cx);
        }
    }
    pub(super) fn attached_preferred_size(&self) -> PreferredWindowSize {
        let expanded = (0..self.workspace_draft.rows().len()).any(|index| {
            self.all_expanded != self.expansion_overrides.contains(&index)
        });
        PreferredWindowSize {
            width: if expanded { 368.0 } else { FLOATING_DEFAULT_SIZE.width },
            ..FLOATING_DEFAULT_SIZE
        }
    }

    fn collapse_button(&self, mount: floating_workspace::MountIdentity, cx: &mut Context<Self>) -> Button {
        Button::new("multi-manager-window-collapse")
            .label(if self.collapsed { "▶" } else { "▼" })
            .accessibility_label(if self.collapsed { "Expand MultiManager window" } else { "Collapse MultiManager window" })
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .track_focus(&self.collapse_focus)
            .tab_stop(true)
            .disabled(self.pending || self.editing() || self.review.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.pending && !view.editing() && view.review.is_none()
                    && view.floating_mount_is_current(mount) && view.current(window, cx)
                {
                    view.collapsed = !view.collapsed;
                    view.collapse_focus.focus(window, cx);
                    cx.notify();
                }
            }))
    }

    fn floating_close_button(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new("multi-manager-window-close")
            .label("×")
            .accessibility_label("Close MultiManager")
            .tooltip("Close")
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .text_size(px(18.0))
            .disabled(self.pending || self.editing() || self.review.is_some())
            .track_focus(&self.title_close_focus)
            .tab_index(0)
            .on_click(cx.listener(move |view, _, window, cx| {
                if key == floating_workspace::FloatingWindowKey::MultiManager
                    && view.floating_mount_is_current(mount)
                {
                    view.close(window, cx);
                }
            }))
            .into_any_element()
    }
    fn search_feedback(&self, failed: bool, cx: &mut Context<Self>) {
        let Some(message) = self.message.clone() else { return; };
        let root = self.root.clone();
        let host = self.host;
        let mount = self.mount.clone();
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        cx.spawn(async move |_, cx| {
            let _ = host.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if !mount.is_current() || !window.is_window_active()
                        || root.root_visibility.request_revision.load(Ordering::Acquire) != revision
                        || !root.external_launch_preferences.enable_toasts
                        || (failed && !root.external_launch_preferences.show_error_toasts)
                    { return; }
                    static NEXT: AtomicU64 = AtomicU64::new(1 << 60);
                    root.external_notification(NEXT.fetch_add(1, Ordering::Relaxed), 0, message, failed,
                        root.external_launch_preferences.toast_duration, window, cx);
                });
            });
        }).detach();
    }

    fn settle_wait(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let entity = cx.entity_id();
        cx.spawn(async move |_, cx| {
            let _ =
                root.update(cx, |root, cx| {
                    root.refresh_virtual_desktop_workspace_query(cx);
                    if root.multi_manager_view.as_ref().is_some_and(|view| {
                        view.entity_id() == entity && view.read(cx).blocks_close()
                    }) {
                        return;
                    }
                    if root.restart_status.as_deref() == Some(WAIT) {
                        root.restart_status = None;
                    }
                    if root.launcher_search_error.as_deref() == Some(WAIT) {
                        root.launcher_search_error = None;
                    }
                    cx.notify();
                });
        })
        .detach();
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open && self.host_current(window, cx)
    }

    fn host_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mount.is_current()
            && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &self.visibility,
                        self.visibility.request_revision.load(Ordering::Acquire),
                        Some(native),
                        false,
                    )
            })
            && self.root.upgrade().is_some_and(|root| {
                root.read(cx)
                    .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    pub(super) fn revoke_restore(&mut self) {
        if let Some(lease) = self.restore_lease.take() {
            lease.store(false, Ordering::Release);
        }
        if let Some(intent) = self.restore_intent.take() {
            intent.lease.store(false, Ordering::Release);
            self.operation_lease = None;
            self.focus_guard = None;
            self.activation_guard = None;
        }
    }

    fn restore_origin_current(
        &self,
        intent: &RestoreIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        intent.lease.load(Ordering::Acquire)
            && intent.mount.is_current() && intent.mount.matches(&self.mount)
            && self.visibility.request_revision.load(Ordering::Acquire) == intent.visibility_revision
            && self.native == Some(intent.native)
            && self.host_current(window, cx) && !window.has_active_prompt()
            && match intent.origin.launcher_focus() {
                Some(focus) => focus.is_focused(window),
                None => self.open && self.focus.contains_focused(window, cx),
            }
            && match &intent.origin {
                RestoreOrigin::Toolbar => true,
                RestoreOrigin::Search { query, action, generation, index, .. } => {
                    self.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.multi_manager_view.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
                            && !root.plugin_membership_uncertain && !root.multi_manager_paths_uncertain
                            && root.plugin_membership_pending != Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
                            && root.query.read(cx).value().as_ref() == query
                            && root.launcher_results.resolve_result(*generation, *index, query).is_some_and(|result| {
                                matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "MultiManager")
                                    && result.action == *action
                                    && current_provider(query, &result.action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
                            })
                    })
                }
            }
    }

    fn toolbar_restore_available(&self) -> bool {
        self.workspace_ready
            && self.workspace_draft.has_snapshot()
            && self.binding_source.is_some()
            && !self.pending
            && !self.dirty()
            && !self.editing()
            && self.review.is_none()
            && self.capture_slot.is_none()
            && self.restore_lease.is_none()
    }

    fn queue_restore(
        &mut self,
        kind: WorkspaceOperationKind,
        origin: RestoreOrigin,
        visibility_revision: u64,
        native: NativeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.restore_intent.is_some()
            || self.editing()
            || self.review.is_some()
            || self.capture_slot.is_some()
            || (kind.requires_clean_workspace() && self.dirty())
            || restore_busy(self.pending, self.loading, self.restore_lease.is_some())
        {
            return false;
        }
        let Some(permit) = self.admission.admit() else {
            return false;
        };
        if kind.requires_clean_workspace() {
            self.retire_auto_reconnect();
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(origin.launcher_focus().unwrap_or(&self.focus), window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let intent = RestoreIntent {
            kind,
            origin,
            visibility_revision,
            native,
            mount: self.mount.clone(),
            lease,
            permit: Some(permit),
            validated: false,
        };
        self.restore_lease = Some(intent.lease.clone());
        self.operation_lease = Some(intent.lease.clone());
        self.restore_intent = Some(intent);
        true
    }

    fn restore_from_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.toolbar_restore_available() || !self.current(window, cx) {
            return;
        }
        let Some(native) = self.native else { return; };
        self.focus.focus(window, cx);
        if !self.queue_restore(
            WorkspaceOperationKind::RestoreBindings,
            RestoreOrigin::Toolbar,
            self.visibility.request_revision.load(Ordering::Acquire),
            native,
            window,
            cx,
        ) {
            return;
        }
        let view = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| view.validate_restore(window, cx));
        });
    }

    fn validate_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let valid = self
            .restore_intent
            .as_ref()
            .is_some_and(|intent| self.restore_origin_current(intent, window, cx));
        if !valid {
            self.revoke_restore();
            self.operation_lease = None;
            self.focus_guard = None;
            self.activation_guard = None;
            return;
        }
        if let Some(intent) = self.restore_intent.as_mut() {
            intent.validated = true;
        }
        if !self.pending {
            self.start_restore(window, cx);
        }
    }

    fn start_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self.restore_intent.take() else {
            return;
        };
        if self.pending
            || self.editing()
            || self.review.is_some()
            || (intent.kind.requires_clean_workspace() && self.dirty())
            || !self.restore_origin_current(&intent, window, cx)
        {
            self.focus_guard = None;
            self.activation_guard = None;
            self.operation_lease = None;
            self.restore_lease = None;
            return;
        }
        if intent.kind == WorkspaceOperationKind::Reload && intent.origin.launcher_focus().is_some() {
            // A hidden reload must never discard a draft that became dirty
            // between Search activation and the initial checked load.
            self.restore_lease = None;
            self.operation_lease = None;
            if self.dirty() || self.capture_slot.is_some() || self.workspace_draft.busy() {
                self.focus_guard = None;
                self.activation_guard = None;
                self.message = Some("Finish the current MultiManager edit or operation first.".into());
                self.search_feedback(true, cx);
                return;
            }
            self.operation_lease = Some(intent.lease.clone());
            self.load_workspaces_for(WorkspaceLoad::Reload, Some(intent), cx);
            return;
        }
        if !intent.kind.requires_clean_workspace() {
            self.focus_guard = None;
            self.activation_guard = None;
            self.operation_lease = None;
            self.restore_lease = None;
            match intent.kind {
                WorkspaceOperationKind::RecaptureAll => {
                    self.adopt_auto_reconnect(cx);
                    self.start_recapture_queue(window, cx);
                }
                WorkspaceOperationKind::Save => {
                    let Some(focus) = intent.origin.launcher_focus().cloned() else { return; };
                    if !self.save_workspace(WorkspaceSave::Search(window, focus), cx) {
                        self.message = Some("Could not save MultiManager workspaces. Finish the current edit or operation first.".into());
                        self.search_feedback(true, cx);
                    }
                }
                WorkspaceOperationKind::Reload => self.request_reload(ReloadOrigin::Search, window, cx),
                WorkspaceOperationKind::SaveBindings | WorkspaceOperationKind::SendAllHome => {
                    if self.overlays.is_empty() {
                        self.adopt_auto_reconnect(cx);
                    }
                    if intent.kind == WorkspaceOperationKind::SaveBindings {
                        self.save_binding_snapshot(Some(intent), window, cx);
                    } else {
                        self.move_all_home(intent.origin.launcher_focus().cloned(), window, cx);
                    }
                }
                _ => unreachable!("Only authoring operations settle here"),
            }
            return;
        }
        let Some(snapshot) = self.workspace_draft.snapshot() else {
            self.focus_guard = None;
            self.activation_guard = None;
            self.operation_lease = None;
            self.restore_lease = None;
            self.message = Some("Could not restore bindings without a loaded workspace.".into());
            cx.notify();
            return;
        };
        self.retire_auto_reconnect();
        if intent.kind == WorkspaceOperationKind::CatalogReconnect {
            self.start_catalog(Some(intent), None, window, cx);
            return;
        }
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let revision = self.workspace_draft.revision();
        let path = self.bindings_path.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_mount = intent.mount.clone();
        let worker_lease = intent.lease.clone();
        let native = intent.native;
        let visibility_revision = intent.visibility_revision;
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            checked::restore_checked(
                &snapshot,
                &path,
                || {
                    worker_mount.is_current()
                        && !admission.is_fenced()
                        && worker_lease.load(Ordering::Acquire)
                        && json_utility::native_host_current(
                            &visibility,
                            visibility_revision,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity)
                },
                &checked::NativeRestore,
            )
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let delivered = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if !attempt_current(&intent.mount, &view.mount, attempt, view.attempt) {
                        return;
                    }
                    view.pending = false;
                    let current = view.workspace_draft.revision() == revision
                        && view.restore_origin_current(&intent, window, cx);
                    view.focus_guard = None;
                    view.activation_guard = None;
                    view.operation_lease = None;
                    view.restore_lease = None;
                    if current {
                        let failed = result.is_err();
                        match result {
                            Ok(plan) => {
                                view.message = Some(format!(
                                    "Restored {} window(s), skipped {}.",
                                    plan.bound, plan.skipped
                                ));
                                view.install_restore_overlay(Arc::new(plan));
                                if let Some(root) = view.root.upgrade() {
                                    root.read(cx).multi_manager_hotkeys.publish_reconnect(None);
                                }
                            }
                            Err(error) => {
                                view.message =
                                    Some(format!("Could not restore bindings: {error:#}"))
                            }
                        }
                        if intent.origin.launcher_focus().is_some() { view.search_feedback(failed, cx); }
                    }
                    view.settle_wait(cx);
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = weak.update(cx, |view, cx| {
                    if attempt_current(&intent.mount, &view.mount, attempt, view.attempt) {
                        view.pending = false;
                        view.operation_lease = None;
                        view.restore_lease = None;
                        view.focus_guard = None;
                        view.activation_guard = None;
                        view.message =
                            Some("Restore finished after the launcher became unavailable.".into());
                        view.settle_wait(cx);
                        cx.notify();
                    }
                });
            }
            drop(intent.permit);
        })
        .detach();
        cx.notify();
    }
    fn start_catalog(&mut self, mut intent: Option<RestoreIntent>, restored: Option<Arc<checked::RestorePlan>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.dirty() || self.editing() || self.review.is_some() || self.capture_slot.is_some()
            || (intent.is_none() && !self.current(window, cx)) { return; }
        let Some(snapshot) = self.workspace_draft.snapshot() else { self.message = Some("Load workspaces before reconnecting.".into()); cx.notify(); return; };
        let Some(native) = self.native else { return; };
        let (permit, lease, receipt, visibility_revision) = if let Some(origin) = intent.as_mut() {
            let Some(permit) = origin.permit.take() else { return; };
            (permit, origin.lease.clone(), origin.mount.clone(), origin.visibility_revision)
        } else {
            let Some(permit) = self.admission.admit() else { return; };
            self.focus.focus(window, cx);
            let lease = Arc::new(AtomicBool::new(true));
            let blur = lease.clone();
            self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| blur.store(false, Ordering::Release)));
            let active = lease.clone();
            self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { active.store(false, Ordering::Release); } }));
            (permit, lease, self.mount.clone(), self.visibility.request_revision.load(Ordering::Acquire))
        };
        let prior = self.overlays.iter().rev().find(|overlay| {
            overlay.revision == self.workspace_draft.revision()
                && matches!(&overlay.source, OverlaySource::Catalog(_) | OverlaySource::Restore(_))
        });
        let previous = match prior.map(|row| &row.source) {
            Some(OverlaySource::Catalog(plan)) if plan.matches_snapshot(&snapshot) => Some(plan.clone()),
            _ => None,
        };
        let restored = restored.or_else(|| match prior.map(|row| &row.source) {
            Some(OverlaySource::Restore(plan)) if plan.matches_snapshot(&snapshot)
                && self.binding_source.as_ref().is_some_and(|source| plan.matches_binding_source(source)) => Some(plan.clone()),
            _ => None,
        });
        self.retire_auto_reconnect();
        self.operation_lease = Some(lease.clone()); self.pending = true;
        self.attempt = self.attempt.wrapping_add(1); let attempt = self.attempt; let revision = self.workspace_draft.revision();
        let worker_mount = receipt.clone(); let worker_lease = lease.clone(); let visibility = self.visibility.clone(); let admission = self.admission.clone(); let host = self.host;
        let focus = self.focus.clone(); let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| { let _ = weak.update(app, |view, cx| {
        if !attempt_current(&receipt, &view.mount, attempt, view.attempt) { return; }
        let same_source = view.workspace_draft.snapshot().is_some_and(|current| current.path() == snapshot.path() && current.source() == snapshot.source() && current.workspaces() == snapshot.workspaces());
        let allowed = attempt_current(&receipt, &view.mount, attempt, view.attempt) && view.pending && !view.dirty() && view.workspace_draft.revision() == revision && same_source
            && lease.load(Ordering::Acquire) && view.host_current(window, cx) && view.visibility.request_revision.load(Ordering::Acquire) == visibility_revision
            && (intent.is_some() || focus.is_focused(window)) && intent.as_ref().is_none_or(|origin| view.restore_origin_current(origin, window, cx));
        if !allowed { view.pending = false; view.operation_lease = None; view.restore_lease = None; view.focus_guard = None; view.activation_guard = None; view.message = Some("Reconnect was superseded; try again.".into()); view.settle_wait(cx); cx.notify(); return; }
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && worker_lease.load(Ordering::Acquire) && !admission.is_fenced() && current_foreground_identity() == Some(native.identity) && json_utility::native_host_current(&visibility, visibility_revision, Some(native), false);
            if let Some(restored) = restored {
                checked::reconnect_catalog_after_restore_checked(&snapshot, &restored, current, &checked::NativeReconnect, &checked::NativeRestore)
            } else if let Some(previous) = previous {
                checked::reconnect_catalog_with_previous_checked(&snapshot, &previous, current, &checked::NativeReconnect, &checked::NativeRestore)
            } else {
                checked::reconnect_catalog_checked(&snapshot, current, &checked::NativeReconnect)
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit; let result = task.await;
            let delivered = host.update(cx, |_, window, cx| { let _ = weak.update(cx, |view, cx| {
                if !attempt_current(&receipt, &view.mount, attempt, view.attempt) { return; }
                view.pending = false; view.operation_lease = None; view.restore_lease = None; view.focus_guard = None; view.activation_guard = None;
                let current = view.workspace_draft.revision() == revision && !view.dirty() && lease.load(Ordering::Acquire) && view.host_current(window, cx)
                    && view.visibility.request_revision.load(Ordering::Acquire) == visibility_revision
                    && intent.as_ref().is_none_or(|origin| view.restore_origin_current(origin, window, cx));
                if current {
                    let failed = result.is_err();
                    match result {
                    Ok(plan) if view.workspace_draft.snapshot().is_some_and(|snapshot| plan.matches_snapshot(&snapshot)) => {
                        let plan = Arc::new(plan);
                        if let Some(root) = view.root.upgrade() {
                            root.read(cx).multi_manager_hotkeys.publish_reconnect(Some(plan.clone()));
                        }
                        for row in plan.rows() {
                            view.reconnected_bindings.remove(&row.index);
                            if !row.identities.is_empty()
                                && let Some(binding) = checked::BindingRowReceipt::from_catalog(&plan, row.index)
                            {
                                view.reconnected_bindings.insert(row.index, binding);
                            }
                        }
                        let rows = plan.rows().iter().filter_map(|row| view.workspace_draft.rows().get(row.index).cloned().map(|expected| PlacementOverlay {
                            index: row.index, revision, expected, source: OverlaySource::Catalog(plan.clone()),
                        })).collect::<Vec<_>>();
                        replace_restore_entries(&mut view.overlays, rows, |old| matches!(&old.source, OverlaySource::Reconnect(_) | OverlaySource::Catalog(_)));
                        let state = match plan.outcome { checked::ReconnectCatalogOutcome::Complete => "Reconnect complete", checked::ReconnectCatalogOutcome::Partial => "Reconnect partially complete", checked::ReconnectCatalogOutcome::NoMatch => "No windows matched" };
                        view.message = Some(format!("{state}: {} matched, {} missing, {} ambiguous, {} metadata mismatch, {} workspaces skipped.", plan.summary.reconnected + plan.summary.already_valid, plan.summary.missing, plan.summary.ambiguous, plan.summary.metadata_mismatch, plan.skipped));
                        if view.auto_save {
                            view.save_reconnected_bindings(MultiManagerSaveContinuation::Automatic, cx);
                        }
                    }
                    Ok(_) => view.message = Some("Workspaces changed; reload before reconnecting.".into()),
                    Err(error) => view.message = Some(format!("Could not reconnect: {error:#}")),
                    }
                    if intent.as_ref().is_some_and(|request| failed || request.kind != WorkspaceOperationKind::Reload) {
                        view.search_feedback(failed, cx);
                    }
                }
                view.settle_wait(cx); cx.notify();
            }); });
            if delivered.is_err() { let _ = weak.update(cx, |view, cx| { if attempt_current(&receipt, &view.mount, attempt, view.attempt) { view.pending = false; view.operation_lease = None; view.restore_lease = None; view.focus_guard = None; view.activation_guard = None; view.message = Some("Reconnect finished after the launcher became unavailable.".into()); view.settle_wait(cx); cx.notify(); } }); }
        }).detach(); cx.notify();
        }); }); cx.notify();
    }

    fn request_reload(&mut self, origin: ReloadOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.capture_slot.is_some() || self.review.is_some()
            || self.editing() || !self.current(window, cx)
        {
            return;
        }
        if matches!(origin, ReloadOrigin::Toolbar) || self.dirty() {
            self.review_epoch = self.review_epoch.wrapping_add(1);
            self.review = Some(Review::Reload);
            self.review_cancel.focus(window, cx);
            cx.notify();
        } else {
            self.retire_auto_reconnect();
            self.load_workspaces(WorkspaceLoad::Reload, cx);
        }
    }

    fn install_restore_overlay(&mut self, plan: Arc<checked::RestorePlan>) {
        let replacements = plan.rows().iter().filter_map(|row| {
            let index = row.index();
            self.workspace_draft.rows().get(index).cloned().map(|expected| PlacementOverlay {
                index,
                revision: self.workspace_draft.revision(),
                expected,
                source: OverlaySource::Restore(plan.clone()),
            })
        });
        replace_restore_entries(&mut self.overlays, replacements, |old| {
            matches!(&old.source, OverlaySource::Restore(_))
        });
    }

    fn load_workspaces(&mut self, reason: WorkspaceLoad, cx: &mut Context<Self>) {
        self.load_workspaces_for(reason, None, cx);
    }

    fn load_workspaces_for(&mut self, reason: WorkspaceLoad, search: Option<RestoreIntent>, cx: &mut Context<Self>) {
        if self.pending || !self.mount.is_current() {
            return;
        }
        let Some(load_epoch) = self.workspace_draft.begin_load() else { return; };
        self.display_bindings = None;
        let draft_for_completion = self.workspace_draft.clone();
        let retained = if search.is_some() {
            Vec::new()
        } else if matches!(reason, WorkspaceLoad::Open) {
            std::mem::take(&mut self.overlays)
        } else {
            self.overlays.clear();
            Vec::new()
        };
        if search.is_none() {
            self.geometry_binding = None;
            self.binding_source = None;
            self.workspace_ready = false;
        }
        self.pending = true;
        self.loading = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let path = self.workspace_draft.path().to_owned();
        let binding_path = self.bindings_path.clone();
        let admission = self.admission.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_receipt.is_current() && !admission.is_fenced();
            let (workspace, bindings) =
                checked::load_editor_sources_with_binding_checked(&path, &binding_path, current);
            let restored = match (reason, &workspace, &bindings) {
                (WorkspaceLoad::Reload, Ok(workspace), Ok(bindings)) if bindings.summary().is_some() => {
                    Some(checked::restore_checked(workspace, &binding_path, current, &checked::NativeRestore))
                }
                _ => None,
            };
            (workspace, bindings.map_err(|error| format!("{error:#}")), restored)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (workspace, bindings, restored) = task.await;
            if !draft_for_completion.finish_load(load_epoch) { return; }
            let search_reload = search.is_some();
            let delivered = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if !attempt_current(&receipt, &view.mount, attempt, view.attempt) {
                        return;
                    }
                    let origin_current = search.as_ref().is_none_or(|intent| {
                        view.restore_origin_current(intent, window, cx) && !view.dirty()
                            && !view.editing() && view.review.is_none() && view.capture_slot.is_none()
                    });
                    if search_reload { view.operation_lease = None; }
                    let Some((workspace, bindings, restored)) = finish_workspace_load(
                        &mut view.pending, &mut view.loading, origin_current, (workspace, bindings, restored),
                    ) else {
                        view.focus_guard = None;
                        view.activation_guard = None;
                        view.settle_wait(cx);
                        cx.notify();
                        return;
                    };
                    if search_reload {
                        view.retire_auto_reconnect();
                        view.overlays.clear();
                    }
                    let mut loaded = workspace.is_ok();
                    match workspace {
                        Ok(snapshot) => {
                            let snapshot = match reason {
                                WorkspaceLoad::Open => reopen_snapshot(view.workspace_draft.snapshot(), snapshot),
                                WorkspaceLoad::Reload => snapshot,
                            };
                            if matches!(reason, WorkspaceLoad::Reload) {
                                view.reconnected_bindings.clear();
                            } else {
                                view.reconnected_bindings = std::mem::take(&mut view.reconnected_bindings)
                                    .into_values().filter_map(|row| row.rebase_reconnect(&snapshot)).collect();
                            }
                            // Opening an editor can attach to a dirty draft made
                            // while it was hidden. Keep that draft and its CAS
                            // basis; only accept a matching on-disk source.
                            if matches!(reason, WorkspaceLoad::Open) && view.workspace_draft.dirty() {
                                loaded = view.workspace_draft.snapshot().is_some_and(|current| {
                                    current.path() == snapshot.path() && current.source() == snapshot.source()
                                });
                            } else {
                                view.workspace_draft.loaded(snapshot);
                            }
                            view.rename = None;
                            view.review = None;
                            view.expansion_overrides.clear();
                            view.message = (!loaded).then(|| "Workspaces changed; reload or discard the retained draft.".into());
                        }
                        Err(error) => {
                            view.message = Some(format!("Could not load workspaces: {error:#}"))
                        }
                    }
                    view.workspace_ready = loaded;
                    match bindings {
                        Ok(source) => {
                            view.binding_source = Some(source);
                            view.binding_error = None;
                        }
                        Err(error) => {
                            view.binding_source = None;
                            view.binding_error =
                                Some(format!("Could not load window bindings: {error}"))
                        }
                    }
                    if loaded && !view.dirty() && let Some(source) = view.workspace_draft.snapshot() {
                        view.overlays = retained.into_iter().filter_map(|overlay| {
                            resume_binding(overlay, &source, view.binding_source.as_ref(), view.workspace_draft.revision())
                        }).collect();
                    }
                    if loaded && view.restore_intent.is_none() {
                        match reason {
                            WorkspaceLoad::Open => view.adopt_auto_reconnect(cx),
                            WorkspaceLoad::Reload => {
                                if let Some(root) = view.root.upgrade() {
                                    root.read(cx).multi_manager_hotkeys.publish_reconnect(None);
                                }
                                let restore_requested = restored.is_some();
                                let restored = match restored {
                                    Some(Ok(plan)) if view.binding_source.as_ref()
                                        .is_some_and(|source| plan.matches_binding_source(source)) =>
                                    {
                                        let plan = Arc::new(plan);
                                        view.install_restore_overlay(plan.clone());
                                        Some(plan)
                                    }
                                    Some(Err(error)) => {
                                        view.message = Some(format!("Could not restore bindings on reload: {error:#}").into());
                                        None
                                    }
                                    Some(Ok(_)) => {
                                        view.message = Some("Bindings changed during reload; reload again.".into());
                                        None
                                    }
                                    None => None,
                                };
                                if let Some(message) = reason.success_notice(
                                    view.host_current(window, cx) && (search_reload || view.open), loaded, view.binding_source.is_some(),
                                    !restore_requested || restored.is_some(),
                                ) {
                                    let _ = view.root.update(cx, |root, cx| {
                                        root.multi_manager_workspace_notification(message, window, cx);
                                    });
                                } else if search_reload {
                                    if view.binding_source.is_none() { view.message = view.binding_error.clone(); }
                                    view.search_feedback(true, cx);
                                }
                                if view.root.upgrade().is_some_and(|root| {
                                    root.read(cx).search_catalog.multi_manager_settings.auto_reconnect_on_load
                                }) {
                                    view.start_catalog(search, restored, window, cx);
                                }
                            }
                        }
                    }
                    if !loaded {
                        if search_reload || view.restore_intent.as_ref().is_some_and(|intent| intent.origin.launcher_focus().is_some()) {
                            view.search_feedback(true, cx);
                        }
                        view.revoke_restore();
                    }
                    if search_reload && !view.pending {
                        view.focus_guard = None;
                        view.activation_guard = None;
                    }
                    if view
                        .restore_intent
                        .as_ref()
                        .is_some_and(|intent| intent.validated)
                    {
                        view.start_restore(window, cx);
                    }
                    view.settle_wait(cx);
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = weak.update(cx, |view, cx| {
                    if attempt_current(&receipt, &view.mount, attempt, view.attempt) {
                        view.pending = false;
                        view.loading = false;
                        view.revoke_restore();
                        if search_reload {
                            view.operation_lease = None;
                            view.focus_guard = None;
                            view.activation_guard = None;
                        }
                        view.message = Some(
                            "Workspace load finished after the launcher became unavailable.".into(),
                        );
                        view.settle_wait(cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn snapshot_receipts(&self) -> Option<(Vec<checked::BindingRowReceipt>, Vec<Arc<super::multi_manager_auto::Owner>>)> {
        if !self.workspace_ready || self.pending || self.dirty() || self.editing()
            || self.review.is_some() || self.capture_slot.is_some() { return None; }
        self.binding_source.as_ref()?;
        self.placement_receipts(self.binding_source.as_ref())
    }

    fn placement_receipts(&self, binding_source: Option<&checked::CheckedBindingSource>) -> Option<(Vec<checked::BindingRowReceipt>, Vec<Arc<super::multi_manager_auto::Owner>>)> {
        if !self.workspace_ready || self.pending || self.dirty() || self.editing()
            || self.review.is_some() || self.capture_slot.is_some() { return None; }
        binding_receipts(&self.workspace_draft.snapshot()?, binding_source, &self.workspace_draft.rows(), &self.overlays, self.workspace_draft.revision())
    }

    fn snapshot_available(&self) -> bool {
        self.workspace_ready && !self.pending && !self.dirty() && !self.editing()
            && self.review.is_none() && self.capture_slot.is_none()
            && self.workspace_draft.has_snapshot() && self.binding_source.is_some()
            && self.workspace_draft.rows().iter().enumerate().any(|(index, row)| {
                select_overlay(&self.overlays, index, row, self.workspace_draft.revision()).is_some()
            })
    }

    fn settle_binding_snapshot(
        &mut self,
        result: Result<checked::BindingSaveResult, String>,
        cx: &mut Context<Self>,
    ) {
        let from_search = self.restore_lease.take().is_some_and(|lease| lease.load(Ordering::Acquire));
        let failed = !matches!(result, Ok(checked::BindingSaveResult::Published(_)));
        self.pending = false;
        self.operation_lease = None;
        self.focus_guard = None;
        self.activation_guard = None;
        match result {
            Ok(checked::BindingSaveResult::Published(saved)) => {
                self.reconnected_bindings.clear();
                self.binding_error = None;
                self.overlays.retain(|overlay| match &overlay.source {
                    OverlaySource::Restore(plan) => plan.matches_binding_source(&saved.source),
                    _ => true,
                });
                self.binding_source = Some(saved.source);
                self.message = Some(format!("Saved {} window binding(s).", saved.count));
            }
            Ok(checked::BindingSaveResult::CommittedUnverified(error)) => {
                self.binding_source = None;
                self.overlays.retain(|overlay| !matches!(&overlay.source, OverlaySource::Restore(_)));
                self.binding_error = Some(format!("Bindings were written but could not be verified: {error}. Reload before saving again."));
                self.message = self.binding_error.clone();
            }
            Err(error) => self.message = Some(format!("Could not save window bindings: {error}")),
        }
        if from_search || (failed && !self.open) { self.search_feedback(failed, cx); }
        self.settle_wait(cx);
        cx.notify();
    }

    fn save_reconnected_bindings(
        &mut self,
        reason: MultiManagerSaveContinuation,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.reconnected_bindings.is_empty() || self.pending
            || (matches!(reason, MultiManagerSaveContinuation::Automatic) && !self.mount.is_current())
        {
            return false;
        }
        let (Some(snapshot), Some(binding_source)) =
            (self.workspace_draft.snapshot(), self.binding_source.clone())
        else {
            return false;
        };
        let Some(permit) = self.admission.admit() else { return false; };
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let admission = self.admission.clone();
        let settings_path = self.settings_path.clone();
        let settings_paths = self.settings_paths.clone();
        let root = self.root.clone();
        let rows = self.reconnected_bindings.values().cloned().collect::<Vec<_>>();
        let retired = !self.mount.is_current();
        let task = cx.background_executor().spawn(async move {
            let current = || (retired || worker_mount.is_current()) && !admission.is_fenced();
            let gate = super::external_launch::EffectGate::default();
            let result = checked::update_binding_snapshot_checked(
                &settings_path, &settings_paths, &snapshot, &binding_source, &rows,
                &current, || gate.claim(&current), &checked::NativeRestore,
            ).map_err(|error| format!("{error:#}"));
            (permit, result)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let published = matches!(result, Ok(checked::BindingSaveResult::Published(_)));
            let outcome = weak.update(cx, |view, cx| {
                if mount.matches(&view.mount) && attempt == view.attempt && view.pending {
                    view.settle_binding_snapshot(result, cx);
                    Some(view.binding_error.clone().or_else(|| view.message.clone()))
                } else {
                    None
                }
            });
            drop(permit);
            if !matches!(&outcome, Ok(Some(_)))
                && let MultiManagerSaveContinuation::Restart { settings: Some(settings), .. } = &reason
            {
                let _ = root.update(cx, |root, cx| {
                    root.finish_multi_manager_restart_save_failure(Some(settings), None, cx);
                });
            }
            if !matches!(reason, MultiManagerSaveContinuation::Automatic)
                && let Ok(Some(message)) = outcome
            {
                let _ = root.update(cx, |root, cx| {
                    if !published {
                        let settings = match &reason {
                            MultiManagerSaveContinuation::Restart { settings, .. } => settings.as_ref(),
                            _ => None,
                        };
                        root.finish_multi_manager_restart_save_failure(settings, message, cx);
                        return;
                    }
                    match reason {
                        MultiManagerSaveContinuation::Quit => root.request_quit(cx),
                        MultiManagerSaveContinuation::Restart { context, expected_drafts, settings } => {
                            root.resume_restart_after_multi_manager_save(context, expected_drafts, settings, cx);
                        }
                        MultiManagerSaveContinuation::Automatic => {}
                    }
                });
            }
        }).detach();
        cx.notify();
        true
    }

    fn save_binding_snapshot(&mut self, intent: Option<RestoreIntent>, window: &mut Window, cx: &mut Context<Self>) {
        if intent.is_none() && !self.current(window, cx) { return; }
        let Some((rows, startup_owners)) = self.snapshot_receipts() else {
            self.message = Some("Window bindings changed; reconnect or restore again before saving.".into());
            if intent.is_some() { self.search_feedback(true, cx); }
            cx.notify();
            return;
        };
        let Some(snapshot) = self.workspace_draft.snapshot() else { return; };
        let Some(binding_source) = self.binding_source.clone() else { return; };
        let Some(native) = self.native else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        if intent.is_none() { self.focus.focus(window, cx); }
        let focus = intent.as_ref().and_then(|i| i.origin.launcher_focus()).unwrap_or(&self.focus).clone();
        let lease = Arc::new(AtomicBool::new(true));
        if intent.is_some() { self.restore_lease = Some(lease.clone()); }
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&focus, window, move |_, _, _, _| blur.store(false, Ordering::Release)));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { active.store(false, Ordering::Release); }
        }));
        self.operation_lease = Some(lease.clone());
        self.pending = true;
        self.message = None;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let revision = self.workspace_draft.revision();
        let mount = self.mount.clone();
        let visibility_revision = self.visibility.request_revision.load(Ordering::Acquire);
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                let valid = attempt_current(&mount, &view.mount, attempt, view.attempt)
                    && view.pending && view.workspace_draft.revision() == revision && !view.dirty()
                    && lease.load(Ordering::Acquire) && focus.is_focused(window)
                    && view.visibility.request_revision.load(Ordering::Acquire) == visibility_revision
                    && view.host_current(window, cx) && startup_owners.iter().all(|owner| owner.is_current())
                    && intent.as_ref().is_none_or(|intent| view.restore_origin_current(intent, window, cx));
                if !valid {
                    if attempt_current(&mount, &view.mount, attempt, view.attempt) {
                        view.pending = false; view.operation_lease = None; view.focus_guard = None; view.activation_guard = None;
                        view.message = Some("Save HWND Snapshot was superseded; try again.".into());
                        view.restore_lease = None;
                        view.settle_wait(cx); cx.notify();
                    }
                    return;
                }
                let settings_path = view.settings_path.clone();
                let settings_paths = view.settings_paths.clone();
                let worker_mount = mount.clone();
                let worker_lease = lease.clone();
                let admission = view.admission.clone();
                let visibility = view.visibility.clone();
                let host = view.host;
                let task = cx.background_executor().spawn(async move {
                    let current = || worker_mount.is_current() && worker_lease.load(Ordering::Acquire)
                        && !admission.is_fenced() && startup_owners.iter().all(|owner| owner.is_current())
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(&visibility, visibility_revision, Some(native), false);
                    let gate = super::external_launch::EffectGate::default();
                    let result = checked::save_binding_snapshot_checked(&settings_path, &settings_paths, &snapshot, &binding_source,
                        &rows, &current, || gate.claim(&current), &checked::NativeRestore).map_err(|error| format!("{error:#}"));
                    (permit, result)
                });
                cx.spawn(async move |weak, cx| {
                    let (_permit, result) = task.await;
                    let result = Arc::new(Mutex::new(Some(result)));
                    let delivery = result.clone();
                    let delivered = host.update(cx, |_, _, app| {
                        let _ = weak.update(app, |view, cx| {
                            if attempt_current(&mount, &view.mount, attempt, view.attempt) && view.pending {
                                if let Some(result) = delivery.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                                    view.settle_binding_snapshot(result, cx);
                                }
                            }
                        });
                    });
                    if delivered.is_err() {
                        let _ = weak.update(cx, |view, cx| {
                            if attempt_current(&mount, &view.mount, attempt, view.attempt) && view.pending {
                                if let Some(result) = result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                                    view.settle_binding_snapshot(result, cx);
                                }
                            }
                        });
                    }
                }).detach();
                cx.notify();
            });
        });
        cx.notify();
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.member_edit.is_none() || self.finish_member_edit(window, cx) {
            self.save_workspace(WorkspaceSave::Manual(window), cx);
        }
    }

    fn workspace_edited(&mut self, cx: &mut Context<Self>) {
        self.workspace_draft.bump();
        if self.display_bindings.as_ref().is_some_and(|bindings| !bindings.at_revision(self.workspace_draft.revision())) {
            self.display_bindings = None;
        }
        self.settle_wait(cx);
        if !self.auto_save || (!self.dirty() && !self.member_autosave_pending) {
            return;
        }
        let revision = self.workspace_draft.revision();
        let mount = self.mount.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let retry = weak.update(cx, |view, cx| {
                    if !view.auto_save || !view.open || !mount.is_current() || !mount.matches(&view.mount)
                        || view.workspace_draft.revision() != revision || view.admission.is_fenced()
                    {
                        return false;
                    }
                    if view.pending || view.rename.is_some() || view.hotkey_edit.is_some() || view.review.is_some() {
                        return true;
                    }
                    if view.dirty() {
                        view.save_workspace(WorkspaceSave::Automatic, cx);
                    }
                    false
                }).unwrap_or(false);
                if !retry {
                    break;
                }
            }
        }).detach();
    }

    fn save_workspace(&mut self, reason: WorkspaceSave<'_>, cx: &mut Context<Self>) -> bool {
        let search_focus = match &reason {
            WorkspaceSave::Search(_, focus) => Some(focus.clone()),
            _ => None,
        };
        let from_search = search_focus.is_some();
        let member_autosave = matches!(&reason, WorkspaceSave::Automatic)
            && self.member_edit.is_some() && self.rename.is_none() && self.hotkey_edit.is_none();
        if self.pending
            || (self.editing() && !member_autosave)
            || self.review.is_some()
            || (!from_search && (!self.dirty() || !self.open))
            || (from_search && (!self.workspace_ready || self.capture_slot.is_some()))
            || !self.mount.is_current()
        {
            return false;
        }
        let (window, continuation) = match reason {
            WorkspaceSave::Search(window, focus) => {
                if !self.host_current(window, cx) || !focus.is_focused(window) { return false; }
                (Some(window), MultiManagerSaveContinuation::Automatic)
            }
            WorkspaceSave::Manual(window) => {
                if !self.current(window, cx) {
                    return false;
                }
                (Some(window), MultiManagerSaveContinuation::Automatic)
            }
            WorkspaceSave::Automatic => (None, MultiManagerSaveContinuation::Automatic),
            WorkspaceSave::Quit => (None, MultiManagerSaveContinuation::Quit),
            WorkspaceSave::Restart { context, expected_drafts, settings } => {
                (None, MultiManagerSaveContinuation::Restart { context, expected_drafts, settings })
            }
        };
        let manual = window.is_some();
        let notification_window = window.as_ref().map(|window| window.window_handle());
        let Some(permit) = self.admission.admit() else {
            return false;
        };
        let request = if from_search { self.workspace_draft.begin_explicit_save() }
            else { self.workspace_draft.begin_save() };
        let Some(request) = request else {
            return false;
        };
        self.overlays.clear();
        self.geometry_binding = None;
        self.display_bindings = None;
        self.pending = true;
        self.member_autosave_pending = member_autosave;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let lease = Arc::new(AtomicBool::new(true));
        if let Some(window) = window {
            self.operation_lease = Some(lease.clone());
            if !from_search { self.focus.focus(window, cx); }
            let blur = lease.clone();
            self.focus_guard = Some(cx.on_focus_out(search_focus.as_ref().unwrap_or(&self.focus), window, move |_, _, _, _| {
                blur.store(false, Ordering::Release)
            }));
            let active = lease.clone();
            self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    active.store(false, Ordering::Release);
                }
            }));
        }
        let receipt = self.mount.clone();
        let worker_receipt = receipt.clone();
        let revision = request.revision();
        let visibility = self.visibility.clone();
        let native = self.native;
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let root = self.root.clone();
        let task = cx.background_executor().spawn(async move {
            let result = request.execute(|| {
                worker_receipt.is_current()
                    && !admission.is_fenced()
                    && lease.load(Ordering::Acquire)
                    && (!manual
                        || (json_utility::native_host_current(&visibility, host_revision, native, false)
                            && native.is_some_and(|native| {
                                current_foreground_identity() == Some(native.identity)
                            })))
            });
            (permit, result)
        });
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let outcome = weak.update(cx, |view, cx| {
                if !attempt_current(&receipt, &view.mount, attempt, view.attempt)
                    || (!member_autosave && view.workspace_draft.revision() != revision)
                    || !view.workspace_draft.save_current(revision)
                {
                    return None;
                }
                view.pending = false;
                view.member_autosave_pending = false;
                view.operation_lease = None;
                view.focus_guard = None;
                view.activation_guard = None;
                let outcome = match result {
                    Ok(snapshot) => {
                        view.reconnected_bindings = std::mem::take(&mut view.reconnected_bindings)
                            .into_values()
                            .filter_map(|binding| binding.rebase_reconnect(&snapshot))
                            .collect();
                        let unchanged = view.workspace_draft.finish_save(revision, Some(snapshot))?;
                        if unchanged {
                            if let Some(draft) = &mut view.member_edit {
                                draft.expected_row = view.workspace_draft.rows()[draft.row].clone();
                            }
                        }
                        // A newer live member edit keeps its rows and saves against this snapshot.
                        if view.workspace_draft.revision() == revision {
                            view.message = (!manual).then(|| "Workspaces saved.".into());
                        }
                        Ok(())
                    }
                    Err(error) => {
                        view.workspace_draft.finish_save(revision, None)?;
                        let message = format!("Could not save workspaces: {error:#}");
                        view.message = Some(message.clone());
                        if from_search { view.search_feedback(true, cx); }
                        Err(message)
                    }
                };
                view.settle_wait(cx);
                cx.notify();
                Some(outcome)
            });
            drop(permit);
            if manual
                && matches!(&outcome, Ok(Some(Ok(()))))
                && let Some(notification_window) = notification_window
            {
                let _ = notification_window.update(cx, |_, window, app| {
                    let _ = root.update(app, |root, cx| {
                        root.multi_manager_workspace_notification("Saved MultiManager workspaces", window, cx);
                    });
                });
            }
            if !matches!(&outcome, Ok(Some(_)))
                && let MultiManagerSaveContinuation::Restart { settings: Some(settings), .. } = &continuation
            {
                let _ = root.update(cx, |root, cx| {
                    root.finish_multi_manager_restart_save_failure(Some(settings), None, cx);
                });
            }
            if !matches!(continuation, MultiManagerSaveContinuation::Automatic)
                && let Ok(Some(outcome)) = outcome
            {
                let _ = root.update(cx, |root, cx| match outcome {
                    Ok(()) => match continuation {
                        MultiManagerSaveContinuation::Quit => root.request_quit(cx),
                        MultiManagerSaveContinuation::Restart { context, expected_drafts, settings } => {
                            root.resume_restart_after_multi_manager_save(context, expected_drafts, settings, cx);
                        }
                        MultiManagerSaveContinuation::Automatic => {}
                    },
                    Err(message) => {
                        let settings = match &continuation {
                            MultiManagerSaveContinuation::Restart { settings, .. } => settings.as_ref(),
                            _ => None,
                        };
                        root.finish_multi_manager_restart_save_failure(settings, Some(message), cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
        true
    }
    fn retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owns = self.owns_floating_focus(window, cx);
        let focus = self.focus.clone();
        let title_close_focus = self.title_close_focus.clone();
        let collapse_focus = self.collapse_focus.clone();
        let resize_focus = self.resize_focus.clone();
        let root = self.root.clone();
        let entity = cx.entity_id();
        let receipt = self.mount.clone();
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.revoke_operation();
        self.open = false;
        // Binding authority belongs to the workspace session, not its frame.
        // Reopening rechecks committed source bytes and the exact member rows.
        self.overlays.retain(|row| matches!(row.source, OverlaySource::Catalog(_) | OverlaySource::Restore(_)));
        self.owner.retire();
        self.attempt = self.attempt.wrapping_add(1);
        self.pending = false;
        self.member_autosave_pending = false;
        self.workspace_draft.discard();
        self.expansion_overrides.clear();
        self.name
            .update(cx, |name, cx| name.set_value(String::new(), window, cx));
        self.rename = None;
        self.hotkey_edit = None;
        self.member_edit = None;
        self.review = None;
        self.review_epoch = self.review_epoch.wrapping_add(1);
        self.rename_epoch = self.rename_epoch.wrapping_add(1);
        self.settle_wait(cx);
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                let exact_closed = root.multi_manager_view.as_ref().is_some_and(|view| {
                    view.entity_id() == entity
                        && !view.read(cx).open
                        && receipt.matches(&view.read(cx).mount)
                });
                if !exact_closed {
                    return;
                }
                root.floating_workspace
                    .unmount(floating_workspace::FloatingWindowKey::MultiManager);
                let valid = owns
                    && root.root_window.is_some_and(|host| {
                        host.window_id() == window.window_handle().window_id()
                    })
                    && native.is_some_and(|native| {
                        root.native_window == Some(native)
                            && current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(
                                &root.root_visibility,
                                revision,
                                Some(native),
                                false,
                            )
                    })
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && root.action_sheet.is_none()
                    && root.context_favorite_popup.is_none()
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    && window.focused(cx).is_none_or(|current| {
                        focus.contains(&current, window)
                            || title_close_focus.contains(&current, window)
                            || collapse_focus.contains(&current, window)
                            || resize_focus.contains(&current, window)
                    });
                if valid {
                    root.query.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            });
        });
        cx.notify();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx)
            || self.pending
            || self.review.is_some()
            || self.editing()
        {
            return;
        }
        if self.dirty() || self.editing() {
            self.review_epoch = self.review_epoch.wrapping_add(1);
            self.review = Some(Review::Close);
            self.review_cancel.focus(window, cx);
            cx.notify();
        } else {
            self.retire(window, cx);
        }
    }
    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if !self.owns_floating_focus(window, cx) || !self.current(window, cx) {
            return false;
        }
        if !held && !self.pending {
            if self.review.take().is_some() {
                self.review_epoch = self.review_epoch.wrapping_add(1);
                self.settle_wait(cx);
                self.focus.focus(window, cx);
                cx.notify();
            } else if self.member_edit.take().is_some() {
                self.message = None;
                self.adopt_pending_auto_after_edit(cx);
                self.settle_wait(cx);
                self.focus.focus(window, cx);
                cx.notify();
            } else if self.hotkey_edit.is_some() {
                self.finish_hotkey_edit(window, cx);
            } else if self.rename.take().is_some() {
                self.rename_epoch = self.rename_epoch.wrapping_add(1);
                self.settle_wait(cx);
                self.focus.focus(window, cx);
                cx.notify();
            } else {
                self.close(window, cx);
            }
        }
        true
    }
}

impl Drop for MultiManagerView {
    fn drop(&mut self) {
        self.revoke_operation();
        self.owner.retire();
    }
}

#[derive(Clone, Copy)]
enum RowAction {
    Rename,
    Toggle,
    ToggleRotation,
    Up,
    Down,
    Delete,
    Expand,
    Reconnect,
    Capture,
    CaptureMultiple,
    Home,
    Target,
}

impl MultiManagerView {
    fn row_action(
        &mut self,
        action: RowAction,
        index: usize,
        expected: &MmWorkspace,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending
            || self.review.is_some()
            || self.editing()
            || !self.current(window, cx)
            || !row_current(&self.workspace_draft.rows(), index, expected, revision, self.workspace_draft.revision())
        {
            return;
        }
        if matches!(action, RowAction::Rename | RowAction::Toggle | RowAction::ToggleRotation | RowAction::Delete | RowAction::Capture | RowAction::CaptureMultiple)
            || matches!(action, RowAction::Up) && index > 0
            || matches!(action, RowAction::Down) && index + 1 < self.workspace_draft.rows().len()
        {
            self.retire_auto_reconnect();
        }
        match action {
            RowAction::Rename => {
                self.overlays.clear();
                self.rename_epoch = self.rename_epoch.wrapping_add(1);
                self.name.update(cx, |name, cx| {
                    name.set_value(expected.name.clone(), window, cx)
                });
                self.rename = Some((index, expected.clone(), revision));
                self.name.focus_handle(cx).focus(window, cx);
            }
            RowAction::Toggle => {
                self.overlays.clear();
                let disabled = !self.workspace_draft.rows()[index].disabled;
                self.workspace_draft.rows_mut()[index].disabled = disabled;
                self.workspace_edited(cx);
            }
            RowAction::ToggleRotation => {
                self.overlays.clear();
                self.workspace_draft.rows_mut()[index].rotate = !expected.rotate;
                self.workspace_edited(cx);
            }
            RowAction::Up if index > 0 => {
                self.overlays.clear();
                self.workspace_draft.rows_mut().swap(index, index - 1);
                swap_disclosures(&mut self.expansion_overrides, index, index - 1);
                self.workspace_edited(cx);
            }
            RowAction::Down if index + 1 < self.workspace_draft.rows().len() => {
                self.overlays.clear();
                self.workspace_draft.rows_mut().swap(index, index + 1);
                swap_disclosures(&mut self.expansion_overrides, index, index + 1);
                self.workspace_edited(cx);
            }
            RowAction::Delete => {
                self.review_epoch = self.review_epoch.wrapping_add(1);
                self.review = Some(Review::Delete {
                    index,
                    expected: expected.clone(),
                    revision,
                });
                self.review_cancel.focus(window, cx);
            }
            RowAction::Expand => {
                if !self.expansion_overrides.remove(&index) {
                    self.expansion_overrides.insert(index);
                }
            }
            RowAction::Reconnect => self.reconnect(index, expected, revision, window, cx),
            RowAction::Capture => self.capture_window(index, expected, revision, CaptureTarget::One, false, window, cx),
            RowAction::CaptureMultiple => self.capture_window(index, expected, revision, CaptureTarget::Multiple, false, window, cx),
            RowAction::Home => self.move_windows(
                index,
                expected,
                revision,
                checked::Destination::Home,
                window,
                cx,
            ),
            RowAction::Target => self.move_windows(
                index,
                expected,
                revision,
                checked::Destination::Target,
                window,
                cx,
            ),
            _ => {}
        }
        cx.notify();
    }
}

impl Render for MultiManagerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div()
            .id("multi-manager-pane")
            .key_context("MultiManagerPane")
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.owns_floating_focus(window, cx) {
                        let root = view.root.clone();
                        let latched = root
                            .update(cx, |root, _| {
                                let was = root.pane_escape_latched;
                                root.pane_escape_latched = true;
                                was
                            })
                            .unwrap_or(true);
                        if !latched {
                            view.handle_escape(window, cx, false);
                        }
                        cx.stop_propagation();
                    }
                }),
            )
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .w_full()
            .p_2();
        if let Some(message) = &self.message {
            panel = panel.child(Label::new(message.clone()));
        }
        if let Some(error) = &self.binding_error {
            panel = panel.child(Label::new(error.clone()));
        }
        if self.pending {
            panel = panel.child(Label::new("Working…"));
        }
        if let Some(review) = &self.review
            && !matches!(review, Review::DeleteMember { .. } | Review::Reload)
        {
            return self.render_review(panel, review.clone(), cx);
        }
        if let Some(rename) = self.rename.clone() {
            return self.render_rename(panel, rename, cx);
        }
        if let Some(draft) = &self.hotkey_edit {
            return panel.child(self.render_hotkey_edit(draft, cx));
        }
        self.render_workspaces(panel, cx)
    }
}

impl MultiManagerView {
    #[inline(never)]
    fn render_review(&self, mut panel: Stateful<Div>, review: Review, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, confirm_label) = match &review {
            Review::Delete { expected, .. } => (format!("Delete workspace ‘{}’?", expected.name), "Delete"),
            Review::Close => ("Discard the draft and close?".into(), "Discard"),
            Review::DeleteMember { .. } | Review::Reload => return panel,
        };
        let (cancel, confirm) = self.review_buttons(review, confirm_label, cx);
        panel = panel.child(Label::new(label)).child(
            div().flex().gap_2().child(cancel).child(confirm),
        );
        panel
    }

    fn review_buttons(
        &self,
        review: Review,
        confirm_label: &'static str,
        cx: &mut Context<Self>,
    ) -> (Button, Button) {
        let review_epoch = self.review_epoch;
        (
            Button::new("mm-review-cancel")
                .label("Cancel")
                .track_focus(&self.review_cancel)
                .disabled(self.pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.review_epoch == review_epoch
                        && view.review.is_some()
                        && view.current(window, cx)
                        && !view.pending
                    {
                        view.review = None;
                        view.review_epoch = view.review_epoch.wrapping_add(1);
                        view.settle_wait(cx);
                        view.focus.focus(window, cx);
                        cx.notify();
                    }
                })),
            Button::new("mm-review-confirm")
                .label(confirm_label)
                .disabled(self.pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.confirm_review(&review, review_epoch, window, cx);
                })),
        )
    }

    fn confirm_review(
        &mut self,
        review: &Review,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_epoch != epoch || self.review.as_ref() != Some(review)
            || self.pending || !self.current(window, cx)
        {
            return;
        }
        match review {
            Review::Delete { index, expected, revision }
                if row_current(&self.workspace_draft.rows(), *index, expected, *revision, self.workspace_draft.revision()) =>
            {
                self.workspace_draft.rows_mut().remove(*index);
                remove_disclosure(&mut self.expansion_overrides, *index);
            }
            Review::DeleteMember { index, member, expected, revision }
                if row_current(&self.workspace_draft.rows(), *index, expected, *revision, self.workspace_draft.revision()) =>
            {
                self.retire_auto_reconnect();
                let removed = self.workspace_draft.rows_mut()[*index].windows.remove(*member);
                self.capture_identities.retain(|identity| identity.hwnd != removed.hwnd);
            }
            Review::Reload => {
                self.review = None;
                self.review_epoch = self.review_epoch.wrapping_add(1);
                if self.focus.contains_focused(window, cx) {
                    self.focus.focus(window, cx);
                }
                self.load_workspaces(WorkspaceLoad::Reload, cx);
                return;
            }
            Review::Close => {
                self.retire(window, cx);
                return;
            }
            _ => return,
        }
        self.overlays.clear();
        self.workspace_edited(cx);
        self.review = None;
        self.review_epoch = self.review_epoch.wrapping_add(1);
        if self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.settle_wait(cx);
        cx.notify();
    }

    #[inline(never)]
    fn render_rename(&self, mut panel: Stateful<Div>, (index, expected, revision): (usize, MmWorkspace, u64), cx: &mut Context<Self>) -> Stateful<Div> {
        let rename_epoch = self.rename_epoch;
        panel = panel
            .child(Label::new(format!("Rename {}", expected.name)))
            .child(Input::new(&self.name).aria_label("Workspace name"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("mm-rename-apply")
                            .label("Apply")
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.pending
                                    || view.rename_epoch != rename_epoch
                                    || !view.current(window, cx)
                                    || !row_current(
                                        &view.workspace_draft.rows(),
                                        index,
                                        &expected,
                                        revision,
                                        view.workspace_draft.revision(),
                                    )
                                    || !view.rename.as_ref().is_some_and(|(i, row, rev)| {
                                        *i == index && row == &expected && *rev == revision
                                    })
                                {
                                    return;
                                }
                                let name = view.name.read(cx).value().trim().to_owned();
                                if name.is_empty() {
                                    view.message = Some("Enter a workspace name.".into());
                                } else {
                                    view.workspace_draft.rows_mut()[index].name = name;
                                    view.workspace_edited(cx);
                                    view.rename = None;
                                    view.rename_epoch = view.rename_epoch.wrapping_add(1);
                                    view.message = None;
                                    view.focus.focus(window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("mm-rename-cancel")
                            .label("Cancel")
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.rename_epoch == rename_epoch
                                    && view.rename.is_some()
                                    && view.current(window, cx)
                                    && !view.pending
                                {
                                    view.rename = None;
                                    view.rename_epoch = view.rename_epoch.wrapping_add(1);
                                    view.settle_wait(cx);
                                    view.focus.focus(window, cx);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        panel
    }

    fn sync_member_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if (self.pending && !self.member_autosave_pending) || !self.current(window, cx) { return false; }
        let Some(draft) = &self.member_edit else { return false; };
        let row = draft.row;
        let member = draft.member;
        if !member_edit::member_current(
            &self.workspace_draft.rows(), row, &draft.expected_row, member, &draft.expected_row.windows[member],
            draft.revision, self.workspace_draft.revision(),
        )
            || draft.inputs.iter().any(|input| input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
        {
            return false;
        }
        let updated = match draft.result(cx) {
            Ok(updated) => updated,
            Err(error) => {
                self.message = Some(error.into());
                cx.notify();
                return false;
            }
        };
        if self.workspace_draft.rows()[row].windows[member] != updated {
            self.stage_member_update(row, member, updated);
            self.workspace_edited(cx);
            if let Some(draft) = &mut self.member_edit {
                draft.expected_row = self.workspace_draft.rows()[row].clone();
                draft.revision = self.workspace_draft.revision();
            }
        }
        self.message = None;
        cx.notify();
        true
    }

    fn finish_member_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.sync_member_edit(window, cx) { return false; }
        self.member_edit = None;
        self.adopt_pending_auto_after_edit(cx);
        self.settle_wait(cx);
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    #[inline(never)]
    fn render_member_edit_actions(&self, cx: &mut Context<Self>) -> Div {
        let epoch = self.member_edit_epoch;
        div().flex().flex_wrap().gap_2()
            .child(Button::new("mm-member-swap").label("Swap Home/Target").small().on_click(cx.listener(move |view, _, window, cx| {
                if view.member_edit_epoch != epoch || !view.sync_member_edit(window, cx) { return; }
                if let Some(mut draft) = view.member_edit.take() {
                    let result = draft.swap(window, cx);
                    view.member_edit = Some(draft);
                    match result {
                        Ok(()) => { view.sync_member_edit(window, cx); }
                        Err(error) => { view.message = Some(error.into()); cx.notify(); }
                    }
                }
            })))
            .child(Button::new("mm-member-done").label("Done").on_click(cx.listener(move |view, _, window, cx| {
                if view.member_edit_epoch == epoch { view.finish_member_edit(window, cx); }
            })))
    }

    #[inline(never)]
    fn begin_member_edit(
        &mut self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
        revision: u64,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending || self.capture_slot.is_some() || self.review.is_some() || self.editing()
            || !receipt.is_current() || !receipt.matches(&self.mount) || !self.current(window, cx)
            || !row_current(&self.workspace_draft.rows(), index, row, revision, self.workspace_draft.revision())
            || self.root.upgrade().is_none_or(|root| {
                let root = root.read(cx);
                root.multi_manager_paths_uncertain || root.multi_manager_paths.as_ref().is_some_and(|paths| paths.read(cx).blocks_close(cx))
            })
        {
            return false;
        }
        self.member_edit = Some(member_edit::MemberDraft::new(index, row.clone(), revision, member, window, cx));
        self.member_edit_epoch = self.member_edit_epoch.wrapping_add(1);
        self.message = None;
        cx.notify();
        true
    }

    #[inline(never)]
    fn member_number_drag(
        &self,
        index: usize,
        row: Arc<MmWorkspace>,
        member: usize,
        field: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let press = cx.weak_entity();
        let motion = press.clone();
        let release = press.clone();
        let receipt = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let is_member = move |draft: &member_edit::MemberDraft| {
            draft.row == index && draft.member == member
        };
        number_drag_area(
            move |event, window, app| {
                let _ = press.update(app, |view, cx| {
                    if view.member_edit.is_none()
                        && !view.begin_member_edit(index, &row, member, revision, &receipt, window, cx)
                    {
                        return;
                    }
                    if !view.current(window, cx) || !receipt.is_current() || !receipt.matches(&view.mount) {
                        return;
                    }
                    let Some(draft) = view.member_edit.as_mut().filter(|draft| is_member(draft)) else { return; };
                    let input = &draft.inputs[field];
                    if input.focus_handle(cx).is_focused(window) { return; }
                    let Ok(value) = input.read(cx).value().trim().parse::<i32>() else { return; };
                    let limits = if matches!(field, 3 | 4 | 7 | 8) {
                        1.0..=10000.0
                    } else {
                        f64::from(i32::MIN)..=f64::from(i32::MAX)
                    };
                    draft.drag = Some((field, NumberDrag::new(event.position, f64::from(value), 1.0, Precision::Whole, limits)));
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                let _ = motion.update(app, |view, cx| {
                    let admitted = event.pressed_button == Some(MouseButton::Left) && view.current(window, cx);
                    let Some(draft) = view.member_edit.as_mut().filter(|draft| is_member(draft)) else { return; };
                    let Some((active, drag)) = draft.drag.as_mut() else { return; };
                    if *active != field { return; }
                    if !admitted { draft.drag = None; return; }
                    if let Some(value) = drag.update(event.position, inside, event.modifiers.shift, window.scale_factor()) {
                        draft.inputs[field].update(cx, |input, cx| input.set_value((value as i32).to_string(), window, cx));
                        view.sync_member_edit(window, cx);
                    }
                });
            },
            move |event, inside, window, app| {
                let _ = release.update(app, |view, cx| {
                    let current = view.current(window, cx);
                    let Some(draft) = view.member_edit.as_mut().filter(|draft| is_member(draft)) else { return; };
                    if draft.drag.as_ref().is_none_or(|(active, _)| *active != field) { return; }
                    let Some((_, drag)) = draft.drag.take() else { return; };
                    if current && drag.is_click(event.position, inside) {
                        let input = &draft.inputs[field];
                        input.focus_handle(cx).focus(window, cx);
                        input.update(cx, |input, cx| input.select_all(window, cx));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
        )
    }

    #[inline(never)]
    fn render_member_fields(
        &self,
        index: usize,
        row: &Arc<MmWorkspace>,
        member: usize,
        fields: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const LABELS: [&str; 9] = [
            "Alias", "Home X", "Home Y", "Home width", "Home height",
            "Target X", "Target Y", "Target width", "Target height",
        ];
        const PREFIXES: [&str; 9] = ["", "x ", "y ", "w ", "h ", "x ", "y ", "w ", "h "];
        let entry = &row.windows[member];
        let values = [entry.alias.clone()].into_iter()
            .chain(member_edit::displayed(entry.home_rect))
            .chain(member_edit::displayed(entry.target_rect));
        let draft = self.member_edit.as_ref().filter(|draft| draft.row == index && draft.member == member);
        let receipt = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let caption = match fields.start {
            0 => "Alias",
            1 => "Home",
            _ => "Target",
        };
        let mut area = div().id(("mm-member-field-row", fields.start))
            .flex().flex_wrap().items_center().gap_1()
            .child(Label::new(caption).text_size(px(13.0)).w(px(42.0)));
        for (field, (label, value)) in LABELS.into_iter().zip(values).enumerate().skip(fields.start).take(fields.len()) {
            let control = if let Some(draft) = draft {
                Input::new(&draft.inputs[field]).small().aria_label(label).into_any_element()
            } else {
                let row = row.clone();
                let receipt = receipt.clone();
                Button::new(("mm-member-field-activate", field))
                    .label(if value.is_empty() { " ".to_owned() } else { format!("{}{value}", PREFIXES[field]) })
                    .accessibility_label(format!("Edit {label} for window {}", member + 1))
                    .small()
                    .w_full()
                    .disabled(self.pending || self.capture_slot.is_some() || self.editing())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.begin_member_edit(index, &row, member, revision, &receipt, window, cx)
                            && let Some(draft) = &view.member_edit
                        {
                            draft.inputs[field].focus_handle(cx).focus(window, cx);
                        }
                    })).into_any_element()
            };
            let drag = (field != 0 && (draft.is_some() || !self.editing()))
                .then(|| self.member_number_drag(index, row.clone(), member, field, cx));
            let control = div().id(("mm-member-field", field)).relative()
                .child(control).children(drag);
            area = area.child(if field == 0 {
                control.flex_1().min_w(px(100.0))
            } else {
                control.w(px(60.0))
            });
        }
        area
    }

    #[inline(never)]
    fn render_workspaces(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let toolbar = self.render_operation_buttons(cx);
        let toolbar = self.render_window_buttons(toolbar, cx);
        let toolbar = toolbar.child(self.render_recapture_all(cx));
        panel = panel.child(
            toolbar
                .child(self.render_expand_button(cx))
                .children(self.workspace_save_status(cx))
                .child(self.last_hotkey_status(cx)),
        );
        if matches!(self.review, Some(Review::Reload)) {
            let (cancel, confirm) = self.review_buttons(Review::Reload, "Confirm", cx);
            panel = panel.child(
                div().flex().flex_wrap().items_center().gap_1()
                    .child(Label::new("● Reload and discard unsaved changes?")
                        .text_size(px(13.0)).text_color(cx.theme().warning))
                    .child(confirm.small().danger())
                    .child(cancel.small()),
            );
        }
        if self.capture_slot.is_some() {
            let capture_mount = self.mount.clone();
            let capture_attempt = self.attempt;
            panel = panel.child(
                Button::new("mm-capture-cancel")
                    .label("Cancel Capture")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.capture_slot.is_some()
                            && attempt_current(
                                &capture_mount,
                                &view.mount,
                                capture_attempt,
                                view.attempt,
                            )
                        {
                            view.cancel_capture();
                            view.message = Some("Cancelling capture…".into());
                            cx.notify();
                        }
                    })),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new("Workspaces").text_size(px(18.0)))
                .child(Label::new("Capture windows, review bindings, and manage positions.").text_size(px(12.0))),
        );
        if self.workspace_draft.rows().is_empty() && !self.pending {
            panel = panel.child(Label::new("No workspaces."));
        }
        panel.child(WorkspaceCards { view: cx.weak_entity() })
    }

    #[inline(never)]
    fn last_hotkey_status(&self, cx: &App) -> Label {
        let name = self.root.upgrade()
            .and_then(|root| root.read(cx).multi_manager_hotkeys.last_workspace());
        Label::new(format!("● last hotkey: {}", name.as_deref().unwrap_or("none")))
    }

    fn workspace_save_status(&self, cx: &App) -> Option<Div> {
        if self.pending || !self.workspace_ready || !self.workspace_draft.has_snapshot() {
            return None;
        }
        let (text, color) = if self.dirty() {
            ("● dirty", cx.theme().warning)
        } else {
            ("● saved", cx.theme().success)
        };
        Some(div().self_center().text_size(px(14.0)).text_color(color).child(text))
    }

    #[inline(never)]
    fn render_operation_buttons(&self, cx: &mut Context<Self>) -> Div {
        let issued_revision = self.workspace_draft.revision();
        let issued_attempt = self.attempt;
        let issued_overlay_revision = self.overlay_revision;
        let snapshot_available = self.snapshot_available();
        let mount = self.mount.clone();
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("mm-add")
                    .label("Add Workspace")
                    .small()
                    .h(px(28.0))
                    .disabled(self.pending || self.editing() || !self.workspace_draft.has_snapshot())
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current()
                                && mount.matches(&view.mount)
                                && view.workspace_draft.revision() == issued_revision
                                && !view.pending
                                && view.review.is_none()
                                && !view.editing()
                                && view.workspace_draft.has_snapshot()
                                && view.current(window, cx)
                            {
                                view.retire_auto_reconnect();
                                view.workspace_draft.rows_mut().push(MmWorkspace {
                                    id: new_workspace_id(),
                                    name: "New Workspace".into(),
                                    ..Default::default()
                                });
                                view.overlays.clear();
                                view.workspace_edited(cx);
                                cx.notify();
                            }
                        })
                    }),
            )
            .child(
                Button::new("mm-save")
                    .label("Save")
                    .small()
                    .h(px(28.0))
                    .disabled(self.pending || (self.editing() && self.member_edit.is_none()) || !self.dirty())
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current()
                                && mount.matches(&view.mount)
                                && view.workspace_draft.revision() == issued_revision
                            {
                                view.save(window, cx);
                            }
                        })
                    }),
            )
            .child(
                Button::new("mm-reload")
                    .label("Reload")
                    .small()
                    .h(px(28.0))
                    .disabled(self.pending || self.editing())
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current() && mount.matches(&view.mount)
                                && view.workspace_draft.revision() == issued_revision
                            {
                                view.request_reload(ReloadOrigin::Toolbar, window, cx);
                            }
                        })
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("mm-save-hwnd-{:?}-{issued_revision}-{issued_attempt}-{issued_overlay_revision}", cx.entity_id())))
                    .label("Save HWND Snapshot")
                    .small()
                    .h(px(28.0))
                    .track_focus(&self.snapshot_focus)
                    .tab_stop(true)
                    .disabled(!snapshot_available)
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current() && mount.matches(&view.mount)
                                && view.workspace_draft.revision() == issued_revision && view.attempt == issued_attempt
                                && view.overlay_revision == issued_overlay_revision
                            {
                                view.save_binding_snapshot(None, window, cx);
                            }
                        })
                    }),
            )
    }

    #[inline(never)]
    fn render_window_buttons(&self, toolbar: Div, cx: &mut Context<Self>) -> Div {
        let issued_revision = self.workspace_draft.revision();
        let issued_attempt = self.attempt;
        let issued_overlay_revision = self.overlay_revision;
        let all_home_available = self.workspace_ready && !self.pending && !self.dirty()
            && !self.editing() && self.review.is_none() && self.capture_slot.is_none()
            && self.workspace_draft.has_snapshot() && self.workspace_draft.rows().iter().enumerate().any(|(index, row)|
                select_overlay(&self.overlays, index, row, self.workspace_draft.revision()).is_some());
        let mount = self.mount.clone();
        toolbar
            .child(self.render_restore_button(cx))
            .child(
                Button::new("mm-reconnect-windows")
                    .label("Reconnect Windows")
                    .small()
                    .h(px(28.0))
                    .disabled(self.pending || self.dirty() || !self.workspace_draft.has_snapshot())
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current() && mount.matches(&view.mount) && view.workspace_draft.revision() == issued_revision {
                                view.start_catalog(None, None, window, cx);
                            }
                        })
                    }),
            )
            .child(self.render_refresh_titles(cx))
            .child(self.render_refresh_desktops(cx))
            .child(
                Button::new(SharedString::from(format!("mm-all-home-{:?}-{issued_revision}-{issued_attempt}-{issued_overlay_revision}", cx.entity_id())))
                    .label("Send All Home")
                    .small()
                    .h(px(28.0))
                    .track_focus(&self.all_home_focus)
                    .tab_stop(true)
                    .disabled(!all_home_available)
                    .on_click({
                        let mount = mount.clone();
                        cx.listener(move |view, _, window, cx| {
                            if mount.is_current() && mount.matches(&view.mount)
                                && view.workspace_draft.revision() == issued_revision && view.attempt == issued_attempt
                                && view.overlay_revision == issued_overlay_revision {
                                view.move_all_home(None, window, cx);
                            }
                        })
                    }),
            )
    }

    #[inline(never)]
    fn render_restore_button(&self, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let attempt = self.attempt;
        Button::new("mm-restore-hwnd")
            .label("Restore HWND Snapshot")
            .small()
            .h(px(28.0))
            .disabled(!self.toolbar_restore_available())
            .on_click(cx.listener(move |view, _, window, cx| {
                if attempt_current(&mount, &view.mount, attempt, view.attempt)
                    && view.workspace_draft.revision() == revision
                {
                    view.restore_from_toolbar(window, cx);
                }
            }))
    }

    #[inline(never)]
    fn render_expand_button(&self, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let issued_revision = self.workspace_draft.revision();
        Button::new("mm-expand-all")
            .label(if self.all_expanded { "Collapse All" } else { "Expand All" })
            .small()
            .h(px(28.0))
            .disabled(self.pending || self.editing())
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current()
                    && mount.matches(&view.mount)
                    && view.workspace_draft.revision() == issued_revision
                    && view.current(window, cx)
                    && view.review.is_none()
                    && !view.editing()
                {
                    view.all_expanded = !view.all_expanded;
                    view.expansion_overrides.clear();
                    cx.notify();
                }
            }))
    }

    #[inline(never)]
    fn render_recapture_member(
        &self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        let expected = row.clone();
        let revision = self.workspace_draft.revision();
        Button::new(SharedString::from(format!("mm-member-recapture-{index}-{member}")))
            .label("Recapture")
            .accessibility_label(format!("Recapture window {}", member + 1))
            .small()
            .disabled(self.pending || row.disabled || !row.valid || !self.capture_available(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) {
                    view.capture_window(index, &expected, revision, CaptureTarget::Member(member), false, window, cx);
                }
            }))
    }

    #[inline(never)]
    fn append_member_order(
        &self,
        mut actions: Div,
        index: usize,
        expected: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let revision = self.workspace_draft.revision();
        for (direction, label, destination) in [
            ("up", "↑", member.checked_sub(1)),
            ("down", "↓", (member + 1 < expected.windows.len()).then_some(member + 1)),
        ] {
            let mount = self.mount.clone();
            let expected = expected.clone();
            actions = actions.child(
                Button::new(SharedString::from(format!("mm-member-{index}-{member}-{direction}")))
                    .label(label)
                    .accessibility_label(format!("Move window {} {direction}", member + 1))
                    .small()
                    .disabled(self.pending || self.capture_slot.is_some() || destination.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let Some(destination) = destination else { return; };
                        if view.pending || view.capture_slot.is_some() || view.review.is_some()
                            || view.editing() || !mount.is_current() || !mount.matches(&view.mount)
                            || !view.current(window, cx)
                            || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                        {
                            return;
                        }
                        view.retire_auto_reconnect();
                        view.overlays.clear();
                        view.workspace_draft.rows_mut()[index].windows.swap(member, destination);
                        view.workspace_edited(cx);
                        cx.notify();
                    })),
            );
        }
        actions
    }

    #[inline(never)]
    fn render_delete_member(
        &self,
        index: usize,
        expected: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        Button::new(SharedString::from(format!("mm-member-delete-{index}-{member}")))
            .label("Delete")
            .accessibility_label(format!("Delete window {}", member + 1))
            .small()
            .disabled(self.pending || self.capture_slot.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.pending || view.capture_slot.is_some() || view.review.is_some() || view.editing()
                    || !mount.is_current() || !mount.matches(&view.mount) || !view.current(window, cx)
                    || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                {
                    return;
                }
                view.review_epoch = view.review_epoch.wrapping_add(1);
                view.review = Some(Review::DeleteMember {
                    index, member, expected: expected.clone(), revision,
                });
                view.review_cancel.focus(window, cx);
                cx.notify();
            }))
    }

    fn render_swap_member(
        &self,
        index: usize,
        expected: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let entry = &expected.windows[member];
        Button::new("mm-member-swap-idle")
            .label("Swap Home/Target")
            .small()
            .disabled(self.pending || self.capture_slot.is_some() || self.editing()
                || entry.home_rect == entry.target_rect)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.pending || view.capture_slot.is_some() || view.review.is_some() || view.editing()
                    || !mount.is_current() || !mount.matches(&view.mount) || !view.current(window, cx)
                    || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                {
                    return;
                }
                let mut entry = view.workspace_draft.rows()[index].windows[member].clone();
                std::mem::swap(&mut entry.home_rect, &mut entry.target_rect);
                view.stage_member_update(index, member, entry);
                view.workspace_edited(cx);
                cx.notify();
            }))
    }

    #[inline(never)]
    fn render_workspace_checkbox(
        &self,
        index: usize,
        row: &MmWorkspace,
        action: RowAction,
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let expected = row.clone();
        let weak = cx.weak_entity();
        let palette = appearance::current(cx).palette;
        let (id, label, checked) = if matches!(action, RowAction::ToggleRotation) {
            ("workspace-rotate", "Rotate", row.rotate)
        } else {
            ("workspace-disabled", "Disabled", row.disabled)
        };
        Checkbox::new(id)
            .checked(checked)
            .disabled(self.pending || self.editing() || self.review.is_some())
            .accessibility_label(format!("{label} for {}", row.name))
            .on_change(move |_, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) {
                        view.row_action(action, index, &expected, revision, window, cx);
                    }
                });
            })
            .child(div().flex().items_center().gap_1()
                .child(super::multi_manager_paths::preference_indicator(checked, false, palette).size(px(16.0)))
                .child(Label::new(label).text_size(px(13.0))))
    }

    #[inline(never)]
    fn append_workspace_actions(
        &self,
        mut controls: Div,
        index: usize,
        row: &MmWorkspace,
        actions: &[(&str, RowAction)],
        cx: &mut Context<Self>,
    ) -> Div {
        let issued_revision = self.workspace_draft.revision();
        let mount = self.mount.clone();
        for &(label, action) in actions {
            let expected = row.clone();
            let receipt = mount.clone();
            let overlay_ready =
                select_overlay(&self.overlays, index, row, issued_revision).is_some();
            let unavailable = self.pending || self.editing()
                || match action {
                    RowAction::Capture | RowAction::CaptureMultiple => {
                        !self.capture_available(cx)
                            || !self.workspace_draft.has_snapshot()
                            || row.disabled
                            || !row.valid
                            || row.id.is_empty()
                            || self.workspace_draft.rows().iter().filter(|other| other.id == row.id).count() != 1
                    }
                    RowAction::Reconnect => {
                        self.dirty() || !self.workspace_draft.has_snapshot() || row.disabled || !row.valid
                    }
                    RowAction::Home | RowAction::Target => self.dirty() || !overlay_ready,
                    _ => false,
                };
            let accessible = match action {
                RowAction::Up => format!("Move {} up", row.name),
                RowAction::Down => format!("Move {} down", row.name),
                _ => label.to_owned(),
            };
            controls = controls.child(
                Button::new(SharedString::from(format!("mm-{index}-{label}")))
                    .label(label)
                    .accessibility_label(accessible)
                    .small()
                    .h(px(28.0))
                    .when(matches!(action, RowAction::Up | RowAction::Down), |button| {
                        button.w(px(31.0))
                    })
                    .disabled(unavailable)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if receipt.is_current() && receipt.matches(&view.mount) {
                            view.row_action(
                                action,
                                index,
                                &expected,
                                issued_revision,
                                window,
                                cx,
                            );
                        }
                    })),
            );
        }
            controls
        }

        #[inline(never)]
        fn render_cards(&self, cx: &mut Context<Self>) -> Stateful<Div> {
            let issued_revision = self.workspace_draft.revision();
            let mount = self.mount.clone();
            let display_statuses = self.retained_display_statuses();
            let mut hwnd_counts = std::collections::HashMap::new();
            for (index, row) in self.workspace_draft.rows().iter().enumerate() {
                for (member, entry) in row.windows.iter().enumerate() {
                    let hwnd = self.member_native(index, row, member)
                        .map_or(entry.hwnd, |native| native.hwnd);
                    if hwnd != 0 {
                        *hwnd_counts.entry(hwnd).or_insert(0usize) += 1;
                    }
                }
        }
        let mut cards = div()
            .id("mm-workspaces")
            .flex()
            .flex_col()
            .gap_2();
        for (index, row) in self.workspace_draft.rows().iter().enumerate() {
            let expanded = self.all_expanded != self.expansion_overrides.contains(&index);
            let expected = row.clone();
            let disclosure_mount = mount.clone();
            let label = row.display_label();
            let theme = cx.theme();
            let color = if row.disabled {
                theme.warning
            } else if row.valid && row.hotkey.as_ref().is_some_and(|hotkey| hotkey.is_valid()) {
                theme.success
            } else {
                theme.danger
            };
            let focus_ring = theme.ring;
            let mut card = div()
                .id(SharedString::from(format!("mm-card-{index}")))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    gpui_kit::base::Button::new("workspace-disclosure")
                        .flex()
                        .self_start()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .min_h(px(20.0))
                        .text_size(px(14.0))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .focus_visible(move |style| style.border_color(focus_ring))
                        .accessibility_label(format!("{} {label}", if expanded { "Collapse" } else { "Expand" }))
                        .disabled(self.pending || self.editing())
                        .child(if expanded { "▾" } else { "▸" })
                        .child(div().size(px(7.0)).rounded_full().bg(color))
                        .child(div().text_color(color).child(label))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if disclosure_mount.is_current() && disclosure_mount.matches(&view.mount) {
                                view.row_action(RowAction::Expand, index, &expected, issued_revision, window, cx);
                            }
                        })),
                );
            let summary = self.overlays.iter().rev().find(|overlay| {
                overlay_current(overlay, index, row, self.workspace_draft.revision())
            }).map(|overlay| (overlay.bound_count(), match &overlay.source {
                OverlaySource::Restore(_) => "restored",
                _ => "reconnected",
            })).or_else(|| display_statuses.summaries.get(&index).copied());
            if let Some((count, label)) = summary {
                card = card.child(Label::new(format!(
                    "{} of {} windows {}",
                    count, row.windows.len(), label
                )));
            }
            if expanded {
                let mut body = div()
                    .ml(px(9.0))
                    .pl(px(8.0))
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new("Workspace").text_size(px(16.0)));
                let authoring = div().flex().flex_wrap().items_center().gap_1();
                let authoring = self.append_workspace_actions(
                    authoring, index, row, &[("Rename", RowAction::Rename)], cx,
                ).child(self.render_workspace_checkbox(index, row, RowAction::Toggle, cx))
                    .child(self.render_workspace_checkbox(index, row, RowAction::ToggleRotation, cx));
                body = body.child(self.append_workspace_actions(
                    authoring, index, row,
                    &[("↑", RowAction::Up), ("↓", RowAction::Down), ("Delete", RowAction::Delete)], cx,
                ));
                let hotkey_label = row.hotkey.as_ref().map_or_else(
                    || "Hotkey".to_owned(),
                    |hotkey| format!("Hotkey: {}", hotkey.sequence().unwrap_or_default()),
                );
                body = body.child(
                    div().flex().flex_wrap().items_center().gap_1()
                        .child(Label::new(hotkey_label))
                        .child(self.render_edit_hotkey(index, row, cx)),
                );
                body = body.child(self.render_desktop_binding(index, row, cx));
                let operations = [
                    ("Capture Active Window", RowAction::Capture),
                    ("Capture Multiple Windows", RowAction::CaptureMultiple),
                    ("Reconnect", RowAction::Reconnect),
                    ("Move to Home", RowAction::Home),
                    ("Move to Target", RowAction::Target),
                ];
                body = body.child(self.append_workspace_actions(
                    div().flex().flex_wrap().gap_1(), index, row, &operations, cx,
                ));
                let shared_row = Arc::new(row.clone());
                let overlay = self.overlays.iter().rev().find(|overlay| {
                    overlay_current(overlay, index, row, self.workspace_draft.revision())
                });
                for (window_index, entry) in row.windows.iter().enumerate() {
                    let border = cx.theme().border;
                    let native = self.member_display_native(index, row, window_index);
                    let title = self.member_title(native, entry);
                    let captured_title = (title != entry.fallback_title() && !entry.fallback_title().is_empty())
                        .then(|| Label::new(format!("Captured title: {}", entry.fallback_title())));
                    let hwnd = native.map_or(entry.hwnd, |native| native.hwnd);
                    let status = overlay.or_else(|| self.retained_geometry_overlay(index, window_index))
                        .and_then(|overlay| overlay.member_binding_status(window_index))
                        .or_else(|| display_statuses.members.get(&(index, window_index)).copied())
                        .unwrap_or(entry.binding_status);
                    let member = div()
                        .id(SharedString::from(format!("mm-member-{window_index}")))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .border_1()
                        .border_color(border)
                        .rounded(px(4.0))
                        .p_1()
                        .child(Label::new(format!("Window {}", window_index + 1)).text_size(px(16.0)))
                        .child(self.render_member_fields(index, &shared_row, window_index, 0..1, cx))
                        .child(Label::new(format!("HWND: {hwnd}")))
                        .child(member_binding_badge(status, cx))
                        .children(hwnd_counts.get(&hwnd).is_some_and(|count| *count > 1)
                            .then(|| Label::new("⚠ duplicate HWND").text_color(cx.theme().warning)))
                        .child(Label::new("Window metadata").text_size(px(16.0)))
                        .child(Label::new(format!("Title: {title}")))
                        .children(captured_title)
                        .child(Label::new(format!("Class: {}", entry.class_name)))
                        .child(Label::new(format!("Executable: {}", entry.executable)))
                        .children((!entry.process_path.trim().is_empty()).then(|| MemberProcessDisclosure {
                            path: entry.process_path.clone().into(),
                        }))
                        .child(self.render_member_fields(index, &shared_row, window_index, 1..5, cx))
                        .child(self.render_member_fields(index, &shared_row, window_index, 5..9, cx));
                    if self.member_edit.as_ref().is_some_and(|draft| draft.row == index && draft.member == window_index) {
                        body = body.child(member.child(self.render_member_edit_actions(cx)));
                        continue;
                    }
                    let capture = self.append_member_geometry(
                        div().flex().flex_wrap().gap_1(), index, shared_row.clone(), window_index, cx,
                    );
                    let placement = self.append_member_placement(
                        div().flex().flex_wrap().gap_1(), index, shared_row.clone(), window_index, cx,
                    ).child(self.render_recapture_member(index, row, window_index, cx));
                    let authoring = div().flex().flex_wrap().gap_1()
                        .child(self.render_swap_member(index, shared_row.clone(), window_index, cx));
                    let authoring = self.append_member_order(authoring, index, shared_row.clone(), window_index, cx)
                        .child(self.render_delete_member(index, shared_row.clone(), window_index, cx));
                    let confirmation = self.review.as_ref().and_then(|review| {
                        let Review::DeleteMember { index: reviewed_index, member, .. } = review else {
                            return None;
                        };
                        if *reviewed_index != index || *member != window_index {
                            return None;
                        }
                        let (cancel, confirm) = self.review_buttons(review.clone(), "Delete", cx);
                        Some(div().flex().flex_wrap().items_center().gap_1()
                            .child(Label::new("Confirm delete window?").text_color(cx.theme().warning))
                            .child(confirm.small().danger())
                            .child(cancel.small()))
                    });
                    body = body.child(member.child(capture).child(placement).child(authoring).children(confirmation));
                }
                if let Some(bindings) = self.binding_source.as_ref().and_then(|source| source.summary()) {
                    for (binding_index, binding) in bindings.iter().enumerate().filter(|(_, binding)| {
                        multi_launcher::multi_manager::bindings::workspace_index_for_snapshot(
                            &self.workspace_draft.rows(), binding,
                        ) == Some(index)
                    }) {
                        body = body.child(Label::new(format!(
                            "Saved binding snapshot: {} window(s)",
                            binding.windows.len()
                        )).id(("mm-saved-binding", binding_index)));
                        // Unlike the live member controls, saved labels are direct
                        // siblings under the workspace card. Their call site is shared.
                        for (saved_index, saved) in binding.windows.iter().enumerate() {
                            body = body.child(Label::new(format!(
                                "{} · HWND {} · {}",
                                saved.alias.as_deref().unwrap_or(&saved.captured_title),
                                saved.hwnd,
                                saved.executable.as_deref().unwrap_or("unknown executable")
                            )).id(SharedString::from(format!("mm-saved-window-{binding_index}-{saved_index}"))));
                        }
                    }
                }
                card = card.child(body);
            }
            cards = cards.child(card);
        }
        cards
    }
}

#[derive(IntoElement)]
struct WorkspaceCards {
    view: WeakEntity<MultiManagerView>,
}

impl RenderOnce for WorkspaceCards {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.view
            .update(app, |view, cx| view.render_cards(cx).into_any_element())
            .unwrap_or_else(|_| Empty.into_any_element())
    }
}

impl RootWindow {
    pub(super) fn seed_multi_manager_attached_size(&mut self, window: floating_workspace::FloatingWindowKey) {
        let Some(tool) = multi_manager_size_key(window) else { return; };
        let preference = self.utility_size_store.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .preference(tool);
        if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preference {
            self.floating_workspace.seed_preferred_size(window, size);
        }
    }

    pub(super) fn save_multi_manager_attached_size(
        &mut self,
        window: floating_workspace::FloatingWindowKey,
        size: PreferredWindowSize,
        cx: &mut Context<Self>,
    ) {
        let Some(tool) = multi_manager_size_key(window) else { return; };
        let result = self.utility_size_store.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_preferred_size(tool, size);
        match result {
            Ok(_) => self.start_utility_size_ack_poll(cx),
            Err(error) => {
                self.launcher_search_error = Some(format!("Could not save MultiManager attached size: {error}"));
                cx.notify();
            }
        }
    }

    pub(super) fn finish_multi_manager_restart_save_failure(
        &mut self,
        settings: Option<&settings_host::SettingsRestartRequest>,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = settings {
            if !self.settings_host.take_restart_request(request, true) {
                return;
            }
            if self.settings_editor.shell_receipt().is_some_and(|shell| shell.matches_exact(&request.shell)) {
                let message = message.unwrap_or_else(|| "The MultiManager save could not be confirmed.".into());
                self.settings_editor.restart_status = Some(format!(
                    "{message} Review MultiManager and retry the restart."
                ));
                cx.notify();
            }
        } else {
            self.restart_status = message;
            cx.notify();
        }
    }

    pub(super) fn multi_manager_restart_draft(&self, cx: &App) -> Option<(EntityId, u64)> {
        if !self.search_catalog.multi_manager_settings.save_on_exit { return None; }
        if let Some(entity) = self.multi_manager_view.as_ref().filter(|entity| entity.read(cx).open) {
            let view = entity.read(cx);
            return (view.mount.is_current() && view.dirty() && !view.pending && !view.editing() && view.review.is_none())
                .then_some((entity.entity_id(), view.workspace_draft.revision()));
        }
        let owner = self.multi_manager_workspace_draft.as_ref()?;
        let draft = owner.read(cx);
        (draft.dirty() && !draft.busy()).then_some((owner.entity_id(), draft.revision()))
    }

    pub(super) fn hidden_multi_manager_discard_draft(&self, cx: &App) -> Option<(EntityId, u64)> {
        if self.search_catalog.multi_manager_settings.save_on_exit || !self.hidden_multi_manager_draft_allowed(cx) { return None; }
        let owner = self.multi_manager_workspace_draft.as_ref()?;
        let draft = owner.read(cx);
        (draft.dirty() && !draft.busy()).then_some((owner.entity_id(), draft.revision()))
    }

    pub(super) fn discard_hidden_multi_manager_for_exit(&mut self, expected: (EntityId, u64), cx: &mut Context<Self>) -> bool {
        if self.hidden_multi_manager_discard_draft(cx) != Some(expected) { return false; }
        let Some(owner) = &self.multi_manager_workspace_draft else { return false; };
        owner.update(cx, |owner, cx| {
            let discarded = owner.discard_if_current(expected.1);
            if discarded { cx.notify(); }
            discarded
        })
    }

    pub(super) fn confirm_hidden_multi_manager_quit_discard(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(expected) = self.hidden_multi_manager_discard_draft(cx) else { return false; };
        let Some(host) = self.root_window else { return false; };
        if !self.restart_admission.begin_confirmation() { return true; }
        let root = cx.entity().downgrade();
        cx.defer(move |app| {
            let cancelled = root.clone();
            let delivered = host.update(app, |_, window, app| {
                if window.has_active_dialog(app) { return false; }
                window.activate_window();
                let confirm = root.clone();
                let cancel = root.clone();
                let close = root.clone();
                window.open_alert_dialog(app, move |alert, _, _| {
                    let confirm = confirm.clone();
                    let cancel = cancel.clone();
                    let close = close.clone();
                    alert.title(Label::new("Discard MultiManager workspace changes?"))
                        .description(Label::new("Unsaved workspace changes will be discarded before closing Multi Launcher."))
                        .confirm().ok_text("Discard and close").cancel_text("Cancel")
                        .on_ok(move |_, _, app| {
                            let _ = confirm.update(app, |root, cx| {
                                let discarded = root.discard_hidden_multi_manager_for_exit(expected, cx);
                                root.restart_admission.cancel_confirmation();
                                if discarded { root.request_quit(cx); }
                                else { root.restart_status = Some("The MultiManager workspace changed. Confirm again before closing.".into()); cx.notify(); }
                            });
                            true
                        })
                        .on_cancel(move |_, _, app| {
                            let _ = cancel.update(app, |root, cx| { root.restart_admission.cancel_confirmation(); cx.notify(); });
                            true
                        })
                        .on_close(move |_, _, app| {
                            let _ = close.update(app, |root, cx| { root.restart_admission.cancel_confirmation(); cx.notify(); });
                        })
                });
                true
            });
            if !matches!(delivered, Ok(true)) {
                let _ = cancelled.update(app, |root, cx| {
                    root.restart_admission.cancel_confirmation();
                    root.restart_status = Some("Close the active dialog and retry closing Multi Launcher.".into());
                    cx.notify();
                });
            }
        });
        true
    }

    pub(super) fn defer_restart_for_multi_manager_workspace(
        &mut self,
        context: RestartContext,
        expected_drafts: RestartDrafts,
        settings: Option<settings_host::SettingsRestartRequest>,
        cx: &mut Context<Self>,
    ) {
        self.restart_admission.cancel_confirmation();
        let failure_request = settings.clone();
        let started = if let Some(view) = self.multi_manager_view.as_ref().filter(|view| view.read(cx).open) {
            view.update(cx, |view, cx| {
                view.save_workspace(WorkspaceSave::Restart { context, expected_drafts, settings }, cx)
            })
        } else {
            self.start_hidden_multi_manager_save(MultiManagerSaveContinuation::Restart { context, expected_drafts, settings }, cx)
        };
        if started {
            if failure_request.is_none() {
                self.restart_status = Some("Saving MultiManager workspaces before restarting…".into());
                cx.notify();
            }
        } else {
            self.finish_multi_manager_restart_save_failure(
                failure_request.as_ref(),
                Some("MultiManager workspace save could not start. Review the draft before restarting.".into()),
                cx,
            );
        }
    }

    fn resume_restart_after_multi_manager_save(
        &mut self,
        context: RestartContext,
        expected_drafts: RestartDrafts,
        settings: Option<settings_host::SettingsRestartRequest>,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = &settings {
            if !self.settings_host.restart_request_current(request, true) {
                return;
            }
            if !self.settings_restart_shell_current(&request.shell, cx) {
                self.settings_host.take_restart_request(request, true);
                self.settings_editor.restart_status = Some("Settings lost its active window. Activate Settings and retry the restart.".into());
                cx.notify();
                return;
            }
            if !self.restart_admission.begin_confirmation() {
                self.finish_multi_manager_restart_save_failure(
                    Some(request),
                    Some("Another launcher restart request took priority.".into()),
                    cx,
                );
                return;
            }
        }
        if !self.defer_restart_for_multi_manager_bindings(context.clone(), expected_drafts.clone(), settings.clone(), cx)
            && (settings.is_some() || self.restart_admission.begin_confirmation())
        {
            self.finish_restart_confirmation(context, &expected_drafts, settings.as_ref(), cx);
        }
    }

    pub(super) fn start_multi_manager_exit_binding_save(&mut self, cx: &mut Context<Self>) -> bool {
        let started = self.multi_manager_view.as_ref().is_some_and(|view| {
            view.update(cx, |view, cx| view.save_reconnected_bindings(MultiManagerSaveContinuation::Quit, cx))
        });
        if started {
            self.restart_status = Some("Saving MultiManager bindings before closing…".into());
            cx.notify();
        }
        started
    }

    pub(super) fn defer_restart_for_multi_manager_bindings(
        &mut self,
        context: RestartContext,
        expected_drafts: RestartDrafts,
        settings: Option<settings_host::SettingsRestartRequest>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.multi_manager_view.as_ref() else {
            return false;
        };
        if view.read(cx).reconnected_bindings.is_empty() {
            return false;
        }
        self.restart_admission.cancel_confirmation();
        let failure_request = settings.clone();
        let started = view.update(cx, |view, cx| {
            view.save_reconnected_bindings(
                MultiManagerSaveContinuation::Restart { context, expected_drafts, settings },
                cx,
            )
        });
        if started {
            if failure_request.is_none() {
                self.restart_status = Some("Saving MultiManager bindings before restarting…".into());
                cx.notify();
            }
        } else {
            self.finish_multi_manager_restart_save_failure(
                failure_request.as_ref(),
                Some("MultiManager bindings are unresolved. Reopen the workspace and reconcile them before restarting.".into()),
                cx,
            );
        }
        true
    }

    pub(super) fn start_multi_manager_exit_save(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.search_catalog.multi_manager_settings.save_on_exit {
            return false;
        }
        let started = if let Some(view) = self.multi_manager_view.as_ref().filter(|view| view.read(cx).open) {
            view.update(cx, |view, cx| view.save_workspace(WorkspaceSave::Quit, cx))
        } else {
            self.start_hidden_multi_manager_save(MultiManagerSaveContinuation::Quit, cx)
        };
        if started {
            self.restart_status = Some("Saving MultiManager workspaces before closing…".into());
            cx.notify();
        }
        started
    }

    fn start_hidden_multi_manager_save(&mut self, continuation: MultiManagerSaveContinuation, cx: &mut Context<Self>) -> bool {
        if !self.hidden_multi_manager_draft_allowed(cx) { return false; }
        let Some(owner) = self.multi_manager_workspace_draft.clone() else { return false; };
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        owner.update(cx, |owner, cx| owner.start_background_save(root, admission, continuation, cx))
    }

    fn hidden_multi_manager_draft_allowed(&self, cx: &App) -> bool {
        if self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
            || self.plugin_membership_uncertain || self.multi_manager_paths_uncertain
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("MultiManager"))
            || self.multi_manager_view.as_ref().is_some_and(|view| view.read(cx).open || view.read(cx).pending)
            || self.multi_manager_paths.as_ref().is_some_and(|view| view.read(cx).open || view.read(cx).blocks_close(cx))
        { return false; }
        let base = self.search_catalog.multi_manager_settings_path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let path = state::resolve_relative_to(base, &self.search_catalog.multi_manager_settings.workspaces_path);
        self.multi_manager_workspace_draft.as_ref().is_none_or(|owner| owner.read(cx).handle().path() == path)
    }

    /// Acquire the retained draft without presenting the workspace editor.
    /// A caller can observe the owner while its checked initial read settles.
    pub(super) fn prepare_hidden_multi_manager_draft(&mut self, cx: &mut Context<Self>) -> Option<Entity<WorkspaceDraftOwner>> {
        if !self.hidden_multi_manager_draft_allowed(cx) || self.restart_admission.is_fenced() { return None; }
        let owner = self.ensure_multi_manager_workspace_draft(cx)?;
        if !owner.read(cx).handle().has_snapshot() && !owner.read(cx).busy() {
            let admission = self.restart_admission.clone();
            let root = cx.entity().downgrade();
            if !owner.update(cx, |owner, cx| owner.start_background_load(root, admission, cx)) { return None; }
        }
        Some(owner)
    }

    pub(super) fn workspace_binding_basis(&self, cx: &App) -> Option<WorkspaceBindingBasis> {
        if self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
            || self.plugin_membership_uncertain || self.multi_manager_paths_uncertain
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("MultiManager"))
            || self.multi_manager_paths.as_ref().is_some_and(|view| view.read(cx).open || view.read(cx).blocks_close(cx))
            || self.multi_manager_view.as_ref().is_some_and(|view| { let view = view.read(cx); view.pending || view.editing() || view.review.is_some() || view.capture_slot.is_some() || (view.open && !view.workspace_ready) })
        { return None; }
        let owner = self.multi_manager_workspace_draft.as_ref()?;
        let draft = owner.read(cx);
        if draft.busy() { return None; }
        let handle = draft.handle();
        let base = self.search_catalog.multi_manager_settings_path.parent().unwrap_or_else(|| std::path::Path::new("."));
        if handle.path() != state::resolve_relative_to(base, &self.search_catalog.multi_manager_settings.workspaces_path) { return None; }
        Some(WorkspaceBindingBasis { owner: owner.entity_id(), revision: handle.revision(), snapshot: Arc::new(handle.snapshot()?), rows: handle.rows() })
    }

    pub(super) fn refresh_virtual_desktop_workspace_query(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if !super::virtual_desktop_search::workspace_query(&query) { return; }
        let basis = self.workspace_binding_basis(cx);
        if super::virtual_desktop_search::workspace_refresh_ready(&query, self.project_virtual_desktop(&query), basis.is_some(), self.external_launch.is_pending())
            && basis.as_ref().is_some_and(|basis| !self.search_catalog.providers.virtual_desktop.workspace_projection_current(&query, basis)) {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
    }

    pub(super) fn apply_workspace_binding(&mut self, basis: &WorkspaceBindingBasis, id: &str, binding: Option<multi_launcher::virtual_desktop::VirtualDesktopBinding>, cx: &mut Context<Self>) -> Result<(), String> {
        if self.workspace_binding_basis(cx).as_ref() != Some(basis) { return Err("Workspace draft changed; search again.".into()); }
        let owner = self.multi_manager_workspace_draft.as_ref().ok_or("Workspace draft unavailable")?.clone();
        let changed = owner.update(cx, |owner, cx| {
            let handle = owner.handle();
            let changed = handle.stage_desktop_binding(id, binding)?;
            if changed { cx.notify(); }
            Ok::<_, String>(changed)
        })?;
        if changed {
            self.multi_manager_auto.retire();
            if let Some(view) = self.multi_manager_view.as_ref().filter(|view| view.read(cx).open) {
                view.update(cx, |view, cx| { view.retire_auto_reconnect(); view.overlays.clear(); view.workspace_edited(cx); cx.notify(); });
            } else {
                owner.update(cx, |owner, cx| { owner.handle().bump(); cx.notify(); });
                self.schedule_hidden_multi_manager_autosave(cx);
            }
        }
        Ok(())
    }

    pub(super) fn schedule_hidden_multi_manager_autosave(&mut self, cx: &mut Context<Self>) {
        if !self.hidden_multi_manager_draft_allowed(cx) || !self.search_catalog.multi_manager_settings.auto_save { return; }
        let Some(owner) = self.multi_manager_workspace_draft.clone() else { return; };
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        owner.update(cx, |owner, cx| owner.schedule_background_autosave(root, admission, cx));
    }

    pub(super) fn start_auto_multi_manager(&mut self, cx: &mut Context<Self>) {
        self.configure_multi_manager_hotkeys();
        self.multi_manager_hotkeys.start(self.restart_admission.clone());
        let hotkey_wake = self.multi_manager_hotkeys.wake.clone();
        cx.spawn(async move |root, cx| {
            while hotkey_wake.wait().await {
                if root.update(cx, |root, cx| {
                    if let Some(workspace) = &root.multi_manager_view {
                        workspace.update(cx, |_, cx| cx.notify());
                    }
                }).is_err() {
                    break;
                }
            }
        }).detach();
        let settings = &self.search_catalog.multi_manager_settings;
        let base = self.search_catalog.multi_manager_settings_path.parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let path = state::resolve_relative_to(base, &settings.workspaces_path);
        self.multi_manager_auto.start(
            settings.auto_reconnect_on_load
                && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("MultiManager")),
            path, self.restart_admission.clone(),
        );
        let wake = self.multi_manager_auto.wake.clone();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                if root.update(cx, |root, cx| {
                    if let Some(view) = &root.multi_manager_view {
                        view.update(cx, |view, cx| view.adopt_auto_reconnect(cx));
                    }
                }).is_err() {
                    break;
                }
            }
        }).detach();
    }
    pub(super) fn dispatch_multi_manager_operation(
        &mut self,
        query: String,
        action: Action,
        generation: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = workspace_operation(&action) else { return; };
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        if !self.retire_clean_multi_manager_paths(cx) { return; }
        if self.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).busy()) {
            self.launcher_search_error = Some("Wait for the MultiManager workspaces to finish loading or saving.".into());
            cx.notify();
            return;
        }
        let dirty = self.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).dirty());
        if let Some(view) = &self.multi_manager_view {
            let view_state = view.read(cx);
            if view_state.editing() || view_state.review.is_some() || view_state.capture_slot.is_some() || restore_busy(
                view_state.pending,
                view_state.loading,
                view_state.restore_lease.is_some(),
            ) {
                self.launcher_search_error = Some("Finish the current MultiManager edit or operation first.".into());
                cx.notify();
                return;
            }
            view.update(cx, |view, _| view.revoke_restore());
        }
        let launcher_focus = if kind.uses_launcher_focus(dirty) {
            let Some(focus) = window.focused(cx) else { return; };
            Some(focus)
        } else {
            None
        };
        let Some(view) = self.prepare_multi_manager(launcher_focus.is_none(), window, cx) else { return; };
        let queued = view.update(cx, |view, cx| {
            view.queue_restore(
                kind,
                RestoreOrigin::Search { launcher_focus, query, action, generation, index },
                revision,
                native,
                window,
                cx,
            )
        });
        if !queued {
            self.launcher_search_error = Some("Finish the current MultiManager edit or operation first.".into());
            cx.notify();
            return;
        }
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.validate_restore(window, cx));
        });
    }

    pub(super) fn open_multi_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.prepare_multi_manager(true, window, cx);
    }

    fn prepare_multi_manager(
        &mut self, present: bool, window: &mut Window, cx: &mut Context<Self>,
    ) -> Option<Entity<MultiManagerView>> {
        if self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
            || self.plugin_membership_uncertain
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("MultiManager"))
        {
            return None;
        }
        if self.multi_manager_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            !view.open && view.pending
        }) {
            return None;
        }
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self
                .native_window
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            return None;
        }
        if !self.retire_clean_multi_manager_paths(cx) { return None; }
        if self.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).busy()) {
            self.launcher_search_error = Some("Wait for the MultiManager workspaces to finish loading or saving.".into());
            cx.notify();
            return None;
        }
        let auto_save = self.search_catalog.multi_manager_settings.auto_save;
        let view = if let Some(view) = &self.multi_manager_view {
            let view = view.clone();
            view.update(cx, |view, cx| {
                if !view.open {
                    view.auto_save = auto_save;
                    view.open = present;
                    view.mount = view.owner.attach();
                    view.load_workspaces(WorkspaceLoad::Open, cx);
                }
                if present {
                    view.collapsed = false;
                    view.focus_content(window, cx);
                }
            });
            view
        } else {
            let root = cx.entity().downgrade();
            let native = self.native_window;
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let settings = self.search_catalog.multi_manager_settings.clone();
            let settings_path = self.search_catalog.multi_manager_settings_path.clone();
            let auto = self.multi_manager_auto.clone();
            let owner = self.ensure_multi_manager_workspace_draft(cx)?;
            let workspace_draft = owner.read(cx).handle();
            let view = cx.new(|cx| {
                MultiManagerView::new(
                    window,
                    cx,
                    root,
                    native,
                    visibility,
                    admission,
                    &settings,
                    &settings_path,
                    auto,
                    workspace_draft,
                    present,
                )
            });
            if present {
                view.update(cx, |view, cx| view.focus.focus(window, cx));
            }
            self.multi_manager_view = Some(view.clone());
            view
        };
        if !present { return Some(view); }
        let mount = view.read(cx).floating_mount_identity();
        let key = floating_workspace::FloatingWindowKey::MultiManager;
        self.floating_workspace.mount(key, mount);
        self.seed_multi_manager_attached_size(key);
        self.floating_workspace.raise(key);
        cx.notify();
        Some(view)
    }

    fn ensure_multi_manager_workspace_draft(&mut self, cx: &mut Context<Self>) -> Option<Entity<WorkspaceDraftOwner>> {
        let settings_path = &self.search_catalog.multi_manager_settings_path;
        let base = settings_path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let path = state::resolve_relative_to(base, &self.search_catalog.multi_manager_settings.workspaces_path);
        if let Some(owner) = &self.multi_manager_workspace_draft {
            if owner.read(cx).handle().path() == path { return Some(owner.clone()); }
            if owner.read(cx).blocks_close() || self.multi_manager_view.is_some() { return None; }
        }
        let owner = cx.new(|_| WorkspaceDraftOwner::new(path));
        self.multi_manager_workspace_draft = Some(owner.clone());
        Some(owner)
    }

    fn retire_clean_multi_manager_paths(&mut self, cx: &mut Context<Self>) -> bool {
        let path_retirement = if self.multi_manager_paths_uncertain {
            None
        } else {
            self.multi_manager_paths
                .as_ref()
                .map(|view| view.update(cx, |view, cx| view.retire_for_workspace(cx)))
        };
        let ready = !self.multi_manager_paths_uncertain
            && path_retirement.is_none_or(|result| {
                result == super::multi_manager_paths::WorkspaceRetirement::Retired
            });
        if !ready {
            let editor_owns_refusal = !self.multi_manager_paths_uncertain
                && path_retirement
                    == Some(
                        super::multi_manager_paths::WorkspaceRetirement::BlockedWithEditorStatus,
                    );
            if editor_owns_refusal {
                if self.launcher_search_error.as_deref()
                    == Some(super::multi_manager_paths::WORKSPACE_BLOCKED_STATUS)
                {
                    self.launcher_search_error = None;
                    cx.notify();
                }
            } else if self.launcher_search_error.is_none() {
                self.launcher_search_error =
                    Some(super::multi_manager_paths::WORKSPACE_BLOCKED_STATUS.into());
                cx.notify();
            }
        } else {
            if self.launcher_search_error.as_deref()
                == Some(super::multi_manager_paths::WORKSPACE_BLOCKED_STATUS)
            {
                self.launcher_search_error = None;
                cx.notify();
            }
            self.floating_workspace.unmount(super::multi_manager_paths::FLOATING_KEY);
        }
        ready
    }
}

fn member_binding_badge(status: MmBindingStatus, cx: &App) -> Div {
    let theme = cx.theme();
    let (label, color) = match status {
        MmBindingStatus::Bound => ("Bound", theme.success),
        MmBindingStatus::Reconnected => ("Reconnected", theme.success),
        MmBindingStatus::Missing => ("Missing", theme.danger),
        MmBindingStatus::Closed => ("Closed", theme.warning),
        MmBindingStatus::Ambiguous => ("Ambiguous", theme.warning),
        MmBindingStatus::MetadataMismatch => ("Metadata mismatch", theme.danger),
    };
    div().flex().items_center().gap_1()
        .child(div().size(px(7.0)).rounded_full().bg(color))
        .child(Label::new(label).text_color(color))
}

#[derive(IntoElement)]
struct MemberProcessDisclosure {
    path: SharedString,
}

impl RenderOnce for MemberProcessDisclosure {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("mm-member-process-open", cx, |_, _| false);
        let expanded = *state.read(cx);
        div().flex().flex_col().gap_1()
            .child(Button::new("mm-member-process-disclosure")
                .label(if expanded { "▾ Process" } else { "▸ Process" })
                .accessibility_label(if expanded { "Collapse Process" } else { "Expand Process" })
                .small().ghost().self_start()
                .on_click(move |_, window, cx| {
                    state.update(cx, |expanded, _| *expanded = !*expanded);
                    window.refresh();
                }))
            .children(expanded.then(|| {
                div().ml_2().pl_2().border_l_1().border_color(cx.theme().border)
                    .flex().flex_col().gap_1()
                    .child(Label::new("Process").text_size(px(13.0)))
                    .child(Label::new(self.path).text_size(px(13.0)))
            }))
    }
}

fn multi_manager_size_key(window: floating_workspace::FloatingWindowKey) -> Option<UtilityToolKey> {
    let key = match window {
        floating_workspace::FloatingWindowKey::MultiManager => "multi-manager",
        floating_workspace::FloatingWindowKey::MultiManagerPaths => "multi-manager-settings",
        _ => return None,
    };
    UtilityToolKey::parse(key).ok()
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<MultiManagerView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    AttachedFrame { root, view, key, mount, palette, metrics }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<MultiManagerView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, ref key, ref mount, palette, metrics, .. } = self;
        if !root.floating_workspace_mount_is_current(*key, *mount, cx) {
            return None;
        }
        let state = view.read(cx);
        let collapsed = state.collapsed;
        let fitted = root.floating_workspace.fit_client_window(
            *key,
            state.attached_preferred_size(),
            collapsed.then_some(TITLE_HEIGHT),
        )?;
        let title_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Resize,
        )?;
        Some(floating_frame(
            view.clone(),
            *key,
            *mount,
            fitted,
            root.root_scroll.bounds().origin,
            title_capture,
            resize_capture,
            palette,
            metrics,
            window,
            cx,
        ))
    }
}

fn floating_frame(
    view: Entity<MultiManagerView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: gpui::Point<gpui::Pixels>,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let collapsed = view.read(cx).collapsed;
    let resize_focus = view.read(cx).resize_focus_handle();
    let pane_focus = view.read(cx).pane_focus_handle();
    let body_scroll = view.read(cx).floating_body_scroll_handle();
    let title_payload = super::FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: if collapsed { fitted.drag_visible_size() } else { fitted },
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = super::FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let (collapse_button, close_button) = view.update(cx, |view, cx| {
        (view.collapse_button(mount, cx), view.floating_close_button(key, mount, cx))
    });
    let focused = view.read(cx).owns_floating_focus(window, cx);
    let title_bar = div()
        .id("multi-manager-floating-titlebar")
        .role(Role::Group)
        .aria_label("MultiManager title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(collapse_button)
        .child(
            div()
                .id("multi-manager-floating-drag-region")
                .role(Role::Group)
                .aria_label("MultiManager title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("MultiManager").text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("multi-manager-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize MultiManager window")
        .key_context("MultiManagerPane")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(
                    &resize_mouse_down,
                    event.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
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
        }))
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    floating_workspace::floating_frame(
        SharedString::from("multi-manager-floating-frame"),
        "MultiManager workspace floating window",
        fitted.relative_to(workspace_origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        div()
            .id("multi-manager-floating-content")
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .children((!collapsed).then(||
                div()
                    .id("multi-manager-floating-body-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&body_scroll)
                    .child(view.clone())
                    .vertical_scrollbar(&body_scroll)
            ))
            .children((!collapsed).then_some(resize_handle)),
    )
    .track_focus(&pane_focus)
    .key_context("MultiManagerPane")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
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
        move |root, event: &DragMoveEvent<super::FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(
                key,
                &payload,
                event.event.position,
                cx,
            );
        },
    ))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        OverlaySource, PlacementOverlay, attempt_current, binding_receipts, current_provider, discard_draft,
        focus_out_revokes, overlay_current, overlay_has_live_identity, replace_restore_entries,
        restore_busy, row_current, select_overlay,
    };
    use multi_launcher::multi_manager::model::MmWorkspace;
    use multi_launcher::multi_manager::{checked, store};
    use multi_launcher::plugin::Plugin;
    use std::collections::HashSet;
    use std::sync::Arc;
    #[test]
    fn workspace_reload_delayed_search_result_requires_current_query_and_focus() {
        for (query, focused, accepted) in [
            ("mm save", true, false),
            ("mm reload", false, false),
            ("mm reload", true, true),
        ] {
            let mut pending = true;
            let mut loading = true;
            let mut state = ("original draft", "live bindings");
            let delayed = ("disk draft", "disk bindings");
            let result = super::finish_workspace_load(
                &mut pending, &mut loading, query == "mm reload" && focused, delayed,
            );
            if let Some(loaded) = result { state = loaded; }
            assert!(!pending && !loading);
            assert_eq!(result.is_some(), accepted);
            assert_eq!(state, if accepted { delayed } else { ("original draft", "live bindings") });
        }
    }

    #[test]
    fn workspace_reload_notice_requires_current_complete_explicit_load() {
        use super::WorkspaceLoad::{Open, Reload};
        assert_eq!(Reload.success_notice(true, true, true, true), Some("Reloaded MultiManager workspaces"));
        assert_eq!(Open.success_notice(true, true, true, true), None);
        assert_eq!(Reload.success_notice(false, true, true, true), None);
        assert_eq!(Reload.success_notice(true, false, true, true), None);
        assert_eq!(Reload.success_notice(true, true, false, true), None);
        assert_eq!(Reload.success_notice(true, true, true, false), None);
    }

    #[test]
    fn workspace_disclosure_follows_moves_and_deletions_under_both_defaults() {
        for all_expanded in [false, true] {
            let mut overrides = HashSet::from([0, 2, 4]);
            let expanded = |set: &HashSet<usize>, index: usize| all_expanded != set.contains(&index);
            super::swap_disclosures(&mut overrides, 2, 1);
            assert_eq!(overrides, HashSet::from([0, 1, 4]));
            assert_eq!(expanded(&overrides, 1), !all_expanded);
            assert_eq!(expanded(&overrides, 2), all_expanded);
            super::swap_disclosures(&mut overrides, 0, 1);
            assert_eq!(overrides, HashSet::from([0, 1, 4]));
            super::swap_disclosures(&mut overrides, 1, 2);
            assert_eq!(overrides, HashSet::from([0, 2, 4]));
            super::remove_disclosure(&mut overrides, 2);
            assert_eq!(overrides, HashSet::from([0, 3]));
            super::remove_disclosure(&mut overrides, 1);
            assert_eq!(overrides, HashSet::from([0, 2]));
            assert_eq!(expanded(&overrides, 2), !all_expanded);
            assert_eq!(expanded(&overrides, 3), all_expanded);
        }
    }

    #[test]
    fn stock_bare_provider_rejects_forged_disabled_and_typed_actions() {
        let stock = multi_launcher::plugins::multi_manager::MultiManagerPlugin.search("mm");
        let action = stock
            .into_iter()
            .find(|row| row.action == "mm:open")
            .unwrap();
        assert!(current_provider("MM", &action, None, None));
        assert!(!current_provider("mm settings", &action, None, None));
        assert!(!current_provider(
            "mm",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let mut forged = action;
        forged.args = Some("other".into());
        assert!(!current_provider("mm", &forged, None, None));
    }
    #[test]
    fn restore_provider_requires_exact_stock_action_and_enabled_search() {
        let action =
            multi_launcher::multi_manager::commands::search_mm_commands("mm restore bindings")
                .into_iter()
                .find(|row| row.action == "mm:restore-bindings")
                .unwrap();
        assert!(current_provider("mm restore bindings", &action, None, None));
        assert!(current_provider("mm restore", &action, None, None));
        assert!(!current_provider(
            "mm restore bindings",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let mut forged = action;
        forged.label.push('!');
        assert!(!current_provider(
            "mm restore bindings",
            &forged,
            None,
            None
        ));
    }

    #[test]
    fn settings_provider_requires_exact_stock_action() {
        let action = multi_launcher::multi_manager::commands::search_mm_commands("mm settings").into_iter().find(|row| row.action == "mm:settings").unwrap();
        assert!(current_provider("mm settings", &action, None, None));
        assert!(current_provider("mm", &action, None, None));
        assert!(!current_provider("mm settings", &action, Some(&HashSet::new()), None));
    }
    #[test]
    fn multi_manager_search_binding_commands_preserve_launcher_focus() {
        use super::WorkspaceOperationKind::*;
        for (query, kind) in [
            ("mm reconnect", CatalogReconnect),
            ("mm restore bindings", RestoreBindings),
            ("mm save bindings", SaveBindings),
            ("mm send all home", SendAllHome),
        ] {
            let action = multi_launcher::multi_manager::commands::search_mm_commands(query).remove(0);
            assert!(current_provider(query, &action, None, None));
            assert_eq!(super::workspace_operation(&action), Some(kind));
            assert!(kind.uses_launcher_focus(false));
        }
        assert!(!RecaptureAll.uses_launcher_focus(false));
    }

    #[test]
    fn multi_manager_search_save_and_clean_reload_keep_launcher_focus() {
        use super::WorkspaceOperationKind::*;
        for (query, kind) in [("mm save", Save), ("mm reload", Reload)] {
            let action = multi_launcher::multi_manager::commands::search_mm_commands(query).remove(0);
            assert!(current_provider(query, &action, None, None));
            assert_eq!(super::workspace_operation(&action), Some(kind));
            assert!(kind.uses_launcher_focus(false));
        }
        assert!(Save.uses_launcher_focus(true));
        assert!(!Reload.uses_launcher_focus(true));
        assert!(!RecaptureAll.uses_launcher_focus(true));
    }

    #[test]
    fn multi_manager_search_reconnect_resumes_only_exact_catalog_after_reopen() {
        use multi_launcher::multi_manager::win::EnumeratedWindow;
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        struct Live;
        impl checked::ReconnectBackend for Live {
            fn enumerate(&self) -> anyhow::Result<Vec<(EnumeratedWindow, WindowSwitchIdentity)>> {
                Ok(vec![(EnumeratedWindow {
                    hwnd: 42, title: "Fixture".into(), executable: "fixture.exe".into(),
                    class_name: "Fixture".into(), process_path: String::new(),
                    rect: multi_launcher::multi_manager::model::MmRect { x: 0, y: 0, w: 320, h: 240 },
                }, WindowSwitchIdentity {
                    native: WindowNativeIdentity { hwnd: 42, pid: 73, tid: 81 },
                    descriptor: WindowTargetIdentity { hwnd: 42, pid: 73, executable: Some("fixture.exe".into()),
                        class_name: Some("Fixture".into()), process_path: None },
                })])
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        let seed = r#"[{"name":"Saved","windows":[{"title":"Fixture","executable":"fixture.exe"}]}]"#;
        std::fs::write(&path, seed).unwrap();
        let source = store::load_checked_workspaces(&path, || true).unwrap();
        let plan = Arc::new(checked::reconnect_catalog_checked(&source, || true, &Live).unwrap());
        let overlay = PlacementOverlay { index: 0, revision: 1, expected: source.workspaces()[0].clone(), source: OverlaySource::Catalog(plan) };
        let reopened = super::reopen_snapshot(Some(source.clone()), store::load_checked_workspaces(&path, || true).unwrap());
        assert_eq!(source.workspaces(), reopened.workspaces());
        let resumed = super::resume_binding(overlay.clone(), &reopened, None, 2).unwrap();
        assert_eq!(resumed.bound_count(), 1);
        assert!(binding_receipts(&reopened, None, reopened.workspaces(), &[resumed], 2).is_some());
        std::fs::write(&path, format!("{seed} ")).unwrap();
        let changed = super::reopen_snapshot(Some(source), store::load_checked_workspaces(&path, || true).unwrap());
        assert!(super::resume_binding(overlay, &changed, None, 3).is_none());
    }

    #[test]
    fn reconnect_provider_requires_exact_stock_action() {
        let action = multi_launcher::multi_manager::commands::search_mm_commands("mm reconnect").into_iter().find(|row| row.action == "mm:reconnect").unwrap();
        assert!(current_provider("mm reconnect", &action, None, None));
        assert!(current_provider("mm", &action, None, None));
        assert!(!current_provider("mm reconnect", &action, Some(&HashSet::new()), None));
        assert_eq!(super::workspace_operation(&action), Some(super::WorkspaceOperationKind::CatalogReconnect));
        let restore = multi_launcher::multi_manager::commands::search_mm_commands("mm restore bindings").into_iter().find(|row| row.action == "mm:restore-bindings").unwrap();
        assert_eq!(super::workspace_operation(&restore), Some(super::WorkspaceOperationKind::RestoreBindings));
        let mut forged = action; forged.args = Some("other".into());
        assert_eq!(super::workspace_operation(&forged), None);
    }
    #[test]
    fn duplicate_id_rows_require_exact_ordinal_revision_and_record() {
        let a = MmWorkspace {
            id: "same".into(),
            name: "A".into(),
            ..Default::default()
        };
        let b = MmWorkspace {
            id: "same".into(),
            name: "B".into(),
            ..Default::default()
        };
        let rows = vec![a.clone(), b.clone()];
        assert!(row_current(&rows, 0, &a, 2, 2));
        assert!(!row_current(&rows, 1, &a, 2, 2));
        assert!(!row_current(&rows, 0, &a, 2, 3));
        assert!(!row_current(&[b, a.clone()], 0, &a, 2, 2));
    }
    #[test]
    fn stale_acknowledgement_cannot_apply_to_new_mount_or_attempt() {
        let owner = super::super::utility_mount::MountOwner::default();
        let issued = owner.attach();
        assert!(attempt_current(&issued, &issued, 3, 3));
        assert!(!attempt_current(&issued, &issued, 3, 4));
        owner.retire();
        let current = owner.attach();
        assert!(!attempt_current(&issued, &current, 3, 3));
    }

    #[test]
    fn placement_focus_lease_rejects_local_ownership_but_allows_external_transfer() {
        assert!(focus_out_revokes(false, true));
        assert!(focus_out_revokes(false, false));
        assert!(focus_out_revokes(true, true));
        assert!(!focus_out_revokes(true, false));
    }

    #[test]
    fn placement_overlay_is_bound_to_exact_workspace_and_revision() {
        let row = MmWorkspace {
            id: "same".into(),
            name: "Workspace".into(),
            ..Default::default()
        };
        let overlay = PlacementOverlay {
            index: 2,
            revision: 4,
            expected: row.clone(),
            source: OverlaySource::Reconnect(
                multi_launcher::multi_manager::checked::ReconnectedWorkspace {
                    workspace: row.clone(),
                    identities: Default::default(),
                    summary: Default::default(),
                },
            ),
        };
        assert!(overlay_current(&overlay, 2, &row, 4));
        assert!(!overlay_current(&overlay, 1, &row, 4));
        assert!(!overlay_current(&overlay, 2, &row, 5));
        let mut changed = row;
        changed.name.push('!');
        assert!(!overlay_current(&overlay, 2, &changed, 4));
    }

    #[test]
    fn binding_snapshot_selection_requires_current_row_and_revision() {
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let dir = tempfile::tempdir().unwrap();
        let workspace_path = dir.path().join("workspaces.json");
        let binding_path = dir.path().join("bindings.json");
        let row = MmWorkspace {
            id: "one".into(), name: "One".into(),
            windows: vec![multi_launcher::multi_manager::model::MmWindow {
                captured_title: "Editor".into(), executable: "editor.exe".into(), ..Default::default()
            }], ..Default::default()
        };
        std::fs::write(&workspace_path, serde_json::to_vec(&[row]).unwrap()).unwrap();
        let snapshot = store::load_checked_workspaces(&workspace_path, || true).unwrap();
        let source = checked::load_checked_binding_source(&binding_path, || true).unwrap();
        let expected = snapshot.workspaces()[0].clone();
        let mut connected = expected.clone();
        connected.windows[0].mark_bound(42);
        let native = WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 };
        let identity = WindowSwitchIdentity { native, descriptor: WindowTargetIdentity { hwnd: 42, pid: 7, executable: Some("editor.exe".into()), process_path: None, class_name: None } };
        let overlay = PlacementOverlay { index: 0, revision: 3, expected: expected.clone(), source: OverlaySource::Reconnect(checked::ReconnectedWorkspace {
            workspace: connected, identities: [(0, identity)].into_iter().collect(), summary: Default::default(),
        }) };
        assert!(binding_receipts(&snapshot, Some(&source), std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 3).is_some());
        assert!(binding_receipts(&snapshot, None, std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 3).is_some());
        assert!(binding_receipts(&snapshot, Some(&source), std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 4).is_none());
        let mut changed = expected; changed.name.push('!');
        assert!(binding_receipts(&snapshot, Some(&source), &[changed], &[overlay], 3).is_none());
    }

    #[test]
    fn binding_snapshot_selection_rejects_restore_with_old_binding_bytes() {
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        use multi_launcher::multi_manager::win::EnumeratedWindow;
        struct Observer(WindowSwitchIdentity);
        impl checked::RestoreObserver for Observer {
            fn observe(&self, hwnd: usize) -> Option<(EnumeratedWindow, WindowSwitchIdentity)> {
                Some((EnumeratedWindow { hwnd, title: "Editor".into(), executable: "editor.exe".into(), process_path: "C:\\editor.exe".into(), class_name: "Editor".into(), rect: multi_launcher::multi_manager::model::MmRect { x: 0, y: 0, w: 100, h: 100 } }, self.0.clone()))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let workspace_path = dir.path().join("workspaces.json");
        let binding_path = dir.path().join("bindings.json");
        let row = MmWorkspace { id: "one".into(), name: "One".into(), windows: vec![multi_launcher::multi_manager::model::MmWindow {
            captured_title: "Editor".into(), executable: "editor.exe".into(), process_path: "C:\\editor.exe".into(), class_name: "Editor".into(), ..Default::default()
        }], ..Default::default() };
        let mut sibling = row.clone();
        sibling.id = "two".into();
        sibling.name = "Two".into();
        std::fs::write(&workspace_path, serde_json::to_vec(&[row, sibling]).unwrap()).unwrap();
        let source = store::load_checked_workspaces(&workspace_path, || true).unwrap();
        let binding = multi_launcher::multi_manager::bindings::WorkspaceBindingSnapshot { workspace_id: Some("one".into()), workspace_name: "One".into(), windows: vec![multi_launcher::multi_manager::bindings::WindowBindingSnapshot {
            window_id: 0, window_index: 0, captured_title: "Editor".into(), hwnd: 42,
            executable: Some("editor.exe".into()), process_path: Some("C:\\editor.exe".into()), class_name: Some("Editor".into()), ..Default::default()
        }] };
        let bytes = serde_json::to_vec(&[binding]).unwrap();
        std::fs::write(&binding_path, &bytes).unwrap();
        let old = checked::load_checked_binding_source(&binding_path, || true).unwrap();
        let pid = std::process::id().wrapping_add(1).max(1);
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid, tid: 8 }, descriptor: WindowTargetIdentity { hwnd: 42, pid, executable: Some("editor.exe".into()), process_path: Some("C:\\editor.exe".into()), class_name: Some("Editor".into()) } };
        let plan = Arc::new(checked::restore_checked(&source, &binding_path, || true, &Observer(identity.clone())).unwrap());
        let expected = source.workspaces()[0].clone();
        let overlay = PlacementOverlay { index: 0, revision: 1, expected: expected.clone(), source: OverlaySource::Restore(plan) };
        assert!(binding_receipts(&source, Some(&old), std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 1).is_some());
        assert!(binding_receipts(&source, None, std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 1).is_none());
        let mut changed = bytes; changed.push(b' ');
        std::fs::write(&binding_path, changed).unwrap();
        let newer = checked::load_checked_binding_source(&binding_path, || true).unwrap();
        assert!(binding_receipts(&source, Some(&newer), std::slice::from_ref(&expected), std::slice::from_ref(&overlay), 1).is_none());
        let fresh = Arc::new(checked::restore_checked(&source, &binding_path, || true, &Observer(identity.clone())).unwrap());
        let fresh_basis = fresh.binding_source();
        let fresh_overlay = PlacementOverlay { source: OverlaySource::Restore(fresh.clone()), ..overlay };
        let sibling = source.workspaces()[1].clone();
        let mut connected = sibling.clone();
        connected.windows[0].mark_bound(43);
        let mut sibling_identity = identity;
        sibling_identity.native.hwnd = 43;
        sibling_identity.descriptor.hwnd = 43;
        let reconnect = PlacementOverlay { index: 1, revision: 1, expected: sibling.clone(), source: OverlaySource::Reconnect(checked::ReconnectedWorkspace {
            workspace: connected, identities: [(0, sibling_identity)].into_iter().collect(), summary: Default::default(),
        }) };
        assert!(binding_receipts(&source, Some(&fresh_basis), &[expected, sibling], &[fresh_overlay, reconnect], 1).is_some());
        std::fs::write(&binding_path, b"[]").unwrap();
        let changed_again = checked::load_checked_binding_source(&binding_path, || true).unwrap();
        assert!(!fresh.matches_binding_source(&changed_again));
    }

    #[test]
    fn startup_overlay_loses_authority_without_retiring_manual_overlay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        std::fs::write(&path, br#"[{"id":"one","name":"Saved"}]"#).unwrap();
        let snapshot = store::load_checked_workspaces(&path, || true).unwrap();
        let plan = Arc::new(checked::reconnect_catalog_checked(&snapshot, || true, &checked::NativeReconnect).unwrap());
        let row = snapshot.workspaces()[0].clone();
        let owner = Arc::new(super::super::multi_manager_auto::Owner::default());
        let startup = PlacementOverlay { index: 0, revision: 1, expected: row.clone(), source: OverlaySource::Startup(plan.clone(), owner.clone()) };
        let manual = PlacementOverlay { index: 0, revision: 1, expected: row.clone(), source: OverlaySource::Catalog(plan) };
        assert!(overlay_current(&startup, 0, &row, 1));
        owner.retire();
        assert!(!overlay_current(&startup, 0, &row, 1));
        assert!(overlay_current(&manual, 0, &row, 1));
    }

    #[test]
    fn restore_replaces_only_prior_restore_entries_even_when_empty_or_partial() {
        #[derive(Debug, PartialEq)]
        enum Entry {
            Reconnect(u8),
            Restore(u8),
        }
        let mut entries = vec![Entry::Reconnect(1), Entry::Restore(1), Entry::Restore(2)];
        replace_restore_entries(&mut entries, vec![Entry::Restore(3)], |entry| {
            matches!(entry, Entry::Restore(_))
        });
        assert_eq!(entries, vec![Entry::Reconnect(1), Entry::Restore(3)]);
        replace_restore_entries(&mut entries, Vec::new(), |entry| {
            matches!(entry, Entry::Restore(_))
        });
        assert_eq!(entries, vec![Entry::Reconnect(1)]);
    }

    #[test]
    fn restore_busy_preserves_admitted_work_and_allows_first_reopen_load() {
        assert!(!restore_busy(true, true, false));
        assert!(restore_busy(true, true, true));
        assert!(restore_busy(true, false, false));
        assert!(!restore_busy(false, false, false));
    }

    #[test]
    fn capture_duplicate_uses_live_overlay_from_another_workspace() {
        use multi_launcher::window_catalog::{
            WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity,
        };
        let first = MmWorkspace {
            id: "first".into(),
            ..Default::default()
        };
        let second = MmWorkspace {
            id: "second".into(),
            ..Default::default()
        };
        let descriptor = WindowDescriptor {
            title: "Target".into(),
            hwnd: 42,
            pid: 9,
            executable: None,
            process_path: None,
            class_name: None,
        };
        let native = WindowNativeIdentity {
            hwnd: 42,
            pid: 9,
            tid: 3,
        };
        let identity = WindowSwitchIdentity {
            native,
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor),
        };
        let overlay = PlacementOverlay {
            index: 0,
            revision: 4,
            expected: first.clone(),
            source: OverlaySource::Reconnect(
                multi_launcher::multi_manager::checked::ReconnectedWorkspace {
                    workspace: first.clone(),
                    identities: [(0, identity)].into_iter().collect(),
                    summary: Default::default(),
                },
            ),
        };
        let mut empty = overlay.clone();
        if let OverlaySource::Reconnect(ref mut reconnect) = empty.source {
            reconnect.identities.clear();
        }
        let choices = vec![overlay.clone(), empty];
        assert!(std::ptr::eq(
            select_overlay(&choices, 0, &first, 4).unwrap(),
            &choices[0]
        ));
        assert!(select_overlay(&choices[1..], 0, &first, 4).is_none());
        let rows = vec![first, second];
        assert!(overlay_has_live_identity(
            std::slice::from_ref(&overlay),
            &rows,
            4,
            native,
            |_| true
        ));
        assert!(!overlay_has_live_identity(
            std::slice::from_ref(&overlay),
            &rows,
            5,
            native,
            |_| true
        ));
        assert!(!overlay_has_live_identity(
            std::slice::from_ref(&overlay),
            &rows,
            4,
            native,
            |_| false
        ));
    }

    #[test]
    fn terminal_discard_restores_last_committed_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        std::fs::write(&path, br#"[{"id":"one","name":"Saved"}]"#).unwrap();
        let snapshot =
            multi_launcher::multi_manager::store::load_checked_workspaces(&path, || true).unwrap();
        let mut rows = snapshot.workspaces().to_vec();
        rows[0].name = "Discarded".into();
        discard_draft(&mut rows, Some(&snapshot));
        assert_eq!(rows[0].name, "Saved");
        discard_draft(&mut rows, None);
        assert!(rows.is_empty());
    }
}
