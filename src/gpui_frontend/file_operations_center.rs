//! Retained File Operations Center. Draft editing and shared read-only transfer review.
use super::*;
mod job_details;
mod jump;
use gpui_kit::{base::RadioGroup, component::radio::Radio};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    file_operations::ScanCancellation,
    file_transfer::{
        EntryKind, EntrySnapshot, GroupChoice, ReviewChoice, ReviewGeneration, ReviewState, SourceNodeId,
        SourceObservation, TransferAction, TransferDraft, TransferLeaf, TransferReview, TransferJobId,
        TargetOccupancy, ApprovedTransferPlan, TransferQueueClient,
        inspect_exact_source_tree, inspect_picked_source_tree, inspect_source_tree, recheck_source_metadata, review_transfer,
        PreparedReceiptRetry, PreparedReceiptUndo, ReceiptDetail, ReceiptEntryDetail,
        ReceiptEntryStatus, ReceiptEvidenceRole, ReceiptHealth, ReceiptObservation, ReceiptSummary,
        InterruptedTransfer, ReceiptTarget, TransferHistoryError, TransferHistoryQuery, TransferHistoryValue, TransferReceiptId,
        TransferJobInfo, TransferJobStatus, TransferQueueSnapshot,
    },
    plugin::Plugin,
    plugins::file_operations::FileOperationsPlugin,
};
use std::path::PathBuf;
use utility_mount::{MountOwner, MountReceipt};
pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::FileOperationsCenter;
pub(super) const WAIT: &str = "Wait for File Operations to finish changing windows or choosing a path.";
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.,
    height: 320.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 800.,
    height: 650.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::Dialog(DialogCommand::FileOperationsCenter))
    ) && search_providers::search_routed(
        [&FileOperationsPlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == "file_operations" && current == *action)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ActionKind {
    #[default]
    Copy,
    Move,
    Duplicate,
}

#[derive(Clone, Copy)]
enum PickerKind {
    Files,
    Folder,
    Destination,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReviewRequest {
    sources: Vec<PathBuf>,
    exact_sources: Option<Vec<EntrySnapshot>>,
    expected_kind: Option<EntryKind>,
    transfer: TransferDraft,
}

fn approve_review(review: &TransferReview, generation: ReviewGeneration, cancel: &ScanCancellation) -> Result<ApprovedTransferPlan, String> {
    review.approve(generation, cancel).map_err(|e| e.to_string())
}

fn enqueue_reviewed(client: &TransferQueueClient, plan: ApprovedTransferPlan) -> Result<(), String> {
    client.enqueue(plan).map(|_| ()).map_err(|e| e.to_string())
}

fn enqueue_notice(result: Result<(), String>) -> Option<String> {
    result.err()
}

fn recovery_enqueue_notice(result: Result<(), String>) -> String {
    match result {
        Ok(()) => "Recovery added to the transfer queue.".into(),
        Err(error) => error,
    }
}

fn queue_start_hint(queued_armed: impl IntoIterator<Item = bool>) -> Option<&'static str> {
    queued_armed.into_iter().any(|armed| !armed)
        .then_some("Queued. Select Start to run the job.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecoveryVerb { Retry, Undo }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryIntent {
    Interrupted,
    Summaries,
    Detail(TransferReceiptId),
    Recover(TransferReceiptId, u32, RecoveryVerb),
    Discard(TransferReceiptId),
}

impl HistoryIntent {
    fn query(self) -> TransferHistoryQuery {
        match self {
            Self::Interrupted => TransferHistoryQuery::Interrupted,
            Self::Summaries => TransferHistoryQuery::Summaries,
            Self::Detail(id) => TransferHistoryQuery::Detail(id),
            Self::Recover(id, node, RecoveryVerb::Retry) => TransferHistoryQuery::Retry(id, node),
            Self::Recover(id, node, RecoveryVerb::Undo) => TransferHistoryQuery::Undo(id, node),
            Self::Discard(id) => TransferHistoryQuery::Discard(id),
        }
    }
}

fn recovery_eligible(detail: &ReceiptDetail, entry: &ReceiptEntryDetail, verb: RecoveryVerb) -> bool {
    if !detail.trusted_prefix || !detail.outline_complete { return false; }
    match verb {
        RecoveryVerb::Undo => detail.summary.health == ReceiptHealth::Completed
            && entry.verified_atomic_move.is_some(),
        RecoveryVerb::Retry => {
            let source = entry.evidence.iter().any(|e| e.role == ReceiptEvidenceRole::Source
                && e.observation == ReceiptObservation::SameRevision
                && e.recorded_revision.is_some_and(|revision| revision.kind == EntryKind::File));
            let retained = entry.evidence.iter().any(|e| matches!(e.role,
                ReceiptEvidenceRole::Output | ReceiptEvidenceRole::Stage | ReceiptEvidenceRole::Backup | ReceiptEvidenceRole::Quarantine)
                && !matches!(e.observation, ReceiptObservation::Vacant | ReceiptObservation::Unassigned));
            source && !retained && matches!(entry.status, ReceiptEntryStatus::Remaining
                | ReceiptEntryStatus::Failed | ReceiptEntryStatus::Cancelled | ReceiptEntryStatus::Blocked)
        }
    }
}

enum PreparedRecovery {
    Retry(PreparedReceiptRetry),
    Undo(PreparedReceiptUndo),
}

impl PreparedRecovery {
    fn paths(&self) -> (&std::path::Path, &std::path::Path) {
        match self {
            Self::Retry(p) => (p.source(), p.destination()),
            Self::Undo(p) => (p.source(), p.destination()),
        }
    }
    fn approve(self, cancel: &ScanCancellation) -> Result<ApprovedTransferPlan, String> {
        match self {
            Self::Retry(p) => p.approve(cancel),
            Self::Undo(p) => p.approve(cancel),
        }.map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HistoryTicket {
    mount: MountIdentity,
    request: u64,
    intent: HistoryIntent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InterruptedPreview {
    mount: MountIdentity,
    token: u64,
    row: InterruptedTransfer,
}

#[derive(Default)]
struct HistoryState {
    initialized: bool,
    request: Option<HistoryTicket>,
    interrupted: Vec<InterruptedTransfer>,
    interrupted_preview: Option<InterruptedPreview>,
    next_preview: u64,
    summaries: Vec<ReceiptSummary>,
    detail: Option<Arc<ReceiptDetail>>,
    page: usize,
    preview: Option<(HistoryTicket, PreparedRecovery)>,
    approving: Option<(HistoryTicket, ScanCancellation)>,
    enqueuing: Option<HistoryTicket>,
    discarding: Option<HistoryTicket>,
    notice: Option<String>,
}

impl HistoryState {
    fn busy(&self) -> bool {
        self.request.is_some() || self.approving.is_some() || self.enqueuing.is_some() || self.discarding.is_some()
    }
    fn finish_enqueue(&mut self, ticket: HistoryTicket) -> bool {
        if self.enqueuing != Some(ticket) { return false; }
        self.enqueuing = None;
        true
    }
    fn retire(&mut self) {
        if let Some((_, cancel)) = self.approving.take() { cancel.cancel(); }
        self.request = None;
        self.preview = None;
        self.interrupted_preview = None;
    }
    fn preview_interrupted(&mut self, mount: MountIdentity, row: &InterruptedTransfer) -> bool {
        if !self.initialized || self.busy() || !self.interrupted.contains(row) { return false; }
        let Some(token) = self.next_preview.checked_add(1) else { return false; };
        self.next_preview = token;
        self.preview = None;
        self.interrupted_preview = Some(InterruptedPreview { mount, token, row: row.clone() });
        true
    }
    fn take_interrupted(&mut self, mount: MountIdentity, preview: &InterruptedPreview) -> bool {
        if self.busy() || preview.mount != mount || self.interrupted_preview.as_ref() != Some(preview)
            || !self.interrupted.contains(&preview.row) { return false; }
        self.interrupted_preview = None;
        true
    }
    fn cancel_interrupted(&mut self, mount: MountIdentity, preview: &InterruptedPreview) -> bool {
        if preview.mount != mount || self.interrupted_preview.as_ref() != Some(preview) { return false; }
        self.interrupted_preview = None;
        true
    }
    fn finish_discard(&mut self, ticket: HistoryTicket) -> bool {
        if self.discarding != Some(ticket) { return false; }
        self.discarding = None;
        if self.request == Some(ticket) { self.request = None; }
        true
    }
    fn accepts(&self, ticket: HistoryTicket, mount: MountIdentity, request: u64) -> bool {
        self.request == Some(ticket) && ticket.mount == mount && ticket.request == request
    }
    fn take_preview(&mut self, ticket: HistoryTicket) -> Option<PreparedRecovery> {
        if !self.preview.as_ref().is_some_and(|(t, _)| *t == ticket) { return None; }
        self.preview.take().map(|(_, value)| value)
    }
}

fn review_draft(request: &ReviewRequest, cancel: &ScanCancellation) -> Result<TransferReview, String> {
    // File picks must not silently expand into trees. File Search can supply either kind.
    let tree = match (&request.exact_sources, request.expected_kind) {
        (Some(entries), _) => inspect_exact_source_tree(entries, cancel),
        (None, Some(kind)) => inspect_picked_source_tree(&request.sources, kind, cancel),
        (None, None) => inspect_source_tree(&request.sources, cancel),
    }
    .map_err(|err| err.to_string())?;
    let review = review_transfer(Arc::new(tree), request.transfer.clone(), cancel)
        .map_err(|err| err.to_string())?;
    for root in review.source().entries().iter().filter(|entry| entry.parent().is_none()) {
        if let SourceObservation::Ready(entry) = root.observation() {
            recheck_source_metadata(entry, cancel).map_err(|err| err.to_string())?;
        }
    }
    Ok(review)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ticket {
    mount: MountIdentity,
    revision: u64,
}

struct AlternativeDraft {
    value: String,
    input: Option<Entity<InputState>>,
    changes: Option<Subscription>,
}

impl Default for AlternativeDraft {
    fn default() -> Self { Self { value: String::new(), input: None, changes: None } }
}

fn retain_compatible_alternatives<K: Eq + std::hash::Hash, V>(drafts: &mut HashMap<K, V>, same_source: bool, eligible: &HashSet<K>) {
    if same_source { drafts.retain(|node, _| eligible.contains(node)); } else { drafts.clear(); }
}

fn retain_compatible_selection<K: Eq + std::hash::Hash>(selected: &mut HashSet<K>, same_source: bool, eligible: &HashSet<K>) {
    if same_source { selected.retain(|node| eligible.contains(node)); } else { selected.clear(); }
}

fn alternative_leaf(name: &str) -> Option<TransferLeaf> {
    TransferLeaf::new(std::ffi::OsStr::new(name)).ok()
}

fn matching_alternative_leaf(painted: Option<&TransferLeaf>, name: &str) -> Option<TransferLeaf> {
    alternative_leaf(name).filter(|leaf| Some(leaf) == painted)
}

#[derive(Default)]
struct Draft {
    revision: u64,
    sources: Vec<PathBuf>,
    exact_sources: Option<Vec<EntrySnapshot>>,
    expected_kind: Option<EntryKind>,
    action: ActionKind,
    destination: Option<PathBuf>,
    verify: bool,
    review_page: usize,
    picker: Option<Arc<AtomicBool>>,
    pending: Option<ScanCancellation>,
    enqueuing: Option<Ticket>,
    review: Option<Arc<TransferReview>>,
    notice: Option<String>,
}

impl Draft {
    fn ticket(&self, mount: MountIdentity) -> Ticket {
        Ticket {
            mount,
            revision: self.revision,
        }
    }
    fn invalidate(&mut self) {
        if let Some(lease) = self.picker.take() {
            lease.store(false, Ordering::Release);
        }
        if let Some(cancel) = self.pending.take() {
            cancel.cancel();
        }
        self.review = None;
        self.review_page = 0;
        self.notice = None;
        self.revision = self.revision.wrapping_add(1);
    }

    // An accepted plan may already be writing to the durable queue. Retain its
    // ownership across invalidation or host retirement until the worker settles.
    fn begin_enqueue(&mut self, mount: MountIdentity) -> Option<Ticket> {
        if self.enqueuing.is_some() || self.pending.is_some() || self.picker.is_some() || self.review.is_none() {
            return None;
        }
        self.invalidate();
        let ticket = self.ticket(mount);
        self.enqueuing = Some(ticket);
        Some(ticket)
    }

    fn finish_enqueue(&mut self, ticket: Ticket) -> bool {
        if self.enqueuing != Some(ticket) { return false; }
        self.enqueuing = None;
        true
    }
    fn select(&mut self, source: PathBuf) {
        self.invalidate();
        self.exact_sources = None;
        self.sources = vec![source];
        self.expected_kind = None;
    }

    fn select_downloads(&mut self, entries: Vec<EntrySnapshot>, moving: bool, suggestion: Option<PathBuf>) {
        self.invalidate();
        self.sources = entries.iter().map(EntrySnapshot::path).collect();
        self.exact_sources = Some(entries);
        self.expected_kind = None;
        self.action = if moving { ActionKind::Move } else { ActionKind::Copy };
        self.destination = suggestion;
    }
    fn edit(&mut self, action: ActionKind, verify: bool) {
        if self.action != action || self.verify != verify {
            self.invalidate();
            self.action = action;
            self.verify = verify;
        }
    }
    fn transfer(&self) -> Option<TransferDraft> {
        let action = match self.action {
            ActionKind::Copy => TransferAction::CopyTo(self.destination.clone()?),
            ActionKind::Move => TransferAction::MoveTo(self.destination.clone()?),
            ActionKind::Duplicate => TransferAction::Duplicate,
        };
        Some(TransferDraft { action, verify: self.verify })
    }
    fn commit_native(&mut self, presentation: Presentation, foreground: bool, path: &PathBuf) -> bool {
        if presentation != Presentation::Activating || !foreground || self.picker.is_some()
            || self.pending.is_some() || self.enqueuing.is_some() {
            return false;
        }
        self.select(path.clone());
        true
    }
    fn finish_picker(
        &mut self,
        lease: &Arc<AtomicBool>,
        current: bool,
        kind: PickerKind,
        selected: Option<Vec<PathBuf>>,
    ) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, lease))
        {
            return;
        }
        self.picker = None;
        let Some(paths) = selected.filter(|paths| current && !paths.is_empty()) else { return; };
        self.invalidate();
        match kind {
            PickerKind::Files => {
                self.exact_sources = None;
                self.sources = paths;
                self.expected_kind = Some(EntryKind::File);
            }
            PickerKind::Folder => {
                self.exact_sources = None;
                self.sources = vec![paths[0].clone()];
                self.expected_kind = Some(EntryKind::Directory);
            }
            PickerKind::Destination => self.destination = Some(paths[0].clone()),
        }
    }
    fn begin_review(
        &mut self,
        mount: MountIdentity,
    ) -> Option<(Ticket, ReviewRequest, ScanCancellation)> {
        if self.pending.is_some() || self.picker.is_some() || self.enqueuing.is_some() {
            return None;
        }
        if self.sources.is_empty() { return None; }
        let request = ReviewRequest {
            transfer: self.transfer()?,
            sources: self.sources.clone(),
            exact_sources: self.exact_sources.clone(),
            expected_kind: self.expected_kind,
        };
        self.invalidate();
        let cancel = ScanCancellation::new();
        self.pending = Some(cancel.clone());
        Some((self.ticket(mount), request, cancel))
    }
    fn finish_review(
        &mut self,
        mount: MountIdentity,
        ticket: Ticket,
        request: &ReviewRequest,
        result: Result<TransferReview, String>,
    ) {
        if ticket != self.ticket(mount)
            || self.sources != request.sources
            || self.exact_sources != request.exact_sources
            || self.expected_kind != request.expected_kind
            || self.transfer().as_ref() != Some(&request.transfer)
            || self.pending.take().is_none()
        {
            return;
        }
        match result {
            Ok(review) => self.review = Some(Arc::new(review)),
            Err(error) => self.notice = Some(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presentation {
    Closed,
    Attached,
    Opening,
    Detaching,
    Docking,
    Activating,
    ActivatingDirect,
    Native,
}

impl Presentation {
    fn restore_popout(self, has_source: bool, preference: Option<RememberedPresentation>) -> bool {
        self == Self::Closed && !has_source && preference == Some(RememberedPresentation::Popout)
    }

    fn rehost(self, active: bool) -> Self {
        match (self, active) {
            (Self::Attached, true) => Self::Opening,
            (Self::Native, true) => Self::Activating,
            (Self::Opening | Self::Detaching | Self::Docking, false) => Self::Attached,
            (Self::Activating | Self::ActivatingDirect, false) => Self::Native,
            (state, _) => state,
        }
    }
    fn transitioning(self) -> bool {
        matches!(self, Self::Opening | Self::Detaching | Self::Docking | Self::Activating | Self::ActivatingDirect)
    }
    fn native(self) -> bool {
        matches!(self, Self::Activating | Self::ActivatingDirect | Self::Native)
    }
    fn may_close(self, picker: bool, current_mount: bool) -> bool {
        current_mount && !picker && matches!(self, Self::Attached | Self::Native)
    }
    fn begin_manual(&mut self, draft: &Draft, ticket: Ticket, mount: MountIdentity) -> Option<bool> {
        if draft.pending.is_some() || draft.enqueuing.is_some()
            || !self.may_close(draft.picker.is_some(), draft.ticket(mount) == ticket) {
            return None;
        }
        let popout = *self == Self::Attached;
        *self = if popout { Self::Detaching } else { Self::Activating };
        Some(popout)
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Destination(EntityId, Presentation, Ticket);

pub(super) struct FileOperationsCenterView {
    presentation: Presentation,
    owner: MountOwner,
    pub(super) receipt: MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) host_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    draft: Draft,
    history: HistoryState,
    selected: HashSet<SourceNodeId>,
    alternatives: HashMap<SourceNodeId, AlternativeDraft>,
    selection_scope: Option<(Ticket, ReviewGeneration)>,
    activity_job: Option<TransferJobId>,
    reveal_job: Option<TransferJobId>,
    body_scroll: ScrollHandle,
    reorder_pending: bool,
    result_pages: HashMap<TransferJobId, usize>,
    expanded_sources: HashSet<TransferJobId>,
    jump: jump::Paint,
}

impl FileOperationsCenterView {
    pub(super) fn focus_activity_job(&mut self, job: TransferJobId, cx: &mut Context<Self>) {
        self.activity_job = Some(job);
        self.reveal_job = Some(job);
        cx.notify();
    }

    fn new(
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = MountOwner::default();
        let receipt = owner.attach();
        let mount = MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() };
        let view = Self {
            presentation: Presentation::Attached, owner, receipt, host, native, mount, root, admission,
            draft: Draft::default(), history: HistoryState::default(), selected: HashSet::new(), alternatives: HashMap::new(), selection_scope: None, activity_job: None, host_error: None, geometry_error: None,
            focus: cx.focus_handle(), resize_focus: cx.focus_handle(), reorder_pending: false, reveal_job: None,
            body_scroll: ScrollHandle::new(),
            result_pages: HashMap::new(), expanded_sources: HashSet::new(), jump: jump::Paint::default(),
        };
        view.watch_queue(cx);
        view
    }

    fn watches_queue(&self, receipt: &MountReceipt) -> bool {
        self.open() && receipt.is_current() && self.receipt.matches(receipt)
    }

    // A closed entity is reused on reopen. Bind the queue/history refresh to
    // each mount so that an old task cannot resume after a rapid host change.
    fn watch_queue(&self, cx: &mut Context<Self>) {
        let receipt = self.receipt.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                if !receipt.is_current() || !weak.update(cx, |view, cx| {
                    if !view.watches_queue(&receipt) { return false; }
                    view.ensure_history(cx);
                    cx.notify();
                    true
                }).unwrap_or(false) { break; }
            }
        }).detach();
    }
    pub(super) fn open(&self) -> bool { self.presentation != Presentation::Closed }
    pub(super) fn attached(&self) -> bool {
        matches!(self.presentation, Presentation::Attached | Presentation::Docking) && self.receipt.is_current()
    }
    pub(super) fn popout(&self) -> bool { self.presentation.native() }
    pub(super) fn rehosting(&self) -> bool { self.presentation.transitioning() }
    pub(super) fn close_blocked(&self) -> bool {
        self.rehosting() || self.draft.picker.is_some() || self.draft.enqueuing.is_some()
    }
    pub(super) fn mounted(&self, id: WindowId, popup: bool) -> bool {
        self.open() && self.receipt.is_current() && self.host.window_id() == id && self.popout() == popup
    }
    pub(super) fn replace_host(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        let retain_selection = self.draft.review.as_ref().is_some_and(|review|
            self.selection_scope == Some((self.draft.ticket(self.mount), review.generation())));
        for draft in self.alternatives.values_mut() {
            if let Some(input) = draft.input.take() { draft.value = input.read(cx).value().to_string(); }
            draft.changes = None;
        }
        self.history.retire();
        let enqueuing = self.history.enqueuing.take();
        let discarding = self.history.discarding.take();
        self.history = HistoryState { enqueuing, discarding, ..HistoryState::default() };
        self.host = host;
        self.native = native;
        self.receipt = self.owner.attach();
        self.mount = MountIdentity { generation: self.receipt.generation(), session_epoch: self.receipt.owner_identity() };
        if retain_selection {
            self.selection_scope = self.draft.review.as_ref().map(|review| (self.draft.ticket(self.mount), review.generation()));
        } else {
            self.selected.clear();
            self.selection_scope = None;
        }
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.watch_queue(cx);
        cx.notify();
    }
    pub(super) fn set_popout(&mut self, popup: bool) {
        self.presentation = match (popup, self.presentation) {
            (true, Presentation::Detaching) => Presentation::ActivatingDirect,
            (true, _) => Presentation::Activating,
            (false, _) => Presentation::Docking,
        };
    }
    pub(super) fn set_rehosting(&mut self, active: bool) {
        self.presentation = self.presentation.rehost(active);
    }
    pub(super) fn direct_popout(&self) -> bool { self.presentation == Presentation::Detaching }
    pub(super) fn direct_candidate(&self) -> bool { self.presentation == Presentation::ActivatingDirect }
    pub(super) fn candidate_current(&self, root: &RootWindow) -> bool {
        root.file_operations_popup.as_ref().is_some_and(|popup| {
            self.mounted(popup.window.window_id(), true) && popup.native == self.native
                && popup.native.is_some_and(|native| native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity))
        })
    }
    pub(super) fn transfer_unblocked(&self, prompt: bool, dialog: bool) -> bool {
        self.rehosting() && self.receipt.is_current() && !self.admission.is_fenced()
            && !prompt && !dialog && self.draft.picker.is_none() && self.draft.pending.is_none()
            && self.draft.enqueuing.is_none()
    }
    pub(super) fn dock_destination(&self, receipt: &MountReceipt, window: WindowId) -> bool {
        self.presentation == Presentation::Docking && self.mounted(window, false)
            && self.receipt.matches(receipt) && !self.admission.is_fenced()
    }
    pub(super) fn focus_dock(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }
    pub(super) fn shutdown(&mut self) {
        if self.open() {
            self.history.retire();
            self.owner.retire();
            self.presentation = Presentation::Closed;
            self.draft.invalidate();
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rehosting() && self.mounted(window.window_handle().window_id(), self.popout()) && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        !self.rehosting() && self.mounted(window.window_handle().window_id(), self.popout())
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn current(&self, ticket: Ticket, cx: &App) -> bool {
        self.open() && !self.rehosting() && self.receipt.is_current()
            && !self.admission.is_fenced()
            && ticket == self.draft.ticket(self.mount)
            && self.root.upgrade().is_some_and(|root| {
                self.installed(root.read(cx))
            })
    }

    fn draft_current(&self, ticket: Ticket, cx: &App) -> bool {
        self.draft.enqueuing.is_none() && self.current(ticket, cx)
    }

    fn installed(&self, root: &RootWindow) -> bool {
        if self.presentation == Presentation::Native {
            root.file_operations_popup.as_ref().is_some_and(|popup|
                popup.window.window_id() == self.host.window_id() && popup.native == self.native
                    && self.native.is_some_and(native_window_is_valid))
        } else {
            self.attached() && root.root_window.is_some_and(|w| w.window_id() == self.host.window_id())
                && self.native == root.native_window && root.floating_workspace.is_mounted(KEY, self.mount)
        }
    }

    fn request_rehost(&mut self, ticket: Ticket, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft_current(ticket, cx) || !self.mounted(window.window_handle().window_id(), self.popout())
            || window.has_active_prompt() || window.has_active_dialog(cx)
        { return; }
        let Some(source) = checked_active_dialog_owner(window).ok().flatten().filter(|n| {
            Some(*n) == self.native && current_foreground_identity() == Some(n.identity)
        })
        else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let owner = root.read(cx);
        if owner.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid)) {
            return;
        }
        let gesture = hash_dock::Gesture {
            source, foreground_authorized: true,
            visibility_revision: owner.root_visibility.request_revision.load(Ordering::Acquire),
        };
        let Some(popout) = self.presentation.begin_manual(&self.draft, ticket, self.mount) else { return; };
        self.host_error = None;
        let receipt = self.receipt.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_operations_rehost(popout, gesture, receipt, cx));
        }).detach();
        cx.notify();
    }

    fn edit(&mut self, ticket: Ticket, action: ActionKind, verify: bool, cx: &mut Context<Self>) {
        if self.draft_current(ticket, cx) && self.draft.picker.is_none() && self.draft.pending.is_none() {
            self.draft.edit(action, verify);
            cx.notify();
        }
    }

    fn choose(&mut self, ticket: Ticket, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft_current(ticket, cx) || self.draft.picker.is_some() || self.draft.pending.is_some()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let host = window.window_handle();
        let popout = self.popout();
        if !self.mounted(host.window_id(), popout) || window.has_active_prompt()
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|n| Some(*n) == self.native)
        else {
            self.draft.notice = Some("Activate File Operations before choosing a path.".into());
            cx.notify();
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let active = Arc::new(AtomicBool::new(true));
        self.draft.picker = Some(active.clone());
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
            match kind {
                PickerKind::Files => picker.pick_files(),
                PickerKind::Folder | PickerKind::Destination => picker.pick_folder().map(|path| vec![path]),
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let path = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let result = update_kit_window_content(host, &view, cx, |view, window, cx| {
                let current = view.current(ticket, cx)
                    && active.load(Ordering::Acquire)
                    && view.mounted(window.window_handle().window_id(), popout)
                    && view.native == Some(native)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    );
                view.draft.finish_picker(&active, current, kind, path);
                cx.notify();
            });
            if result.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.draft.finish_picker(&active, false, kind, None);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn review(&mut self, ticket: Ticket, cx: &mut Context<Self>) {
        if !self.draft_current(ticket, cx) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some((issued, request, cancel)) = self.draft.begin_review(self.mount) else {
            return;
        };
        self.alternatives.clear();
        self.selected.clear();
        self.selection_scope = None;
        let task = cx.background_executor().spawn(async move {
            let review = review_draft(&request, &cancel);
            (request, review)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let (request, result) = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.current(issued, cx) {
                    view.draft.finish_review(view.mount, issued, &request, result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn alternative_input(&mut self, node: SourceNodeId, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let draft = self.alternatives.entry(node).or_default();
        if let Some(input) = &draft.input { return input.clone(); }
        let value = draft.value.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Alternative filename").character_limit(255).default_value(value));
        let changes = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            if let Some(draft) = view.alternatives.get_mut(&node).filter(|draft| draft.input.as_ref() == Some(&input)) {
                draft.value = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        draft.input = Some(input.clone());
        draft.changes = Some(changes);
        input
    }

    fn alternative_current(&self, ticket: Ticket, generation: ReviewGeneration, page: usize, index: usize,
        node: SourceNodeId, input: &Entity<InputState>, cx: &App) -> bool {
        self.draft_current(ticket, cx) && self.draft.pending.is_none() && self.draft.picker.is_none()
            && self.draft.review_page == page
            && !input.read(cx).has_active_composition()
            && self.alternatives.get(&node).is_some_and(|draft| draft.input.as_ref() == Some(input))
            && self.draft.review.as_ref().is_some_and(|review| review.generation() == generation
                && review.rows().get(index).is_some_and(|row| row.source() == node && matches!(row.state(), ReviewState::Conflict(_))))
    }

    fn review_choice(
        &mut self, ticket: Ticket, generation: ReviewGeneration,
        choice: impl FnOnce(&TransferReview, &ScanCancellation) -> Result<TransferReview, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.draft_current(ticket, cx) || self.draft.pending.is_some() { return; }
        let Some(review) = self.draft.review.clone().filter(|r| r.generation() == generation) else { return; };
        let source = review.source().clone();
        let Some(permit) = self.admission.admit() else { return; };
        let cancel = ScanCancellation::new();
        self.draft.pending = Some(cancel.clone());
        let task = cx.background_executor().spawn(async move { choice(&review, &cancel) });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.current(ticket, cx) && view.draft.review.as_ref().is_some_and(|r| r.generation() == generation)
                    && view.draft.pending.take().is_some()
                {
                    match result {
                        Ok(review) => {
                            let same_source = Arc::ptr_eq(&source, review.source());
                            let eligible = review.rows().iter().filter(|row| matches!(row.state(), ReviewState::Conflict(_)))
                                .map(|row| row.source()).collect();
                            retain_compatible_alternatives(&mut view.alternatives, same_source, &eligible);
                            retain_compatible_selection(&mut view.selected, same_source, &eligible);
                            view.selection_scope = Some((ticket, review.generation()));
                            view.draft.review = Some(Arc::new(review)); view.draft.notice = None;
                        }
                        Err(error) => view.draft.notice = Some(error),
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn queue(&mut self, ticket: Ticket, generation: ReviewGeneration, cx: &mut Context<Self>) {
        if !self.draft_current(ticket, cx) || self.draft.pending.is_some() || self.history.busy() || self.reorder_pending { return; }
        let Some(review) = self.draft.review.clone().filter(|r| r.generation() == generation) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let cancel = ScanCancellation::new();
        self.draft.pending = Some(cancel.clone());
        let task = cx.background_executor().spawn(async move { approve_review(&review, generation, &cancel) });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !view.current(ticket, cx) || !view.draft.review.as_ref().is_some_and(|r| r.generation() == generation)
                    || view.draft.pending.take().is_none() { return; }
                let plan = match result {
                    Ok(plan) => plan,
                    Err(error) => { view.draft.notice = Some(error); cx.notify(); return; }
                };
                let Some(root) = view.root.upgrade() else { return; };
                let client = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).queue_client();
                // Approval has been accepted. Consume this review before durable enqueue.
                let Some(issued) = view.draft.begin_enqueue(view.mount) else { return; };
                let task = cx.background_executor().spawn(async move { enqueue_reviewed(&client, plan) });
                cx.spawn(async move |weak, cx| {
                    let _permit = _permit;
                    let result = task.await;
                    let _ = weak.update(cx, |view, cx| {
                        if !view.draft.finish_enqueue(issued) { return; }
                        if view.current(issued, cx) {
                            view.draft.notice = enqueue_notice(result);
                        }
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn order_current(&self, ticket: Ticket, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.reorder_pending || self.draft.picker.is_some() || self.draft.pending.is_some()
            || self.draft.enqueuing.is_some()
            || !self.current(ticket, cx) || !self.mounted(window.window_handle().window_id(), self.popout())
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
        { return false; }
        #[cfg(windows)]
        return checked_active_dialog_owner(window).ok().flatten().is_some_and(|owner| {
            self.native == Some(owner) && current_foreground_identity() == Some(owner.identity)
        });
        #[cfg(not(windows))]
        true
    }

    fn start_queue(&mut self, ticket: Ticket, displayed: &[(TransferJobId, bool)], window: &mut Window, cx: &mut Context<Self>) {
        if !self.order_current(ticket, window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(_permit) = self.admission.admit() else { return; };
        let jobs = root.read(cx).transfer_jobs.clone();
        let result = match jobs.try_lock() {
            Ok(mut jobs) => jobs.try_start_if_current(displayed),
            Err(_) => Ok(None),
        };
        match result {
            Ok(Some(_)) => {}
            Ok(None) => self.draft.notice = Some("The transfer queue is busy or changed. Review it before starting.".into()),
            Err(error) => self.draft.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    fn queue_command(&mut self, ticket: Ticket, command: QueueCommand, cx: &mut Context<Self>) {
        if !self.draft_current(ticket, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let jobs = root.read(cx).transfer_jobs.clone();
        let Some(permit) = self.admission.admit() else { return; };
        let client = {
            let jobs = jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !queue_command_current(&jobs.snapshot(), &command) { return; }
            match command {
                QueueCommand::Pause(id) => { jobs.pause(id); cx.notify(); return; }
                QueueCommand::Resume(id) => { jobs.resume(id); cx.notify(); return; }
                _ => jobs.queue_client(),
            }
        };
        let reorder = matches!(command, QueueCommand::Reorder(_));
        if reorder {
            self.reorder_pending = true;
            cx.notify();
        }
        let task = cx.background_executor().spawn(async move {
            match command {
                QueueCommand::Cancel(id) => client.try_cancel(id).map(|_| ()).map_err(|e| e.to_string()),
                QueueCommand::Reorder(step) => step.apply(&client),
                _ => Ok(()),
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if reorder {
                    view.reorder_pending = false;
                    cx.notify();
                }
                if view.current(ticket, cx) {
                    if let Err(error) = result { view.draft.notice = Some(error); }
                    cx.notify();
                }
            });
        }).detach();
    }

    fn inspect_job_receipt(&mut self, mount: MountIdentity, job: TransferJobId, receipt: TransferReceiptId, cx: &mut Context<Self>) {
        if self.mount != mount || self.history.busy() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let snapshot = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
        if !snapshot.history.iter().any(|row| row.id == job && row.receipt_id == Some(receipt)) { return; }
        self.history_action(mount, HistoryIntent::Detail(receipt), cx);
    }

    fn result_page(&mut self, ticket: Ticket, id: TransferJobId, result: Arc<multi_launcher::file_transfer::TransferJobResult>, displayed_page: usize, page: usize, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) { return; }
        if self.result_pages.get(&id).copied().unwrap_or(0) != displayed_page { return; }
        let (_, Some(report)) = job_details::report(&result) else { return; };
        if page >= report.rows.len().div_ceil(job_details::RESULT_PAGE_ROWS).max(1) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let snapshot = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
        if !snapshot.history.iter().any(|row| row.id == id && row.result.as_ref().is_some_and(|r| Arc::ptr_eq(r, &result))) { return; }
        self.result_pages.insert(id, page);
        cx.notify();
    }

    fn toggle_job_sources(&mut self, ticket: Ticket, id: TransferJobId, expanded: bool, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) || self.expanded_sources.contains(&id) != expanded { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let snapshot = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
        if !snapshot.queued.iter().any(|job| job.id == id && job.roots.len() > 1) { return; }
        if expanded { self.expanded_sources.remove(&id); } else { self.expanded_sources.insert(id); }
        cx.notify();
    }

    fn ensure_history(&mut self, cx: &mut Context<Self>) {
        if !self.history.initialized && !self.history.busy() && self.draft.pending.is_none()
            && self.draft_current(self.draft.ticket(self.mount), cx) {
            self.history_query(HistoryIntent::Interrupted, cx);
        }
    }

    fn history_action(&mut self, mount: MountIdentity, intent: HistoryIntent, cx: &mut Context<Self>) {
        if self.mount == mount && !matches!(intent, HistoryIntent::Discard(_)) {
            self.history.notice = None;
            self.history_query(intent, cx);
        }
    }

    fn history_query(&mut self, intent: HistoryIntent, cx: &mut Context<Self>) {
        if !self.draft_current(self.draft.ticket(self.mount), cx) || self.draft.pending.is_some()
            || self.history.busy() { return; }
        match intent {
            HistoryIntent::Detail(id) if !self.history.summaries.iter().any(|s| s.id == Some(id))
                && !self.root.upgrade().is_some_and(|root| root.read(cx).transfer_jobs.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner).snapshot().history.iter().any(|job| job.receipt_id == Some(id))) => return,
            HistoryIntent::Recover(id, node, verb) if !self.history.detail.as_ref().is_some_and(|d|
                d.summary.id == Some(id) && d.entries.iter().any(|e| e.index == node && recovery_eligible(d, e, verb))) => return,
            _ => {}
        }
        self.history.retire();
        if matches!(intent, HistoryIntent::Interrupted) { self.history.initialized = false; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let jobs = root.read(cx).transfer_jobs.clone();
        let request = jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).request_history(intent.query());
        let request = match request {
            Ok(request) => request,
            // A retired mount still owns the response drain. Retry on the next tick.
            Err(TransferHistoryError::Busy) => {
                self.history.notice = Some("History is finishing a previous request. Refresh to try again.".into());
                return;
            }
            Err(error) => {
                self.history.initialized = true;
                self.history.notice = Some(format!("History unavailable · {error:?}"));
                cx.notify();
                return;
            }
        };
        if matches!(intent, HistoryIntent::Summaries | HistoryIntent::Detail(_)) {
            self.history.detail = None;
            self.history.page = 0;
        }
        let ticket = HistoryTicket { mount: self.mount, request, intent };
        self.history.request = Some(ticket);
        if matches!(intent, HistoryIntent::Discard(_)) {
            // A committed mutation remains owned through rehosting and closing.
            self.history.discarding = Some(ticket);
        }
        // The detached task owns the drain even if the view closes or changes host.
        let executor = cx.background_executor().clone();
        let task = cx.background_executor().spawn(async move {
            loop {
                {
                    let jobs = jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(response) = jobs.take_history_response() { return Some(response); }
                }
                executor.timer(std::time::Duration::from_millis(50)).await;
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let response = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.history.finish_discard(ticket) {
                    if view.mount == ticket.mount && view.current(view.draft.ticket(view.mount), cx) {
                        view.history.notice = Some(match response.filter(|r| r.request == ticket.request).map(|r| r.result) {
                            Some(Ok(TransferHistoryValue::Discarded(true))) => "Interrupted entry discarded. No files were changed.".into(),
                            Some(Ok(TransferHistoryValue::Discarded(false))) => "Interrupted entry was already absent. Refreshing history.".into(),
                            Some(Err(TransferHistoryError::Refused)) => "Discard refused. The entry is live or has receipt evidence.".into(),
                            Some(Err(error)) => format!("Discard unavailable · {error:?}"),
                            _ => "Discard stopped or returned unexpected evidence.".into(),
                        });
                    }
                    view.history.initialized = false;
                    view.ensure_history(cx);
                    cx.notify();
                    return;
                }
                if !view.history.accepts(ticket, view.mount, response.as_ref().map_or(request, |r| r.request)) { return; }
                view.history.request = None;
                if !view.current(view.draft.ticket(view.mount), cx) {
                    view.history.initialized = false;
                    return;
                }
                let result = response.map(|r| r.result);
                match (intent, result) {
                    (HistoryIntent::Interrupted, Some(Ok(TransferHistoryValue::Interrupted(rows)))) => {
                        view.history.interrupted = rows;
                        view.history_query(HistoryIntent::Summaries, cx);
                    }
                    (HistoryIntent::Summaries, Some(Ok(TransferHistoryValue::Summaries(rows)))) => {
                        view.history.summaries = rows;
                        view.history.initialized = true;
                    }
                    (HistoryIntent::Detail(id), Some(Ok(TransferHistoryValue::Detail(detail)))) if detail.summary.id == Some(id) => {
                        view.history.detail = Some(Arc::new(detail));
                    }
                    (HistoryIntent::Recover(_, _, RecoveryVerb::Retry), Some(Ok(TransferHistoryValue::Retry(p)))) => {
                        view.history.preview = Some((ticket, PreparedRecovery::Retry(p)));
                    }
                    (HistoryIntent::Recover(_, _, RecoveryVerb::Undo), Some(Ok(TransferHistoryValue::Undo(p)))) => {
                        view.history.preview = Some((ticket, PreparedRecovery::Undo(p)));
                    }
                    (_, Some(Err(TransferHistoryError::Refused))) => {
                        view.history.initialized = true;
                        view.history.notice = Some("Recovery was refused. Receipt evidence may have changed or the entry may be ineligible. Refresh history.".into());
                    }
                    (_, Some(Err(error))) => {
                        view.history.initialized = true;
                        view.history.notice = Some(format!("History request unavailable · {error:?}"));
                    }
                    _ => {
                        view.history.initialized = true;
                        view.history.notice = Some("History request stopped or returned unexpected evidence.".into());
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn cancel_recovery(&mut self, ticket: HistoryTicket, cx: &mut Context<Self>) {
        if self.history.preview.as_ref().is_some_and(|(t, _)| *t == ticket)
            || self.history.approving.as_ref().is_some_and(|(t, _)| *t == ticket) {
            self.history.retire();
            self.history.notice = Some("Recovery cancelled.".into());
            cx.notify();
        }
    }

    fn preview_interrupted(&mut self, mount: MountIdentity, row: &InterruptedTransfer, cx: &mut Context<Self>) {
        if self.mount == mount && self.current(self.draft.ticket(self.mount), cx)
            && self.history.preview_interrupted(mount, row) {
            self.history.notice = None;
            cx.notify();
        }
    }

    fn cancel_interrupted(&mut self, preview: &InterruptedPreview, cx: &mut Context<Self>) {
        if self.history.cancel_interrupted(self.mount, preview) {
            self.history.notice = Some("Discard cancelled.".into());
            cx.notify();
        }
    }

    fn confirm_discard(&mut self, preview: &InterruptedPreview, cx: &mut Context<Self>) {
        if !self.draft_current(self.draft.ticket(self.mount), cx) || self.draft.pending.is_some()
            || !self.history.take_interrupted(self.mount, preview) { return; }
        self.history.notice = None;
        self.history_query(HistoryIntent::Discard(preview.row.receipt_id), cx);
        cx.notify();
    }

    fn history_page(&mut self, mount: MountIdentity, id: TransferReceiptId, page: usize, cx: &mut Context<Self>) {
        if self.mount == mount && self.history.detail.as_ref().is_some_and(|d| d.summary.id == Some(id)
            && page < d.entries.len().div_ceil(50).max(1)) {
            self.history.page = page;
            cx.notify();
        }
    }

    fn queue_recovery(&mut self, ticket: HistoryTicket, cx: &mut Context<Self>) {
        if ticket.mount != self.mount || !self.draft_current(self.draft.ticket(self.mount), cx)
            || self.draft.pending.is_some() || self.history.busy() { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(preview) = self.history.take_preview(ticket) else { return; };
        let cancel = ScanCancellation::new();
        self.history.approving = Some((ticket, cancel.clone()));
        let task = cx.background_executor().spawn(async move { preview.approve(&cancel) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.mount != ticket.mount || !view.history.approving.as_ref().is_some_and(|(t, _)| *t == ticket) { return; }
                view.history.approving = None;
                if !view.current(view.draft.ticket(view.mount), cx) { return; }
                let plan = match result {
                    Ok(plan) => plan,
                    Err(error) => { view.history.notice = Some(error); cx.notify(); return; }
                };
                let Some(root) = view.root.upgrade() else { return; };
                let client = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).queue_client();
                view.history.enqueuing = Some(ticket);
                let task = cx.background_executor().spawn(async move { enqueue_reviewed(&client, plan) });
                cx.spawn(async move |weak, cx| {
                    let _permit = permit;
                    let result = task.await;
                    let _ = weak.update(cx, |view, cx| {
                        if !view.history.finish_enqueue(ticket) { return; }
                        if view.mount == ticket.mount && view.open() {
                            view.history.notice = Some(recovery_enqueue_notice(result));
                        }
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

enum QueueCommand { Pause(TransferJobId), Resume(TransferJobId), Cancel(TransferJobId), Reorder(QueueMove) }

fn can_pause(status: TransferJobStatus) -> bool {
    matches!(status, TransferJobStatus::Preparing | TransferJobStatus::Running)
}
fn can_resume(status: TransferJobStatus) -> bool {
    matches!(status, TransferJobStatus::PauseRequested | TransferJobStatus::Paused)
}
fn can_cancel_active(status: TransferJobStatus) -> bool {
    can_pause(status) || can_resume(status)
}
fn queue_command_current(snapshot: &TransferQueueSnapshot, command: &QueueCommand) -> bool {
    match command {
        QueueCommand::Pause(id) => snapshot.active.as_ref().is_some_and(|job| job.id == *id && can_pause(job.status)),
        QueueCommand::Resume(id) => snapshot.active.as_ref().is_some_and(|job| job.id == *id && can_resume(job.status)),
        QueueCommand::Cancel(id) => snapshot.active.as_ref().is_some_and(|job| job.id == *id && can_cancel_active(job.status))
            || snapshot.queued.iter().any(|job| job.id == *id && job.status == TransferJobStatus::Queued),
        QueueCommand::Reorder(step) => snapshot.queued.iter().map(|job| (job.id, job.armed))
            .eq(step.displayed.iter().copied()),
    }
}

#[derive(Clone, Copy)]
enum MoveDirection { Up, Down }

#[derive(Clone)]
struct QueueMove {
    id: TransferJobId,
    before: Option<TransferJobId>,
    displayed: Arc<[(TransferJobId, bool)]>,
}

impl QueueMove {
    fn new(displayed: &Arc<[(TransferJobId, bool)]>, index: usize, direction: MoveDirection) -> Option<Self> {
        let &(id, armed) = displayed.get(index)?;
        let neighbor = match direction {
            MoveDirection::Up => index.checked_sub(1)?,
            MoveDirection::Down => index + 1,
        };
        let &(other, other_armed) = displayed.get(neighbor)?;
        if armed != other_armed { return None; }
        let before = match direction {
            MoveDirection::Up => Some(other),
            MoveDirection::Down => displayed.get(neighbor + 1).map(|&(id, _)| id),
        };
        Some(Self { id, before, displayed: displayed.clone() })
    }

    fn apply(&self, client: &TransferQueueClient) -> Result<(), String> {
        match client.try_reorder_if_current(self.id, self.before, &self.displayed) {
            Ok(true) => Ok(()),
            Ok(false) => Err("The transfer queue changed. Review the current order and try again.".into()),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl Render for FileOperationsCenterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ticket = self.draft.ticket(self.mount);
        let scope = self.draft.review.as_ref().map(|review| (ticket, review.generation()));
        if self.selection_scope != scope {
            self.selected.clear();
            if scope.is_none() { self.alternatives.clear(); }
            self.selection_scope = scope;
        }
        let publisher = self.prepare_jump(window, cx);
        let jump = self.jump.clone();
        let busy = self.draft.pending.is_some() || self.close_blocked();
        let root = self.root.clone();
        let action = self.draft.action;
        let verify = self.draft.verify;
        let actions = RadioGroup::new("file-operations-action")
            .flex().flex_wrap().gap_3().aria_label("Operation")
            .children([
                (ActionKind::Copy, "Copy", "file-operations-copy"),
                (ActionKind::Move, "Move", "file-operations-move"),
                (ActionKind::Duplicate, "Duplicate", "file-operations-duplicate"),
            ].into_iter().map(|(kind, label, id)| {
                let weak = cx.weak_entity();
                jump.radio(Radio::new(id).checked(action == kind).disabled(busy)
                    .accessibility_label(label).child(Label::new(label))
                    .on_change(move |_, _, app| {
                        let _ = weak.update(app, |view, cx| view.edit(ticket, kind, verify, cx));
                    }), id, label, !busy, cx)
            }));
        let weak = cx.weak_entity();
        let verification = Checkbox::new("file-operations-verify")
            .accessibility_label("Verify copied data").checked(verify).disabled(busy)
            .min_h(px(24.)).flex_shrink_0()
            .child(settings_editor::checkbox_content("Verify copied data", verify, cx))
            .on_change(move |state, _, _, app| {
                let _ = weak.update(app, |view, cx| {
                    view.edit(ticket, action, state == CheckboxState::Checked, cx);
                });
            });
        let verification = jump.checkbox(verification, "verify", "Verify copied data", !busy, cx);
        let pickers = div().flex().flex_wrap().items_center().gap_2().children([
            (PickerKind::Files, "Choose files…", "file-operations-choose"),
            (PickerKind::Folder, "Choose folder…", "file-operations-folder"),
            (PickerKind::Destination, "Choose destination…", "file-operations-destination"),
        ].into_iter().map(|(kind, label, id)| {
            jump.button(!(busy), id, label, Button::new(id).label(label).disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| view.choose(ticket, kind, window, cx))), cx)
        })).child(jump.button(!(busy || self.draft.sources.is_empty()), "file-operations-clear-draft", "Clear draft", Button::new("file-operations-clear-draft").label("Clear draft")
            .disabled(busy || self.draft.sources.is_empty())
            .on_click(cx.listener(move |view, _, _, cx| {
                if view.draft_current(ticket, cx) && view.draft.pending.is_none() && view.draft.picker.is_none() {
                    view.draft.invalidate();
                    view.draft.sources.clear();
                    view.draft.exact_sources = None;
                    view.draft.expected_kind = None;
                    view.draft.destination = None;
                    cx.notify();
                }
            })), cx));
        let mut body = div()
            .id("file-operations-body")
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(Label::new("Transfer draft"))
            .child(actions)
            .child(verification)
            .child(pickers)
            .child(Label::new(format!("Sources: {}", self.draft.sources.len())));
        for (index, source) in self.draft.sources.iter().enumerate() {
            body = body.child(Label::new(source.display().to_string())
                .id(format!("file-operations-source-{index}")).whitespace_normal());
        }
        if let Some(destination) = &self.draft.destination {
            body = body.child(Label::new(format!("Destination: {}", destination.display()))
                .id("file-operations-destination-path").whitespace_normal());
        }
        let mut controls = div().flex().flex_wrap().items_center().gap_2().child(
            jump.button(!(busy || self.draft.sources.is_empty() || self.draft.transfer().is_none()), "file-operations-review", "Review", Button::new("file-operations-review")
                .label("Review")
                .disabled(busy || self.draft.sources.is_empty() || self.draft.transfer().is_none())
                .on_click(cx.listener(move |view, _, _, cx| view.review(ticket, cx))), cx),
        );
        if self.draft.pending.is_some() || self.draft.review.is_some() {
            controls = controls.child(
                jump.button(!(self.draft.picker.is_some()), "file-operations-cancel", "Cancel review", Button::new("file-operations-cancel")
                    .label("Cancel review")
                    .disabled(self.draft.picker.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.draft_current(ticket, cx) && view.draft.picker.is_none() {
                            view.draft.invalidate();
                            view.draft.notice = Some("Review cancelled.".into());
                            cx.notify();
                        }
                    })), cx),
            );
        }
        body = body.child(controls);
        if let Some(message) = &self.host_error {
            body = body.child(Label::new(message.clone()));
        }
        if let Some(message) = &self.geometry_error {
            body = body.child(Label::new(message.clone()));
        }
        if self.draft.pending.is_some() {
            body = body.child(Label::new("Reviewing…"));
        }
        if self.draft.enqueuing.is_some() {
            body = body.child(Label::new("Queueing reviewed transfer…").id("file-operations-enqueuing"));
        }
        if let Some(message) = &self.draft.notice {
            body = body.child(Label::new(message.clone()).id("file-operations-notice"));
        }
        if let Some(review) = self.draft.review.clone() {
            let generation = review.generation();
            body = body.child(Label::new("Review"));
            body = body.child(Label::new("Replacing a file retains the original backup; generic Undo is unavailable."));
            const PAGE_ROWS: usize = 50;
            let pages = review.rows().len().div_ceil(PAGE_ROWS).max(1);
            let page = self.draft.review_page.min(pages - 1);
            let page_button = |id: &'static str, label: &'static str, target: Option<usize>| {
                let caption = if id == "file-operations-prev" { "Previous" } else { "Next" };
                jump.button(!(busy || target.is_none()), id, label, Button::new(id).label(caption).accessibility_label(label).disabled(busy || target.is_none())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(target) = target
                            && view.draft_current(ticket, cx) && view.draft.picker.is_none()
                            && view.draft.review.is_some() && view.draft.review_page == page
                        {
                            view.draft.review_page = target;
                            cx.notify();
                        }
                    })), cx)
            };
            body = body.child(div().flex().flex_wrap().items_center().gap_2()
                .child(page_button("file-operations-prev", "Previous review page", page.checked_sub(1)))
                .child(Label::new(format!("Page {} / {}", page + 1, pages)))
                .child(page_button("file-operations-next", "Next review page", (page + 1 < pages).then_some(page + 1))));
            for (index, row) in review.rows().iter().enumerate().skip(page * PAGE_ROWS).take(PAGE_ROWS) {
                let Some(entry) = review.source().get(row.source()) else { continue; };
                let state = match row.state() {
                    ReviewState::Vacant(_) => "Ready".to_owned(),
                    ReviewState::Blocked(reason) => format!("Blocked ({reason:?})"),
                    ReviewState::Conflict(_) => "Choose an action".to_owned(),
                    ReviewState::PlannedParent { .. } => "Parent will be created".to_owned(),
                    ReviewState::WaitingParent { .. } => "Waiting for parent".to_owned(),
                    ReviewState::Skipped => "Skipped".to_owned(),
                    ReviewState::Replace(_) => "Replace".to_owned(),
                    ReviewState::Merge { .. } => "Merge".to_owned(),
                };
                let target = row
                    .destination_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Destination unavailable".into());
                let text = format!("{} → {} — {}", entry.path().display(), target, state);
                body = body.child(Label::new(text).id(format!("file-operations-review-row-{index}")).whitespace_normal());
                let node = row.source();
                {
                    let source_kind = match entry.observation() {
                        SourceObservation::Ready(source) => Some(source.metadata().kind),
                        _ => None,
                    };
                    let target_kind = match row.state() {
                        ReviewState::Conflict(target) | ReviewState::Replace(target) => match target.occupancy() {
                            TargetOccupancy::Occupied(entry) => Some(entry.metadata().kind),
                            _ => None,
                        },
                        ReviewState::Merge { .. } => Some(EntryKind::Directory),
                        _ => None,
                    };
                    let mut choices = div().flex().flex_wrap().items_center().gap_2();
                    if matches!(row.state(), ReviewState::Conflict(_)) {
                        let selected = self.selected.contains(&node);
                        choices = choices.child(jump.button(!(busy), format!("select-{index}"), if selected { "Deselect" } else { "Select" }, Button::new(format!("select-{index}"))
                            .label(if selected { "Deselect" } else { "Select" }).disabled(busy)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.draft_current(ticket, cx) && view.draft.pending.is_none()
                                    && view.draft.review.as_ref().is_some_and(|r| r.generation() == generation) {
                                    if !view.selected.remove(&node) { view.selected.insert(node); }
                                    cx.notify();
                                }
                            })), cx));
                    }
                    for (label, allowed, choice) in [
                        ("Reset", true, ReviewChoice::Reset),
                        ("Skip", true, ReviewChoice::Skip),
                        ("Replace", source_kind == Some(EntryKind::File) && target_kind == Some(EntryKind::File), ReviewChoice::Replace),
                        ("Merge", source_kind == Some(EntryKind::Directory) && target_kind == Some(EntryKind::Directory), ReviewChoice::Merge),
                    ] {
                        choices = choices.child(jump.button(!(busy || !allowed), format!("{label}-{index}"), label, Button::new(format!("{label}-{index}")).label(label)
                            .disabled(busy || !allowed)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let choice = choice.clone();
                                view.review_choice(ticket, generation, move |review, cancel| review.choose(generation, node, choice, cancel).map_err(|e| e.to_string()), cx);
                            })), cx));
                    }
                    body = body.child(choices);
                    if matches!(row.state(), ReviewState::Conflict(_)) {
                        let input = self.alternative_input(node, window, cx);
                        let name = input.read(cx).value();
                        let leaf = alternative_leaf(name.as_ref());
                        let enabled = !busy && !input.read(cx).has_active_composition() && leaf.is_some();
                        let click_input = input.clone();
                        body = body.child(div().flex().flex_wrap().items_center().gap_2()
                            .child(div().w(px(280.)).max_w_full().min_w_0().child(jump.input(
                                Input::new(&input).w_full().aria_label("Alternative filename").disabled(busy),
                                format!("input/row/{node:?}"), "Alternative filename", input.focus_handle(cx), cx)))
                            .child(jump.button(enabled, format!("keep-{index}"), "Keep both", Button::new(format!("keep-{index}")).label("Keep both").disabled(!enabled)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if !view.alternative_current(ticket, generation, page, index, node, &click_input, cx) { return; }
                                    let name = click_input.read(cx).value();
                                    if let Some(leaf) = matching_alternative_leaf(leaf.as_ref(), name.as_ref()) {
                                        view.review_choice(ticket, generation, move |review, cancel|
                                            review.choose(generation, node, ReviewChoice::KeepBoth(leaf), cancel).map_err(|e| e.to_string()), cx);
                                    }
                                })), cx)));
                    }
                }
            }
            let mut group = div().flex().flex_wrap().items_center().gap_2();
            let mut selected_class = None;
            let mut compatible = true;
            for row in review.rows().iter().filter(|row| self.selected.contains(&row.source())) {
                let class = match row.state() {
                    ReviewState::Conflict(target) => match target.occupancy() {
                        TargetOccupancy::Occupied(target) => review.source().get(row.source()).and_then(|source| match source.observation() {
                            SourceObservation::Ready(source) => Some((source.metadata().kind, target.metadata().kind)),
                            _ => None,
                        }),
                        _ => None,
                    },
                    _ => None,
                };
                if class.is_none() || selected_class.is_some_and(|previous| Some(previous) != class) { compatible = false; }
                if selected_class.is_none() { selected_class = class; }
            }
            for (label, choice) in [("Skip selected", GroupChoice::Skip), ("Replace selected", GroupChoice::Replace)] {
                let nodes: Vec<_> = self.selected.iter().copied().collect();
                let allowed = compatible && (matches!(choice, GroupChoice::Skip) || selected_class == Some((EntryKind::File, EntryKind::File)));
                group = group.child(jump.button(!(busy || nodes.is_empty() || !allowed), label, label, Button::new(label).label(label).disabled(busy || nodes.is_empty() || !allowed)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let nodes = nodes.clone();
                        view.review_choice(ticket, generation, move |review, cancel|
                            review.choose_group(generation, &nodes, choice, cancel).map_err(|e| e.to_string()), cx);
                    })), cx));
            }
            let queue_busy = busy || self.history.busy() || self.reorder_pending;
            group = group.child(jump.button(!(queue_busy || review.rows().iter().any(|r| matches!(r.state(), ReviewState::Conflict(_) | ReviewState::WaitingParent { .. } | ReviewState::Blocked(_)))), "queue-reviewed-transfer", "Queue reviewed transfer", Button::new("queue-reviewed-transfer").label("Queue transfer").accessibility_label("Queue reviewed transfer")
                .disabled(queue_busy || review.rows().iter().any(|r| matches!(r.state(), ReviewState::Conflict(_) | ReviewState::WaitingParent { .. } | ReviewState::Blocked(_))))
                .on_click(cx.listener(move |view, _, _, cx| view.queue(ticket, generation, cx))), cx));
            body = body.child(group);
        }
        if let Some(root) = self.root.upgrade() {
            let snapshot = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
            let displayed: Arc<[_]> = snapshot.queued.iter().map(|job| (job.id, job.armed)).collect();
            let start_order = displayed.clone();
            let queue_locked = self.draft.enqueuing.is_some();
            let order_busy = self.reorder_pending || self.draft.picker.is_some() || self.draft.pending.is_some() || queue_locked;
            let start_hint = queue_start_hint(snapshot.queued.iter().map(|job| job.armed));
            let awaiting_start = start_hint.is_some();
            body = body.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Label::new("Transfer queue"))
                .child(jump.button(!(order_busy || !awaiting_start), "start-transfers", "Start", Button::new("start-transfers").label("Start")
                    .disabled(order_busy || !awaiting_start)
                    .on_click(cx.listener(move |view, _, window, cx| view.start_queue(ticket, &start_order, window, cx))), cx)))
                .when_some(start_hint, |body, hint| body.child(Label::new(hint).id("transfer-start-hint")));
            if snapshot.persistence_uncertain || snapshot.newer_snapshot_incomplete {
                body = body.child(Label::new("Transfer history persistence needs attention."));
            }
            let reveal = self.reveal_job.take();
            let owner = cx.weak_entity();
            let mount = self.mount;
            let job_row = |id| div().flex_shrink_0().when(reveal == Some(id), |row| {
                let owner = owner.clone();
                row.on_children_prepainted(move |bounds, window, _| {
                    let Some(label) = bounds.into_iter().next() else { return };
                    let owner = owner.clone();
                    window.on_next_frame(move |window, app| {
                        let Some(entity) = owner.upgrade() else { return };
                        let view = entity.read(app);
                        if view.mount != mount || view.activity_job != Some(id)
                            || !view.owns_focus(window, app) { return; }
                        let scroll = &view.body_scroll;
                        let offset = scroll.offset();
                        let y = settings_navigation::reveal_control_offset(
                            scroll.bounds(), label, offset.y, scroll.max_offset().y,
                        );
                        if offset.y != y {
                            scroll.set_offset(point(offset.x, y));
                            window.refresh();
                        }
                    });
                })
            });
            self.result_pages.retain(|id, _| snapshot.history.iter().any(|job| job.id == *id));
            self.expanded_sources.retain(|id| snapshot.queued.iter().any(|job| job.id == *id));
            if let Some(job) = &snapshot.active {
                let id = job.id;
                let mut controls = div().flex().flex_wrap().items_center().gap_2();
                if can_resume(job.status) {
                    controls = controls.child(jump.button(!queue_locked, format!("resume-transfer-{}", id.get()), "Resume", Button::new(format!("resume-transfer-{}", id.get())).label("Resume").disabled(queue_locked)
                        .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Resume(id), cx))), cx));
                } else {
                    controls = controls.child(jump.button(!queue_locked && can_pause(job.status), format!("pause-transfer-{}", id.get()), "Pause", Button::new(format!("pause-transfer-{}", id.get())).label("Pause")
                        .disabled(queue_locked || !can_pause(job.status))
                        .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Pause(id), cx))), cx));
                }
                controls = controls.child(jump.button(!queue_locked && can_cancel_active(job.status), format!("cancel-active-transfer-{}", id.get()), "Cancel", Button::new(format!("cancel-active-transfer-{}", id.get())).label("Cancel")
                    .disabled(queue_locked || !can_cancel_active(job.status))
                    .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Cancel(id), cx))), cx));
                body = body.child(job_row(id).child(job_details::details(job, self.activity_job == Some(id), true)).child(controls));
            }
            for (index, job) in snapshot.queued.iter().enumerate() {
                let id = job.id;
                let up = QueueMove::new(&displayed, index, MoveDirection::Up);
                let down = QueueMove::new(&displayed, index, MoveDirection::Down);
                let mut controls = div().flex().flex_wrap().items_center().gap_2()
                    .child(jump.button(!queue_locked, format!("cancel-queued-{}", id.get()), "Cancel", Button::new(format!("cancel-queued-{}", id.get())).label("Cancel").disabled(queue_locked)
                        .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Cancel(id), cx))), cx));
                if up.is_some() {
                    controls = controls.child(jump.button(!(order_busy), format!("move-up-queued-{}", id.get()), "Move up", Button::new(format!("move-up-queued-{}", id.get())).label("Move up").disabled(order_busy)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.order_current(ticket, window, cx) { return; }
                            if let Some(step) = &up { view.queue_command(ticket, QueueCommand::Reorder(step.clone()), cx); }
                        })), cx));
                }
                if down.is_some() {
                    controls = controls.child(jump.button(!(order_busy), format!("move-down-queued-{}", id.get()), "Move down", Button::new(format!("move-down-queued-{}", id.get())).label("Move down").disabled(order_busy)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.order_current(ticket, window, cx) { return; }
                            if let Some(step) = &down { view.queue_command(ticket, QueueCommand::Reorder(step.clone()), cx); }
                        })), cx));
                }
                let expanded = self.expanded_sources.contains(&id);
                let row = job_row(id).child(job_details::details(job, self.activity_job == Some(id), expanded));
                if job.roots.len() > 1 {
                    let label = if expanded { "Hide sources".to_owned() } else { format!("All {} sources", job.roots.len()) };
                    let button = Button::new(format!("transfer-{}-sources", id.get())).label(label.clone())
                        .on_click(cx.listener(move |view, _, _, cx| view.toggle_job_sources(ticket, id, expanded, cx)));
                    controls = controls.child(jump.button(true, format!("transfer-{}-sources", id.get()), &label, button, cx));
                }
                body = body.child(row.child(controls));
            }
            body = body.child(Label::new("Transfer job history"));
            for job in &snapshot.history {
                let id = job.id;
                body = body.child(job_row(id).child(job_details::details(job, self.activity_job == Some(id), true)));
                if let Some(result) = &job.result {
                    let (messages, report) = job_details::report(result);
                    for (index, message) in messages.into_iter().enumerate() {
                        body = body.child(Label::new(message).id(format!("transfer-{}-outcome-{index}", id.get())).whitespace_normal());
                    }
                    if let Some(report) = report {
                        let pages = report.rows.len().div_ceil(job_details::RESULT_PAGE_ROWS).max(1);
                        let page = self.result_pages.get(&id).copied().unwrap_or(0).min(pages - 1);
                        if pages > 1 {
                            let previous = result.clone();
                            let next = result.clone();
                            body = body.child(div().flex().flex_wrap().items_center().gap_2()
                                .child(jump.button(!(page == 0), format!("transfer-{}-previous", id.get()), "Previous results", Button::new(format!("transfer-{}-previous", id.get())).label("Previous").accessibility_label("Previous results").disabled(page == 0)
                                    .on_click(cx.listener(move |view, _, _, cx| view.result_page(ticket, id, previous.clone(), page, page.saturating_sub(1), cx))), cx))
                                .child(Label::new(format!("Results {} / {pages}", page + 1)))
                                .child(jump.button(!(page + 1 >= pages), format!("transfer-{}-next", id.get()), "Next results", Button::new(format!("transfer-{}-next", id.get())).label("Next").accessibility_label("Next results").disabled(page + 1 >= pages)
                                    .on_click(cx.listener(move |view, _, _, cx| view.result_page(ticket, id, next.clone(), page, page + 1, cx))), cx)));
                        }
                        for (row_index, row) in report.rows.iter().enumerate().skip(page * job_details::RESULT_PAGE_ROWS).take(job_details::RESULT_PAGE_ROWS) {
                            for (line_index, line) in job_details::row_lines(&row.state).into_iter().enumerate() {
                                body = body.child(Label::new(line)
                                    .id(format!("transfer-{}-result-{row_index}-{line_index}", id.get())).whitespace_normal());
                            }
                        }
                    }
                }
                if let Some(receipt) = job.receipt_id {
                    let history_busy = self.history.busy() || self.draft.pending.is_some() || queue_locked;
                    body = body.child(jump.button(!history_busy, format!("transfer-{}-receipt", id.get()), "Inspect receipt", Button::new(format!("transfer-{}-receipt", id.get())).label("Inspect receipt").disabled(history_busy)
                        .on_click(cx.listener(move |view, _, _, cx| view.inspect_job_receipt(mount, id, receipt, cx))), cx));
                }
            }
        }
        let history_busy = self.history.busy() || self.draft.pending.is_some() || self.draft.enqueuing.is_some();
        let history_mount = self.mount;
        body = body.child(div().flex().flex_wrap().items_center().gap_2()
            .child(Label::new("Durable receipt history"))
            .child(jump.button(!(history_busy), "receipt-history-refresh", "Refresh history", Button::new("receipt-history-refresh").label("Refresh").accessibility_label("Refresh history").disabled(history_busy)
                .on_click(cx.listener(move |view, _, _, cx| view.history_action(history_mount, HistoryIntent::Interrupted, cx))), cx)));
        if history_busy { body = body.child(Label::new("Reading or reviewing receipt evidence…")); }
        if let Some(message) = &self.history.notice {
            body = body.child(Label::new(message.clone()).id("receipt-history-notice").whitespace_normal());
        }
        body = body.child(Label::new("Interrupted transfers"));
        for row in &self.history.interrupted {
            let id = row.receipt_id;
            let selected = row.clone();
            body = body.child(div().flex().flex_wrap().items_center().gap_2().w_full()
                .child(Label::new(format!("{id} · {:?} · {} items", row.action, row.item_count))
                    .id(format!("interrupted-transfer-{id}")).whitespace_normal())
                .child(jump.button(!(history_busy), format!("interrupted-preview-{id}"), "Preview discard", Button::new(format!("interrupted-preview-{id}")).label("Preview discard").disabled(history_busy)
                    .accessibility_label(format!("Preview discard for {id}"))
                    .on_click(cx.listener(move |view, _, _, cx| view.preview_interrupted(history_mount, &selected, cx))), cx)));
        }
        if let Some(preview) = &self.history.interrupted_preview {
            let row = &preview.row;
            let id = row.receipt_id;
            let confirm = preview.clone();
            let cancel = preview.clone();
            body = body.child(Label::new(format!("Discard preview · {id}")).id(format!("interrupted-detail-{id}")))
                .child(Label::new(format!("Action: {:?} · Items: {} · Verify requested: {} · Truncated: {}",
                    row.action, row.item_count, row.verify_requested, row.truncated)))
                .child(Label::new(format!("Source: {}", row.source)).id(format!("interrupted-source-{id}")).whitespace_normal())
                .child(Label::new(format!("Destination: {}", row.destination)).id(format!("interrupted-destination-{id}")).whitespace_normal())
                .child(Label::new("Discard removes this interrupted queue entry. Files are unchanged."))
                .child(div().flex().flex_wrap().items_center().gap_2()
                .child(jump.button(!(history_busy), format!("interrupted-confirm-{id}"), "Confirm Discard", Button::new(format!("interrupted-confirm-{id}")).label("Confirm Discard").disabled(history_busy)
                    .on_click(cx.listener(move |view, _, _, cx| view.confirm_discard(&confirm, cx))), cx))
                .child(jump.button(true, format!("interrupted-cancel-{id}"), "Cancel", Button::new(format!("interrupted-cancel-{id}")).label("Cancel")
                    .on_click(cx.listener(move |view, _, _, cx| view.cancel_interrupted(&cancel, cx))), cx)));
        }
        if self.history.discarding.is_some() {
            body = body.child(Label::new("Discarding interrupted entry…").id("interrupted-discarding"));
        }
        for (summary_index, summary) in self.history.summaries.iter().enumerate() {
            let Some(id) = summary.id else {
                body = body.child(Label::new(format!("Receipt unavailable · {:?}", summary.health))
                    .id(format!("receipt-unavailable-{summary_index}")));
                continue;
            };
            body = body.child(div().flex().flex_wrap().items_center().gap_2().w_full()
                .child(Label::new(format!("{id} · {:?} · {} completed / {} remaining",
                    summary.health, summary.completed, summary.remaining)).id(format!("receipt-summary-{id}")).whitespace_normal())
                .child(jump.button(!(history_busy), format!("receipt-detail-{id}"), "Receipt details", Button::new(format!("receipt-detail-{id}")).label("Receipt details").disabled(history_busy)
                    .accessibility_label(format!("Receipt details for {id}"))
                    .on_click(cx.listener(move |view, _, _, cx| view.history_action(history_mount, HistoryIntent::Detail(id), cx))), cx)));
        }
        if let Some(detail) = &self.history.detail {
            if let Some(id) = detail.summary.id {
                let pages = detail.entries.len().div_ceil(50).max(1);
                let page = self.history.page.min(pages - 1);
                body = body.child(Label::new(format!("Receipt {id} · {:?} · trusted: {} · complete outline: {}",
                    detail.summary.health, detail.trusted_prefix, detail.outline_complete)))
                    .child(div().flex().flex_wrap().items_center().gap_2()
                        .child(jump.button(!(page == 0), format!("receipt-prev-{id}"), "Previous receipt page", Button::new(format!("receipt-prev-{id}")).label("Previous").accessibility_label("Previous receipt page").disabled(page == 0)
                            .on_click(cx.listener(move |view, _, _, cx| view.history_page(history_mount, id, page.saturating_sub(1), cx))), cx))
                        .child(Label::new(format!("Page {} / {pages}", page + 1)))
                        .child(jump.button(!(page + 1 >= pages), format!("receipt-next-{id}"), "Next receipt page", Button::new(format!("receipt-next-{id}")).label("Next").accessibility_label("Next receipt page").disabled(page + 1 >= pages)
                            .on_click(cx.listener(move |view, _, _, cx| view.history_page(history_mount, id, page + 1, cx))), cx)));
                for entry in detail.entries.iter().skip(page * 50).take(50) {
                    let node = entry.index;
                    let target = match &entry.intended_target {
                        ReceiptTarget::Direct { path, choice, .. } => format!("{} · {choice:?}", path.display()),
                        ReceiptTarget::Child { parent_node, leaf } => format!("Child of {parent_node} / {}", leaf.to_string_lossy()),
                        ReceiptTarget::Skipped => "Skipped".into(),
                    };
                    body = body.child(Label::new(format!("Entry {node} · {:?}", entry.status)).id(format!("receipt-{id}-node-{node}")))
                        .child(Label::new(format!("Target: {target}"))
                            .id(format!("receipt-{id}-node-{node}-target")).whitespace_normal());
                    for (index, evidence) in entry.evidence.iter().enumerate() {
                        body = body.child(Label::new(format!("{:?}: {} · {:?}", evidence.role, evidence.path.display(), evidence.observation))
                            .id(format!("receipt-{id}-node-{node}-evidence-{index}")).whitespace_normal());
                    }
                    let mut controls = div().flex().flex_wrap().items_center().gap_2();
                    for (verb, label, key) in [(RecoveryVerb::Retry, "Retry", "retry"), (RecoveryVerb::Undo, "Undo", "undo")] {
                        controls = controls.child(jump.button(!(history_busy || !recovery_eligible(detail, entry, verb)), format!("receipt-{id}-node-{node}-{key}"), label, Button::new(format!("receipt-{id}-node-{node}-{key}")).label(label)
                            .disabled(history_busy || !recovery_eligible(detail, entry, verb))
                            .on_click(cx.listener(move |view, _, _, cx| view.history_action(history_mount, HistoryIntent::Recover(id, node, verb), cx))), cx));
                    }
                    body = body.child(controls);
                }
            }
        }
        if let Some((ticket, preview)) = &self.history.preview {
            let ticket = *ticket;
            let (source, destination) = preview.paths();
            let description = match ticket.intent {
                HistoryIntent::Recover(id, node, verb) => format!("{verb:?} preview · Receipt {id} · Entry {node}"),
                _ => "Recovery preview".into(),
            };
            body = body.child(Label::new(description))
                .child(Label::new(format!("Source: {}", source.display())).whitespace_normal())
                .child(Label::new(format!("Destination: {}", destination.display())).whitespace_normal())
                .child(div().flex().flex_wrap().items_center().gap_2()
                .child(jump.button(true, "receipt-recovery-queue", "Queue recovery", Button::new("receipt-recovery-queue").label("Queue recovery")
                    .on_click(cx.listener(move |view, _, _, cx| view.queue_recovery(ticket, cx))), cx))
                .child(jump.button(true, "receipt-recovery-cancel", "Cancel recovery", Button::new("receipt-recovery-cancel").label("Cancel recovery")
                    .on_click(cx.listener(move |view, _, _, cx| view.cancel_recovery(ticket, cx))), cx)));
        }
        if self.history.enqueuing.is_some() {
            body = body.child(Label::new("Queueing recovery…").id("receipt-recovery-enqueuing"));
        }
        if let Some((ticket, _)) = &self.history.approving {
            let ticket = *ticket;
            body = body.child(jump.button(true, "receipt-recovery-cancel-approval", "Cancel recovery", Button::new("receipt-recovery-cancel-approval").label("Cancel recovery")
                .on_click(cx.listener(move |view, _, _, cx| view.cancel_recovery(ticket, cx))), cx));
        }
        div()
            .id("file-operations-pane")
            .role(Role::Group)
            .aria_label("File Operations Center")
            .key_context("FileOperationsCenterPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .child(
                div().flex().flex_wrap().items_center().flex_shrink_0().gap_2().child(
                    jump.button(!(busy), "file-operations-rehost", if self.popout() { "Dock" } else { "Pop Out" }, Button::new("file-operations-rehost")
                        .label(if self.popout() { "Dock" } else { "Pop Out" })
                        .disabled(busy)
                        .on_click(cx.listener(move |view, _, window, cx| view.request_rehost(ticket, window, cx))), cx),
                ).child(
                    jump.button(!(self.close_blocked()), "file-operations-close", "Close", Button::new("file-operations-close")
                        .label("Close")
                        .disabled(self.close_blocked())
                        .on_click(move |_, window, app| {
                            let root = root.clone();
                            window.defer(app, move |window, app| {
                                let _ = root.update(app, |root, cx| {
                                    root.close_file_operations_center_view(ticket, window, cx)
                                });
                            });
                        }), cx),
                ),
            )
            .child(body)
            .children(publisher)
    }
}

fn related_transfer<'a, T>(
    requested: u64,
    active: Option<&'a T>,
    queued: &'a [T],
    history: &'a [T],
    id: impl Fn(&T) -> u64,
) -> Option<&'a T> {
    active.into_iter().chain(queued).chain(history).find(|entry| id(entry) == requested)
}

impl RootWindow {
    fn inbox_transfer_target(&self, job: u64, cx: &App) -> Option<TransferJobId> {
        if self.restart_admission.is_fenced()
            || self.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
        {
            return None;
        }
        let popup = self.file_operations_popup.is_some();
        if let Some(entity) = &self.file_operations_center_view {
            let view = entity.read(cx);
            if view.close_blocked() || view.draft.pending.is_some() || view.reorder_pending
                || (view.open() && (!view.installed(self) || view.popout() != popup))
                || (popup && !view.open())
            {
                return None;
            }
        } else if popup {
            return None;
        }
        let snapshot = self.transfer_jobs.lock().ok()?.snapshot();
        related_transfer(job, snapshot.active.as_ref(), &snapshot.queued, &snapshot.history,
            |entry| entry.id.get()).map(|entry| entry.id)
    }

    pub(super) fn open_inbox_transfer(
        &mut self,
        job: u64,
        origin: notification_inbox::related::Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !origin.current(self, cx) || window.has_active_prompt() || window.has_active_dialog(cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return false;
        }
        let Some(id) = self.inbox_transfer_target(job, cx) else { return false };
        if self.file_operations_popup.is_some() {
            return self.reveal_hosted_popup_if::<FileOperationsCenterView>(
                window, cx,
                move |root, cx| origin.current(root, cx) && root.inbox_transfer_target(job, cx) == Some(id),
                move |view, window, cx| {
                    if !window.has_active_prompt() {
                        view.focus_activity_job(id, cx);
                        view.focus(window, cx);
                    }
                },
            );
        }
        self.open_file_operations_center_view(None, window, cx);
        let Some(entity) = self.file_operations_center_view.clone() else { return false };
        let view = entity.read(cx);
        if !view.attached() || !view.owns_focus(window, cx)
            || self.inbox_transfer_target(job, cx) != Some(id)
        {
            return false;
        }
        entity.update(cx, |view, cx| view.focus_activity_job(id, cx));
        true
    }

    pub(super) fn sync_operations_mount(&mut self, cx: &App) -> bool {
        let Some(entity) = &self.file_operations_center_view else { return false; };
        let view = entity.read(cx);
        if !view.attached() || self.root_window.is_none_or(|root| !view.mounted(root.window_id(), false)) {
            return false;
        }
        self.floating_workspace.mount_preserving_focus(KEY, view.mount);
        true
    }

    pub(super) fn operations_destination(&self, cx: &App) -> Option<Destination> {
        self.file_operations_center_view.as_ref().map(|entity| {
            let view = entity.read(cx);
            Destination(entity.entity_id(), view.presentation, view.draft.ticket(view.mount))
        })
    }

    fn retained_operations(&mut self, host: AnyWindowHandle, cx: &mut Context<Self>) -> Entity<FileOperationsCenterView> {
        let native = self.native_window;
        if let Some(view) = &self.file_operations_center_view {
            if !view.read(cx).open() {
                view.update(cx, |view, cx| {
                    view.replace_host(host, native, cx);
                    view.presentation = Presentation::Attached;
                    view.host_error = None;
                });
            }
            return view.clone();
        }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let view = cx.new(|cx| FileOperationsCenterView::new(host, native, root, admission, cx));
        self.file_operations_center_view = Some(view.clone());
        view
    }

    pub(super) fn open_operations_from_search(&mut self, origin: file_search_handoff::FileSearchOrigin, cx: &mut Context<Self>) {
        let Some(root_host) = self.root_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let reuse = self.file_operations_popup.is_some();
        let blocked = self.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
            || self.file_operations_center_view.as_ref().is_some_and(|view| {
                let state = view.read(cx);
                state.close_blocked() || state.draft.pending.is_some()
                    || (state.open() && (!state.installed(self) || state.popout() != reuse))
            })
            || (reuse && origin.fresh)
            || self.file_operations_popup.as_ref().is_some_and(|p| p.native.is_none_or(|n| !checked_hash_popup_visible(n)));
        if blocked {
            if let Some(source) = &self.file_search {
                source.update(cx, |view, cx| view.report_operations_error("The center is busy or unavailable.", cx));
            }
            return;
        }
        if !reuse && !origin.popout { return; }
        let view = self.retained_operations(root_host, cx);
        if reuse {
            self.activate_operations_popup(origin, permit, cx);
        } else {
            let receipt = view.update(cx, |view, cx| {
                view.set_rehosting(true);
                cx.notify();
                view.receipt.clone()
            });
            self.start_operations_popup(receipt, origin, permit, cx);
        }
        cx.notify();
    }

    pub(super) fn abort_operations_handoff(&mut self, owner: EntityId, expected: &MountReceipt, fresh: bool, cx: &mut Context<Self>) {
        let Some(entity) = self.file_operations_center_view.clone().filter(|v| v.entity_id() == owner) else { return; };
        if !expected.is_current() || !entity.read(cx).receipt.matches(expected) { return; }
        let host = self.root_window;
        let native = self.native_window;
        let restored = entity.update(cx, |view, cx| {
            cx.notify();
            if fresh {
                // No prefill was admitted. Retire just the provisional mount;
                // a previously closed center still owns its original draft.
                view.owner.retire();
                view.presentation = Presentation::Closed;
                return None;
            }
            if host.is_none() {
                view.shutdown();
                return None;
            }
            // A failed candidate may have lost its window before the host could roll back.
            if view.popout() {
                view.replace_host(host?, native, cx);
                view.set_popout(false);
            }
            view.set_rehosting(false);
            Some(view.mount)
        });
        if let Some(mount) = restored {
            if !self.floating_workspace.is_mounted(KEY, mount) { self.floating_workspace.mount(KEY, mount); }
        } else {
            self.floating_workspace.unmount(KEY);
        }
        cx.notify();
    }

    pub(super) fn commit_operations_handoff(&mut self, owner: EntityId, host: WindowId, path: &PathBuf, cx: &mut Context<Self>) -> bool {
        let Some(entity) = self.file_operations_center_view.clone().filter(|v| v.entity_id() == owner) else { return false; };
        let Some(native) = self.file_operations_popup.as_ref().filter(|p| p.window.window_id() == host).and_then(|p| p.native) else { return false; };
        entity.update(cx, |view, cx| {
            if !view.mounted(host, true) || view.native != Some(native) || view.admission.is_fenced()
                || !checked_hash_popup_visible(native)
                || !view.draft.commit_native(view.presentation, current_foreground_identity() == Some(native.identity), path)
            { return false; }
            cx.notify();
            true
        })
    }

    #[inline(never)]
    pub(super) fn open_downloads_transfer(
        &mut self,
        sources: Vec<EntrySnapshot>,
        moving: bool,
        suggestion: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if sources.is_empty() || self.restart_admission.is_fenced()
            || window.has_active_prompt() || window.has_active_dialog(cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || self.file_operations_popup.is_some()
            || self.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
        {
            return Err("File Operations is unavailable.".into());
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return Err("File Operations is unavailable.".into());
        };
        if self.file_operations_center_view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            state.close_blocked() || state.draft.pending.is_some() || !state.draft.sources.is_empty()
                || (state.open() && !state.attached())
        }) {
            return Err("Clear the existing File Operations draft first.".into());
        }
        let view = self.retained_operations(window.window_handle(), cx);
        let state = view.read(cx);
        if state.close_blocked() || state.draft.pending.is_some() || !state.attached()
            || (state.open() && !state.draft.sources.is_empty())
        {
            return Err("Finish or close the existing File Operations draft first.".into());
        }
        let mount = state.mount;
        view.update(cx, |view, cx| {
            view.draft.select_downloads(sources, moving, suggestion);
            cx.notify();
        });
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
        Ok(())
    }

    #[inline(never)]
    pub(super) fn open_file_operations_center_view(
        &mut self,
        source: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        if self.file_operations_center_view.as_ref().is_some_and(|v| v.read(cx).close_blocked())
            || self.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid)) { return; }
        if self.file_operations_popup.is_some() {
            if source.is_none() { self.reveal_operations_popup(window, cx); }
            return;
        }
        let prior = self.file_operations_center_view.as_ref()
            .map_or(Presentation::Closed, |view| view.read(cx).presentation);
        let preference = UtilityToolKey::parse("file-operations-center").ok()
            .and_then(|key| self.utility_presentations.preference(key));
        let restore_popout = prior.restore_popout(source.is_some(), preference);
        let view = self.retained_operations(window.window_handle(), cx);
        if !view.read(cx).attached() { return; }
        let mount = view.read(cx).mount;
        if let Some(source) = source {
            view.update(cx, |view, cx| {
                view.draft.select(source);
                cx.notify();
            });
        }
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        if restore_popout && view.read(cx).owns_focus(window, cx)
            && let Some(origin) = self.raised_file_origin(window, cx)
        {
            let ticket = view.read(cx).draft.ticket(mount);
            let id = view.entity_id();
            let receipt = view.read(cx).receipt.clone();
            cx.spawn(async move |root, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.cold_utility_origin_current::<FileOperationsCenterView>(&origin, cx)
                        || !root.floating_workspace.is_mounted(KEY, mount)
                        || root.file_operations_popup.is_some()
                        || root.file_operations_retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid)) { return; }
                    let Some(view) = root.file_operations_center_view.clone().filter(|view| view.entity_id() == id) else { return };
                    if !view.update(cx, |view, cx| {
                        if view.presentation != Presentation::Attached || !view.mounted(origin.host.window_id(), false)
                            || view.native != Some(origin.native) || !receipt.matches(&view.receipt)
                            || view.admission.is_fenced()
                            || view.presentation.begin_manual(&view.draft, ticket, view.mount) != Some(true) { return false; }
                        view.host_error = None;
                        cx.notify();
                        true
                    }) { return; }
                    root.start_hosted_rehost::<FileOperationsCenterView>(true, None, receipt, None, Some(origin), cx);
                });
            }).detach();
        }
        cx.notify();
    }

    fn close_file_operations_center_view(
        &mut self,
        ticket: Ticket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_prompt() || window.has_active_dialog(cx) || self.restart_admission.is_fenced() { return; }
        let Some(entity) = self.file_operations_center_view.clone() else { return; };
        let view = entity.read(cx);
        if view.close_blocked()
            || !view.presentation.may_close(view.draft.picker.is_some(), view.draft.ticket(view.mount) == ticket)
            || !view.mounted(window.window_handle().window_id(), view.popout()) || !view.installed(self)
        { return; }
        let popup = view.popout();
        if popup {
            if checked_native_window(window).ok().flatten() != view.native { return; }
            self.drain_operations_geometry(cx, true);
        }
        entity.update(cx, |view, cx| { view.shutdown(); cx.notify(); });
        if popup { window.remove_window(); return; }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_file_operations_center_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if window.has_active_dialog(cx) || window.has_active_prompt() { return false; }
        let Some(view) = self
            .file_operations_center_view
            .as_ref()
            .map(|v| v.read(cx))
        else {
            return false;
        };
        let ticket = view.draft.ticket(view.mount);
        if !view.owns_focus(window, cx)
            || !view.installed(self)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            if !view.popout() { self.pane_escape_latched = true; }
            self.close_file_operations_center_view(ticket, window, cx);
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
    let view = root.file_operations_center_view.as_ref()?.read(cx);
    if !view.attached() {
        return None;
    }
    let mount = view.mount;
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
    let view = root.file_operations_center_view.clone()?;
    let ticket = view.read(cx).draft.ticket(mount);
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("file-operations-center-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("File Operations Center").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("file-operations-center-close")
                .label("×")
                .accessibility_label("Close File Operations Center")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_file_operations_center_view(ticket, window, cx)
                })),
        );
    let grip = div()
        .id("file-operations-center-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize File Operations Center")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("FileOperationsCenterPane")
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
            "file-operations-center-floating-frame".into(),
            "File Operations Center",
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
    #[test]
    fn alternative_drafts_follow_only_eligible_nodes_in_the_same_source() {
        let mut drafts = std::collections::HashMap::from([(1, "one"), (2, "two"), (3, "three")]);
        let mut selected = std::collections::HashSet::from([1, 2, 3]);
        let eligible = std::collections::HashSet::from([2, 3, 4]);
        super::retain_compatible_alternatives(&mut drafts, true, &eligible);
        super::retain_compatible_selection(&mut selected, true, &eligible);
        assert_eq!(drafts, std::collections::HashMap::from([(2, "two"), (3, "three")]));
        assert_eq!(selected, std::collections::HashSet::from([2, 3]));
        super::retain_compatible_alternatives(&mut drafts, false, &eligible);
        super::retain_compatible_selection(&mut selected, false, &eligible);
        assert!(drafts.is_empty());
        assert!(selected.is_empty());
    }

    #[test]
    fn alternative_dispatch_requires_the_exact_valid_painted_leaf() {
        let leaf = super::alternative_leaf("copy.txt").unwrap();
        assert!(super::matching_alternative_leaf(Some(&leaf), "copy.txt").is_some());
        assert!(super::matching_alternative_leaf(Some(&leaf), "other.txt").is_none());
        assert!(super::matching_alternative_leaf(Some(&leaf), "../copy.txt").is_none());
        assert!(super::matching_alternative_leaf(None, "copy.txt").is_none());
        assert!(super::alternative_leaf("").is_none());
    }

    #[::core::prelude::v1::test]
    fn draft_enqueue_owns_settlement_across_retirement_and_rejects_competing_work() {
        use super::{ActionKind, Draft, Presentation};
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.txt");
        std::fs::write(&source, b"fixture").unwrap();
        let mut draft = Draft::default();
        draft.select(source.clone());
        draft.edit(ActionKind::Duplicate, false);
        let (ticket, request, cancel) = draft.begin_review(mount(1)).unwrap();
        let review = super::review_draft(&request, &cancel);
        draft.finish_review(mount(1), ticket, &request, review);
        let enqueue = draft.begin_enqueue(mount(1)).unwrap();
        assert!(draft.review.is_none());
        assert!(draft.begin_enqueue(mount(1)).is_none());
        assert!(draft.begin_review(mount(1)).is_none());
        assert_eq!(Presentation::Attached.begin_manual(&draft, enqueue, mount(1)), None);
        assert!(!draft.commit_native(Presentation::Activating, true, &source));
        assert!(!draft.finish_enqueue(super::Ticket { mount: mount(2), ..enqueue }));

        // A forced host retirement invalidates UI authority while the write remains owned.
        draft.invalidate();
        assert!(draft.enqueuing.is_some());
        assert!(draft.begin_review(mount(2)).is_none());
        assert!(draft.finish_enqueue(enqueue));
        assert!(!draft.finish_enqueue(enqueue));
        assert!(draft.notice.is_none());
        assert_eq!(draft.sources, vec![source]);
        assert!(draft.begin_review(mount(2)).is_some());
    }

    #[::core::prelude::v1::test]
    fn enqueue_feedback_keeps_start_instructions_in_the_live_queue() {
        use super::{enqueue_notice, queue_start_hint, recovery_enqueue_notice};
        assert_eq!(enqueue_notice(Ok(())), None);
        assert_eq!(enqueue_notice(Err("Queue unavailable".into())).as_deref(), Some("Queue unavailable"));
        assert_eq!(recovery_enqueue_notice(Ok(())), "Recovery added to the transfer queue.");
        assert_eq!(recovery_enqueue_notice(Err("Recovery refused".into())), "Recovery refused");

        // Only unarmed queued jobs need Start. Active and completed jobs are absent
        // from this input, and armed jobs no longer require a Start instruction.
        assert_eq!(queue_start_hint([false, true, false]), Some("Queued. Select Start to run the job."));
        assert_eq!(queue_start_hint([true]), None); // Start armed the remaining job.
        assert_eq!(queue_start_hint([]), None); // The job finished or was removed.
    }

    #[::core::prelude::v1::test]
    fn gpui_file_operations_terminal_transfer_reaches_shared_inbox() {
        use multi_launcher::{
            activity::ActivityCenter,
            file_transfer::TransferJobs,
            platform::app_data::AppDataRoot,
            plugins::timer_session::{InboxRelatedRoute, TimerSession},
        };
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = Arc::new(TimerSession::start(profile.clone(), Arc::new(|| {})).unwrap());
        let activity = ActivityCenter::new();
        super::super::inbox_publishers::attach(Some(&session), &activity, &Default::default());
        let mut jobs = TransferJobs::with_data_root(activity, profile);
        let source = dir.path().join("source.txt");
        let destination = dir.path().join("destination");
        std::fs::write(&source, b"synthetic transfer").unwrap();
        std::fs::create_dir(&destination).unwrap();
        let mut draft = super::Draft::default();
        draft.select(source);
        draft.destination = Some(destination.clone());
        draft.verify = true;
        let (_, request, cancel) = draft.begin_review(mount(1)).unwrap();
        let review = super::review_draft(&request, &cancel).unwrap();
        super::enqueue_reviewed(&jobs.queue_client(), review.approve(review.generation(), &cancel).unwrap()).unwrap();
        let job = jobs.snapshot().queued[0].id;
        jobs.start().unwrap();
        wait_for_job(&jobs, job);
        assert_eq!(std::fs::read(destination.join("source.txt")).unwrap(), b"synthetic transfer");

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let found = session.try_inbox_snapshot().is_some_and(|snapshot| {
                let found = snapshot.records().any(|row| {
                    row.summary() == "Transfer completed" && row.open_related().is_some_and(|related|
                        session.resolve_inbox_related(&related, Some(&row.id()))
                            == Some(InboxRelatedRoute::Transfer { job: job.get() }))
                });
                found
            });
            if found { break; }
            assert!(Instant::now() < deadline, "completed transfer did not reach the Inbox");
            std::thread::sleep(Duration::from_millis(10));
        }
        jobs.shutdown();
        session.shutdown().unwrap();
    }

    #[::core::prelude::v1::test]
    fn transfer_controls_follow_current_status_and_job_identity() {
        use super::{can_cancel_active, can_pause, can_resume, queue_command_current, Draft, QueueCommand};
        use multi_launcher::file_transfer::{TransferJobStatus::*, TransferJobs};

        for status in [Queued, Preparing, Running, PauseRequested, Paused, Cancelling, Completed, Partial, Cancelled, Failed] {
            assert_eq!(can_pause(status), matches!(status, Preparing | Running));
            assert_eq!(can_resume(status), matches!(status, PauseRequested | Paused));
            assert_eq!(can_cancel_active(status), matches!(status, Preparing | Running | PauseRequested | Paused));
        }
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("destination");
        std::fs::create_dir(&destination).unwrap();
        let jobs = TransferJobs::new(multi_launcher::activity::ActivityCenter::new());
        let client = jobs.queue_client();
        let enqueue = |name: &str| {
            let source = dir.path().join(name);
            std::fs::write(&source, name).unwrap();
            let mut draft = Draft::default();
            draft.select(source);
            draft.destination = Some(destination.clone());
            let (_, request, cancel) = draft.begin_review(mount(1)).unwrap();
            let review = super::review_draft(&request, &cancel).unwrap();
            client.enqueue(review.approve(review.generation(), &cancel).unwrap()).unwrap()
        };
        let first = enqueue("first");
        let second = enqueue("second");
        let mut snapshot = jobs.snapshot();
        assert!(queue_command_current(&snapshot, &QueueCommand::Cancel(first)));
        assert!(!queue_command_current(&snapshot, &QueueCommand::Pause(first)));
        let mut active = snapshot.queued.remove(0);
        active.status = Running;
        snapshot.active = Some(active);
        assert!(queue_command_current(&snapshot, &QueueCommand::Pause(first)));
        assert!(!queue_command_current(&snapshot, &QueueCommand::Resume(first)));
        assert!(!queue_command_current(&snapshot, &QueueCommand::Pause(second)));
        snapshot.active.as_mut().unwrap().status = Paused;
        assert!(!queue_command_current(&snapshot, &QueueCommand::Pause(first)));
        assert!(queue_command_current(&snapshot, &QueueCommand::Resume(first)));
        snapshot.active.as_mut().unwrap().status = Cancelling;
        assert!(!queue_command_current(&snapshot, &QueueCommand::Cancel(first)));
        assert!(!queue_command_current(&snapshot, &QueueCommand::Resume(first)));
        assert!(queue_command_current(&snapshot, &QueueCommand::Cancel(second)));
    }

    #[test]
    fn inbox_transfer_resolves_only_exact_live_or_retained_job_ids() {
        let resolve = |job| super::related_transfer(job, Some(&17u64), &[29, 38], &[41, 55], |id| *id).copied();
        for job in [17, 29, 38, 41, 55] {
            assert_eq!(resolve(job), Some(job));
        }
        for expired in [0, 1, 16, 42, u64::MAX] {
            assert_eq!(resolve(expired), None);
        }
        assert_eq!(super::related_transfer(17, None, &[], &[17], |id| *id), Some(&17));
        assert_eq!(super::related_transfer(17, None, &[], &[], |id| *id), None);
    }

    #[test]
    fn downloads_transfer_replaces_only_admitted_draft_with_explicit_operation() {
        use super::{ActionKind, Draft};
        use multi_launcher::file_transfer::inspect_source;
        let mut draft = Draft::default();
        let directory = tempfile::tempdir().unwrap();
        let paths = [directory.path().join("first"), directory.path().join("second")];
        for path in &paths { std::fs::write(path, b"test").unwrap(); }
        let cancel = ScanCancellation::new();
        let entries: Vec<_> = paths.iter().map(|path| inspect_source(path, &cancel).unwrap()).collect();
        draft.destination = Some("old destination".into());
        draft.select_downloads(entries.clone(), true, None);
        assert_eq!(draft.sources, paths);
        assert_eq!(draft.exact_sources.as_ref(), Some(&entries));
        assert_eq!(draft.action, ActionKind::Move);
        assert!(draft.destination.is_none());
        let target = tempfile::tempdir().unwrap();
        for moving in [false, true] {
            draft.select_downloads(entries.clone(), moving, Some(target.path().to_path_buf()));
            assert_eq!(draft.destination.as_deref(), Some(target.path()));
            assert_eq!(draft.action, if moving { ActionKind::Move } else { ActionKind::Copy });
            assert!(draft.pending.is_none());
            assert!(draft.review.is_none());
            assert!(draft.transfer().is_some());
            assert!(std::fs::read_dir(target.path()).unwrap().next().is_none());
            assert!(paths.iter().all(|path| path.exists()));
        }
        let revision = draft.revision;
        std::fs::remove_file(&paths[0]).unwrap();
        std::fs::write(&paths[0], b"replacement").unwrap();
        assert!(multi_launcher::file_transfer::inspect_exact_source_tree(&entries, &cancel).is_err());
        draft.select_downloads(entries, false, None);
        assert!(draft.destination.is_none());
        assert_eq!(draft.action, ActionKind::Copy);
        assert!(draft.revision > revision);
        draft.select(paths[0].clone());
        assert!(draft.exact_sources.is_none());
    }

    use super::{HistoryIntent, HistoryState, HistoryTicket, PreparedRecovery, RecoveryVerb, recovery_eligible};
    use multi_launcher::file_operations::ScanCancellation;
    use multi_launcher::file_transfer::{TransferHistoryError, TransferHistoryQuery, TransferHistoryValue, TransferJobs};

    fn history_query(jobs: &mut TransferJobs, query: TransferHistoryQuery) -> TransferHistoryValue {
        history_result(jobs, query).unwrap()
    }

    fn history_result(jobs: &mut TransferJobs, query: TransferHistoryQuery) -> Result<TransferHistoryValue, TransferHistoryError> {
        use std::time::{Duration, Instant};
        let request = jobs.request_history(query).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(response) = jobs.take_history_response() {
                assert_eq!(response.request, request);
                return response.result;
            }
            assert!(Instant::now() < deadline, "history timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_job(jobs: &TransferJobs, id: multi_launcher::file_transfer::TransferJobId) {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(15);
        while !jobs.snapshot().history.iter().any(|job| job.id == id) {
            assert!(Instant::now() < deadline, "transfer timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn interrupted_preview_requires_current_exact_confirmation_and_persists_only_discard() {
        use multi_launcher::{
            activity::ActivityCenter,
            file_transfer::{inspect_source_tree, review_transfer, TransferAction, TransferDraft},
            platform::app_data::AppDataRoot,
        };
        use std::{fs, sync::Arc};

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let sources = [dir.path().join("a"), dir.path().join("b")];
        let cancel = ScanCancellation::new();
        let mut jobs = TransferJobs::with_data_root(ActivityCenter::new(), root.clone());
        for source in &sources {
            fs::write(source, b"original").unwrap();
            let tree = Arc::new(inspect_source_tree(&[source.clone()], &cancel).unwrap());
            let review = review_transfer(tree, TransferDraft {
                action: TransferAction::CopyTo(out.clone()), verify: true,
            }, &cancel).unwrap();
            jobs.enqueue(review.approve(review.generation(), &cancel).unwrap()).unwrap();
        }
        let live = jobs.snapshot().queued[0].receipt_id.unwrap();
        assert!(matches!(history_result(&mut jobs, TransferHistoryQuery::Discard(live)),
            Err(TransferHistoryError::Refused)));
        drop(jobs);

        let mut restored = TransferJobs::with_data_root(ActivityCenter::new(), root.clone());
        let TransferHistoryValue::Interrupted(rows) = history_query(&mut restored, TransferHistoryQuery::Interrupted)
            else { panic!("interrupted") };
        assert_eq!(rows.len(), 2);
        let selected = rows[0].clone();
        let mut state = HistoryState { initialized: true, interrupted: rows, ..HistoryState::default() };
        assert!(state.preview_interrupted(mount(1), &selected));
        let cancelled = state.interrupted_preview.clone().unwrap();
        assert!(!state.cancel_interrupted(mount(2), &cancelled));
        assert!(state.cancel_interrupted(mount(1), &cancelled));
        assert!(!state.take_interrupted(mount(1), &cancelled));
        assert!(state.preview_interrupted(mount(1), &selected));
        let preview = state.interrupted_preview.clone().unwrap();
        assert_ne!(preview.token, cancelled.token);
        assert!(!state.take_interrupted(mount(2), &preview));
        assert!(!state.take_interrupted(mount(1), &cancelled));
        let mut changed = selected.clone();
        changed.destination.push_str("-changed");
        state.interrupted[0] = changed;
        assert!(!state.take_interrupted(mount(1), &preview));
        state.interrupted[0] = selected.clone();
        drop(restored);

        let mut restored = TransferJobs::with_data_root(ActivityCenter::new(), root.clone());
        let TransferHistoryValue::Interrupted(rows) = history_query(&mut restored, TransferHistoryQuery::Interrupted)
            else { panic!("interrupted") };
        assert_eq!(rows, state.interrupted);
        let receipt_dir = dir.path().join("transfers").join("receipts");
        fs::create_dir_all(&receipt_dir).unwrap();
        let receipt = receipt_dir.join(format!("{}.receipt", selected.receipt_id));
        fs::write(&receipt, b"retained evidence").unwrap();
        assert!(matches!(history_result(&mut restored, TransferHistoryQuery::Discard(selected.receipt_id)),
            Err(TransferHistoryError::Refused)));
        assert_eq!(fs::read(&receipt).unwrap(), b"retained evidence");
        fs::remove_file(&receipt).unwrap();

        assert!(state.take_interrupted(mount(1), &preview));
        assert!(!state.take_interrupted(mount(1), &preview));
        let request = restored.request_history(TransferHistoryQuery::Discard(selected.receipt_id)).unwrap();
        let ticket = HistoryTicket { mount: mount(1), request, intent: HistoryIntent::Discard(selected.receipt_id) };
        state.discarding = Some(ticket);
        state.retire();
        assert!(state.busy());
        assert!(!state.finish_discard(HistoryTicket { mount: mount(2), ..ticket }));
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(15);
        let response = loop {
            if let Some(response) = restored.take_history_response() { break response; }
            assert!(Instant::now() < deadline, "discard timed out");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(response.request, request);
        assert!(matches!(response.result, Ok(TransferHistoryValue::Discarded(true))));
        assert!(state.finish_discard(ticket));
        assert!(!state.finish_discard(ticket));
        drop(restored);

        let mut restarted = TransferJobs::with_data_root(ActivityCenter::new(), root);
        let TransferHistoryValue::Interrupted(rows) = history_query(&mut restarted, TransferHistoryQuery::Interrupted)
            else { panic!("interrupted") };
        assert_eq!(rows.len(), 1);
        assert_ne!(rows[0].receipt_id, selected.receipt_id);
        assert!(!out.join("a").exists() && !out.join("b").exists());
        for source in sources { assert_eq!(fs::read(source).unwrap(), b"original"); }
    }

    #[test]
    fn recovery_enqueue_remains_busy_until_its_exact_terminal() {
        let ticket = HistoryTicket {
            mount: mount(1),
            request: 7,
            intent: HistoryIntent::Recover(multi_launcher::file_transfer::TransferReceiptId([1; 16]), 3, RecoveryVerb::Retry),
        };
        let mut history = HistoryState { enqueuing: Some(ticket), ..HistoryState::default() };
        history.retire();
        assert!(history.busy());
        assert!(!history.finish_enqueue(HistoryTicket { request: 8, ..ticket }));
        assert!(!history.finish_enqueue(HistoryTicket { mount: mount(2), ..ticket }));
        assert!(!history.finish_enqueue(HistoryTicket {
            intent: HistoryIntent::Recover(multi_launcher::file_transfer::TransferReceiptId([1; 16]), 3, RecoveryVerb::Undo),
            ..ticket
        }));
        assert!(history.busy());
        assert!(history.finish_enqueue(ticket));
        assert!(!history.busy());
        assert!(!history.finish_enqueue(ticket));
    }

    #[test]
    fn receipt_undo_requires_current_evidence_and_explicit_start() {
        use multi_launcher::{activity::ActivityCenter, file_transfer::{inspect_source_tree, review_transfer, TransferAction, TransferDraft}, platform::app_data::AppDataRoot};
        use std::{fs, sync::Arc};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(&source, b"original").unwrap();
        let cancel = ScanCancellation::new();
        let tree = Arc::new(inspect_source_tree(&[source.clone()], &cancel).unwrap());
        let review = review_transfer(tree, TransferDraft { action: TransferAction::MoveTo(out.clone()), verify: true }, &cancel).unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut jobs = TransferJobs::with_data_root(ActivityCenter::new(), root);
        let job = jobs.enqueue(review.approve(review.generation(), &cancel).unwrap()).unwrap();
        jobs.start().unwrap();
        wait_for_job(&jobs, job);
        let receipt = jobs.snapshot().history.iter().find(|j| j.id == job).unwrap().receipt_id.unwrap();
        let TransferHistoryValue::Detail(detail) = history_query(&mut jobs, TransferHistoryQuery::Detail(receipt)) else { panic!("detail") };
        assert!(recovery_eligible(&detail, &detail.entries[0], RecoveryVerb::Undo));
        assert!(!recovery_eligible(&detail, &detail.entries[0], RecoveryVerb::Retry));
        let TransferHistoryValue::Undo(undo) = history_query(&mut jobs, TransferHistoryQuery::Undo(receipt, 0)) else { panic!("undo") };
        fs::write(&source, b"foreign").unwrap();
        assert!(PreparedRecovery::Undo(undo).approve(&cancel).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"foreign");
        fs::remove_file(&source).unwrap();
        let TransferHistoryValue::Undo(undo) = history_query(&mut jobs, TransferHistoryQuery::Undo(receipt, 0)) else { panic!("undo") };
        let cancelled = ScanCancellation::new();
        cancelled.cancel();
        assert!(PreparedRecovery::Undo(undo).approve(&cancelled).is_err());
        let TransferHistoryValue::Undo(undo) = history_query(&mut jobs, TransferHistoryQuery::Undo(receipt, 0)) else { panic!("undo") };
        let ticket = HistoryTicket { mount: mount(1), request: 10, intent: HistoryIntent::Recover(receipt, 0, RecoveryVerb::Undo) };
        let mut history = HistoryState::default();
        history.request = Some(ticket);
        assert!(history.accepts(ticket, mount(1), 10));
        assert!(!history.accepts(ticket, mount(2), 10));
        assert!(!history.accepts(ticket, mount(1), 11));
        history.request = None;
        history.preview = Some((ticket, PreparedRecovery::Undo(undo)));
        let wrong = HistoryTicket { intent: HistoryIntent::Recover(receipt, 0, RecoveryVerb::Retry), ..ticket };
        assert!(history.take_preview(wrong).is_none());
        let preview = history.take_preview(ticket).unwrap();
        assert!(history.take_preview(ticket).is_none());
        let plan = preview.approve(&cancel).unwrap();
        super::enqueue_reviewed(&jobs.queue_client(), plan).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(out.join("source")).unwrap(), b"original");
        let undo_job = jobs.snapshot().queued[0].id;
        jobs.start().unwrap();
        wait_for_job(&jobs, undo_job);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert!(!out.join("source").exists());
        jobs.shutdown();
    }

    #[test]
    fn receipt_retry_checks_source_and_queues_only_the_selected_entry() {
        use multi_launcher::{activity::ActivityCenter, file_transfer::{inspect_source_tree, review_transfer, TransferAction, TransferDraft}, platform::app_data::AppDataRoot};
        use std::{fs, sync::Arc};
        for mutate in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("source");
            let out = dir.path().join("out");
            fs::create_dir(&out).unwrap();
            fs::write(&source, b"original").unwrap();
            let cancel = ScanCancellation::new();
            let tree = Arc::new(inspect_source_tree(&[source.clone()], &cancel).unwrap());
            let review = review_transfer(tree, TransferDraft { action: TransferAction::CopyTo(out.clone()), verify: true }, &cancel).unwrap();
            let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
            let mut jobs = TransferJobs::with_data_root(ActivityCenter::new(), root);
            let job = jobs.enqueue(review.approve(review.generation(), &cancel).unwrap()).unwrap();
            // Occupy the reviewed destination after approval. The failed transfer
            // records the untouched source and leaves the foreign file intact.
            fs::write(out.join("source"), b"foreign").unwrap();
            jobs.start().unwrap();
            wait_for_job(&jobs, job);
            let receipt = jobs.snapshot().history.iter().find(|j| j.id == job).unwrap().receipt_id.unwrap();
            assert_eq!(fs::read(out.join("source")).unwrap(), b"foreign");
            fs::remove_file(out.join("source")).unwrap();
            let TransferHistoryValue::Detail(detail) = history_query(&mut jobs, TransferHistoryQuery::Detail(receipt)) else { panic!("detail") };
            let entry = &detail.entries[0];
            assert!(recovery_eligible(&detail, entry, RecoveryVerb::Retry), "{entry:?}");
            assert!(!recovery_eligible(&detail, entry, RecoveryVerb::Undo));
            let TransferHistoryValue::Retry(retry) = history_query(&mut jobs, TransferHistoryQuery::Retry(receipt, entry.index)) else { panic!("retry") };
            if mutate {
                fs::write(&source, b"changed source content").unwrap();
                assert!(PreparedRecovery::Retry(retry).approve(&cancel).is_err());
                assert!(jobs.snapshot().queued.is_empty());
                assert!(!out.join("source").exists());
            } else {
                let plan = PreparedRecovery::Retry(retry).approve(&cancel).unwrap();
                super::enqueue_reviewed(&jobs.queue_client(), plan).unwrap();
                assert!(!out.join("source").exists());
                let retry_job = jobs.snapshot().queued[0].id;
                jobs.start().unwrap();
                wait_for_job(&jobs, retry_job);
                let snapshot = jobs.snapshot();
                let result = snapshot.history.iter().find(|j| j.id == retry_job).unwrap();
                assert_eq!(result.status, multi_launcher::file_transfer::TransferJobStatus::Completed);
                assert_ne!(result.receipt_id, Some(receipt));
                assert_eq!(fs::read(out.join("source")).unwrap(), b"original");
            }
            jobs.shutdown();
        }
    }

    #[test]
    fn blocked_rows_can_be_skipped_and_durable_enqueue_failure_never_starts() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("ready.bin");
        let missing = dir.path().join("missing.bin");
        let destination = dir.path().join("out");
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(&source, b"original").unwrap();
        let mut draft = Draft::default();
        draft.sources = vec![missing, source.clone()];
        draft.destination = Some(destination.clone());
        let (ticket, request, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), ticket, &request, super::review_draft(&request, &cancel));
        let review = draft.review.as_ref().unwrap();
        let generation = review.generation();
        assert!(super::approve_review(review, generation, &cancel).is_err());
        let blocked = review.rows().iter().find(|row| matches!(row.state(), super::ReviewState::Blocked(_))).unwrap().source();
        let skipped = review.choose(generation, blocked, super::ReviewChoice::Skip, &cancel).unwrap();
        assert!(super::approve_review(&skipped, generation, &cancel).is_err());
        let plan = super::approve_review(&skipped, skipped.generation(), &cancel).unwrap();
        std::fs::write(dir.path().join("transfers"), b"occupied").unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let jobs = multi_launcher::file_transfer::TransferJobs::with_data_root(multi_launcher::activity::ActivityCenter::new(), root);
        assert!(super::enqueue_reviewed(&jobs.queue_client(), plan).is_err());
        assert!(jobs.snapshot().queued.is_empty());
        assert!(jobs.snapshot().active.is_none());
        assert!(!destination.join("ready.bin").exists());
        assert_eq!(std::fs::read(source).unwrap(), b"original");
    }
    #[test]
    fn queued_moves_step_once_reject_stale_neighbors_and_never_start_jobs() {
        use super::{MoveDirection::{Down, Up}, QueueMove};
        use multi_launcher::file_transfer::{TransferJobId, TransferJobs};
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("destination");
        std::fs::create_dir(&destination).unwrap();
        let mut jobs = TransferJobs::new(multi_launcher::activity::ActivityCenter::new());
        let client = jobs.queue_client();
        let enqueue = |name: &str| {
            let source = dir.path().join(name);
            std::fs::write(&source, name).unwrap();
            let mut draft = Draft::default();
            draft.select(source);
            draft.destination = Some(destination.clone());
            let (_, request, cancel) = draft.begin_review(mount(1)).unwrap();
            let review = review_draft(&request, &cancel).unwrap();
            client.enqueue(review.approve(review.generation(), &cancel).unwrap()).unwrap()
        };
        let order = || -> Arc<[(TransferJobId, bool)]> {
            jobs.snapshot().queued.iter().map(|job| (job.id, job.armed)).collect()
        };
        let a = enqueue("a.txt");
        let b = enqueue("b.txt");
        let old_tail = QueueMove::new(&order(), 0, Down).unwrap();
        let c = enqueue("c.txt");
        assert!(old_tail.apply(&client).is_err());
        let initial = order();
        assert_eq!(&*initial, &[(a, false), (b, false), (c, false)]);
        assert!(QueueMove::new(&initial, 0, Up).is_none());
        assert!(QueueMove::new(&initial, 2, Down).is_none());
        let stale_up = QueueMove::new(&initial, 2, Up).unwrap();
        QueueMove::new(&initial, 0, Down).unwrap().apply(&client).unwrap();
        assert!(stale_up.apply(&client).is_err());
        assert_eq!(&*order(), &[(b, false), (a, false), (c, false)]);
        QueueMove::new(&order(), 1, Down).unwrap().apply(&client).unwrap();
        assert_eq!(&*order(), &[(b, false), (c, false), (a, false)]);
        QueueMove::new(&order(), 2, Up).unwrap().apply(&client).unwrap();
        assert_eq!(&*order(), &[(b, false), (a, false), (c, false)]);
        let boundary = Arc::from([(b, true), (a, false), (c, false)]);
        assert!(QueueMove::new(&boundary, 0, Down).is_none());
        assert!(QueueMove::new(&boundary, 1, Up).is_none());
        assert!(QueueMove::new(&boundary, 1, Down).unwrap().apply(&client).is_err());
        assert_eq!(jobs.try_start_if_current(&initial).unwrap(), None);
        assert!(jobs.snapshot().active.is_none());
        assert!(std::fs::read_dir(&destination).unwrap().next().is_none());
    }

    #[test]
    fn file_operations_center_async_review_queue_and_start_are_separate() {
        use multi_launcher::file_transfer::TransferJobs;
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("destination");
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(&source, b"reviewed bytes").unwrap();
        let mut draft = Draft::default();
        draft.select(source.clone());
        draft.destination = Some(destination.clone());
        let (ticket, request, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), ticket, &request, super::review_draft(&request, &cancel));
        let review = draft.review.as_ref().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut jobs = TransferJobs::with_data_root(multi_launcher::activity::ActivityCenter::new(), root);
        let plan = review.approve(review.generation(), &cancel).unwrap();
        let duplicate = review.approve(review.generation(), &cancel).unwrap();
        super::enqueue_reviewed(&jobs.queue_client(), plan).unwrap();
        assert!(super::enqueue_reviewed(&jobs.queue_client(), duplicate).is_err());
        assert!(jobs.snapshot().queued[0].receipt_id.is_some());
        let first_job = jobs.snapshot().queued[0].id;
        assert!(!destination.join("source.bin").exists());
        assert!(!jobs.snapshot().queued[0].armed);
        assert_eq!(jobs.try_start_if_current(&[(first_job, false)]).unwrap(), Some(1));
        let later_source = dir.path().join("later.bin");
        std::fs::write(&later_source, b"later bytes").unwrap();
        let mut later = Draft::default();
        later.select(later_source);
        later.destination = Some(destination.clone());
        let (ticket, request, cancel) = later.begin_review(mount(1)).unwrap();
        later.finish_review(mount(1), ticket, &request, super::review_draft(&request, &cancel));
        let review = later.review.as_ref().unwrap();
        let later_job = jobs.queue_client()
            .enqueue(super::approve_review(review, review.generation(), &cancel).unwrap()).unwrap();
        let snapshot = jobs.snapshot();
        let later_queued = snapshot.queued.iter().find(|job| job.id == later_job).unwrap();
        assert!(!later_queued.armed);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !jobs.snapshot().history.iter().any(|job| job.id == first_job) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let snapshot = jobs.snapshot();
        assert!(snapshot.history.iter().any(|job| job.id == first_job));
        assert!(!snapshot.queued.iter().find(|job| job.id == later_job).unwrap().armed);
        assert_eq!(std::fs::read(destination.join("source.bin")).unwrap(), b"reviewed bytes");
        assert!(!destination.join("later.bin").exists());
        jobs.shutdown();
    }
    use super::{ActionKind, Draft, MountIdentity, PickerKind, Presentation, provider_is_current, review_draft, search_providers};
    use multi_launcher::file_transfer::{ReviewState, TransferAction};
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn mount(generation: u64) -> MountIdentity {
        MountIdentity {
            generation,
            session_epoch: generation,
        }
    }

    #[test]
    fn exact_file_operations_provider_aliases_require_enabled_current_rows() {
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["file_operations".to_owned()]);
        let disabled = HashMap::from([("file_operations".to_owned(), Vec::new())]);
        for query in [" FileOps ", "file operations", "FILE OPERATIONS CENTER"] {
            let rows =
                search_providers::search_routed(installed.plugins(), query, Some(&enabled), None);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, "file_operations");
            let mut action = rows[0].1.clone();
            assert!(provider_is_current(query, &action, Some(&enabled), None));
            assert!(!provider_is_current(
                "fileops extra",
                &action,
                Some(&enabled),
                None
            ));
            assert!(!provider_is_current(
                query,
                &action,
                Some(&HashSet::new()),
                None
            ));
            assert!(!provider_is_current(
                query,
                &action,
                Some(&enabled),
                Some(&disabled)
            ));
            action.args = Some("untrusted".into());
            assert!(!provider_is_current(query, &action, Some(&enabled), None));
        }
    }

    #[test]
    fn native_prefill_requires_activated_destination_and_reuses_only_the_current_draft() {
        let mut draft = Draft::default();
        let first = PathBuf::from("fixtures/other.txt");
        let exact = PathBuf::from(r"C:\fixtures\Café & 雪\report.txt");
        draft.select(first.clone());
        let previous = draft.ticket(mount(1));
        for phase in [Presentation::Closed, Presentation::Attached, Presentation::Opening, Presentation::Native] {
            assert!(!draft.commit_native(phase, true, &exact));
        }
        let reuse = Presentation::Native.rehost(true);
        assert_eq!(reuse, Presentation::Activating);
        assert!(!draft.commit_native(reuse, false, &exact));
        assert_eq!(reuse.rehost(false), Presentation::Native);
        assert_eq!(Presentation::Attached.rehost(true).rehost(false), Presentation::Attached);
        assert_eq!(Presentation::Closed.rehost(false), Presentation::Closed);
        assert_eq!(draft.ticket(mount(1)), previous);
        assert_eq!(draft.sources.first(), Some(&first));
        assert!(draft.commit_native(reuse, true, &exact));
        assert_eq!(draft.sources.first().unwrap().as_os_str(), exact.as_os_str());
        assert_ne!(draft.ticket(mount(1)), previous);
        assert!(!Presentation::Native.may_close(false, draft.ticket(mount(1)) == previous));
        assert!(!draft.commit_native(Presentation::Native, true, &first));
        assert!(draft.pending.is_none() && draft.review.is_none());
    }

    #[test]
    fn native_picker_blocks_replacement_and_close_until_matching_lease_finishes() {
        let mut draft = Draft::default();
        draft.edit(ActionKind::Duplicate, false);
        let old = PathBuf::from("fixtures/old");
        draft.select(old.clone());
        let lease = Arc::new(AtomicBool::new(true));
        draft.picker = Some(lease.clone());
        assert!(!draft.commit_native(Presentation::Activating, true, &"wrong".into()));
        for phase in [Presentation::Attached, Presentation::Native] {
            assert!(!phase.may_close(draft.picker.is_some(), true));
            assert!(!phase.may_close(false, false));
        }
        draft.finish_picker(&Arc::new(AtomicBool::new(true)), true, PickerKind::Files, Some(vec!["wrong".into()]));
        assert!(draft.picker.is_some());
        draft.finish_picker(&lease, false, PickerKind::Files, Some(vec!["late".into()]));
        assert_eq!(draft.sources.first(), Some(&old));
        assert!(Presentation::Native.may_close(draft.picker.is_some(), true));
        for phase in [Presentation::Opening, Presentation::Activating, Presentation::Closed] {
            assert!(!phase.may_close(false, true));
        }
        let (issued, path, cancel) = draft.begin_review(mount(2)).unwrap();
        draft.invalidate();
        assert!(cancel.is_cancelled());
        draft.finish_review(mount(3), issued, &path, Err("closed".into()));
        assert!(draft.notice.is_none());
    }

    #[test]
    fn picker_cancel_and_stale_owner_preserve_the_current_draft() {
        let mut draft = Draft::default();
        let source = PathBuf::from("source");
        draft.select(source.clone());
        let first = Arc::new(AtomicBool::new(true));
        draft.picker = Some(first.clone());
        draft.finish_picker(&first, true, PickerKind::Files, None);
        assert_eq!(draft.sources.first(), Some(&source));
        draft.picker = Some(first.clone());
        draft.invalidate();
        assert!(!first.load(Ordering::Acquire));
        let second = Arc::new(AtomicBool::new(true));
        draft.picker = Some(second.clone());
        draft.finish_picker(&first, true, PickerKind::Files, Some(vec!["late".into()]));
        assert!(draft.picker.is_some());
        draft.finish_picker(&second, false, PickerKind::Files, Some(vec!["stale".into()]));
        assert_eq!(draft.sources.first(), Some(&source));
        assert!(draft.picker.is_none());
        let third = Arc::new(AtomicBool::new(true));
        draft.picker = Some(third.clone());
        draft.finish_picker(&third, true, PickerKind::Files, Some(vec!["replacement".into()]));
        assert_eq!(draft.sources, [PathBuf::from("replacement")]);
        assert!(draft.pending.is_none() && draft.review.is_none());
    }

    #[test]
    fn late_review_cannot_overwrite_another_source_mount_or_request() {
        let mut draft = Draft::default();
        draft.edit(ActionKind::Duplicate, false);
        assert!(draft.begin_review(mount(1)).is_none());
        draft.select("first".into());
        let (old, path, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.select("next".into());
        assert!(cancel.is_cancelled());
        let (current, next, running) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), old, &path, Err("old".into()));
        draft.finish_review(mount(2), current, &next, Err("wrong host".into()));
        draft.finish_review(mount(1), current, &path, Err("wrong file".into()));
        assert!(draft.pending.is_some() && draft.notice.is_none());
        draft.invalidate();
        assert!(running.is_cancelled());
        draft.finish_review(mount(1), current, &next, Err("late".into()));
        assert!(draft.notice.is_none());
    }

    #[test]
    fn file_operations_center_host_rechecks_modal_ownership_and_dock_receipts() {
        use super::{FileOperationsCenterView, RestartAdmission, WeakEntity, px, size};
        let mut app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            super::super::appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
        });
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            FileOperationsCenterView::new(window.window_handle(), None, WeakEntity::new_invalid(),
                Arc::new(RestartAdmission::default()), cx)
        });
        handle.update(&mut app, |view, window, cx| {
            let root = window.window_handle();
            let original = view.receipt.clone();
            assert!(view.watches_queue(&original));
            let sources = vec![PathBuf::from("second"), PathBuf::from("first")];
            pick(&mut view.draft, PickerKind::Files, sources.clone());
            pick(&mut view.draft, PickerKind::Destination, vec!["output".into()]);
            view.draft.edit(ActionKind::Move, true);
            let original_transfer = view.draft.transfer().unwrap();
            let ticket = view.draft.ticket(view.mount);
            assert_eq!(view.presentation.begin_manual(&view.draft, ticket, view.mount), Some(true));
            assert!(view.direct_popout());
            assert!(view.transfer_unblocked(false, false));
            assert!(!view.transfer_unblocked(true, false));
            assert!(!view.transfer_unblocked(false, true));
            view.replace_host(root, None, cx);
            view.set_popout(true);
            assert!(view.direct_candidate());
            assert!(!original.is_current());
            assert!(!view.watches_queue(&original));
            assert!(view.watches_queue(&view.receipt));
            assert!(!view.transfer_unblocked(false, true));
            view.set_rehosting(false);
            assert!(view.popout());
            let popup = view.receipt.clone();
            let ticket = view.draft.ticket(view.mount);
            assert_eq!(view.presentation.begin_manual(&view.draft, ticket, view.mount), Some(false));
            view.replace_host(root, None, cx);
            view.set_popout(false);
            assert!(!view.dock_destination(&popup, root.window_id()));
            assert!(view.dock_destination(&view.receipt, root.window_id()));
            assert!(view.focus_dock(window, cx));
            view.set_rehosting(false);
            assert!(!view.dock_destination(&view.receipt, root.window_id()));
            assert!(view.attached());
            assert_eq!(view.draft.sources, sources);
            assert_eq!(view.draft.transfer().unwrap(), original_transfer);
            assert_eq!(view.draft.revision, ticket.revision);
            let docked = view.receipt.clone();
            assert!(!view.watches_queue(&popup));
            assert!(view.watches_queue(&docked));
            view.shutdown();
            assert!(!view.watches_queue(&docked));
            view.replace_host(root, None, cx);
            view.presentation = Presentation::Attached;
            assert!(!view.watches_queue(&docked));
            assert!(view.watches_queue(&view.receipt));
            view.set_rehosting(true);
            view.set_popout(true);
            assert!(!view.direct_candidate());
        }).unwrap();
    }

    #[test]
    fn file_operations_remembered_popout_only_on_fresh_unseeded_open() {
        use super::RememberedPresentation::{Docked, Popout};
        assert!(Presentation::Closed.restore_popout(false, Some(Popout)));
        assert!(!Presentation::Closed.restore_popout(true, Some(Popout)));
        assert!(!Presentation::Closed.restore_popout(false, Some(Docked)));
        assert!(!Presentation::Closed.restore_popout(false, None));
        for host in [
            Presentation::Attached, Presentation::Opening, Presentation::Detaching,
            Presentation::Docking, Presentation::Activating, Presentation::ActivatingDirect,
            Presentation::Native,
        ] {
            assert!(!host.restore_popout(false, Some(Popout)));
        }
    }

    #[test]
    fn manual_operations_host_actions_keep_review_and_reject_stale_or_busy_requests() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("file.txt");
        std::fs::write(&source, b"unchanged").unwrap();
        let mut draft = Draft::default();
        draft.edit(ActionKind::Duplicate, false);
        let mut host = Presentation::Attached;
        let stale = draft.ticket(mount(1));
        draft.select(source.clone());
        assert_eq!(host.begin_manual(&draft, stale, mount(1)), None);
        let (issued, path, cancel) = draft.begin_review(mount(1)).unwrap();
        assert_eq!(host.begin_manual(&draft, issued, mount(1)), None);
        draft.finish_review(mount(1), issued, &path, review_draft(&path, &cancel));
        let ticket = draft.ticket(mount(1));
        draft.picker = Some(Arc::new(AtomicBool::new(true)));
        assert_eq!(host.begin_manual(&draft, ticket, mount(1)), None);
        draft.picker = None;
        assert_eq!(host.begin_manual(&draft, ticket, mount(1)), Some(true));
        assert_eq!(host, Presentation::Detaching);
        assert_eq!(host.begin_manual(&draft, ticket, mount(1)), None);
        assert_eq!(host.rehost(false), Presentation::Attached);
        host = Presentation::Activating.rehost(false);
        assert_eq!(host.begin_manual(&draft, ticket, mount(2)), None);
        let native = draft.ticket(mount(2));
        assert_eq!(host.begin_manual(&draft, native, mount(2)), Some(false));
        assert_eq!(host.rehost(false), Presentation::Native);
        assert_eq!(Presentation::Docking.rehost(false), Presentation::Attached);
        assert_eq!(draft.sources.first(), Some(&source));
        assert_eq!(draft.revision, ticket.revision);
        let review = draft.review.as_ref().unwrap();
        assert_eq!(review.rows().len(), 1);
        assert!(!review.rows()[0].destination_path().unwrap().exists());
    }

    #[test]
    fn explicit_duplicate_review_uses_a_vacant_sibling_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("file.txt");
        std::fs::write(&source, b"unchanged").unwrap();
        let mut draft = Draft::default();
        draft.edit(ActionKind::Duplicate, false);
        draft.select(source.clone());
        let (ticket, path, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), ticket, &path, review_draft(&path, &cancel));
        let review = draft.review.as_ref().unwrap();
        assert_eq!(review.draft().action, TransferAction::Duplicate);
        assert_eq!(review.rows().len(), 1);
        let row = &review.rows()[0];
        assert!(matches!(row.state(), ReviewState::Vacant(_)));
        let destination = row.destination_path().unwrap();
        assert_eq!(destination.file_name().unwrap(), "file (copy).txt");
        assert!(!destination.exists());
        assert_eq!(std::fs::read(&source).unwrap(), b"unchanged");
        draft.invalidate();
        assert!(draft.review.is_none());
        assert_eq!(draft.sources.first(), Some(&source));
        let mut wrong_type = path;
        wrong_type.sources = vec![dir.path().to_owned()];
        wrong_type.expected_kind = Some(super::EntryKind::File);
        assert!(review_draft(&wrong_type, &cancel).is_err());
    }

    fn pick(draft: &mut Draft, kind: PickerKind, paths: Vec<PathBuf>) {
        let lease = Arc::new(AtomicBool::new(true));
        draft.picker = Some(lease.clone());
        draft.finish_picker(&lease, true, kind, Some(paths));
    }

    #[test]
    fn ordered_files_copy_move_and_folder_review_leave_sources_and_destination_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("input");
        let output = dir.path().join("output");
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&output).unwrap();
        let sources = vec![folder.join("z.txt"), folder.join("a.txt")];
        for source in &sources {
            std::fs::write(source, b"original").unwrap();
        }
        let mut draft = Draft::default();
        pick(&mut draft, PickerKind::Files, sources.clone());
        assert_eq!(draft.action, ActionKind::Copy);
        assert!(!draft.verify);
        assert!(draft.begin_review(mount(1)).is_none());
        pick(&mut draft, PickerKind::Destination, vec![output.clone()]);
        for (kind, action) in [
            (ActionKind::Copy, TransferAction::CopyTo(output.clone())),
            (ActionKind::Move, TransferAction::MoveTo(output.clone())),
            (ActionKind::Duplicate, TransferAction::Duplicate),
        ] {
            draft.edit(kind, true);
            assert!(draft.review.is_none());
            let (ticket, request, cancel) = draft.begin_review(mount(1)).unwrap();
            assert_eq!(request.sources, sources);
            draft.finish_review(mount(1), ticket, &request, review_draft(&request, &cancel));
            let review = draft.review.as_ref().unwrap();
            assert_eq!(review.draft().action, action);
            assert!(review.draft().verify);
            assert_eq!(review.rows().len(), sources.len());
            for (row, source) in review.rows().iter().zip(&sources) {
                assert_eq!(review.source().get(row.source()).unwrap().path(), source);
                assert!(!row.destination_path().unwrap().exists());
            }
        }
        let unchanged = draft.ticket(mount(1));
        pick(&mut draft, PickerKind::Destination, Vec::new());
        assert_eq!(unchanged, draft.ticket(mount(1)));
        assert!(draft.review.is_some());
        draft.edit(ActionKind::Duplicate, false);
        assert!(draft.review.is_none());
        pick(&mut draft, PickerKind::Folder, vec![folder.clone(), output.clone()]);
        assert_eq!(draft.sources, [folder]);
        draft.edit(ActionKind::Copy, false);
        let (_, request, cancel) = draft.begin_review(mount(1)).unwrap();
        let review = review_draft(&request, &cancel).unwrap();
        assert_eq!(review.rows().len(), 3);
        assert_eq!(review.draft().action, TransferAction::CopyTo(output.clone()));
        assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
        for source in &sources {
            assert_eq!(std::fs::read(source).unwrap(), b"original");
        }
    }

    #[test]
    fn ordinary_unavailable_sources_stay_blocked_alongside_ready_files() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.txt");
        let ready = dir.path().join("ready.txt");
        std::fs::write(&ready, b"original").unwrap();
        let mut draft = Draft::default();
        draft.edit(ActionKind::Duplicate, false);
        pick(&mut draft, PickerKind::Files, vec![missing.clone(), ready.clone()]);
        let (_, request, cancel) = draft.begin_review(mount(1)).unwrap();
        let review = review_draft(&request, &cancel).unwrap();
        assert_eq!(review.rows().len(), 2);
        assert!(matches!(review.rows()[0].state(),
            ReviewState::Blocked(multi_launcher::file_transfer::ReviewBlock::SourceUnavailable)));
        assert!(matches!(review.rows()[1].state(), ReviewState::Vacant(_)));
        assert!(!missing.exists());
        assert_eq!(std::fs::read(&ready).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn destination_and_verify_edits_revoke_old_reviews_and_stale_picker_results() {
        let mut draft = Draft::default();
        draft.select("source".into());
        pick(&mut draft, PickerKind::Destination, vec!["old".into()]);
        let (old, request, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.edit(ActionKind::Copy, true);
        assert!(cancel.is_cancelled());
        let lease = Arc::new(AtomicBool::new(true));
        draft.picker = Some(lease.clone());
        draft.finish_picker(&lease, false, PickerKind::Destination, Some(vec!["late".into()]));
        assert_eq!(draft.destination, Some("old".into()));
        pick(&mut draft, PickerKind::Destination, vec!["new".into()]);
        let (current, next, _) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), old, &request, Err("stale".into()));
        draft.finish_review(mount(1), current, &request, Err("wrong draft".into()));
        assert!(draft.pending.is_some() && draft.notice.is_none());
        assert_eq!(next.transfer.action, TransferAction::CopyTo("new".into()));
        assert!(next.transfer.verify);
        draft.finish_review(mount(1), current, &next, Err("current".into()));
        assert_eq!(draft.notice.as_deref(), Some("current"));
    }
}
