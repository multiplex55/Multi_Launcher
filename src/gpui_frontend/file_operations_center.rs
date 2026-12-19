//! Retained File Operations Center. Only the shared read-only Duplicate planner is available.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    file_operations::ScanCancellation,
    file_transfer::{
        EntryKind, ReviewState, SourceObservation, TransferAction, TransferDraft, TransferReview,
        inspect_source, inspect_source_tree, recheck_source_metadata, review_transfer,
    },
    plugin::Plugin,
    plugins::file_operations::FileOperationsPlugin,
};
use std::path::PathBuf;
use utility_mount::{MountOwner, MountReceipt};
pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::FileOperationsCenter;
pub(super) const WAIT: &str = "Wait for File Operations to finish changing windows or choosing a file.";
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

fn review_duplicate(path: &PathBuf, cancel: &ScanCancellation) -> Result<TransferReview, String> {
    // Reject folders before requesting a tree. A replacement during observation
    // must not silently turn this single-file review into a different proposal.
    let expected = inspect_source(path, cancel).map_err(|err| err.to_string())?;
    if expected.metadata().kind != EntryKind::File {
        return Err("Choose a single file for Duplicate review.".into());
    }
    let tree =
        inspect_source_tree(std::slice::from_ref(path), cancel).map_err(|err| err.to_string())?;
    if !matches!(tree.entries(), [entry] if matches!(entry.observation(), SourceObservation::Ready(current) if current == &expected))
    {
        return Err("The selected file changed. Review the selection again.".into());
    }
    let review = review_transfer(
        Arc::new(tree),
        TransferDraft {
            action: TransferAction::Duplicate,
            verify: false,
        },
        cancel,
    )
    .map_err(|err| err.to_string())?;
    recheck_source_metadata(&expected, cancel).map_err(|err| err.to_string())?;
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
    source: Option<PathBuf>,
    picker: Option<Arc<AtomicBool>>,
    pending: Option<ScanCancellation>,
    review: Option<TransferReview>,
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
        self.notice = None;
        self.revision = self.revision.wrapping_add(1);
    }
    fn select(&mut self, source: PathBuf) {
        self.invalidate();
        self.source = Some(source);
    }
    fn commit_native(&mut self, presentation: Presentation, foreground: bool, path: &PathBuf) -> bool {
        if presentation != Presentation::Activating || !foreground || self.picker.is_some() || self.pending.is_some() {
            return false;
        }
        self.select(path.clone());
        true
    }
    fn finish_picker(&mut self, lease: &Arc<AtomicBool>, current: bool, selected: Option<PathBuf>) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, lease))
        {
            return;
        }
        self.picker = None;
        if current && let Some(source) = selected {
            self.select(source);
        }
    }
    fn begin_review(
        &mut self,
        mount: MountIdentity,
    ) -> Option<(Ticket, PathBuf, ScanCancellation)> {
        if self.pending.is_some() || self.picker.is_some() {
            return None;
        }
        let path = self.source.clone()?;
        self.invalidate();
        let cancel = ScanCancellation::new();
        self.pending = Some(cancel.clone());
        Some((self.ticket(mount), path, cancel))
    }
    fn finish_review(
        &mut self,
        mount: MountIdentity,
        ticket: Ticket,
        path: &PathBuf,
        result: Result<TransferReview, String>,
    ) {
        if ticket != self.ticket(mount)
            || self.source.as_ref() != Some(path)
            || self.pending.take().is_none()
        {
            return;
        }
        match result {
            Ok(review) => self.review = Some(review),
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
        Self {
            presentation: Presentation::Attached, owner, receipt, host, native, mount, root, admission,
            draft: Draft::default(), host_error: None, geometry_error: None,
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

    fn choose(&mut self, ticket: Ticket, window: &mut Window, cx: &mut Context<Self>) {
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
            self.draft.notice = Some("Activate File Operations before choosing a file.".into());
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
            picker.pick_file()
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
                view.draft.finish_picker(&active, current, path);
                cx.notify();
            });
            if result.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.draft.finish_picker(&active, false, None);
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
        let Some((issued, source, cancel)) = self.draft.begin_review(self.mount) else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let review = review_duplicate(&source, &cancel);
            (source, review)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let (path, result) = task.await;
            let _ = weak.update(cx, |view, cx| {
                if view.current(issued, cx) {
                    view.draft.finish_review(view.mount, issued, &path, result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for FileOperationsCenterView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ticket = self.draft.ticket(self.mount);
        let busy = self.draft.pending.is_some() || self.close_blocked();
        let root = self.root.clone();
        let mut body = div()
            .id("file-operations-body")
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(Label::new("Transfer draft"))
            .child(Label::new("Duplicate"))
            .child(
                div().flex().child(
                    Button::new("file-operations-choose")
                        .label("Choose file…")
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |view, _, window, cx| view.choose(ticket, window, cx)),
                        ),
                ),
            )
            .child(Label::new(format!(
                "Sources: {}",
                usize::from(self.draft.source.is_some())
            )));
        if let Some(source) = &self.draft.source {
            body =
                body.child(Label::new(source.display().to_string()).id("file-operations-source"));
        }
        let mut controls = div().flex().flex_wrap().gap_2().child(
            Button::new("file-operations-review")
                .label("Review")
                .disabled(busy || self.draft.source.is_none())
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
            body = body.child(Label::new("Review"));
            if let [row] = review.rows()
                && let Some(entry) = review.source().get(row.source())
            {
                let state = match row.state() {
                    ReviewState::Vacant(_) => "Ready".to_owned(),
                    ReviewState::Blocked(reason) => format!("Blocked ({reason:?})"),
                    ReviewState::Conflict(_) => "Choose an action".to_owned(),
                    _ => "Not ready".to_owned(),
                };
                let target = row
                    .destination_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Destination unavailable".into());
                let text = format!("{} → {} — {}", entry.path().display(), target, state);
                body = body.child(Label::new(text).id("file-operations-review-row"));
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
    use super::{Draft, MountIdentity, Presentation, provider_is_current, review_duplicate, search_providers};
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
        assert_eq!(draft.source.as_ref(), Some(&first));
        assert!(draft.commit_native(reuse, true, &exact));
        assert_eq!(draft.source.as_deref().unwrap().as_os_str(), exact.as_os_str());
        assert_ne!(draft.ticket(mount(1)), previous);
        assert!(!Presentation::Native.may_close(false, draft.ticket(mount(1)) == previous));
        assert!(!draft.commit_native(Presentation::Native, true, &first));
        assert!(draft.pending.is_none() && draft.review.is_none());
    }

    #[test]
    fn native_picker_blocks_replacement_and_close_until_matching_lease_finishes() {
        let mut draft = Draft::default();
        let old = PathBuf::from("fixtures/old");
        draft.select(old.clone());
        let lease = Arc::new(AtomicBool::new(true));
        draft.picker = Some(lease.clone());
        assert!(!draft.commit_native(Presentation::Activating, true, &"wrong".into()));
        for phase in [Presentation::Attached, Presentation::Native] {
            assert!(!phase.may_close(draft.picker.is_some(), true));
            assert!(!phase.may_close(false, false));
        }
        draft.finish_picker(&Arc::new(AtomicBool::new(true)), true, Some("wrong".into()));
        assert!(draft.picker.is_some());
        draft.finish_picker(&lease, false, Some("late".into()));
        assert_eq!(draft.source.as_ref(), Some(&old));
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
        draft.finish_picker(&first, true, None);
        assert_eq!(draft.source.as_ref(), Some(&source));
        draft.picker = Some(first.clone());
        draft.invalidate();
        assert!(!first.load(Ordering::Acquire));
        let second = Arc::new(AtomicBool::new(true));
        draft.picker = Some(second.clone());
        draft.finish_picker(&first, true, Some("late".into()));
        assert!(draft.picker.is_some());
        draft.finish_picker(&second, false, Some("stale".into()));
        assert_eq!(draft.source.as_ref(), Some(&source));
        assert!(draft.picker.is_none());
        let third = Arc::new(AtomicBool::new(true));
        draft.picker = Some(third.clone());
        draft.finish_picker(&third, true, Some("replacement".into()));
        assert_eq!(draft.source, Some(PathBuf::from("replacement")));
        assert!(draft.pending.is_none() && draft.review.is_none());
    }

    #[test]
    fn late_review_cannot_overwrite_another_source_mount_or_request() {
        let mut draft = Draft::default();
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
        let mut host = Presentation::Attached;
        let stale = draft.ticket(mount(1));
        draft.select(source.clone());
        assert_eq!(host.begin_manual(&draft, stale, mount(1)), None);
        let (issued, path, cancel) = draft.begin_review(mount(1)).unwrap();
        assert_eq!(host.begin_manual(&draft, issued, mount(1)), None);
        draft.finish_review(mount(1), issued, &path, review_duplicate(&path, &cancel));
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
        assert_eq!(draft.source.as_ref(), Some(&source));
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
        draft.select(source.clone());
        let (ticket, path, cancel) = draft.begin_review(mount(1)).unwrap();
        draft.finish_review(mount(1), ticket, &path, review_duplicate(&path, &cancel));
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
        assert_eq!(draft.source.as_ref(), Some(&source));
        assert!(review_duplicate(&dir.path().to_owned(), &cancel).is_err());
    }
}
