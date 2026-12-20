//! Retained File Operations Center. Draft editing and shared read-only transfer review.
use super::*;
use gpui_kit::{base::RadioGroup, component::radio::Radio};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    file_operations::ScanCancellation,
    file_transfer::{
        EntryKind, GroupChoice, ReviewChoice, ReviewGeneration, ReviewState, SourceNodeId,
        SourceObservation, TransferAction, TransferDraft, TransferLeaf, TransferReview, TransferJobId,
        TargetOccupancy, ApprovedTransferPlan, TransferQueueClient,
        inspect_picked_source_tree, inspect_source_tree, recheck_source_metadata, review_transfer,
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
    expected_kind: Option<EntryKind>,
    transfer: TransferDraft,
}

fn approve_review(review: &TransferReview, generation: ReviewGeneration, cancel: &ScanCancellation) -> Result<ApprovedTransferPlan, String> {
    review.approve(generation, cancel).map_err(|e| e.to_string())
}

fn enqueue_reviewed(client: &TransferQueueClient, plan: ApprovedTransferPlan) -> Result<(), String> {
    client.enqueue(plan).map(|_| ()).map_err(|e| e.to_string())
}

fn review_draft(request: &ReviewRequest, cancel: &ScanCancellation) -> Result<TransferReview, String> {
    // File picks must not silently expand into trees. File Search can supply either kind.
    let tree = match request.expected_kind {
        Some(kind) => inspect_picked_source_tree(&request.sources, kind, cancel),
        None => inspect_source_tree(&request.sources, cancel),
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

#[derive(Default)]
struct Draft {
    revision: u64,
    sources: Vec<PathBuf>,
    expected_kind: Option<EntryKind>,
    action: ActionKind,
    destination: Option<PathBuf>,
    verify: bool,
    review_page: usize,
    picker: Option<Arc<AtomicBool>>,
    pending: Option<ScanCancellation>,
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
    fn select(&mut self, source: PathBuf) {
        self.invalidate();
        self.sources = vec![source];
        self.expected_kind = None;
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
        if presentation != Presentation::Activating || !foreground || self.picker.is_some() || self.pending.is_some() {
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
                self.sources = paths;
                self.expected_kind = Some(EntryKind::File);
            }
            PickerKind::Folder => {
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
        if self.pending.is_some() || self.picker.is_some() {
            return None;
        }
        if self.sources.is_empty() { return None; }
        let request = ReviewRequest {
            transfer: self.transfer()?,
            sources: self.sources.clone(),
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
        if draft.pending.is_some() || !self.may_close(draft.picker.is_some(), draft.ticket(mount) == ticket) {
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
    selected: HashSet<SourceNodeId>,
    alternative: Option<(SourceNodeId, Entity<InputState>)>,
    selection_scope: Option<(Ticket, ReviewGeneration)>,
}

impl FileOperationsCenterView {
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
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                if weak.update(cx, |view: &mut Self, cx| {
                    if view.open() { cx.notify(); true } else { false }
                }).unwrap_or(false) == false { break; }
            }
        }).detach();
        Self {
            presentation: Presentation::Attached, owner, receipt, host, native, mount, root, admission,
            draft: Draft::default(), selected: HashSet::new(), alternative: None, selection_scope: None, host_error: None, geometry_error: None,
            focus: cx.focus_handle(), resize_focus: cx.focus_handle(),
        }
    }
    pub(super) fn open(&self) -> bool { self.presentation != Presentation::Closed }
    pub(super) fn attached(&self) -> bool {
        matches!(self.presentation, Presentation::Attached | Presentation::Docking) && self.receipt.is_current()
    }
    pub(super) fn popout(&self) -> bool { self.presentation.native() }
    pub(super) fn rehosting(&self) -> bool { self.presentation.transitioning() }
    pub(super) fn close_blocked(&self) -> bool { self.rehosting() || self.draft.picker.is_some() }
    pub(super) fn mounted(&self, id: WindowId, popup: bool) -> bool {
        self.open() && self.receipt.is_current() && self.host.window_id() == id && self.popout() == popup
    }
    pub(super) fn replace_host(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        self.host = host;
        self.native = native;
        self.receipt = self.owner.attach();
        self.mount = MountIdentity { generation: self.receipt.generation(), session_epoch: self.receipt.owner_identity() };
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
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
        if !self.current(ticket, cx) || !self.mounted(window.window_handle().window_id(), self.popout())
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
        if self.current(ticket, cx) && self.draft.picker.is_none() && self.draft.pending.is_none() {
            self.draft.edit(action, verify);
            cx.notify();
        }
    }

    fn choose(&mut self, ticket: Ticket, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) || self.draft.picker.is_some() || self.draft.pending.is_some()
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
        if !self.current(ticket, cx) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some((issued, request, cancel)) = self.draft.begin_review(self.mount) else {
            return;
        };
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

    fn review_choice(
        &mut self, ticket: Ticket, generation: ReviewGeneration,
        choice: impl FnOnce(&TransferReview, &ScanCancellation) -> Result<TransferReview, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.current(ticket, cx) || self.draft.pending.is_some() { return; }
        let Some(review) = self.draft.review.clone().filter(|r| r.generation() == generation) else { return; };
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
                        Ok(review) => { view.draft.review = Some(Arc::new(review)); view.selected.clear(); view.alternative = None; view.draft.notice = None; }
                        Err(error) => view.draft.notice = Some(error),
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn queue(&mut self, ticket: Ticket, generation: ReviewGeneration, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) || self.draft.pending.is_some() { return; }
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
                view.draft.invalidate();
                let issued = view.draft.ticket(view.mount);
                let task = cx.background_executor().spawn(async move { enqueue_reviewed(&client, plan) });
                cx.spawn(async move |weak, cx| {
                    let _permit = _permit;
                    let result = task.await;
                    let _ = weak.update(cx, |view, cx| {
                        if view.current(issued, cx) {
                            view.draft.notice = Some(match result {
                                Ok(_) => "Queued. Select Start to run the job.".into(),
                                Err(error) => error,
                            });
                            cx.notify();
                        }
                    });
                }).detach();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn queue_command(&mut self, ticket: Ticket, command: QueueCommand, cx: &mut Context<Self>) {
        if !self.current(ticket, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let jobs = root.read(cx).transfer_jobs.clone();
        let Some(permit) = self.admission.admit() else { return; };
        let client = {
            let mut jobs = jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match command {
                QueueCommand::Start => {
                    if let Err(error) = jobs.start() { self.draft.notice = Some(error.to_string()); }
                    cx.notify();
                    return;
                }
                QueueCommand::Pause(id) => { jobs.pause(id); cx.notify(); return; }
                QueueCommand::Resume(id) => { jobs.resume(id); cx.notify(); return; }
                _ => jobs.queue_client(),
            }
        };
        let task = cx.background_executor().spawn(async move {
            match command {
                QueueCommand::Cancel(id) => client.try_cancel(id).map(|_| ()).map_err(|e| e.to_string()),
                QueueCommand::Reorder(id, before) => client.try_reorder(id, before).map(|_| ()).map_err(|e| e.to_string()),
                _ => Ok(()),
            }
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.current(ticket, cx) {
                    if let Err(error) = result { view.draft.notice = Some(error); }
                    cx.notify();
                }
            });
        }).detach();
    }
}

#[derive(Clone, Copy)]
enum QueueCommand { Start, Pause(TransferJobId), Resume(TransferJobId), Cancel(TransferJobId), Reorder(TransferJobId, Option<TransferJobId>) }

impl Render for FileOperationsCenterView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ticket = self.draft.ticket(self.mount);
        let scope = self.draft.review.as_ref().map(|review| (ticket, review.generation()));
        if self.selection_scope != scope {
            self.selected.clear();
            self.alternative = None;
            self.selection_scope = scope;
        }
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
                Radio::new(id).checked(action == kind).disabled(busy)
                    .accessibility_label(label).child(Label::new(label))
                    .on_change(move |_, _, app| {
                        let _ = weak.update(app, |view, cx| view.edit(ticket, kind, verify, cx));
                    })
            }));
        let weak = cx.weak_entity();
        let verification = Checkbox::new("file-operations-verify")
            .accessibility_label("Verify copied data").checked(verify).disabled(busy)
            .child(div().flex().items_center().gap_2()
                .child(CheckboxIndicator::new().checked(verify))
                .child(Label::new("Verify copied data")))
            .on_change(move |state, _, _, app| {
                let _ = weak.update(app, |view, cx| {
                    view.edit(ticket, action, state == CheckboxState::Checked, cx);
                });
            });
        let pickers = div().flex().flex_wrap().gap_2().children([
            (PickerKind::Files, "Choose files…", "file-operations-choose"),
            (PickerKind::Folder, "Choose folder…", "file-operations-folder"),
            (PickerKind::Destination, "Choose destination…", "file-operations-destination"),
        ].into_iter().map(|(kind, label, id)| {
            Button::new(id).label(label).disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| view.choose(ticket, kind, window, cx)))
        }));
        let mut body = div()
            .id("file-operations-body")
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
        let mut controls = div().flex().flex_wrap().gap_2().child(
            Button::new("file-operations-review")
                .label("Review")
                .disabled(busy || self.draft.sources.is_empty() || self.draft.transfer().is_none())
                .on_click(cx.listener(move |view, _, _, cx| view.review(ticket, cx))),
        );
        if self.draft.pending.is_some() || self.draft.review.is_some() {
            controls = controls.child(
                Button::new("file-operations-cancel")
                    .label("Cancel review")
                    .disabled(self.draft.picker.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current(ticket, cx) && view.draft.picker.is_none() {
                            view.draft.invalidate();
                            view.draft.notice = Some("Review cancelled.".into());
                            cx.notify();
                        }
                    })),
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
        if let Some(message) = &self.draft.notice {
            body = body.child(Label::new(message.clone()).id("file-operations-notice"));
        }
        if let Some(review) = &self.draft.review {
            let generation = review.generation();
            body = body.child(Label::new("Review"));
            const PAGE_ROWS: usize = 50;
            let pages = review.rows().len().div_ceil(PAGE_ROWS).max(1);
            let page = self.draft.review_page.min(pages - 1);
            let page_button = |id: &'static str, label: &'static str, target: Option<usize>| {
                Button::new(id).label(label).disabled(busy || target.is_none())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(target) = target
                            && view.current(ticket, cx) && view.draft.picker.is_none()
                            && view.draft.review.is_some() && view.draft.review_page == page
                        {
                            view.draft.review_page = target;
                            cx.notify();
                        }
                    }))
            };
            body = body.child(div().flex().flex_wrap().gap_2()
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
                    let mut choices = div().flex().flex_wrap().gap_2();
                    if matches!(row.state(), ReviewState::Conflict(_)) {
                        let selected = self.selected.contains(&node);
                        choices = choices.child(Button::new(format!("select-{index}"))
                            .label(if selected { "Deselect" } else { "Select" }).disabled(busy)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if view.current(ticket, cx) && view.draft.pending.is_none()
                                    && view.draft.review.as_ref().is_some_and(|r| r.generation() == generation) {
                                    if !view.selected.remove(&node) { view.selected.insert(node); }
                                    cx.notify();
                                }
                            })));
                    }
                    for (label, allowed, choice) in [
                        ("Reset", true, ReviewChoice::Reset),
                        ("Skip", true, ReviewChoice::Skip),
                        ("Replace", source_kind == Some(EntryKind::File) && target_kind == Some(EntryKind::File), ReviewChoice::Replace),
                        ("Merge", source_kind == Some(EntryKind::Directory) && target_kind == Some(EntryKind::Directory), ReviewChoice::Merge),
                    ] {
                        choices = choices.child(Button::new(format!("{label}-{index}")).label(label)
                            .disabled(busy || !allowed)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let choice = choice.clone();
                                view.review_choice(ticket, generation, move |review, cancel| review.choose(generation, node, choice, cancel).map_err(|e| e.to_string()), cx);
                            })));
                    }
                    choices = choices.child(Button::new(format!("keep-{index}")).label("Keep both…").disabled(busy || !matches!(row.state(), ReviewState::Conflict(_)))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.current(ticket, cx) && view.draft.pending.is_none()
                                && view.draft.review.as_ref().is_some_and(|r| r.generation() == generation) {
                                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Alternative filename"));
                                view.alternative = Some((node, input));
                                cx.notify();
                            }
                        })));
                    body = body.child(choices);
                    if let Some((_, input)) = self.alternative.as_ref().filter(|(id, _)| *id == node) {
                        let input = input.clone();
                        body = body.child(div().flex().gap_2().child(Input::new(&input).disabled(busy))
                            .child(Button::new(format!("confirm-keep-{index}")).label("Use name").disabled(busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let name = input.read(cx).value();
                                    match TransferLeaf::new(std::ffi::OsStr::new(name.as_ref())) {
                                        Ok(leaf) => view.review_choice(ticket, generation, move |review, cancel|
                                            review.choose(generation, node, ReviewChoice::KeepBoth(leaf), cancel).map_err(|e| e.to_string()), cx),
                                        Err(error) => { view.draft.notice = Some(error.to_string()); cx.notify(); }
                                    }
                                }))));
                    }
                }
            }
            let mut group = div().flex().gap_2();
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
                group = group.child(Button::new(label).label(label).disabled(busy || nodes.is_empty() || !allowed)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let nodes = nodes.clone();
                        view.review_choice(ticket, generation, move |review, cancel|
                            review.choose_group(generation, &nodes, choice, cancel).map_err(|e| e.to_string()), cx);
                    })));
            }
            body = body.child(group).child(Button::new("queue-reviewed-transfer").label("Queue reviewed transfer")
                .disabled(busy || review.rows().iter().any(|r| matches!(r.state(), ReviewState::Conflict(_) | ReviewState::WaitingParent { .. } | ReviewState::Blocked(_))))
                .on_click(cx.listener(move |view, _, _, cx| view.queue(ticket, generation, cx))));
        }
        if let Some(root) = self.root.upgrade() {
            let snapshot = root.read(cx).transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
            body = body.child(Label::new("Transfer queue"))
                .child(Button::new("start-transfers").label("Start")
                    .disabled(!snapshot.queued.iter().any(|job| !job.armed))
                    .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Start, cx))));
            if snapshot.persistence_uncertain || snapshot.newer_snapshot_incomplete {
                body = body.child(Label::new("Transfer history persistence needs attention."));
            }
            if let Some(job) = &snapshot.active {
                let id = job.id;
                body = body.child(Label::new(format!("Active #{} · {:?} · {} / {} files", id.get(), job.status, job.progress.completed_files, job.progress.total_files)).id(format!("active-transfer-label-{}", id.get())))
                    .child(div().flex().gap_2()
                        .child(Button::new("pause-transfer").label("Pause")
                            .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Pause(id), cx))))
                        .child(Button::new("resume-transfer").label("Resume")
                            .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Resume(id), cx))))
                        .child(Button::new("cancel-active-transfer").label("Cancel")
                            .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Cancel(id), cx)))));
            }
            for (index, job) in snapshot.queued.iter().enumerate() {
                let id = job.id;
                let before = index.checked_sub(1).map(|i| snapshot.queued[i].id);
                let name = job.roots.first().map(|p| p.display().to_string()).unwrap_or_default();
                body = body.child(Label::new(format!("#{} · {} · {}", id.get(), name, if job.armed { "Starting" } else { "Queued" })).id(format!("queued-transfer-label-{}", id.get())))
                    .child(div().flex().gap_2()
                        .child(Button::new(format!("cancel-queued-{}", id.get())).label("Cancel")
                            .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Cancel(id), cx))))
                        .child(Button::new(format!("move-queued-{}", id.get())).label("Move up").disabled(before.is_none())
                            .on_click(cx.listener(move |view, _, _, cx| view.queue_command(ticket, QueueCommand::Reorder(id, before), cx)))));
            }
            body = body.child(Label::new("Transfer history"));
            for job in &snapshot.history {
                body = body.child(Label::new(format!("#{} · {:?}", job.id.get(), job.status)).id(format!("history-transfer-label-{}", job.id.get())));
            }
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
                div().flex().flex_shrink_0().gap_2().child(
                    Button::new("file-operations-rehost")
                        .label(if self.popout() { "Dock" } else { "Pop Out" })
                        .disabled(busy)
                        .on_click(cx.listener(move |view, _, window, cx| view.request_rehost(ticket, window, cx))),
                ).child(
                    Button::new("file-operations-close")
                        .label("Close")
                        .disabled(self.close_blocked())
                        .on_click(move |_, window, app| {
                            let root = root.clone();
                            window.defer(app, move |window, app| {
                                let _ = root.update(app, |root, cx| {
                                    root.close_file_operations_center_view(ticket, window, cx)
                                });
                            });
                        }),
                ),
            )
            .child(body)
    }
}

impl RootWindow {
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
        if !view.presentation.may_close(view.draft.picker.is_some(), view.draft.ticket(view.mount) == ticket)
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
        assert!(!destination.join("source.bin").exists());
        assert!(!jobs.snapshot().queued[0].armed);
        jobs.start().unwrap();
        let later_source = dir.path().join("later.bin");
        std::fs::write(&later_source, b"later bytes").unwrap();
        let mut later = Draft::default();
        later.select(later_source);
        later.destination = Some(destination.clone());
        let (ticket, request, cancel) = later.begin_review(mount(1)).unwrap();
        later.finish_review(mount(1), ticket, &request, super::review_draft(&request, &cancel));
        let review = later.review.as_ref().unwrap();
        super::enqueue_reviewed(&jobs.queue_client(), super::approve_review(review, review.generation(), &cancel).unwrap()).unwrap();
        assert!(!jobs.snapshot().queued[0].armed);
        let deadline = Instant::now() + Duration::from_secs(10);
        while jobs.snapshot().history.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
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
        app.update(gpui_kit::init);
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            FileOperationsCenterView::new(window.window_handle(), None, WeakEntity::new_invalid(),
                Arc::new(RestartAdmission::default()), cx)
        });
        handle.update(&mut app, |view, window, cx| {
            let root = window.window_handle();
            let original = view.receipt.clone();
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
            view.set_rehosting(true);
            view.set_popout(true);
            assert!(!view.direct_candidate());
        }).unwrap();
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
