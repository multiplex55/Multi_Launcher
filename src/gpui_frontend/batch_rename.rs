//! Attached, read-only Batch Renamer. Only the shared scanner can issue a
//! verified snapshot, and only the shared rule engine computes proposed paths.
use super::*;
mod folder_tree;
mod jump;
mod rule_chooser;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    batch_rename::{
        CaseConversion, EntryInclusion, ExplicitDirectoryRoot, ExtensionPolicy, PreviewReadiness, PreviewRowStatus,
        RenameRule, RenameRuleSet, RulesRevision, SnapshotEntryKind, SnapshotEntryRef,
        SnapshotError,
    },
    commands::BatchRenameCommand,
    file_operations::{
        RenameScanCoordinator, RenameScanGeneration, RenameScanResult, RenameScanStatus,
        RenameScanTicket, ScanAcceptanceError, VerifiedRenamePreview, VerifiedRenameSnapshot,
        VerifiedRenamePlan, RenameRuntimeSnapshot,
    },
    plugin::Plugin,
    plugins::batch_rename::BatchRenamePlugin,
};

pub(super) type CoordinatorSlot = Arc<Mutex<Option<RenameScanCoordinator>>>;

pub(super) fn start_coordinator(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    activity: multi_launcher::activity::ActivityCenter,
) -> CoordinatorSlot {
    let coordinator = RenameScanCoordinator::new_with_journal(
        root.path().join(multi_launcher::batch_rename_transaction::RECOVERY_JOURNAL_FILE),
    ).map(|mut coordinator| {
        coordinator.attach_activity_center(activity);
        coordinator
    }).map_err(|error| tracing::error!(%error, "Cannot start Batch Renamer"));
    Arc::new(Mutex::new(coordinator.ok()))
}

pub(super) fn shutdown_coordinator(slot: &CoordinatorSlot) {
    let drain = |slot: &CoordinatorSlot| {
        let coordinator = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(coordinator) = coordinator
            && let Err(error) = coordinator.shutdown()
        {
            tracing::error!(%error, "Batch Renamer shutdown failed");
        }
    };
    let worker_slot = slot.clone();
    match std::thread::Builder::new().name("batch-rename-drain".into())
        .spawn(move || drain(&worker_slot))
    {
        Ok(worker) => {
            if worker.join().is_err() {
                tracing::error!("Batch Renamer shutdown thread panicked");
            }
        }
        Err(error) => {
            tracing::error!(%error, "Cannot start Batch Renamer shutdown thread");
            drain(slot);
        }
    }
}

fn runtime(slot: &CoordinatorSlot) -> RenameRuntimeSnapshot {
    slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref().map(RenameScanCoordinator::runtime_snapshot).unwrap_or_else(|| RenameRuntimeSnapshot {
            journal_error: Some("The rename worker is unavailable.".into()),
            ..Default::default()
        })
}

fn blocks_apply(status: multi_launcher::batch_rename_transaction::RenameTransactionStatus) -> bool {
    use multi_launcher::batch_rename_transaction::RenameTransactionStatus;
    matches!(status, RenameTransactionStatus::Applying | RenameTransactionStatus::Undoing
        | RenameTransactionStatus::RecoveryRequired)
}

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::BatchRename;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 520.,
    height: 360.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1060.,
    height: 740.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::BatchRename(BatchRenameCommand::Open))
    ) && search_providers::search_routed(
        [&BatchRenamePlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == "batch_rename" && current == *action)
}

type EntryUpdate = (SnapshotEntryRef, Option<bool>, Option<EntryInclusion>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuleKind {
    Prefix,
    Suffix,
    Number,
    LiteralReplace,
    RegexReplace,
    Lowercase,
    Uppercase,
}

impl RuleKind {
    const ALL: [Self; 7] = [
        Self::Prefix, Self::Suffix, Self::Number, Self::LiteralReplace,
        Self::RegexReplace, Self::Lowercase, Self::Uppercase,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Prefix => "Prefix",
            Self::Suffix => "Suffix",
            Self::Number => "Number",
            Self::LiteralReplace => "Literal replace",
            Self::RegexReplace => "Regex replace",
            Self::Lowercase => "Lowercase",
            Self::Uppercase => "Uppercase",
        }
    }

    fn fields(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Prefix => &[("Prefix", "")],
            Self::Suffix => &[("Suffix", "")],
            Self::Number => &[("Start", "1"), ("Step", "1"), ("Padding", "2")],
            Self::LiteralReplace => &[("Find", ""), ("Replace with", "")],
            Self::RegexReplace => &[("Pattern", ""), ("Replacement, e.g. $1", "")],
            Self::Lowercase | Self::Uppercase => &[],
        }
    }

    fn build(self, fields: &[String]) -> Result<RenameRule, String> {
        let value = |index: usize| fields.get(index).cloned().unwrap_or_default();
        Ok(match self {
            Self::Prefix => RenameRule::Prefix(value(0)),
            Self::Suffix => RenameRule::Suffix(value(0)),
            Self::Number => {
                let start = value(0).parse().map_err(|_| "Enter a valid number start.")?;
                let step = value(1).parse().map_err(|_| "Enter a valid number step.")?;
                let padding = value(2).parse().map_err(|_| "Enter valid number padding.")?;
                if padding > 32 {
                    return Err("Number padding must be between 0 and 32.".into());
                }
                RenameRule::Number { start, step, padding }
            }
            Self::LiteralReplace => RenameRule::LiteralReplace {
                find: value(0), replace_with: value(1),
            },
            Self::RegexReplace => RenameRule::RegexReplace {
                pattern: value(0), replace_with: value(1),
            },
            Self::Lowercase => RenameRule::Case(CaseConversion::Lowercase),
            Self::Uppercase => RenameRule::Case(CaseConversion::Uppercase),
        })
    }
}

struct RuleDraft {
    id: u64,
    kind: RuleKind,
    fields: Vec<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ReviewSortColumn {
    #[default]
    ScanOrder,
    OriginalName,
    RelativePath,
    FullPath,
    ProposedPath,
    Status,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ReviewSort {
    column: ReviewSortColumn,
    descending: bool,
}

impl ReviewSort {
    fn select(&mut self, column: ReviewSortColumn) {
        self.descending = self.column == column && !self.descending;
        self.column = column;
    }
}

fn status_sort_key(status: &PreviewRowStatus) -> u8 {
    match status {
        PreviewRowStatus::Ready => 0,
        PreviewRowStatus::NoOp => 1,
        PreviewRowStatus::Invalid(_) => 2,
        PreviewRowStatus::Conflict(_) => 3,
        PreviewRowStatus::Unselected => 4,
        PreviewRowStatus::Excluded => 5,
        PreviewRowStatus::Ineligible => 6,
    }
}

struct Review {
    snapshot: Arc<VerifiedRenameSnapshot>,
    // Directory and other entries remain in the proof for collision checks.
    files: Arc<HashMap<SnapshotEntryRef, PathBuf>>,
    selected: Arc<HashSet<SnapshotEntryRef>>,
    projection: Option<Arc<Projection>>,
    visible: Arc<Vec<usize>>,
    visible_epoch: u64,
    sort: ReviewSort,
    folders: folder_tree::FolderTree,
}

struct Projection {
    preview: VerifiedRenamePreview,
    rows: Vec<(usize, String)>,
    totals: String,
}

impl Projection {
    fn build(
        snapshot: &VerifiedRenameSnapshot,
        files: &HashMap<SnapshotEntryRef, PathBuf>,
        rules: &RenameRuleSet,
    ) -> Self {
        let preview = snapshot.preview(rules);
        let mut rows = Vec::with_capacity(files.len());
        let (mut selected, mut actionable, mut unchanged, mut excluded, mut invalid, mut conflicts) =
            (0, 0, 0, 0, 0, 0);
        for (index, row) in preview.preview().rows().iter().enumerate() {
            let Some(relative) = files.get(&row.entry_ref()) else {
                continue;
            };
            match row.status() {
                PreviewRowStatus::Ready => {
                    selected += 1;
                    actionable += 1;
                }
                PreviewRowStatus::NoOp => {
                    selected += 1;
                    unchanged += 1;
                }
                PreviewRowStatus::Excluded => excluded += 1,
                PreviewRowStatus::Invalid(_) => {
                    selected += 1;
                    invalid += 1;
                }
                PreviewRowStatus::Conflict(_) => {
                    selected += 1;
                    conflicts += 1;
                }
                PreviewRowStatus::Unselected | PreviewRowStatus::Ineligible => {}
            }
            rows.push((
                index,
                format!("{}\n{}", relative.display(), row.source_path().display()).to_lowercase(),
            ));
        }
        let totals = format!(
            "{selected} selected • {excluded} excluded • {actionable} actionable • {unchanged} unchanged • {invalid} invalid • {conflicts} conflicts"
        );
        Self {
            preview,
            rows,
            totals,
        }
    }

    fn filter(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.rows
            .iter()
            .filter_map(|(index, text)| text.contains(&query).then_some(*index))
            .collect()
    }

    fn visible_rows(
        &self,
        query: &str,
        sort: ReviewSort,
        files: &HashMap<SnapshotEntryRef, PathBuf>,
    ) -> Vec<usize> {
        let mut visible = self.filter(query);
        if sort.column == ReviewSortColumn::ScanOrder {
            if sort.descending {
                visible.reverse();
            }
            return visible;
        }
        let rows = self.preview.preview().rows();
        visible.sort_unstable_by(|left, right| {
            let a = &rows[*left];
            let b = &rows[*right];
            let source_order = || a.source_path().cmp(b.source_path());
            let order = match sort.column {
                ReviewSortColumn::ScanOrder => left.cmp(right),
                ReviewSortColumn::OriginalName => a.source_name().cmp(b.source_name()).then_with(source_order),
                ReviewSortColumn::RelativePath => files.get(&a.entry_ref())
                    .cmp(&files.get(&b.entry_ref())).then_with(source_order),
                ReviewSortColumn::FullPath => source_order(),
                ReviewSortColumn::ProposedPath => a.proposed_path().cmp(&b.proposed_path()).then_with(source_order),
                ReviewSortColumn::Status => status_sort_key(a.status())
                    .cmp(&status_sort_key(b.status())).then_with(source_order),
            };
            if sort.descending { order.reverse() } else { order }
        });
        visible
    }
}

impl Review {
    fn accept(result: RenameScanResult, generation: RenameScanGeneration) -> Result<Self, String> {
        let folders = folder_tree::FolderTree::from_scan(&result);
        let files = result
            .rows()
            .iter()
            .filter(|row| row.kind() == SnapshotEntryKind::File)
            .map(|row| (row.entry_ref(), row.relative_path().to_owned()))
            .collect();
        let snapshot = result.accept(generation).map_err(|error| match error {
            ScanAcceptanceError::StaleGeneration { .. } => "The scan was replaced.".to_owned(),
            ScanAcceptanceError::Incomplete(status) => {
                let reason = match status {
                    RenameScanStatus::Complete => "missing verification data",
                    RenameScanStatus::Partial => "partial scan",
                    RenameScanStatus::InvalidRoot => "invalid root",
                    RenameScanStatus::Inaccessible => "folder inaccessible",
                    RenameScanStatus::Unsupported => "unsupported folder",
                    RenameScanStatus::Cancelled => "scan cancelled",
                    RenameScanStatus::ResourceLimit => "resource limit reached",
                    RenameScanStatus::ChangedDuringScan => "folder changed during scan",
                };
                format!("Preview unavailable ({reason}).")
            }
        })?;
        Ok(Self {
            snapshot: Arc::new(snapshot),
            files: Arc::new(files),
            selected: Arc::default(),
            projection: None,
            visible: Arc::default(),
            visible_epoch: 0,
            sort: ReviewSort::default(),
            folders,
        })
    }

    fn visible_updates(
        &self,
        rendered: &Arc<Vec<usize>>,
        select: bool,
    ) -> Option<Vec<EntryUpdate>> {
        // Filtering replaces the displayed indices without rebuilding the verified preview.
        if !self.visible_current(rendered) {
            return None;
        }
        let rows = self.projection.as_ref()?.preview.preview().rows();
        Some(
            rendered
                .iter()
                .filter_map(|&i| rows.get(i))
                .map(|row| (row.entry_ref(), Some(select), None))
                .collect(),
        )
    }

    fn visible_current(&self, rendered: &Arc<Vec<usize>>) -> bool {
        self.projection.is_some() && Arc::ptr_eq(rendered, &self.visible)
    }

    fn rebuild_visible(&mut self, query: &str) {
        if let Some(projection) = &self.projection {
            self.visible = Arc::new(projection.visible_rows(query, self.sort, &self.files));
            self.visible_epoch = self.visible_epoch.wrapping_add(1);
        }
    }

    fn update(&mut self, updates: &[EntryUpdate]) -> Result<(), String> {
        let snapshot = self
            .snapshot
            .with_entry_updates(updates)
            .map_err(|err| match err {
                SnapshotError::TooManySelected { count, limit } => {
                    format!("Selection limit reached. {count} files requested, limit {limit}.")
                }
                _ => format!("The file selection could not be updated ({err:?})."),
            })?;
        let selected = Arc::make_mut(&mut self.selected);
        for &(entry, state, _) in updates {
            match state {
                Some(true) => {
                    selected.insert(entry);
                }
                Some(false) => {
                    selected.remove(&entry);
                }
                None => {}
            }
        }
        self.snapshot = Arc::new(snapshot);
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScanReceipt {
    mount: MountIdentity,
    generation: RenameScanGeneration,
}

impl ScanReceipt {
    fn current(
        self,
        open: bool,
        mount: MountIdentity,
        pending: Option<RenameScanGeneration>,
    ) -> bool {
        open && self.mount == mount && pending == Some(self.generation)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PreviewReceipt {
    scan: ScanReceipt,
    revision: u64,
}

pub(super) struct BatchRenameView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) host_mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    root_path: Option<ExplicitDirectoryRoot>,
    recursive: bool,
    protect: bool,
    rules: Vec<RuleDraft>,
    next_rule_id: u64,
    new_rule_kind: RuleKind,
    rule_trigger: FocusHandle,
    rule_popup_focus: FocusHandle,
    rule_chooser: Option<rule_chooser::Chooser>,
    rule_error: Option<String>,
    filter: Entity<InputState>,
    _subscriptions: [Subscription; 1],
    scroll: UniformListScrollHandle,
    confirmation_scroll: ScrollHandle,
    confirmation_page: usize,
    body_scroll: ScrollHandle,
    horizontal_scroll: ScrollHandle,
    pub(super) picker: Option<Arc<AtomicBool>>,
    worker: CoordinatorSlot,
    confirmation: Option<Confirmation>,
    confirmation_revision: u64,
    displayed_receipt: Option<String>,
    pending: Option<Rc<RenameScanTicket>>,
    summary: Option<String>,
    error: Option<String>,
    review: Option<Review>,
    revision: u64,
    preview_running: bool,
    folders_open: bool,
    expanded_folders: HashSet<usize>,
    jump: jump::Paint,
}

enum Confirmation {
    Apply { receipt: PreviewReceipt, projection: Arc<Projection>, plan: VerifiedRenamePlan, details: Arc<Vec<String>> },
    Undo { mount: MountIdentity, receipt: Arc<multi_launcher::batch_rename_transaction::RenameRecoveryReceipt>, details: Arc<Vec<String>> },
}

const CONFIRMATION_PAGE_SIZE: usize = 32;

fn confirmation_page_range(total: usize, page: usize) -> std::ops::Range<usize> {
    let last_page = total.saturating_sub(1) / CONFIRMATION_PAGE_SIZE;
    let start = page.min(last_page) * CONFIRMATION_PAGE_SIZE;
    start..start.saturating_add(CONFIRMATION_PAGE_SIZE).min(total)
}

impl BatchRenameView {
    pub(super) fn host_close_blocked(&self) -> bool {
        self.picker.is_some() || self.confirmation.is_some() || self.rehosting
    }

    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        worker: CoordinatorSlot,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name, path, or extension"));
        let subscriptions = [
            cx.subscribe(&filter, |view: &mut Self, _, event: &InputEvent, cx| {
                if view.open && matches!(event, InputEvent::Change) {
                    view.refilter(cx);
                }
            }),
        ];
        cx.on_release(|view, app| {
            view.retire();
            let _ = app;
        })
        .detach();
        let owner = utility_mount::MountOwner::default();
        let host_mount = owner.attach();
        Self {
            owner,
            host_mount,
            host: window.window_handle(),
            native: checked_active_dialog_owner(window).ok().flatten(),
            popout: false,
            rehosting: false,
            presentation_error: None,
            geometry_error: None,
            open: true,
            mount,
            root,
            admission,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            root_path: None,
            recursive: false,
            protect: true,
            rules: Vec::new(),
            next_rule_id: 0,
            new_rule_kind: RuleKind::Prefix,
            rule_trigger: cx.focus_handle(),
            rule_popup_focus: cx.focus_handle(),
            rule_chooser: None,
            rule_error: None,
            filter,
            _subscriptions: subscriptions,
            scroll: Default::default(),
            confirmation_scroll: ScrollHandle::new(),
            confirmation_page: 0,
            body_scroll: ScrollHandle::new(),
            horizontal_scroll: ScrollHandle::new(),
            picker: None,
            worker,
            confirmation: None,
            confirmation_revision: 0,
            displayed_receipt: None,
            pending: None,
            summary: None,
            error: None,
            review: None,
            revision: 0,
            preview_running: false,
            folders_open: false,
            expanded_folders: HashSet::new(),
            jump: Default::default(),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn current(&self, mount: MountIdentity) -> bool {
        self.open && !self.rehosting && self.host_mount.is_current() && self.mount == mount && !self.admission.is_fenced()
    }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.host_mount.is_current() && self.popout == popout && self.host.window_id() == id
    }

    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        self.host_mount = self.owner.attach();
        self.mount.generation = self.mount.generation.wrapping_add(1).max(1);
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.rule_trigger = cx.focus_handle();
        self.rule_popup_focus = cx.focus_handle();
        self.rule_chooser = None;
        self.confirmation = None;
        // A pending preview is bound to the old mount. Rebuild it for the new mount.
        if self.review.is_some() {
            self.request_preview(cx);
        }
    }

    pub(super) fn request_rehost(&mut self, target: bool, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.picker.is_some() || self.confirmation.is_some()
            || self.admission.is_fenced() || self.popout == target || !self.host_mount.is_current() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source, foreground_authorized: native_window_is_valid(source) && current_foreground_identity() == Some(source.identity),
            visibility_revision: revision,
        });
        self.rehosting = true;
        let mount = self.host_mount.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_batch_rename_rehost(target, gesture, mount, cx));
        }).detach();
        cx.notify();
    }

    fn clear_scan(&mut self) {
        self.rule_chooser = None;
        self.expanded_folders.clear();
        self.confirmation = None;
        if let Some(pending) = self.pending.take() {
            pending.cancel();
        }
        self.review = None;
        self.summary = None;
        self.error = None;
        self.revision = self.revision.wrapping_add(1);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
        self.open = false;
        if let Some(picker) = self.picker.take() {
            picker.store(false, Ordering::Release);
        }
        self.clear_scan();
    }

    fn dismiss_confirmation(&mut self, cx: &mut Context<Self>) -> bool {
        let dismissed = self.confirmation.take().is_some();
        if dismissed { cx.notify(); }
        dismissed
    }

    fn watch_runtime(&self, permit: Option<EffectPermit>, cx: &mut Context<Self>) {
        let slot = self.worker.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            loop {
                let state = runtime(&slot);
                if !state.operation_active && (state.journal_ready || state.journal_error.is_some()) {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                    break;
                }
                let _ = weak.update(cx, |_, cx| cx.notify());
                cx.background_executor().timer(Duration::from_millis(150)).await;
            }
        }).detach();
    }

    fn begin_apply(
        &mut self,
        mount: MountIdentity,
        receipt: PreviewReceipt,
        rendered: &Arc<Projection>,
        cx: &mut Context<Self>,
    ) {
        if self.receipt() != Some(receipt)
            || !self.review.as_ref().and_then(|review| review.projection.as_ref())
                .is_some_and(|projection| Arc::ptr_eq(projection, rendered))
        {
            return;
        }
        let state = runtime(&self.worker);
        if !self.current(mount) || state.operation_active || !state.journal_ready
            || state.receipts.iter().any(|receipt| blocks_apply(receipt.status()))
        {
            return;
        }
        if rendered.preview.preview().readiness() != PreviewReadiness::Ready { return; }
        let Some(plan) = rendered.preview.verified_plan()
            .filter(|plan| !plan.plan().actions().is_empty())
        else { return; };
        self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        let details = Arc::new(plan.plan().actions().iter().map(|action| {
            format!("{} → {}", action.source_path().display(), action.target_path().display())
        }).collect());
        self.confirmation_page = 0;
        self.confirmation_scroll.set_offset(Default::default());
        self.confirmation = Some(Confirmation::Apply { receipt, projection: rendered.clone(), plan, details });
        cx.notify();
    }

    fn confirmation_current(&self) -> bool {
        let state = runtime(&self.worker);
        if !state.journal_ready || state.operation_active { return false; }
        match &self.confirmation {
            Some(Confirmation::Apply { receipt, projection, .. }) => self.receipt() == Some(*receipt)
                && !state.receipts.iter().any(|r| blocks_apply(r.status()))
                && self.review.as_ref().and_then(|review| review.projection.as_ref())
                    .is_some_and(|live| Arc::ptr_eq(live, projection)),
            Some(Confirmation::Undo { mount, receipt, .. }) => *mount == self.mount
                && state.receipts.iter().any(|r| r == receipt.as_ref()
                    && r.status().can_undo() && r.remaining_undo_count() > 0),
            None => false,
        }
    }

    fn begin_undo(&mut self, mount: MountIdentity, id: &str, cx: &mut Context<Self>) {
        if !self.current(mount) || self.confirmation.is_some() { return; }
        let state = runtime(&self.worker);
        if state.operation_active || !state.journal_ready { return; }
        let Some(receipt) = state.receipts.into_iter().find(|r| r.id() == id
            && r.status().can_undo() && r.remaining_undo_count() > 0) else { return; };
        let details = receipt.entries().iter().filter_map(|entry| {
            let current = entry.current_path()?;
            (current != entry.original_path()).then(|| {
                format!("{} → {}", current.display(), entry.original_path().display())
            })
        }).collect();
        self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        self.confirmation_page = 0;
        self.confirmation_scroll.set_offset(Default::default());
        self.confirmation = Some(Confirmation::Undo { mount, receipt: Arc::new(receipt), details: Arc::new(details) });
        cx.notify();
    }

    fn confirm_operation(&mut self, mount: MountIdentity, revision: u64, cx: &mut Context<Self>) {
        // The view is already leased by this callback. Compare the root's handle
        // without reading the view through the entity map.
        if self.confirmation_revision != revision || !self.current(mount) || !self.root.upgrade().is_some_and(|root|
            root.read(cx).batch_rename_view.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
        ) { return; }
        self.submit_confirmation(mount, revision, cx);
    }

    fn submit_confirmation(&mut self, mount: MountIdentity, revision: u64, cx: &mut Context<Self>) {
        if self.confirmation_revision != revision || !self.current(mount) || !self.confirmation_current() { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(confirmation) = self.confirmation.take() else { return; };
        let slot = self.worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = match (confirmation, slot.as_ref()) {
            (Confirmation::Apply { receipt, plan, .. }, Some(worker)) if self.receipt() == Some(receipt) =>
                worker.submit_apply(plan),
            (Confirmation::Undo { mount: owner, receipt, .. }, Some(worker)) if owner == mount =>
                worker.submit_undo(receipt.id().to_owned()),
            _ => Err(std::io::Error::other("The confirmation is no longer current.")),
        };
        drop(slot);
        match result {
            Ok(()) => {
                self.clear_scan();
                self.error = Some("Operation submitted. Rescan before another rename.".into());
                self.watch_runtime(Some(permit), cx);
            }
            Err(error) => self.error = Some(format!("Operation was not started: {error}")),
        }
        cx.notify();
    }

    fn operations(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = runtime(&self.worker);
        let mount = self.mount;
        let apply = self.receipt().zip(self.review.as_ref().and_then(|review| review.projection.clone()));
        let ready = state.journal_ready && !state.operation_active
            && !state.receipts.iter().any(|receipt| blocks_apply(receipt.status()))
            && self.review.as_ref().and_then(|review| review.projection.as_ref())
                .is_some_and(|projection| projection.preview.preview().readiness() == PreviewReadiness::Ready
                    && projection.preview.preview().plan().is_some_and(|plan| !plan.actions().is_empty()));
        let mut panel = div().flex().flex_col().gap_2().w_full().min_w_0()
            .child(self.jump.button(Button::new("rename-apply").label("Apply renames…").disabled(!ready)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some((receipt, projection)) = &apply {
                        view.begin_apply(mount, *receipt, projection, cx);
                        if view.confirmation.is_some() { view.focus.focus(window, cx); }
                    }
                })), "apply", "Apply selected renames", 3_000_000, ready, cx));
        if let Some(error) = &state.journal_error {
            panel = panel.child(Label::new(format!("Recovery journal unavailable: {error}")).w_full().min_w_0().whitespace_normal());
        } else if !state.journal_ready {
            panel = panel.child(Label::new("Loading recovery journal…"));
        }
        if state.operation_active {
            if let Some(progress) = &state.progress {
                panel = panel.child(Label::new(format!("{} — {}/{}", progress.message, progress.completed, progress.total)));
            } else {
                panel = panel.child(Label::new("Rename operation running…"));
            }
            panel = panel.child(self.jump.button(Button::new("rename-cancel-operation").label("Cancel operation")
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.current(mount) && let Some(worker) = view.worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
                        worker.cancel_operation();
                    }
                    cx.notify();
                })), "cancel-operation", "Cancel operation", 3_000_001, true, cx));
        } else if let Some(message) = &state.last_message {
            panel = panel.child(Label::new(message.clone()).w_full().min_w_0().whitespace_normal());
        }
        for (index, receipt) in state.receipts.iter().enumerate() {
            let id = receipt.id().to_owned();
            let details_id = id.clone();
            let eligible = state.journal_ready && !state.operation_active && receipt.status().can_undo() && receipt.remaining_undo_count() > 0;
            let mut row = div().id(("rename-receipt-row", index)).flex().flex_col().gap_1().w_full().min_w_0()
                .child(Label::new(format!("Rename receipt · {:?}", receipt.status())).id("status").whitespace_normal())
                .child(div().flex().flex_wrap().gap_2().items_center().flex_shrink_0()
                .child(self.jump.button(Button::new(("rename-receipt", index)).label("Details")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current(mount) {
                            view.displayed_receipt = if view.displayed_receipt.as_ref() == Some(&details_id) {
                                None
                            } else {
                                Some(details_id.clone())
                            };
                            cx.notify();
                        }
                    })), format!("receipt/{index}/details"), "Rename receipt details", 3_000_010 + index as u64 * 2, true, cx))
                .child(self.jump.button(Button::new(("rename-undo", index)).label("Undo…").disabled(!eligible)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.begin_undo(mount, &id, cx);
                        if view.confirmation.is_some() {
                            view.focus.focus(window, cx);
                        }
                    })), format!("receipt/{index}/undo"), "Undo rename", 3_000_011 + index as u64 * 2, eligible, cx)))
                .child(Label::new(format!("Root: {}", receipt.root_path().display())).id("root").w_full().min_w_0().whitespace_normal())
                .child(Label::new(receipt.message().to_owned()).id("message").w_full().min_w_0().whitespace_normal());
            if self.displayed_receipt.as_deref() == Some(receipt.id()) {
                for (entry_index, entry) in receipt.entries().iter().enumerate() {
                    let current = entry.current_path().map_or_else(|| "Unknown".into(), |path| path.display().to_string());
                    row = row.child(Label::new(format!("{} → {} ({:?})", entry.original_path().display(), current, entry.outcome()))
                        .id(("rename-receipt-entry", entry_index)).w_full().min_w_0().whitespace_normal());
                }
            }
            panel = panel.child(row);
        }
        panel.into_any_element()
    }

    fn set_confirmation_page(&mut self, mount: MountIdentity, revision: u64, from: usize, to: usize, total: usize, cx: &mut Context<Self>) {
        if !self.current(mount) || self.confirmation.is_none() || self.confirmation_revision != revision
            || self.confirmation_page != from || confirmation_page_range(total, to).is_empty()
        { return; }
        let page = confirmation_page_range(total, to).start / CONFIRMATION_PAGE_SIZE;
        self.confirmation_page = page;
        self.confirmation_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn confirmation_details(&self, details: Arc<Vec<String>>, cx: &mut Context<Self>) -> AnyElement {
        let range = confirmation_page_range(details.len(), self.confirmation_page);
        let mut list = div().id("rename-confirm-details").flex().flex_col().gap_1()
            .w_full().min_w_0().h(px(260.)).overflow_y_scroll()
            .track_scroll(&self.confirmation_scroll);
        for index in range.clone() {
            let text = &details[index];
            list = list.child(Label::new(text.clone()).id(("rename-confirm-detail", index))
                .w_full().min_w_0().whitespace_normal());
        }
        let mut panel = div().flex().flex_col().gap_1().w_full().min_w_0();
        if details.len() > CONFIRMATION_PAGE_SIZE {
            let mount = self.mount;
            let revision = self.confirmation_revision;
            let page = self.confirmation_page;
            let total = details.len();
            let previous = page > 0;
            let next = range.end < total;
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Label::new(format!("Files {}–{} of {total}", range.start + 1, range.end)))
                .child(self.jump.button(Button::new("rename-confirm-prev").label("Previous").disabled(!previous)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_confirmation_page(mount, revision, page, page.saturating_sub(1), total, cx);
                    })), "confirmation/previous", "Previous files", 0, previous, cx))
                .child(self.jump.button(Button::new("rename-confirm-next").label("Next").disabled(!next)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_confirmation_page(mount, revision, page, page.saturating_add(1), total, cx);
                    })), "confirmation/next", "Next files", 1, next, cx)));
        }
        panel.child(list).into_any_element()
    }

    fn confirmation_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(confirmation) = &self.confirmation else { return Empty.into_any_element(); };
        let mount = self.mount;
        let mut panel = div().flex().flex_col().gap_2().min_h(px(0.)).min_w_0().w_full();
        let message = match confirmation {
            Confirmation::Apply { plan, details, .. } => {
                panel = panel
                    .child(Label::new(format!("Root: {}", plan.canonical_root().display())).w_full().min_w_0().whitespace_normal())
                    .child(Label::new(format!("Scope: {} · files: {} · scan generation: {} · rules revision: {}",
                        if plan.recursive_scope() { "recursive" } else { "direct children" },
                        plan.plan().actions().len(), plan.generation().0, plan.plan().rules_revision().0)).w_full().min_w_0().whitespace_normal())
                    .child(Label::new("These exact source and target names are frozen for this transaction.").w_full().min_w_0().whitespace_normal())
                    .child(Label::new("Each file is staged in its own folder. Existing names are never replaced. Blocked rollback paths remain in the receipt.").w_full().min_w_0().whitespace_normal())
                    .child(Label::new("Undo checks file identity, bytes, size and modification time. Content verification allows 1 GiB per file and 4 GiB per batch.").w_full().min_w_0().whitespace_normal());
                panel = panel.child(self.confirmation_details(details.clone(), cx));
                format!("Apply {} verified rename(s)? Sources and destinations will be checked again before writing.", plan.plan().actions().len())
            }
            Confirmation::Undo { receipt, details, .. } => {
                panel = panel
                    .child(Label::new(format!("Root: {}", receipt.root_path().display())).w_full().min_w_0().whitespace_normal())
                    .child(Label::new(format!("Restore {} recorded file(s) to their original names and bytes.", receipt.remaining_undo_count())).w_full().min_w_0().whitespace_normal())
                    .child(self.confirmation_details(details.clone(), cx));
                format!("Undo rename receipt {}?", receipt.id())
            }
        };
        {
            let revision = self.confirmation_revision;
            panel = panel.child(div().flex().flex_col().gap_2().w_full().min_w_0().child(Label::new(message).w_full().min_w_0().whitespace_normal())
                .child(div().flex().flex_wrap().gap_2()
                    .child(self.jump.button(Button::new("rename-confirm-operation").label("Confirm").disabled(!self.confirmation_current())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.confirm_operation(mount, revision, cx);
                            if view.confirmation.is_none() { view.focus.focus(window, cx); }
                        })),
                        "confirm", "Confirm batch rename", 2, self.confirmation_current(), cx))
                    .child(self.jump.button(Button::new("rename-dismiss-operation").label("Cancel")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.current(mount) && view.confirmation_revision == revision {
                                view.confirmation = None;
                                view.focus.focus(window, cx);
                                cx.notify();
                            }
                        })), "cancel", "Cancel batch rename", 3, true, cx))));
        }
        panel.into_any_element()
    }

    fn choose_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.picker.is_some() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let host = window.window_handle();
        if !self.host_mount.is_current() || self.host.window_id() != host.window_id()
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|n| Some(*n) == self.native)
        else {
            self.error = Some("Activate Batch Renamer before choosing a folder.".into());
            cx.notify();
            return;
        };
        let visibility = root.root_visibility.clone();
        let popout = self.popout;
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let mount = self.mount;
        let active = Arc::new(AtomicBool::new(true));
        self.picker = Some(active.clone());
        let lease = active.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if !lease.load(Ordering::Acquire)
                || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    popout,
                )
            {
                return None;
            }
            picker.pick_folder()
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let path = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !view
                    .picker
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &active))
                {
                    return;
                }
                view.picker = None;
                cx.notify();
                if !view.current(mount)
                    || window.window_handle().window_id() != host.window_id()
                    || !json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
                    || !view.root.upgrade().is_some_and(|root| {
                        let _ = root.read(cx);
                        view.native == Some(native)
                            && view.host_mount.is_current()
                    })
                {
                    return;
                }
                if let Some(path) = path {
                    match ExplicitDirectoryRoot::new(path) {
                        Ok(root) => {
                            view.root_path = Some(root);
                            view.scan(cx);
                        }
                        Err(err) => {
                            view.error = Some(format!("Choose an explicit folder ({err:?})."))
                        }
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.picker.is_some() {
            return;
        }
        let Some(root) = self.root_path.clone() else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.clear_scan();
        cx.notify();
        let slot = self.worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(worker) = slot.as_ref() else {
            self.error = Some("The rename worker is unavailable.".into());
            return;
        };
        let ticket = match worker.submit(root, self.recursive) {
            Ok(ticket) => Rc::new(ticket),
            Err(error) => {
                self.error = Some(format!("Cannot start the scan. {error}"));
                return;
            }
        };
        drop(slot);
        let issued = ScanReceipt {
            mount: self.mount,
            generation: ticket.generation(),
        };
        self.pending = Some(ticket.clone());
        // Keep admission until the shared worker acknowledges cancellation, even after Close.
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match ticket.try_recv() {
                    Ok(Some(result)) => break Ok(result),
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(40)).await,
                    Err(err) => break Err(err),
                }
            };
            let _ = weak.update(cx, |view, cx| {
                let pending = view.pending.as_ref().map(|p| p.generation());
                if !view.open || !view.pending.as_ref().is_some_and(|current| Rc::ptr_eq(current, &ticket)) || pending != Some(issued.generation) || view.admission.is_fenced() {
                    return;
                }
                view.pending = None;
                match result {
                    Ok(result) if result.generation() == issued.generation => {
                        let summary = result.summary();
                        view.summary = Some(format!(
                            "{} file(s), {} folder(s), {} other entries • {} reparse point(s) excluded • {} issue(s). {}",
                            summary.files_seen(), summary.directories_seen(), summary.other_entries_seen(),
                            summary.reparse_entries_excluded(), summary.issue_count(),
                            summary.issues().first().map_or("", |i| i.message()),
                        ));
                        match Review::accept(result, issued.generation) {
                            Ok(review) => {
                                if let Ok(root) = ExplicitDirectoryRoot::new(review.snapshot.canonical_root()) {
                                    view.root_path = Some(root);
                                }
                                view.review = Some(review);
                                view.request_preview(cx);
                            }
                            Err(error) => view.error = Some(error),
                        }
                    }
                    Ok(_) => view.error = Some("The scan was replaced.".into()),
                    Err(err) => view.error = Some(format!("The scan worker disconnected. {err}")),
                }
                cx.notify();
            });
        }).detach();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = &mut self.review && review.projection.is_some() {
            review.rebuild_visible(self.filter.read(cx).value().as_str());
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn sort_by(
        &mut self,
        receipt: PreviewReceipt,
        rendered: &Arc<Vec<usize>>,
        column: ReviewSortColumn,
        cx: &mut Context<Self>,
    ) {
        if self.receipt() != Some(receipt) || self.admission.is_fenced() {
            return;
        }
        let Some(review) = &mut self.review else { return; };
        if !review.visible_current(rendered) { return; }
        review.sort.select(column);
        review.rebuild_visible(self.filter.read(cx).value().as_str());
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn receipt(&self) -> Option<PreviewReceipt> {
        self.open.then_some(PreviewReceipt {
            scan: ScanReceipt {
                mount: self.mount,
                generation: self.review.as_ref()?.snapshot.generation(),
            },
            revision: self.revision,
        })
    }

    fn request_preview(&mut self, cx: &mut Context<Self>) {
        self.confirmation = None;
        self.revision = self.revision.wrapping_add(1);
        if let Some(review) = &mut self.review {
            review.projection = None;
        }
        self.launch_preview(cx);
        cx.notify();
    }

    fn add_rule(&mut self, kind: RuleKind, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_rule_id;
        self.next_rule_id = self.next_rule_id.checked_add(1).expect("rule identity exhausted");
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for &(label, initial) in kind.fields() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(label).default_value(initial));
            subscriptions.push(cx.subscribe(&input, move |view: &mut Self, _, event: &InputEvent, cx| {
                if view.open && matches!(event, InputEvent::Change)
                    && view.rules.iter().any(|rule| rule.id == id)
                {
                    view.request_preview(cx);
                }
            }));
            fields.push(input);
        }
        self.rules.push(RuleDraft { id, kind, fields, _subscriptions: subscriptions });
        self.request_preview(cx);
    }

    fn build_rules(&self, cx: &App) -> Result<Vec<RenameRule>, String> {
        self.rules.iter().map(|rule| {
            let fields = rule.fields.iter().map(|input| input.read(cx).value().to_string()).collect::<Vec<_>>();
            rule.kind.build(&fields)
        }).collect()
    }

    fn launch_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_running {
            return;
        }
        let Some(receipt) = self.receipt() else {
            return;
        };
        let Some(review) = &self.review else {
            return;
        };
        let rules = match self.build_rules(cx) {
            Ok(rules) => {
                self.rule_error = None;
                rules
            }
            Err(error) => {
                self.rule_error = Some(error);
                return;
            }
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let snapshot = review.snapshot.clone();
        let files = review.files.clone();
        let rules = RenameRuleSet::new(
            if self.protect {
                ExtensionPolicy::Preserve
            } else {
                ExtensionPolicy::Edit
            },
            rules,
        )
        .with_revision(RulesRevision(receipt.revision));
        self.preview_running = true;
        let task = cx
            .background_executor()
            .spawn(async move { Projection::build(&snapshot, &files, &rules) });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let projection = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.preview_running = false;
                if view.admission.is_fenced() {
                    return;
                }
                if view.receipt() == Some(receipt) {
                    if let Some(review) = &mut view.review {
                        review.projection = Some(Arc::new(projection));
                        review.rebuild_visible(view.filter.read(cx).value().as_str());
                    }
                    cx.notify();
                } else {
                    // Coalesce rapid edits into one fresh job after this receipt retires.
                    view.launch_preview(cx);
                }
            });
        })
        .detach();
    }

    fn update_rows(
        &mut self,
        receipt: PreviewReceipt,
        updates: &[EntryUpdate],
        cx: &mut Context<Self>,
    ) {
        if self.receipt() != Some(receipt) || self.admission.is_fenced() || updates.is_empty() {
            return;
        }
        let Some(review) = &mut self.review else {
            return;
        };
        match review.update(updates) {
            Ok(()) => {
                self.error = None;
                self.request_preview(cx);
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn select_visible(
        &mut self,
        receipt: PreviewReceipt,
        rendered: &Arc<Vec<usize>>,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = &self.review else {
            return;
        };
        let Some(updates) = review.visible_updates(rendered, select) else {
            return;
        };
        self.update_rows(receipt, &updates, cx);
    }
}

fn indicator(
    checked: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> CheckboxIndicator {
    CheckboxIndicator::new()
        .checked(checked)
        .size(px(18.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .when(checked, |indicator| {
            indicator
                .bg(appearance::to_hsla(palette.accent))
                .text_color(appearance::to_hsla(palette.primary_text))
        })
        .flex()
        .items_center()
        .justify_center()
        .child(if checked { "✓" } else { "" })
}

fn checkbox(id: &'static str, label: &'static str, checked: bool, cx: &App) -> Checkbox {
    Checkbox::new(id)
        .checked(checked)
        .accessibility_label(label)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(indicator(checked, appearance::current(cx).palette))
                .child(Label::new(label).id(id)),
        )
}

impl BatchRenameView {
    fn folder_current(&self, mount: MountIdentity, generation: RenameScanGeneration,
        window: &mut Window, cx: &mut App) -> bool {
        self.current(mount) && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.owns_focus(window, cx) && self.picker.is_none() && self.confirmation.is_none()
            && self.pending.is_none() && !self.preview_running
            && self.native.is_some_and(|native| checked_active_dialog_owner(window).ok().flatten() == Some(native))
            && folder_tree::generation_current(generation, self.review.as_ref().map(|review| review.snapshot.generation()),
                self.pending.is_some() || self.preview_running, self.admission.is_fenced())
    }

    fn select_scan_folder(&mut self, mount: MountIdentity, generation: RenameScanGeneration,
        index: usize, relative: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        if !self.folder_current(mount, generation, window, cx) { return; }
        let Some(_permit) = self.admission.admit() else { return; };
        let Some(review) = &self.review else { return; };
        let Some(path) = review.folders.target(review.snapshot.canonical_root(), index, relative) else { return; };
        let Ok(root) = ExplicitDirectoryRoot::new(&path) else { return; };
        // Retire the old proof and confirmation before issuing the new scan.
        self.clear_scan();
        self.root_path = Some(root);
        self.scan(cx);
        cx.notify();
    }

    fn folder_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(review) = &self.review else { return div().into_any_element(); };
        let generation = review.snapshot.generation();
        let mount = self.mount;
        let mut body = div().flex().flex_col().gap_1().child(
            self.jump.button(Button::new("rename-folders-toggle").label(if self.folders_open { "▾ Folders in this scan" } else { "▸ Folders in this scan" })
                .small().on_click(cx.listener(move |view, _, window, cx| {
                    if view.folder_current(mount, generation, window, cx) {
                        view.folders_open = !view.folders_open;
                        cx.notify();
                    }
                })), "folders", "Folders in this scan", 9_000, true, cx));
        if self.folders_open {
            if review.folders.nodes.is_empty() { body = body.child(Label::new("No subfolders were found.")); }
            let mut visible = Vec::<bool>::with_capacity(review.folders.nodes.len());
            for (index, node) in review.folders.nodes.iter().enumerate() {
                let shown = node.parent.is_none_or(|parent| visible[parent] && self.expanded_folders.contains(&parent));
                visible.push(shown);
                if !shown { continue; }
                let expanded = self.expanded_folders.contains(&index);
                let relative = node.relative.clone();
                let name = relative.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let row = div().id(("rename-folder-row", index)).flex().items_center().gap_1()
                    .pl(px((node.depth.min(100) * 16) as f32))
                    .child(self.jump.button(Button::new(("rename-folder-expand", index)).small()
                        .label(if expanded { "▾" } else { "▸" }).disabled(!node.has_children)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.folder_current(mount, generation, window, cx) { return; }
                            if !view.expanded_folders.remove(&index) { view.expanded_folders.insert(index); }
                            cx.notify();
                        })), format!("folder/{index}/expand"), "Expand folder", 10_000 + index as u64 * 2, node.has_children, cx))
                    .child(Label::new(name))
                    .child(self.jump.button(Button::new(("rename-folder-root", index)).label("Use as root").small()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.select_scan_folder(mount, generation, index, &relative, window, cx);
                        })), format!("folder/{index}/root"), "Use folder as root", 10_001 + index as u64 * 2, true, cx));
                body = body.child(row);
            }
        }
        body.into_any_element()
    }

    #[inline(never)]
    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let weak = cx.weak_entity();
        let picking = self.picker.is_some();
        let scope = if self.recursive {
            "recursive"
        } else {
            "direct children"
        };
        let path = self
            .root_path
            .as_ref()
            .map(|r| r.as_path().display().to_string())
            .unwrap_or_else(|| "No folder selected".into());
        let banner = if self.pending.is_some() {
            "Scanning…"
        } else if self.review.is_some() {
            "Complete scan. Preview is read-only."
        } else if self.root_path.is_some() {
            "Rescan to create a preview."
        } else {
            "Choose a root folder to scan files."
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.jump.button(Button::new("rename-root")
                            .label("Choose root folder…")
                            .disabled(picking)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(mount) {
                                    view.choose_root(window, cx);
                                }
                            })), "root", "Choose root folder", 1, !picking, cx),
                    )
                    .child(
                        self.jump.checkbox(checkbox("rename-recursive", "Include subfolders", self.recursive, cx)
                            .disabled(picking)
                            .on_change(move |state, _, _, app| {
                                let _ = weak.update(app, |view, cx| {
                                    let recursive = state == CheckboxState::Checked;
                                    if view.current(mount)
                                        && view.picker.is_none()
                                        && view.recursive != recursive
                                    {
                                        view.recursive = recursive;
                                        view.scan(cx);
                                        cx.notify();
                                    }
                                });
                            }), "recursive", "Include subfolders", 2, !picking, cx),
                    )
                    .child(
                        self.jump.button(Button::new("rename-rescan")
                            .label("Rescan")
                            .disabled(picking || self.root_path.is_none())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.current(mount) {
                                    view.scan(cx);
                                }
                            })), "rescan", "Rescan", 3, !picking && self.root_path.is_some(), cx),
                    ),
            )
            .child(Label::new(format!("Root: {path}    Scope: {scope}")))
            .child(Label::new(banner))
            .when_some(self.summary.clone(), |body, text| {
                body.child(Label::new(text))
            })
            .when_some(self.error.clone(), |body, text| {
                body.child(Label::new(text))
            })
            .into_any_element()
    }

    #[inline(never)]
    fn rules(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let weak = cx.weak_entity();
        let kind = self.new_rule_kind;
        let enabled = self.rule_controls_enabled();
        let mut body = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .child(Label::new("Ordered filename rules"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.jump.checkbox(checkbox("rename-protect", "Protect extension (default)", self.protect, cx)
                            .disabled(!enabled)
                            .on_change(move |state, _, _, app| {
                                let _ = weak.update(app, |view, cx| {
                                    if view.current(mount) && view.rule_controls_enabled() && view.rule_chooser.is_none() {
                                        view.protect = state == CheckboxState::Checked;
                                        view.request_preview(cx);
                                    }
                                });
                            }), "protect", "Protect extension", 100_000, enabled, cx),
                    )
                    .child(self.rule_type_selector(cx))
                    .child(
                        self.jump.button(Button::new("rename-add")
                            .label("Add rule")
                            .disabled(!enabled || self.rule_chooser.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(mount) && view.rule_controls_enabled()
                                    && view.rule_chooser.is_none() && view.new_rule_kind == kind
                                {
                                    view.add_rule(kind, window, cx);
                                }
                            })), "add-rule", "Add rule", 100_002, enabled && self.rule_chooser.is_none(), cx),
                    ),
            );
        if let Some(error) = &self.rule_error {
            body = body.child(Label::new(error.clone()));
        }
        for (index, rule) in self.rules.iter().enumerate() {
            let id = rule.id;
            let mut row = div()
                .id(("rename-rule", id))
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(Label::new(format!("{}. {}", index + 1, rule.kind.label())));
            for (field_index, (label, _)) in rule.kind.fields().iter().enumerate() {
                row = row
                    .child(Label::new(*label).id(("rename-rule-field-label", field_index)))
                    .child(
                        div()
                            .w(px(if rule.kind == RuleKind::Number { 75. } else { 180. }))
                            .max_w_full()
                            .child(self.jump.input(Input::new(&rule.fields[field_index]).aria_label(*label),
                                &rule.fields[field_index], format!("input/rule/{id}/{field_index}"), label,
                                110_000 + index as u64 * 10 + field_index as u64, cx)),
                    );
            }
            if matches!(rule.kind, RuleKind::Lowercase | RuleKind::Uppercase) {
                for kind in [RuleKind::Lowercase, RuleKind::Uppercase] {
                    row = row.child(
                        self.jump.button(Button::new((if kind == RuleKind::Lowercase { "rename-lowercase" } else { "rename-uppercase" }, id))
                            .label(kind.label())
                            .disabled(rule.kind == kind)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if !view.current(mount) {
                                    return;
                                }
                                if let Some(rule) = view.rules.iter_mut().find(|rule| rule.id == id)
                                    && matches!(rule.kind, RuleKind::Lowercase | RuleKind::Uppercase)
                                {
                                    rule.kind = kind;
                                    view.request_preview(cx);
                                }
                            })), format!("rule/{id}/{}", kind.label()), kind.label(),
                            110_000 + index as u64 * 10 + 3, rule.kind != kind, cx),
                    );
                }
            }
            for (direction, label) in [(-1isize, "Up"), (1, "Down")] {
                let destination = index.checked_add_signed(direction)
                    .filter(|&position| position < self.rules.len());
                row = row.child(
                    self.jump.button(Button::new((if direction < 0 { "rename-up" } else { "rename-down" }, id))
                        .label(label)
                        .disabled(destination.is_none())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.current(mount) {
                                return;
                            }
                            let Some(position) = view.rules.iter().position(|rule| rule.id == id) else {
                                return;
                            };
                            if let Some(target) = position.checked_add_signed(direction)
                                .filter(|&target| target < view.rules.len())
                            {
                                view.rules.swap(position, target);
                                view.request_preview(cx);
                            }
                        })), format!("rule/{id}/{label}"), label,
                        110_000 + index as u64 * 10 + if direction < 0 { 5 } else { 6 }, destination.is_some(), cx),
                );
            }
            row = row.child(
                self.jump.button(Button::new(("rename-remove", id))
                    .label("Remove")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current(mount) {
                            if let Some(position) = view.rules.iter().position(|rule| rule.id == id) {
                                view.rules.remove(position);
                                view.request_preview(cx);
                            }
                        }
                    })), format!("rule/{id}/remove"), "Remove rule",
                    110_000 + index as u64 * 10 + 7, true, cx),
            );
            body = body.child(row);
        }
        body.into_any_element()
    }
    #[inline(never)]
    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(receipt) = self.receipt() else {
            return Empty.into_any_element();
        };
        let Some(review) = &self.review else {
            return Empty.into_any_element();
        };
        let mut body = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .min_w(px(0.));
        let selectable = !review.visible.is_empty() && review.projection.is_some();
        let select_rows = review.visible.clone();
        let clear_rows = review.visible.clone();
        body = body.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(Label::new("Filter files"))
                .child(
                    div()
                        .w(px(280.))
                        .max_w_full()
                        .child(self.jump.input(Input::new(&self.filter).aria_label("Filter files"),
                            &self.filter, "input/filter".into(), "Filter preview files", 1_000_000, cx)),
                )
                .child(
                    self.jump.button(Button::new("rename-select-visible")
                        .label("Select visible")
                        .disabled(!selectable)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.select_visible(receipt, &select_rows, true, cx)
                        })), "select-visible", "Select visible files", 1_000_001, selectable, cx),
                )
                .child(
                    self.jump.button(Button::new("rename-clear-visible")
                        .label("Clear visible")
                        .disabled(!selectable)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.select_visible(receipt, &clear_rows, false, cx)
                        })), "clear-visible", "Clear visible selection", 1_000_002, selectable, cx),
                ),
        );
        let Some(projection) = review.projection.clone() else {
            if self.rule_error.is_some() {
                return body
                    .child(Label::new("Correct the rule fields to build a preview."))
                    .into_any_element();
            }
            return body
                .child(Label::new("Building preview…"))
                .into_any_element();
        };
        let readiness = match projection.preview.preview().readiness() {
            PreviewReadiness::Ready => "The selected preview has no naming conflicts.",
            PreviewReadiness::Invalid => "Resolve every invalid name or conflict.",
            PreviewReadiness::EmptySelection => "Select files to create a preview.",
            PreviewReadiness::AllNoOp => "The selected names are unchanged.",
        };
        body = body
            .child(Label::new(format!(
                "{} visible • {}",
                review.visible.len(),
                projection.totals
            )))
            .child(Label::new(readiness));
        if let Some(error) = projection.preview.preview().rule_errors().first() {
            body = body.child(Label::new(format!("Rule error: {error:?}")));
        }
        let visible = review.visible.clone();
        let selected = review.selected.clone();
        let files = review.files.clone();
        let owner = cx.weak_entity();
        let palette = appearance::current(cx).palette;
        let sort = review.sort;
        let heading = |id: &'static str, label: &'static str, column: ReviewSortColumn, width: f32| {
            let indicator = if sort.column == column {
                if sort.descending { " ↓" } else { " ↑" }
            } else {
                ""
            };
            let rendered = visible.clone();
            div().w(px(width)).flex_shrink_0().pr_1().overflow_hidden().child(
                self.jump.button(Button::new(id).small().label(format!("{label}{indicator}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.sort_by(receipt, &rendered, column, cx)
                    })), id, label, match column {
                        ReviewSortColumn::OriginalName => 1_000_010,
                        ReviewSortColumn::RelativePath => 1_000_011,
                        ReviewSortColumn::FullPath => 1_000_012,
                        ReviewSortColumn::ProposedPath => 1_000_013,
                        ReviewSortColumn::Status => 1_000_014,
                        ReviewSortColumn::ScanOrder => 1_000_015,
                    }, true, cx),
            )
        };
        // Kit labels default to the constructor call site. Scope each repeated
        // cell by its column within the header or stable scan-entry row.
        let headings = div()
            .id("rename-headings")
            .flex()
            .items_center()
            .child(cell("include", "Include", 70.))
            .child(cell("select", "Select", 65.))
            .child(heading("rename-sort-name", "Original filename", ReviewSortColumn::OriginalName, 165.))
            .child(heading("rename-sort-relative", "Relative path", ReviewSortColumn::RelativePath, 165.))
            .child(heading("rename-sort-source", "Original full path", ReviewSortColumn::FullPath, 255.))
            .child(heading("rename-sort-target", "Proposed path", ReviewSortColumn::ProposedPath, 255.))
            .child(heading("rename-sort-status", "Status", ReviewSortColumn::Status, 250.));
        let paint = self.jump.clone();
        let list = gpui_kit::uniform_list("rename-files", visible.len(), move |range, _, app| {
            range
                .filter_map(|i| {
                    let row = projection.preview.preview().rows().get(*visible.get(i)?)?;
                    let entry = row.entry_ref();
                    let relative = files.get(&entry)?;
                    let included = !matches!(row.status(), PreviewRowStatus::Excluded);
                    let is_selected = selected.contains(&entry);
                    let file = row.source_name().to_string_lossy();
                    let check = |include: bool, checked: bool| {
                        let weak = owner.clone();
                        let rendered = visible.clone();
                        let action = if include { "Include" } else { "Select" };
                        let control = Checkbox::new((action, entry.0 as usize))
                            .checked(checked)
                            .accessibility_label(format!("{action} {file}"))
                            .child(indicator(checked, palette))
                            .on_change(move |state, _, _, app| {
                                let checked = state == CheckboxState::Checked;
                                let update = if include {
                                    (
                                        entry,
                                        None,
                                        Some(if checked {
                                            EntryInclusion::Included
                                        } else {
                                            EntryInclusion::Excluded
                                        }),
                                    )
                                } else {
                                    (entry, Some(checked), None)
                                };
                                let _ = weak.update(app, |view, cx| {
                                    if view.review.as_ref().is_some_and(|review| review.visible_current(&rendered)) {
                                        view.update_rows(receipt, &[update], cx);
                                    }
                                });
                            });
                        paint.checkbox(control, format!("entry/{}/{action}", entry.0),
                            if include { "Include file" } else { "Select file" },
                            2_000_000 + i as u64 * 2 + u64::from(!include), true, app)
                    };
                    let status: String = match row.status() {
                        PreviewRowStatus::Ready => "Ready".into(),
                        PreviewRowStatus::NoOp => "No-op (unchanged)".into(),
                        PreviewRowStatus::Unselected => "Not selected".into(),
                        PreviewRowStatus::Excluded => "Excluded from preview".into(),
                        PreviewRowStatus::Ineligible => "Cannot be renamed".into(),
                        PreviewRowStatus::Invalid(reason) => format!("Invalid: {reason:?}"),
                        PreviewRowStatus::Conflict(reason) => format!("Conflict: {reason:?}"),
                    };
                    Some(
                        div()
                            .id(("rename-row", entry.0 as usize))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .child(div().w(px(70.)).child(check(true, included)))
                            .child(div().w(px(65.)).child(check(false, is_selected)))
                            .child(cell("filename", file.into_owned(), 165.))
                            .child(cell("relative", relative.display().to_string(), 165.))
                            .child(path_cell("source", entry, row.source_path()))
                            .child(match row.proposed_path() {
                                Some(path) => path_cell("target", entry, path),
                                None => cell("target", "—", 255.).into_any_element(),
                            })
                            .child(cell("status", status, 250.))
                            .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .h(px(240.))
        .w_full();
        body.child(
            div()
                .id("rename-horizontal")
                .min_w(px(0.))
                .max_w_full()
                .overflow_x_scroll()
                .track_scroll(&self.horizontal_scroll)
                .child(
                    div()
                        .w(px(1225.))
                        .flex()
                        .flex_col()
                        .child(headings)
                        .child(list),
                ),
        )
        .into_any_element()
    }
}

fn path_cell(kind: &'static str, entry: SnapshotEntryRef, path: &std::path::Path) -> AnyElement {
    let full = path.display().to_string();
    let label = if full.chars().count() > 31 {
        let tail = full
            .chars()
            .rev()
            .take(29)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        format!("…{tail}")
    } else {
        full.clone()
    };
    div()
        .id((kind, entry.0 as usize))
        .w(px(255.))
        .flex_shrink_0()
        .pr_1()
        .overflow_hidden()
        .tooltip(move |_, cx| {
            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(full.clone()))
                .into()
        })
        .child(Label::new(label).id(kind).truncate())
        .into_any_element()
}

fn cell(id: &'static str, text: impl Into<SharedString>, width: f32) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .pr_1()
        .overflow_hidden()
        .child(Label::new(text).id(id).truncate())
}

impl Render for BatchRenameView {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mount = self.mount;
        let root = self.root.clone();
        let publisher = self.prepare_jump(window, cx);
        let content = if self.confirmation.is_some() {
            self.confirmation_panel(cx)
        } else {
            div().flex().flex_col().gap_2().w_full().min_w_0()
                .child(self.toolbar(cx))
                .child(self.folder_tree(cx))
                .child(self.rules(cx))
                .child(self.results(cx))
                .child(self.operations(cx))
                .into_any_element()
        };
        div()
            .id("batch-rename-pane")
            .role(Role::Group)
            .aria_label("Batch Renamer")
            .key_context("BatchRenamePane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .when_some(self.presentation_error.as_ref().or(self.geometry_error.as_ref()), |row, error| {
                row.child(Label::new(error.clone()))
            })
            .child(
                div()
                    .id("rename-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w_0()
                    .w_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(content),
            )
            .when(self.confirmation.is_none(), |pane| pane.child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .pr_5()
                    .when(self.popout, |row| row.child(self.jump.button(Button::new("rename-dock").label("Dock")
                        .disabled(self.rehosting || self.picker.is_some() || self.confirmation.is_some())
                        .on_click(cx.listener(|view, _, _, cx| view.request_rehost(false, cx))),
                        "dock", "Dock Batch Renamer", 4_000_000, !self.rehosting && self.picker.is_none(), cx)))
                    .child(self.jump.button(Button::new("rename-close").label("Close").on_click(
                        move |_, window, app| {
                            let root = root.clone();
                            window.defer(app, move |window, app| {
                                let _ = root.update(app, |root, cx| {
                                    root.close_batch_rename_view(mount, window, cx)
                                });
                            });
                        },
                    ), "close", "Close Batch Renamer", 4_000_001, true, cx))
                    .child(
                        self.jump.button(Button::new("rename-preview")
                            .label("Preview")
                            .disabled(self.review.is_none())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.current(mount) && view.review.is_some() {
                                    view.request_preview(cx);
                                }
                            })), "preview", "Preview rename plan", 4_000_002, self.review.is_some(), cx),
                    ),
            ))
            .children(publisher)
    }
}

impl RootWindow {
    pub(super) fn sync_batch_rename_workspace_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let mount = self.root_window.and_then(|host| {
            let view = self.batch_rename_view.as_ref()?.read(cx);
            view.is_mounted_in(host.window_id(), false).then_some(view.mount)
        });
        let Some(mount) = mount else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_preserving_focus(KEY, mount);
        }
        Some(mount)
    }

    #[inline(never)]
    pub(super) fn open_batch_rename_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        if self.batch_rename_popup.is_some() { self.reveal_hosted_popup::<BatchRenameView>(window, cx); return; }
        let mount = if let Some(view) = &self.batch_rename_view {
            view.update(cx, |view, cx| {
                if !view.open {
                    let next = view.mount.generation.wrapping_add(1).max(1);
                    view.mount = MountIdentity {
                        generation: next,
                        session_epoch: next,
                    };
                    view.host_mount = view.owner.attach();
                    view.host = window.window_handle();
                    view.native = checked_active_dialog_owner(window).ok().flatten();
                    view.popout = false; view.rehosting = false;
                    view.open = true;
                    cx.notify();
                }
                view.mount
            })
        } else {
            let mount = MountIdentity {
                generation: 1,
                session_epoch: 1,
            };
            let root = cx.weak_entity();
            let admission = self.restart_admission.clone();
            let worker = self.batch_rename_coordinator.clone();
            self.batch_rename_view =
                Some(cx.new(|cx| BatchRenameView::new(root, admission, worker, mount, window, cx)));
            mount
        };
        self.sync_batch_rename_workspace_mount(cx);
        if !runtime(&self.batch_rename_coordinator).journal_ready {
            if let Some(view) = &self.batch_rename_view {
                view.update(cx, |view, cx| view.watch_runtime(None, cx));
            }
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        let prefers_popup = multi_launcher::settings::UtilityToolKey::parse("batch-rename").ok().is_some_and(|key|
            self.utility_presentations.preference(key).unwrap_or(multi_launcher::settings::RememberedPresentation::Docked)
                == multi_launcher::settings::RememberedPresentation::Popout);
        if prefers_popup {
            if let Some(view) = self.batch_rename_view.clone() {
                let weak = view.downgrade();
                cx.spawn(async move |_, cx| { let _ = weak.update(cx, |view, cx| view.request_rehost(true, cx)); }).detach();
            }
        }
        cx.notify();
    }

    fn close_batch_rename_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.batch_rename_view.as_ref().is_some_and(|view| { let view = view.read(cx); view.mount == mount && view.is_mounted_in(window.window_handle().window_id(), view.popout) && !view.rehosting && view.picker.is_none() }) {
            return;
        }
        if let Some(view) = &self.batch_rename_view {
            view.update(cx, |view, cx| {
                view.retire();
                cx.notify();
            });
        }
        if self.batch_rename_popup.take().is_some() {
            window.remove_window();
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_batch_rename_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.batch_rename_view.as_ref().map(|v| v.read(cx)) else {
            return false;
        };
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !view.is_mounted_in(window.window_handle().window_id(), view.popout)
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            self.pane_escape_latched = true;
            let dismissed = self.batch_rename_view.as_ref().is_some_and(|view| {
                view.update(cx, |view, cx| {
                    let dismissed = view.dismiss_confirmation(cx);
                    if dismissed { view.focus.focus(window, cx); }
                    dismissed
                })
            });
            if !dismissed {
                self.close_batch_rename_view(mount, window, cx);
            }
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.batch_rename_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    if root.sync_batch_rename_workspace_mount(cx).is_none() { return None; }
    let mount = root.batch_rename_view.as_ref()?.read(cx).mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.batch_rename_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let rehost_view = view.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("batch-rename-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Batch Renamer").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(Button::new("batch-rename-popout").label("Pop Out")
            .disabled(view.read(cx).rehosting || view.read(cx).picker.is_some() || view.read(cx).confirmation.is_some())
            .on_click(cx.listener(move |_, _, window, cx| {
                let view = rehost_view.downgrade();
                window.defer(cx, move |window, app| {
                    let _ = view.update(app, |view, cx| {
                        if view.current(mount) && view.is_mounted_in(window.window_handle().window_id(), false) {
                            view.request_rehost(true, cx);
                        }
                    });
                });
            })))
        .child(
            Button::new("batch-rename-close")
                .label("×")
                .accessibility_label("Close Batch Renamer")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_batch_rename_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("batch-rename-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Batch Renamer")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("BatchRenamePane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "batch-rename-floating-frame".into(),
            "Batch Renamer",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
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
    use super::RuleKind;
    use multi_launcher::batch_rename::{CaseConversion, RenameRule};

    fn empty_undo_test_receipt() -> multi_launcher::batch_rename_transaction::RenameRecoveryReceipt {
        serde_json::from_value(serde_json::json!({
            "id": "test",
            "root_path": "fixture",
            "root_identity": multi_launcher::file_operations::NativeFileIdentity::default(),
            "generation": 1,
            "rules_revision": 1,
            "status": "applied",
            "entries": [],
            "pending_move": null,
            "message": "test"
        })).unwrap()
    }

    #[test]
    fn batch_rename_confirmation_pages_cover_every_file_without_overflow() {
        use super::confirmation_page_range;
        assert_eq!(confirmation_page_range(0, 0), 0..0);
        assert_eq!(confirmation_page_range(32, 0), 0..32);
        assert_eq!(confirmation_page_range(33, 0), 0..32);
        assert_eq!(confirmation_page_range(33, 1), 32..33);
        assert_eq!(confirmation_page_range(33, usize::MAX), 32..33);
        assert_eq!(confirmation_page_range(2_048, 63), 2_016..2_048);
        let last = confirmation_page_range(usize::MAX, usize::MAX);
        assert_eq!(last.end, usize::MAX);
        assert!(!last.is_empty());
    }

    #[test]
    fn batch_rename_number_fields_have_distinct_accessibility_nodes() {
        use super::*;
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            BatchRenameView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()),
                Arc::new(Mutex::new(None)), mount, window, cx)
        });
        handle.update(&mut app, |view, window, cx| {
            view.add_rule(RuleKind::Number, window, cx);
            assert_eq!(view.rules[0].fields.len(), 3);
        }).unwrap();
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| { window.draw(cx).clear(cx); });
    }

    #[test]
    fn batch_rename_host_transfer_rotates_authority_and_preserves_draft() {
        use super::*;
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let slot = Arc::new(Mutex::new(None));
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            BatchRenameView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), slot, mount, window, cx)
        });
        handle.update(&mut app, |view, window, cx| {
            view.root_path = Some(ExplicitDirectoryRoot::new(std::env::temp_dir()).unwrap());
            view.recursive = true;
            view.confirmation = Some(Confirmation::Undo {
                mount, receipt: Arc::new(empty_undo_test_receipt()), details: Arc::new(Vec::new()),
            });
            view.request_rehost(true, cx);
            assert!(!view.rehosting, "confirmation blocks a host transfer");
            view.dismiss_confirmation(cx);
            let old = view.host_mount.clone();
            let host = window.window_handle();
            view.replace_mount(host, None, cx);
            assert!(!old.is_current());
            assert!(!view.current(mount));
            assert!(view.recursive && view.root_path.is_some());
            view.focus(window, cx);
            assert!(view.owns_focus(window, cx), "the destination owns focus after Dock");
            let destination = view.host_mount.clone();
            view.replace_mount(host, None, cx);
            assert!(!destination.is_current(), "rollback also revokes destination authority");
            assert!(view.recursive && view.root_path.is_some());
        }).unwrap();
    }

    #[test]
    fn batch_rename_recovery_status_blocks_new_apply() {
        use multi_launcher::batch_rename_transaction::RenameTransactionStatus as Status;
        for status in [Status::Applying, Status::Undoing, Status::RecoveryRequired] {
            assert!(super::blocks_apply(status));
        }
        for status in [Status::Applied, Status::Undone, Status::Restored, Status::Cancelled] {
            assert!(!super::blocks_apply(status));
        }
    }

    #[cfg(windows)]
    #[test]
    fn batch_rename_hosted_confirmation_applies_and_undoes_after_close() {
        use super::*;
        use multi_launcher::file_operations::{scan_rename_root, RenameScanRequest, ScanCancellation};
        use std::time::Instant;

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("files");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("alpha.txt"), b"alpha").unwrap();
        let worker = RenameScanCoordinator::new_with_journal(
            fixture.path().join(multi_launcher::batch_rename_transaction::RECOVERY_JOURNAL_FILE),
        ).unwrap();
        let slot = Arc::new(Mutex::new(Some(worker)));
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let state = runtime(&slot);
                if !state.operation_active && (state.journal_ready || state.journal_error.is_some()) {
                    return state;
                }
                assert!(Instant::now() < deadline, "rename worker timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        assert!(wait().journal_ready);
        let result = scan_rename_root(
            RenameScanRequest::new(ExplicitDirectoryRoot::new(root.clone()).unwrap(), false, RenameScanGeneration(1)),
            &ScanCancellation::new(),
        );
        let updates: Vec<_> = result.rows().iter()
            .filter(|row| row.kind() == SnapshotEntryKind::File)
            .map(|row| (row.entry_ref(), Some(true), None)).collect();
        let mut review = Review::accept(result, RenameScanGeneration(1)).unwrap();
        review.update(&updates).unwrap();
        let rules = RenameRuleSet::new(ExtensionPolicy::Preserve, vec![RenameRule::Prefix("new-".into())]);
        review.projection = Some(Arc::new(Projection::build(&review.snapshot, &review.files, &rules)));
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            super::super::appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let host_slot = slot.clone();
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            BatchRenameView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), host_slot, mount, window, cx)
        });
        handle.update(&mut app, |view, _, cx| {
            view.review = Some(review);
            let receipt = view.receipt().unwrap();
            let projection = view.review.as_ref().unwrap().projection.as_ref().unwrap().clone();
            let review = view.review.as_ref().unwrap();
            let other_projection = Arc::new(Projection::build(&review.snapshot, &review.files, &rules));
            let stale = PreviewReceipt { revision: receipt.revision.wrapping_add(1), ..receipt };
            view.begin_apply(mount, stale, &projection, cx);
            assert!(view.confirmation.is_none(), "a stale preview cannot create a confirmation");
            view.begin_apply(mount, receipt, &other_projection, cx);
            assert!(view.confirmation.is_none(), "a replaced projection cannot create a confirmation");
            view.begin_apply(mount, receipt, &projection, cx);
            let old_revision = view.confirmation_revision;
            view.review.as_mut().unwrap().projection = Some(other_projection);
            assert!(!view.confirmation_current(), "replacement invalidates the frozen confirmation");
            view.submit_confirmation(mount, old_revision, cx);
            assert!(view.confirmation.is_some());
            view.review.as_mut().unwrap().projection = Some(projection.clone());
            assert!(view.confirmation_current());
            assert!(view.dismiss_confirmation(cx));
            view.submit_confirmation(mount, old_revision, cx);
            assert!(!runtime(&slot).operation_active);
            view.begin_apply(mount, receipt, &projection, cx);
            let revision = view.confirmation_revision;
            view.submit_confirmation(mount, old_revision, cx);
            assert!(view.confirmation.is_some());
            view.submit_confirmation(mount, revision, cx);
            view.submit_confirmation(mount, revision, cx);
            view.retire();
        }).unwrap();
        let state = wait();
        assert!(root.join("new-alpha.txt").exists(), "{:?}", state.last_message);
        let id = state.receipts.iter().find(|receipt| receipt.status().can_undo()).unwrap().id().to_owned();
        let reopened = MountIdentity { generation: 2, session_epoch: 2 };
        handle.update(&mut app, |view, _, cx| {
            view.open = true;
            view.host_mount = view.owner.attach();
            view.mount = reopened;
            view.confirmation_revision += 1;
            view.begin_undo(reopened, &id, cx);
            assert!(view.confirmation_current());
            let Some(Confirmation::Undo { receipt, details, .. }) = &view.confirmation else { panic!("Undo review was not opened"); };
            assert_eq!(receipt.root_path(), root.as_path());
            assert_eq!(details.as_slice(), &[format!("{} → {}", receipt.root_path().join("new-alpha.txt").display(), receipt.root_path().join("alpha.txt").display())]);
            let original = receipt.clone();
            let mut changed = serde_json::to_value(receipt.as_ref()).unwrap();
            changed["message"] = serde_json::Value::String("changed after review".into());
            let changed = Arc::new(serde_json::from_value(changed).unwrap());
            if let Some(Confirmation::Undo { receipt, .. }) = &mut view.confirmation { *receipt = changed; }
            assert!(!view.confirmation_current(), "a changed receipt cannot authorize Undo");
            if let Some(Confirmation::Undo { receipt, .. }) = &mut view.confirmation { *receipt = original; }
            view.submit_confirmation(mount, view.confirmation_revision, cx);
            assert!(view.confirmation.is_some());
            view.submit_confirmation(reopened, view.confirmation_revision, cx);
            view.retire();
        }).unwrap();
        let state = wait();
        assert!(root.join("alpha.txt").exists(), "{:?}", state.last_message);
        assert!(!root.join("new-alpha.txt").exists());
        shutdown_coordinator(&slot);
    }

    #[test]
    fn batch_rename_rule_fields_build_stock_defaults_and_preserve_order() {
        let rules = [
            RuleKind::Prefix.build(&["pre-".into()]).unwrap(),
            RuleKind::Number.build(&["1".into(), "1".into(), "2".into()]).unwrap(),
            RuleKind::Suffix.build(&["-end".into()]).unwrap(),
            RuleKind::Lowercase.build(&[]).unwrap(),
            RuleKind::Uppercase.build(&[]).unwrap(),
        ];
        assert_eq!(rules, [
            RenameRule::Prefix("pre-".into()),
            RenameRule::Number { start: 1, step: 1, padding: 2 },
            RenameRule::Suffix("-end".into()),
            RenameRule::Case(CaseConversion::Lowercase),
            RenameRule::Case(CaseConversion::Uppercase),
        ]);
        assert!(RuleKind::Number.build(&["invalid".into(), "1".into(), "2".into()]).is_err());
        for padding in ["0", "32"] {
            assert!(RuleKind::Number.build(&["1".into(), "1".into(), padding.into()]).is_ok());
        }
        for padding in ["-1", "33", "invalid"] {
            assert!(RuleKind::Number.build(&["1".into(), "1".into(), padding.into()]).is_err());
        }
        assert_eq!(RuleKind::LiteralReplace.build(&["a".into(), "b".into()]).unwrap(),
            RenameRule::LiteralReplace { find: "a".into(), replace_with: "b".into() });
        assert_eq!(RuleKind::RegexReplace.build(&["(".into(), "$1".into()]).unwrap(),
            RenameRule::RegexReplace { pattern: "(".into(), replace_with: "$1".into() });
    }
    use super::{
        MountIdentity, RenameScanGeneration, ScanReceipt, provider_is_current, search_providers,
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn batch_rename_scan_receipts_retire_on_replace_close_and_reopen() {
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 1,
        };
        let generation = RenameScanGeneration(7);
        let issued = ScanReceipt { mount, generation };
        assert!(issued.current(true, mount, Some(generation)));
        assert!(!issued.current(true, mount, Some(RenameScanGeneration(8))));
        assert!(!issued.current(true, mount, None));
        assert!(!issued.current(false, mount, Some(generation)));
        let reopened = MountIdentity {
            generation: 2,
            session_epoch: 2,
        };
        assert!(!issued.current(true, reopened, Some(generation)));
    }

    #[test]
    fn batch_rename_requires_the_exact_enabled_provider_result() {
        let enabled = HashSet::from(["batch_rename".to_owned()]);
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let rows =
            search_providers::search_routed(installed.plugins(), " ReNaMe ", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "batch_rename");
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(
            " ReNaMe ",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "rename extra",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "rename",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let disabled = HashMap::from([("batch_rename".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            "rename",
            &action,
            Some(&enabled),
            Some(&disabled)
        ));
        action.args = Some("untrusted".into());
        assert!(!provider_is_current(
            "rename",
            &action,
            Some(&enabled),
            None
        ));
    }

    #[cfg(windows)]
    #[test]
    fn batch_rename_sort_preserves_snapshot_selection_and_numbering() {
        use super::{Projection, Review, ReviewSort, ReviewSortColumn};
        use super::{ExplicitDirectoryRoot, ExtensionPolicy, RenameRule, RenameRuleSet};
        use multi_launcher::file_operations::{RenameScanRequest, ScanCancellation, scan_rename_root};
        use std::sync::Arc;

        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("Nested")).unwrap();
        for name in ["z.txt", "a.txt", "Nested/a.txt", "B.txt"] {
            std::fs::write(temp.path().join(name), name).unwrap();
        }
        let root = ExplicitDirectoryRoot::new(temp.path().to_owned()).unwrap();
        let generation = RenameScanGeneration(11);
        let scan = scan_rename_root(
            RenameScanRequest::new(root, true, generation),
            &ScanCancellation::new(),
        );
        let mut review = Review::accept(scan, generation).unwrap();
        let rules = RenameRuleSet::new(
            ExtensionPolicy::Preserve,
            vec![RenameRule::Number { start: 1, step: 1, padding: 2 }],
        );
        let initial = Projection::build(&review.snapshot, &review.files, &rules);
        let selected = initial.preview.preview().rows().iter().filter_map(|row| {
            let relative = review.files.get(&row.entry_ref())?;
            (relative == std::path::Path::new("Nested/a.txt") || relative == std::path::Path::new("z.txt"))
                .then_some((row.entry_ref(), Some(true), None))
        }).collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        review.update(&selected).unwrap();
        let projection = Arc::new(Projection::build(&review.snapshot, &review.files, &rules));
        let proposed_names = projection.preview.preview().rows().iter().filter_map(|row| {
            row.proposed_path()?.file_name().map(|name| name.to_string_lossy().into_owned())
        }).collect::<Vec<_>>();
        assert_eq!(proposed_names, ["01a.txt", "02z.txt"]);
        let proposed = |projection: &Projection| projection.preview.preview().rows().iter()
            .map(|row| (row.entry_ref(), row.proposed_path().map(std::path::Path::to_owned)))
            .collect::<Vec<_>>();
        let numbering = proposed(&projection);
        review.projection = Some(projection.clone());
        review.rebuild_visible("");
        let scan_order = review.visible.clone();
        let names = |review: &Review| review.visible.iter().map(|&index| {
            let row = &review.projection.as_ref().unwrap().preview.preview().rows()[index];
            review.files[&row.entry_ref()].to_string_lossy().replace('\\', "/")
        }).collect::<Vec<_>>();
        let columns = [
            (ReviewSortColumn::OriginalName, vec!["B.txt", "Nested/a.txt", "a.txt", "z.txt"]),
            (ReviewSortColumn::RelativePath, vec!["B.txt", "Nested/a.txt", "a.txt", "z.txt"]),
            (ReviewSortColumn::FullPath, vec!["B.txt", "Nested/a.txt", "a.txt", "z.txt"]),
            (ReviewSortColumn::ProposedPath, vec!["B.txt", "a.txt", "z.txt", "Nested/a.txt"]),
            (ReviewSortColumn::Status, vec!["Nested/a.txt", "z.txt", "B.txt", "a.txt"]),
        ];
        let mut sort = ReviewSort::default();
        for (column, expected) in columns {
            sort.select(column);
            assert!(!sort.descending);
            review.sort = sort;
            review.rebuild_visible("");
            assert_eq!(names(&review), expected, "{column:?}");
            assert!(review.visible_updates(&scan_order, false).is_none());
            let ascending = review.visible.clone();
            sort.select(column);
            assert!(sort.descending);
            review.sort = sort;
            review.rebuild_visible("");
            assert_eq!(names(&review), expected.into_iter().rev().collect::<Vec<_>>(), "{column:?}");
            assert!(review.visible_updates(&ascending, true).is_none());
        }
        review.rebuild_visible("a.txt");
        assert_eq!(names(&review), ["a.txt", "Nested/a.txt"]);
        let filtered = review.visible.clone();
        let updates = review.visible_updates(&filtered, false).unwrap();
        assert_eq!(updates.len(), 2);
        assert!(updates.iter().all(|(entry, _, _)| review.files[entry].ends_with("a.txt")));
        assert_eq!(proposed(&projection), numbering);
        assert!(selected.iter().all(|(entry, _, _)| review.selected.contains(entry)));
        let rebuilt = Arc::new(Projection::build(&review.snapshot, &review.files, &rules));
        assert_eq!(proposed(&rebuilt), numbering);
        review.projection = Some(rebuilt);
        review.rebuild_visible("a.txt");
        assert!(review.visible_updates(&filtered, true).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn batch_rename_replaces_scope_rejects_stale_scans_and_previews_without_writing() {
        use super::{
            EntryInclusion, ExplicitDirectoryRoot, ExtensionPolicy, PreviewReadiness, Projection,
            RenameRule, RenameRuleSet, Review,
        };
        use multi_launcher::file_operations::{
            RenameScanRequest, ScanCancellation, scan_rename_root,
        };
        use std::sync::Arc;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        std::fs::create_dir(dir.join("Nested")).unwrap();
        let files = ["alpha.txt", "beta.txt", "Nested/nested.txt"];
        for file in files {
            std::fs::write(dir.join(file), file).unwrap();
        }
        let root = ExplicitDirectoryRoot::new(dir.to_owned()).unwrap();
        let scan = |recursive, generation| {
            scan_rename_root(
                RenameScanRequest::new(root.clone(), recursive, RenameScanGeneration(generation)),
                &ScanCancellation::new(),
            )
        };
        assert!(Review::accept(scan(false, 1), RenameScanGeneration(2)).is_err());
        let rules = RenameRuleSet::new(
            ExtensionPolicy::Preserve,
            vec![RenameRule::Prefix("pre-".into())],
        );
        for (recursive, generation, count) in [(false, 2, 2), (true, 3, 3)] {
            let mut review = Review::accept(
                scan(recursive, generation),
                RenameScanGeneration(generation),
            )
            .unwrap();
            let initial = Projection::build(&review.snapshot, &review.files, &rules);
            assert_eq!(
                initial.preview.preview().readiness(),
                PreviewReadiness::EmptySelection
            );
            assert_eq!(initial.filter("").len(), count);
            assert_eq!(initial.filter("ALPHA").len(), 1);
            assert_eq!(initial.filter("nested.txt").len(), usize::from(recursive));
            let initial = Arc::new(initial);
            review.projection = Some(initial.clone());
            review.visible = Arc::new(initial.filter("alpha.txt"));
            let rendered = review.visible.clone();
            assert_eq!(review.visible_updates(&rendered, true).unwrap().len(), 1);
            review.visible = Arc::new(initial.filter("beta.txt"));
            assert!(review.visible_updates(&rendered, true).is_none());
            assert!(review.visible_updates(&rendered, false).is_none());
            review.visible = Arc::new(initial.filter("alpha.txt"));
            assert!(review.visible_updates(&rendered, true).is_none());
            review.visible = Arc::new(initial.filter(""));
            let updates = review.visible_updates(&review.visible, true).unwrap();
            review.update(&updates).unwrap();
            let ready = Projection::build(&review.snapshot, &review.files, &rules);
            assert_eq!(ready.preview.preview().readiness(), PreviewReadiness::Ready);
            let ordered = RenameRuleSet::new(
                ExtensionPolicy::Preserve,
                vec![RenameRule::Prefix("pre-".into()), RenameRule::Suffix("-end".into())],
            ).with_revision(super::RulesRevision(2));
            let ordered_preview = Projection::build(&review.snapshot, &review.files, &ordered);
            for action in ordered_preview.preview.preview().plan().unwrap().actions() {
                let source = action.source_path();
                let stem = source.file_stem().unwrap().to_string_lossy();
                assert_eq!(action.target_path(), source.with_file_name(format!("pre-{stem}-end.txt")));
            }
            let invalid = RenameRuleSet::new(
                ExtensionPolicy::Preserve,
                vec![RenameRule::RegexReplace { pattern: "(".into(), replace_with: "".into() }],
            ).with_revision(super::RulesRevision(3));
            let invalid_preview = Projection::build(&review.snapshot, &review.files, &invalid);
            assert!(!invalid_preview.preview.preview().rule_errors().is_empty());
            assert_ne!(invalid_preview.preview.preview().readiness(), PreviewReadiness::Ready);
            let actions = ready.preview.preview().plan().unwrap().actions();
            assert_eq!(actions.len(), count);
            for action in actions {
                let name = action.source_path().file_name().unwrap().to_string_lossy();
                assert_eq!(
                    action.target_path(),
                    action.source_path().with_file_name(format!("pre-{name}"))
                );
                assert!(!action.target_path().exists());
            }
            let entry = updates[0].0;
            review
                .update(&[(entry, None, Some(EntryInclusion::Excluded))])
                .unwrap();
            assert!(review.selected.contains(&entry));
            assert_eq!(
                review
                    .snapshot
                    .preview(&rules)
                    .preview()
                    .plan()
                    .unwrap()
                    .actions()
                    .len(),
                count - 1
            );
        }
        for file in files {
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), file);
        }
    }
}
