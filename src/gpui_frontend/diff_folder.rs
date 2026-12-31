//! Attached Folder comparison over the shared Diff projection.
use super::*;
use gpui_kit::ScrollStrategy;
use gpui_kit::base::Selectable;
use gpui_kit::component::menu::ContextMenuExt;
use multi_launcher::diff::file_ops::{
    self, CopyDirection, CopyPlan, DeleteMode, DeletePlan, ExecutionReport, ItemOutcome,
    OperationEvent, OperationHandle,
};
use multi_launcher::diff::{
    folder_compare::{EntryKind, FolderStatus, project_folder_rows},
    folder_runtime::FolderRoots,
    folder_selection::{DifferenceNavigation, SelectionGesture, apply_selection, difference_index},
    model::{FolderCompareState, FolderDisplayFilter},
    settings::FolderSortColumn,
    watch::FolderWatch,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[path = "diff_folder/organization.rs"]
mod organization;
#[path = "diff_folder/table.rs"]
pub(super) mod table;

static NEXT_OPERATION_ID: AtomicU64 = AtomicU64::new(1);
static MUTATION_ACTIVE: AtomicBool = AtomicBool::new(false);

fn next_operation_id() -> u64 {
    NEXT_OPERATION_ID.fetch_add(1, Ordering::Relaxed)
}

fn owns_terminal(active_id: u64, listener_id: u64, generation: u64) -> bool {
    active_id == listener_id && listener_id == generation
}

fn take_owned<T>(slot: &mut Option<T>, matches: impl FnOnce(&T) -> bool) -> Option<T> {
    if slot.as_ref().is_some_and(matches) {
        slot.take()
    } else {
        None
    }
}

pub(super) fn mutation_active() -> bool {
    MUTATION_ACTIVE.load(Ordering::Acquire)
}

#[derive(Clone, Copy)]
enum OperationKind {
    CopyLeft,
    CopyRight,
    DeleteLeft,
    DeleteRight,
}

enum Plan {
    Copy(CopyPlan),
    Delete(DeletePlan),
}

impl Plan {
    fn targets(&self) -> Vec<&std::path::Path> {
        match self {
            Self::Copy(plan) => plan
                .copies
                .iter()
                .map(|item| item.target.as_path())
                .collect(),
            Self::Delete(plan) => plan
                .items
                .iter()
                .map(|item| item.target.as_path())
                .collect(),
        }
    }

    fn blocked(&self, dirty: &HashSet<PathBuf>) -> bool {
        let fatal = match self {
            Self::Copy(plan) => plan.has_fatal_errors(),
            Self::Delete(plan) => plan.errors.iter().any(|error| error.fatal),
        };
        fatal
            || self
                .targets()
                .iter()
                .any(|target| contains_dirty(target, dirty))
    }
}

fn copy_byte_totals(plan: &CopyPlan) -> (u128, u128, u128) {
    let mut copy = 0;
    let mut overwrite_source = 0;
    let mut replaced = 0;
    for item in &plan.copies {
        let bytes = u128::from(item.expected_source.len);
        copy += bytes;
        if item.overwrite {
            overwrite_source += bytes;
            replaced += item
                .expected_destination
                .as_ref()
                .map_or(0, |id| u128::from(id.len));
        }
    }
    (copy, overwrite_source, replaced)
}

fn contains_dirty(target: &std::path::Path, dirty: &HashSet<PathBuf>) -> bool {
    let target = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    dirty.iter().any(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        path == target || path.starts_with(&target)
    })
}

struct Preview {
    id: u64,
    host: OperationHost,
    view_id: u64,
    generation: u64,
    roots: FolderRoots,
    paths: [PathBuf; 2],
    selection: std::collections::BTreeSet<PathBuf>,
    source_selection: Vec<PathBuf>,
    dirty: HashSet<PathBuf>,
    blocked_paths: Vec<PathBuf>,
    blocked: bool,
    plan: Plan,
}

#[derive(Clone)]
struct OperationHost {
    mount: MountIdentity,
    owner: gpui::EntityId,
    window: gpui::AnyWindowHandle,
    native: NativeWindow,
}

// The lease follows the worker through cancellation and a window close.
struct MutationLease {
    _permit: EffectPermit,
}

impl Drop for MutationLease {
    fn drop(&mut self) {
        MUTATION_ACTIVE.store(false, Ordering::Release);
    }
}

struct ActiveOperation {
    id: u64,
    view_id: u64,
    generation: u64,
    roots: FolderRoots,
    paths: [PathBuf; 2],
    handle: Option<OperationHandle>,
    lease: Option<MutationLease>,
}

impl Drop for ActiveOperation {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.cancel();
            let lease = self.lease.take();
            // Keep admission closed until the worker exits, without blocking the UI.
            std::thread::spawn(move || {
                let _lease = lease;
                while let Ok(event) = handle.receiver.recv() {
                    if matches!(event, OperationEvent::Completed(_)) {
                        break;
                    }
                }
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Operations {
    planning: Option<u64>,
    preview: Option<Preview>,
    active: Option<ActiveOperation>,
    feedback: Option<String>,
}

// Planning and confirmation can share an operation ID. A delayed button
// from one phase must never cancel the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Review {
    Checking(u64),
    Confirm(u64),
}

impl Operations {
    fn review(&self) -> Option<Review> {
        self.planning.map(Review::Checking)
            .or_else(|| self.preview.as_ref().map(|preview| Review::Confirm(preview.id)))
    }

    fn cancel_review(&mut self, expected: Review) -> bool {
        if self.review() != Some(expected) {
            return false;
        }
        match expected {
            Review::Checking(_) => self.planning = None,
            Review::Confirm(_) => self.preview = None,
        }
        true
    }
}

fn report_summary(report: &ExecutionReport) -> String {
    let mut completed = 0;
    let mut failed = 0;
    let mut details = Vec::new();
    for item in &report.items {
        match &item.outcome {
            ItemOutcome::Failed(message) => {
                failed += 1;
                if details.len() < 20 {
                    details.push(format!("{}: failed, {message}", item.relative.display()));
                }
            }
            ItemOutcome::Cancelled => {
                if details.len() < 20 {
                    details.push(format!("{}: cancelled", item.relative.display()));
                }
            }
            outcome => {
                completed += 1;
                if details.len() < 20 {
                    details.push(format!("{}: {outcome:?}", item.relative.display()));
                }
            }
        }
    }
    let mut result = format!(
        "Completed: {completed}, failed: {failed}{}",
        if report.cancelled { ", cancelled" } else { "" }
    );
    for detail in details {
        result.push_str(&format!("\n{detail}"));
    }
    if report.items.len() > 20 {
        result.push_str(&format!("\n{} further outcomes", report.items.len() - 20));
    }
    result
}

impl DiffView {
    pub(super) fn folder_transfer_blocked(&self) -> bool {
        self.folder_operations.planning.is_some() || self.folder_operations.preview.is_some()
            || self.folder_operations.active.is_some()
    }

    pub(super) fn retire_folder_confirmation(&mut self) {
        self.folder_operations.planning = None;
        self.folder_operations.preview = None;
    }

    pub(super) fn folder_review(&self) -> Option<Review> {
        self.folder_operations.review()
    }

    pub(super) fn cancel_folder_review(
        &mut self,
        expected: Review,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.folder_operations.cancel_review(expected) {
            return;
        }
        if let Some(folder) = self.folders.get(&self.current_view_id()) {
            folder.table_focus.focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn operation_host(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<OperationHost> {
        let host = OperationHost {
            mount: self.mount,
            owner: cx.entity_id(),
            window: window.window_handle(),
            native: checked_active_dialog_owner(window).ok().flatten()?,
        };
        self.operation_host_current(&host, window, cx)
            .then_some(host)
    }

    fn operation_host_current(
        &self,
        host: &OperationHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.operation_owner_current(host, cx)
            || window.window_handle().window_id() != host.window.window_id()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !window.is_window_active()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || checked_active_dialog_owner(window).ok().flatten() != Some(host.native)
            || current_foreground_identity() != Some(host.native.identity)
        {
            return false;
        }
        true
    }

    fn operation_owner_current(&self, host: &OperationHost, cx: &Context<Self>) -> bool {
        if self.mount != host.mount
            || cx.entity_id() != host.owner
            || self.picker_pending()
            || self.folder_rules.is_some()
        {
            return false;
        }
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            !root.restart_admission.is_fenced()
                && root
                    .diff_view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == host.owner)
                && self.receipt.is_current() && self.host == host.window.window_id()
                && if self.popout {
                    root.diff_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host && p.native == self.native)
                } else { root.floating_workspace.is_mounted(KEY, host.mount) }
        })
    }

    fn dirty_folder_paths(&self) -> HashSet<PathBuf> {
        let mut dirty = HashSet::new();
        for comparison in self.comparisons.values() {
            let model = &comparison.model;
            if model.left.is_dirty()
                && let Some(path) = &model.left_path
            {
                dirty.insert(path.clone());
            }
            if model.right.is_dirty()
                && let Some(path) = &model.right_path
            {
                dirty.insert(path.clone());
            }
        }
        dirty
    }

    fn preview_folder_operation(
        &mut self,
        id: u64,
        kind: OperationKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running.get()
            || mutation_active()
            || self.folder_transfer_blocked()
            || self.workspace.current_view.id != id
        {
            return;
        }
        let Some(host) = self.operation_host(window, cx) else {
            self.error =
                Some("Activate the Diff window to preview a folder operation.".into());
            cx.notify();
            return;
        };
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else {
            return;
        };
        if organization::blocks_operation(state) {
            self.error = Some("Remove intersecting alignment overrides before copying or deleting these paths.".into());
            cx.notify();
            return;
        }
        let Some(roots) = self.folders.get(&id).and_then(|p| p.roots.clone()) else {
            return;
        };
        let source_left = matches!(kind, OperationKind::CopyRight | OperationKind::DeleteLeft);
        let selected: Vec<_> = state
            .selected_paths
            .iter()
            .filter(|path| {
                state.model.entries.values().any(|entry| {
                    &entry.relative_path == *path
                        && if source_left {
                            entry.left.is_some()
                        } else {
                            entry.right.is_some()
                        }
                })
            })
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        let paths = [state.left_root.clone(), state.right_root.clone()];
        let selection = state.selected_paths.clone();
        let source_selection = selected.clone();
        let generation = self.folders[&id].generation;
        let dirty = self.dirty_folder_paths();
        let operation_id = next_operation_id();
        self.folder_operations.preview = None;
        self.folder_operations.planning = Some(operation_id);
        self.folder_operations.feedback = None;
        // Keep keyboard ownership on the persistent pane while its folder
        // controls are replaced with the operation review.
        self.focus.focus(window, cx);
        let expected_roots = roots.clone();
        let expected_paths = paths.clone();
        let expected_dirty = dirty.clone();
        let task = cx.background_executor().spawn(async move {
            roots.recheck()?;
            let plan = match kind {
                OperationKind::CopyRight => file_ops::plan_copy(
                    &paths[0],
                    &paths[1],
                    CopyDirection::LeftToRight,
                    selected,
                    operation_id,
                )
                .map(Plan::Copy),
                OperationKind::CopyLeft => file_ops::plan_copy(
                    &paths[1],
                    &paths[0],
                    CopyDirection::RightToLeft,
                    selected,
                    operation_id,
                )
                .map(Plan::Copy),
                OperationKind::DeleteLeft => file_ops::plan_delete(
                    &paths[0],
                    "Left",
                    selected,
                    operation_id,
                    DeleteMode::Recycle,
                )
                .map(Plan::Delete),
                OperationKind::DeleteRight => file_ops::plan_delete(
                    &paths[1],
                    "Right",
                    selected,
                    operation_id,
                    DeleteMode::Recycle,
                )
                .map(Plan::Delete),
            }?;
            roots.recheck()?;
            let blocked = plan.blocked(&expected_dirty);
            let blocked_paths: Vec<_> = expected_dirty
                .iter()
                .filter(|path| {
                    let singleton = HashSet::from([(*path).clone()]);
                    plan.targets()
                        .iter()
                        .any(|target| contains_dirty(target, &singleton))
                })
                .cloned()
                .collect();
            Ok::<_, String>((plan, blocked, blocked_paths))
        });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                if view.folder_operations.planning != Some(operation_id) {
                    return;
                }
                view.folder_operations.planning = None;
                match result {
                    Ok((plan, blocked, blocked_paths)) => {
                        let preview = Preview {
                            id: operation_id,
                            host,
                            view_id: id,
                            generation,
                            roots: expected_roots,
                            paths: expected_paths,
                            selection,
                            source_selection,
                            dirty,
                            blocked_paths,
                            blocked,
                            plan,
                        };
                        if view.operation_owner_current(&preview.host, cx)
                            && current_foreground_identity() == Some(preview.host.native.identity)
                            && view.folder_preview_current(&preview)
                            && view.dirty_folder_paths() == preview.dirty
                        {
                            view.folder_operations.preview = Some(preview);
                        } else {
                            view.error = Some("Folder operation changed. Preview it again.".into());
                        }
                    }
                    Err(error) => {
                        view.error = Some(format!("Cannot plan folder operation: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn folder_preview_current(&self, preview: &Preview) -> bool {
        self.workspace.current_view.id == preview.view_id
            && self.folders.get(&preview.view_id).is_some_and(|p| {
                p.generation == preview.generation && p.roots.as_ref() == Some(&preview.roots)
            })
            && matches!(&self.workspace.current_view.view, DomainView::FolderCompare(state)
                if state.left_root == preview.paths[0] && state.right_root == preview.paths[1]
                    && state.selected_paths == preview.selection
                    && !organization::blocks_operation(state))
    }

    fn execute_folder_operation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = take_owned(&mut self.folder_operations.preview, |p| p.id == id) else {
            return;
        };
        let dirty = self.dirty_folder_paths();
        if self.running.get()
            || self.folder_operations.active.is_some()
            || !self.operation_host_current(&preview.host, window, cx)
            || !self.folder_preview_current(&preview)
            || dirty != preview.dirty
            || preview.blocked
            || self.folder_operations.planning.is_some()
        {
            self.error = Some(
                "Folder operation changed or is blocked by unsaved changes. Preview it again."
                    .into(),
            );
            cx.notify();
            return;
        }
        // A delayed cancellation from the initial planning screen must not
        // cancel this second check. The plan keeps its original execution ID.
        let id = next_operation_id();
        let host_window = preview.host.window.clone();
        self.folder_operations.planning = Some(id);
        self.focus.focus(window, cx);
        let roots = preview.roots.clone();
        let task = cx
            .background_executor()
            .spawn(async move { roots.recheck() });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = owner.upgrade() else { return };
            let delivered =
                update_kit_window_content(host_window, &view, cx, |view, window, cx| {
                    if view.folder_operations.planning != Some(id) {
                        return;
                    }
                    view.folder_operations.planning = None;
                    if let Err(error) = result {
                        view.error = Some(error);
                        cx.notify();
                        return;
                    }
                    view.start_verified_folder_operation(preview, window, cx);
                });
            if delivered.is_err() {
                view.update(cx, |view, cx| {
                    if view.folder_operations.planning == Some(id) {
                        view.folder_operations.planning = None;
                        view.error = Some("The Diff window closed.".into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn start_verified_folder_operation(
        &mut self,
        preview: Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.dirty_folder_paths();
        if self.running.get()
            || self.folder_operations.active.is_some()
            || !self.operation_host_current(&preview.host, window, cx)
            || !self.folder_preview_current(&preview)
            || dirty != preview.dirty
            || preview.blocked
        {
            self.error = Some("Folder operation changed. Preview it again.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self
            .root
            .update(cx, |root, _| root.restart_admission.admit())
            .ok()
            .flatten()
        else {
            self.error = Some("Restart is in progress. Folder operation was not started.".into());
            cx.notify();
            return;
        };
        if MUTATION_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            self.error = Some("Another folder operation is still finishing.".into());
            cx.notify();
            return;
        }
        let lease = MutationLease { _permit: permit };
        let Preview {
            id,
            view_id,
            generation,
            roots,
            paths,
            plan,
            ..
        } = preview;
        let handle = match plan {
            Plan::Copy(plan) => Ok(file_ops::spawn_copy(plan, dirty)),
            Plan::Delete(plan) => file_ops::spawn_recycle_delete(
                plan,
                dirty,
                std::sync::Arc::new(file_ops::SystemTrash),
            ),
        };
        match handle {
            Ok(handle) => {
                self.folder_operations.active = Some(ActiveOperation {
                    id,
                    view_id,
                    generation,
                    roots,
                    paths,
                    handle: Some(handle),
                    lease: Some(lease),
                });
                let owner = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                        let active =
                            owner.update(cx, |view, cx| view.poll_folder_operation(id, cx));
                        if !matches!(active, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn poll_folder_operation(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(active) = self
            .folder_operations
            .active
            .as_ref()
            .filter(|active| active.id == id)
        else {
            return false;
        };
        let Some(handle) = active.handle.as_ref() else {
            return false;
        };
        let mut terminal = None;
        loop {
            match handle.receiver.try_recv() {
                Ok(OperationEvent::Completed(report))
                    if owns_terminal(active.id, id, report.generation) =>
                {
                    terminal = Some(Ok(report));
                    break;
                }
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    terminal = Some(Err(
                        "Folder operation worker stopped unexpectedly.".to_owned()
                    ));
                    break;
                }
            }
        }
        let Some(result) = terminal else { return true };
        let mut active = self
            .folder_operations
            .active
            .take()
            .expect("matching operation");
        active.handle.take();
        active.lease.take();
        self.folder_operations.feedback = Some(match result {
            Ok(report) => report_summary(&report),
            Err(error) => error,
        });
        let current = self.workspace.current_view.id == active.view_id
            && self.folders.get(&active.view_id).is_some_and(|p| {
                p.generation == active.generation && p.roots.as_ref() == Some(&active.roots)
            })
            && matches!(&self.workspace.current_view.view, DomainView::FolderCompare(state)
                if state.left_root == active.paths[0] && state.right_root == active.paths[1]);
        if current && !self.running.get() {
            self.rescan_folder(active.view_id, cx);
        }
        cx.notify();
        false
    }
}

pub(super) struct Row {
    path: PathBuf,
    depth: usize,
    branch: bool,
    status: FolderStatus,
    sizes: [Option<u64>; 2],
    modified: [Option<std::time::SystemTime>; 2],
    sides: [bool; 2],
    directory: bool,
}

impl AsRef<std::path::Path> for Row {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}

pub(super) fn project(state: &FolderCompareState) -> Vec<Row> {
    let aligned = (!state.alignment_overrides.is_empty()).then(|| {
        state
            .model
            .with_alignment_overrides(&state.alignment_overrides)
    });
    let model = aligned.as_ref().unwrap_or(&state.model);
    let by_path: HashMap<_, _> = model
        .entries
        .values()
        .map(|entry| (entry.relative_path.as_path(), entry))
        .collect();
    project_folder_rows(
        model,
        state.display_filter.clone(),
        &state.path_filter,
        &state.expanded_nodes,
        state.sort.clone(),
    )
    .into_iter()
    .filter_map(|row| {
        let entry = by_path.get(row.path.as_path())?;
        Some(Row {
            path: row.path,
            depth: row.depth,
            branch: row.has_children,
            status: entry.effective_status,
            sizes: [&entry.left, &entry.right]
                .map(|side| side.as_ref()?.metadata.as_ref().map(|meta| meta.size)),
            modified: [&entry.left, &entry.right]
                .map(|side| side.as_ref()?.metadata.as_ref()?.modified),
            sides: [entry.left.is_some(), entry.right.is_some()],
            directory: entry.left.as_ref().or(entry.right.as_ref())
                .and_then(|side| side.metadata.as_ref())
                .is_some_and(|meta| meta.kind == EntryKind::Directory),
        })
    })
    .collect()
}

/// Counts always describe the complete comparison, even when the table
/// projection is narrowed by a path filter or collapsed directories.
pub(super) struct LoadedFolder {
    rows: Vec<Row>,
    counts: [usize; FOLDER_DISPLAY_FILTERS.len()],
}

impl LoadedFolder {
    pub(super) fn new(state: &FolderCompareState) -> Self {
        let mut counts = [0; FOLDER_DISPLAY_FILTERS.len()];
        let aligned = (!state.alignment_overrides.is_empty())
            .then(|| state.model.with_alignment_overrides(&state.alignment_overrides));
        for entry in aligned.as_ref().unwrap_or(&state.model).entries.values() {
            for (count, (_, filter)) in counts.iter_mut().zip(FOLDER_DISPLAY_FILTERS.iter()) {
                *count += usize::from(filter.matches(entry.effective_status));
            }
        }
        Self { rows: project(state), counts }
    }
}

pub(super) struct FolderPresentation {
    counts: [usize; FOLDER_DISPLAY_FILTERS.len()],
    rows: Vec<Row>,
    scroll: gpui_kit::UniformListScrollHandle,
    table_focus: FocusHandle,
    pub(super) roots: Option<FolderRoots>,
    watch: Option<Box<FolderWatch>>,
    pub(super) watch_error: Option<String>,
    refresh: WatchRefresh,
    next_root_check: std::time::Instant,
    watch_generation: u64,
    pub(super) generation: u64,
    root_check_pending: bool,
    path_filter: Option<FolderPathFilter>,
    alignment_review_open: bool,
    resize: Option<table::Resize>,
}

struct FolderPathFilter {
    input: Entity<InputState>,
    _subscription: Subscription,
    focused: bool,
}

impl DiffView {
    pub(super) fn folder_filters_composing(&self, cx: &App) -> bool {
        self.folders.values().filter_map(|p| p.path_filter.as_ref())
            .any(|filter| filter.input.read(cx).has_active_composition())
    }

    pub(super) fn rebind_folder_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.folders.iter().filter_map(|(&id, p)| p.path_filter.as_ref().map(|_| id)).collect();
        for id in ids {
            let text = self.folders[&id].path_filter.as_ref().unwrap().input.read(cx).value().to_string();
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            let subscription = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
                if !view.receipt.is_current() || !view.folders.get(&id).and_then(|p| p.path_filter.as_ref())
                    .is_some_and(|f| f.input.entity_id() == input.entity_id()) { return; }
                if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    if let Some(filter) = view.folders.get_mut(&id).and_then(|p| p.path_filter.as_mut()) {
                        filter.focused = matches!(event, InputEvent::Focus);
                    }
                } else if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    view.update_folder(id, |state, presentation| {
                        if state.path_filter != text {
                            state.path_filter = text;
                            presentation.rows = project(state);
                            presentation.reveal_anchor(state);
                        }
                    });
                    cx.notify();
                }
            });
            self.folders.get_mut(&id).unwrap().path_filter = Some(FolderPathFilter { input, _subscription: subscription, focused: false });
        }
    }
}

#[derive(Default)]
pub(super) struct WatchRefresh {
    observed: u64,
    attempted: u64,
    changed_at: Option<std::time::Instant>,
}

#[cfg(test)]
mod tests {
    use super::{
        FOLDER_DISPLAY_FILTERS, Plan, WatchRefresh, apply_display_filter, copy_byte_totals,
        owns_terminal, project, take_owned,
    };
    use multi_launcher::diff::{
        file_ops::{self, CopyDirection, DeleteMode, ItemOutcome, OperationEvent, TrashBackend},
        folder_compare::{EntrySide, FolderEntry, FolderStatus, PathKeyPolicy},
        folder_selection::{
            DifferenceNavigation, SelectionGesture, apply_selection, difference_index,
        },
        model::{FolderCompareState, FolderDisplayFilter, PreparedPaths},
        settings::DiffConfigV1,
        worker::CancellationToken,
    };
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    #[cfg(debug_assertions)]
    #[test]
    fn folder_results_fit_multiple_rows_in_default_window() {
        use super::*;

        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        for index in 0..8 {
            let name = format!("file-{index}.txt");
            std::fs::write(left.join(&name), "left").unwrap();
            std::fs::write(right.join(&name), "right").unwrap();
        }
        let token = CancellationToken::default();
        let mut prepared = PreparedPaths::resolve(
            [&left, &right].map(|path| path.to_string_lossy().into_owned()),
            &DiffConfigV1::default(),
            &token,
        ).unwrap();
        prepared.load_folder(&token, |_| {}).unwrap();
        let roots = prepared.folder_roots().unwrap().clone();

        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
        ));
        let owner = MountOwner::default();
        let receipt = owner.attach();
        let mount = MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() };
        let handle = app.open_window(size(px(880.0), px(610.0)), |window, cx| {
            DiffView::new(mount, owner, receipt, WeakEntity::new_invalid(),
                std::rc::Rc::new(std::cell::Cell::new(false)), multi_launcher::activity::ActivityCenter::new(),
                DiffConfigV1::default(), window, cx)
        });
        let widths = handle.update(&mut app, |view, _, cx| {
            let id = view.workspace.adopt_prepared_paths(prepared);
            let DomainView::FolderCompare(state) = &view.workspace.current_view.view else {
                panic!("expected folder comparison");
            };
            view.folders.insert(id, FolderPresentation::new(
                LoadedFolder::new(state), Some(roots), None, cx.focus_handle(),
            ));
            cx.notify();
            state.column_widths.validated().as_array()
        }).unwrap();
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let roots = visual.debug_bounds("diff-folder-roots-viewport").unwrap();
        let header = visual.debug_bounds("diff-folder-header").unwrap();
        let viewport = visual.debug_bounds("diff-folder-table-viewport").unwrap();
        assert!(roots.size.height <= px(30.0));
        assert!(header.top() >= roots.bottom());
        assert!(viewport.size.height >= px(116.0));
        for row in ["diff-folder-row-0", "diff-folder-row-1", "diff-folder-row-2"] {
            let row = visual.debug_bounds(row).unwrap();
            assert!(row.top() >= header.bottom() && row.bottom() <= viewport.bottom());
        }
        // These short root-level names have no indentation or disclosure.
        // Their click targets must cover the path columns, not just the text.
        let row = visual.debug_bounds("diff-folder-row-0").unwrap();
        let left = visual.debug_bounds("diff-folder-left-path-0").unwrap();
        let right = visual.debug_bounds("diff-folder-right-path-0").unwrap();
        assert_eq!(left.left(), row.left());
        assert_eq!(left.size.width, px(widths[0]));
        assert_eq!(right.left(), row.left() + px(widths[..4].iter().sum::<f32>() + 4.0 * 8.0));
        assert_eq!(right.size.width, px(widths[4]));

        // The first click exposes alignment and exclusion actions. The next
        // press at the same screen point must still hit the same path.
        handle.update(&mut app, |view, _, cx| {
            let id = view.current_view_id();
            view.update_folder(id, |state, presentation| {
                let first = &presentation.rows[0].path;
                apply_selection(state, &presentation.rows, Some(first), SelectionGesture::Click);
                assert!(state.selected_paths.contains(first));
            });
            cx.notify();
        }).unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(visual.debug_bounds("diff-folder-table-viewport").unwrap(), viewport);
        assert_eq!(visual.debug_bounds("diff-folder-left-path-0").unwrap(), left);
        assert_eq!(visual.debug_bounds("diff-folder-right-path-0").unwrap(), right);
    }

    #[test]
    fn checked_copy_preview_blocks_dirty_overwrites() {
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        std::fs::write(left.join("file.txt"), "new content").unwrap();
        std::fs::write(right.join("file.txt"), "old").unwrap();
        let plan = file_ops::plan_copy(
            &left,
            &right,
            CopyDirection::LeftToRight,
            [PathBuf::from("file.txt")],
            1,
        )
        .unwrap();
        assert_eq!(plan.totals.overwrites, 1);
        assert_eq!(copy_byte_totals(&plan), (11, 11, 3));
        let plan = Plan::Copy(plan);
        assert!(!plan.blocked(&HashSet::new()));
        assert!(plan.blocked(&HashSet::from([right.join("file.txt")])));
        assert_eq!(
            std::fs::read_to_string(right.join("file.txt")).unwrap(),
            "old"
        );
    }

    #[test]
    fn confirmation_consumes_only_its_own_preview_once() {
        let mut preview = Some(12);
        assert_eq!(take_owned(&mut preview, |id| *id == 11), None);
        assert_eq!(take_owned(&mut preview, |id| *id == 12), Some(12));
        assert_eq!(take_owned(&mut preview, |id| *id == 12), None);
    }

    #[test]
    fn review_cancellation_requires_the_same_phase_and_operation() {
        use super::{Operations, Review};
        let mut operations = Operations { planning: Some(12), ..Default::default() };
        assert!(!operations.cancel_review(Review::Checking(11)));
        assert!(!operations.cancel_review(Review::Confirm(12)));
        assert_eq!(operations.review(), Some(Review::Checking(12)));
        assert!(operations.cancel_review(Review::Checking(12)));
        assert_eq!(operations.review(), None);
        assert!(!operations.cancel_review(Review::Checking(12)));
        let first = super::next_operation_id();
        let recheck = super::next_operation_id();
        operations.planning = Some(recheck);
        assert!(!operations.cancel_review(Review::Checking(first)));
        assert!(!operations.cancel_review(Review::Confirm(first)));
        assert_eq!(operations.review(), Some(Review::Checking(recheck)));
        assert!(operations.cancel_review(Review::Checking(recheck)));
    }

    #[test]
    fn hosted_confirmation_rejects_a_retired_owner_and_cannot_be_replayed() {
        use super::*;
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        std::fs::write(left.join("file"), "new").unwrap();
        std::fs::write(right.join("file"), "old").unwrap();
        let token = CancellationToken::default();
        let mut prepared = PreparedPaths::resolve(
            [&left, &right].map(|p| p.to_string_lossy().into_owned()),
            &DiffConfigV1::default(),
            &token,
        )
        .unwrap();
        prepared.load_folder(&token, |_| {}).unwrap();
        let roots = prepared.folder_roots().unwrap().clone();
        let plan = file_ops::plan_copy(
            &left,
            &right,
            CopyDirection::LeftToRight,
            [PathBuf::from("file")],
            42,
        )
        .unwrap();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let owner = MountOwner::default();
        let receipt = owner.attach();
        let mount = MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() };
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            DiffView::new(
                mount,
                owner,
                receipt,
                WeakEntity::new_invalid(),
                std::rc::Rc::new(std::cell::Cell::new(false)),
                multi_launcher::activity::ActivityCenter::new(),
                DiffConfigV1::default(),
                window,
                cx,
            )
        });
        handle
            .update(&mut app, |view, window, cx| {
                let id = view.workspace.adopt_prepared_paths(prepared);
                let DomainView::FolderCompare(state) = &view.workspace.current_view.view else {
                    panic!("expected folder")
                };
                let paths = [state.left_root.clone(), state.right_root.clone()];
                let selection = state.selected_paths.clone();
                let generation = 1;
                view.folders.insert(
                    id,
                    FolderPresentation::new(
                        super::LoadedFolder::new(state),
                        Some(roots.clone()),
                        None,
                        cx.focus_handle(),
                    ),
                );
                view.folder_operations.preview = Some(Preview {
                    id: 42,
                    host: OperationHost {
                        mount,
                        owner: cx.entity_id(),
                        window: window.window_handle(),
                        native: NativeWindow {
                            identity: ForegroundIdentity {
                                hwnd: 0,
                                process_id: 0,
                                thread_id: 0,
                            },
                        },
                    },
                    view_id: id,
                    generation,
                    roots,
                    paths,
                    selection,
                    source_selection: vec![PathBuf::from("file")],
                    dirty: HashSet::new(),
                    blocked_paths: Vec::new(),
                    blocked: false,
                    plan: Plan::Copy(plan),
                });
                assert!(!view.folder_operations.cancel_review(Review::Checking(42)));
                assert!(!view.folder_operations.cancel_review(Review::Confirm(41)));
                cx.notify();
            })
            .unwrap();
        #[cfg(debug_assertions)]
        {
            // Test the real pane, including the space taken by its surrounding
            // controls. The review must not inherit the main toolbar's height.
            let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
            for (width, height) in [(880., 610.), (440., 350.)] {
                visual.simulate_resize(size(px(width), px(height)));
                visual.update(|window, cx| window.draw(cx).clear(cx));
                let viewport = visual.update(|window, _| window.viewport_size());
                let details = visual.debug_bounds("diff-folder-operation-details").unwrap();
                assert!(details.size.height > px(0.));
                for name in ["diff-folder-execute", "diff-folder-cancel-preview"] {
                    let button = visual.debug_bounds(name).unwrap();
                    assert!(button.size.height > px(0.) && button.size.width > px(0.));
                    assert!(button.origin.y >= details.origin.y + details.size.height);
                    assert!(button.origin.y + button.size.height <= viewport.height);
                    assert!(button.origin.x >= px(0.) && button.origin.x + button.size.width <= viewport.width);
                }
            }
        }
        handle
            .update(&mut app, |view, window, cx| {
                view.execute_folder_operation(41, window, cx);
                assert!(view.folder_operations.preview.is_some());
                view.execute_folder_operation(42, window, cx);
                assert!(view.folder_operations.preview.is_none());
                assert!(view.folder_operations.active.is_none());
                view.execute_folder_operation(42, window, cx);
                assert!(view.folder_operations.active.is_none());
            })
            .unwrap();
        assert_eq!(std::fs::read_to_string(right.join("file")).unwrap(), "old");
    }

    #[test]
    fn captured_folder_roots_reject_replacement() {
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let token = CancellationToken::default();
        let mut prepared = PreparedPaths::resolve(
            [&left, &right].map(|p| p.to_string_lossy().into_owned()),
            &DiffConfigV1::default(),
            &token,
        )
        .unwrap();
        prepared.load_folder(&token, |_| {}).unwrap();
        let roots = prepared.folder_roots().unwrap().clone();
        assert!(roots.recheck().is_ok());
        std::fs::rename(&right, fixture.path().join("previous")).unwrap();
        std::fs::create_dir(&right).unwrap();
        assert!(roots.recheck().is_err());
    }

    struct TestTrash;
    impl TrashBackend for TestTrash {
        fn recycle(&self, path: &Path) -> Result<(), String> {
            if path.file_name().unwrap() == "b" {
                Err("test failure".into())
            } else {
                Ok(())
            }
        }
        fn permanently_delete(&self, _: &Path) -> Result<(), String> {
            panic!("permanent deletion is forbidden")
        }
    }

    #[test]
    fn recycle_reports_partial_failure_without_using_system_trash() {
        let fixture = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            std::fs::write(fixture.path().join(name), name).unwrap();
        }
        let plan = file_ops::plan_delete(
            fixture.path(),
            "Left",
            [PathBuf::from("a"), PathBuf::from("b")],
            7,
            DeleteMode::Recycle,
        )
        .unwrap();
        let handle =
            file_ops::spawn_recycle_delete(plan, HashSet::new(), Arc::new(TestTrash)).unwrap();
        let OperationEvent::Completed(report) = handle.receiver.recv().unwrap() else {
            panic!("expected terminal")
        };
        assert!(
            report
                .items
                .iter()
                .any(|item| matches!(item.outcome, ItemOutcome::Copied))
        );
        assert!(
            report
                .items
                .iter()
                .any(|item| matches!(item.outcome, ItemOutcome::Failed(_)))
        );
        assert!(fixture.path().join("a").exists());
    }

    struct BlockingTrash {
        entered: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
    }
    impl TrashBackend for BlockingTrash {
        fn recycle(&self, _: &Path) -> Result<(), String> {
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Ok(())
        }
        fn permanently_delete(&self, _: &Path) -> Result<(), String> {
            panic!("permanent deletion is forbidden")
        }
    }

    #[test]
    fn cancel_keeps_worker_owned_until_terminal_and_rejects_late_results() {
        let fixture = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            std::fs::write(fixture.path().join(name), name).unwrap();
        }
        let (entered, wait) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let backend = Arc::new(BlockingTrash {
            entered,
            release: Mutex::new(resume),
        });
        let plan = file_ops::plan_delete(
            fixture.path(),
            "Left",
            [PathBuf::from("a"), PathBuf::from("b")],
            8,
            DeleteMode::Recycle,
        )
        .unwrap();
        let handle = file_ops::spawn_recycle_delete(plan, HashSet::new(), backend).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        handle.cancel();
        release.send(()).unwrap();
        let OperationEvent::Completed(report) = handle
            .receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
        else {
            panic!("expected terminal")
        };
        assert!(report.cancelled);
        assert_eq!(report.items.len(), 1);
        assert!(owns_terminal(8, 8, report.generation));
        assert!(!owns_terminal(9, 8, report.generation));
        assert!(!owns_terminal(9, 9, report.generation));
    }

    #[test]
    fn folder_watch_coalesces_and_retries_only_new_revisions() {
        let now = Instant::now();
        let mut state = WatchRefresh::default();
        assert!(!state.ready(now, 1));
        assert!(!state.ready(now + Duration::from_millis(100), 2));
        assert!(state.ready(now + Duration::from_millis(230), 2));
        assert!(state.ready(now + Duration::from_millis(250), 2));
        state.attempted = 2;
        assert!(!state.ready(now + Duration::from_millis(400), 2));
        assert!(!state.ready(now + Duration::from_millis(410), 3));
        assert!(state.ready(now + Duration::from_millis(540), 3));
    }

    #[test]
    fn folder_filtered_projection_drives_selection_and_difference_endpoints() {
        let mut state = FolderCompareState {
            path_filter: "MATCH".into(),
            ..Default::default()
        };
        for path in ["a-match.txt", "b-other.txt", "c-match.txt", "d-match.txt"] {
            state
                .model
                .upsert(
                    Path::new(path),
                    EntrySide {
                        path: path.into(),
                        metadata: None,
                        error: None,
                    },
                    true,
                    PathKeyPolicy::Platform,
                    Duration::from_secs(2),
                )
                .unwrap();
        }
        let rows = project(&state);
        assert_eq!(rows.len(), 3);
        apply_selection(
            &mut state,
            &rows,
            Some(Path::new("a-match.txt")),
            SelectionGesture::Click,
        );
        apply_selection(
            &mut state,
            &rows,
            Some(Path::new("d-match.txt")),
            SelectionGesture::Range,
        );
        assert_eq!(state.selected_paths.len(), 3);
        assert!(!state.selected_paths.contains(Path::new("b-other.txt")));
        apply_selection(
            &mut state,
            &rows,
            Some(Path::new("c-match.txt")),
            SelectionGesture::Toggle,
        );
        assert_eq!(state.selected_paths.len(), 2);
        apply_selection(&mut state, &rows, None, SelectionGesture::MoveUp);
        assert_eq!(
            state.primary_selection.as_deref(),
            Some(Path::new("c-match.txt"))
        );
        apply_selection(&mut state, &rows, None, SelectionGesture::SelectAll);
        assert_eq!(state.selected_paths.len(), 3);
        assert_eq!(
            difference_index(rows.len(), None, DifferenceNavigation::First),
            Some(0)
        );
        assert_eq!(
            difference_index(rows.len(), None, DifferenceNavigation::Last),
            Some(2)
        );
        assert_eq!(
            difference_index(rows.len(), Some(2), DifferenceNavigation::Next),
            Some(0)
        );
    }

    #[::core::prelude::v1::test]
    fn folder_stock_display_filters_preserve_selection_and_model() {
        use FolderDisplayFilter as F;
        use FolderStatus as S;

        let mut state = FolderCompareState::default();
        for (path, status) in [
            ("same", S::Identical),
            ("different", S::Different),
            ("left-only", S::LeftOnly),
            ("right-only", S::RightOnly),
            ("left-newer", S::LeftNewer),
            ("right-newer", S::RightNewer),
            ("pending", S::PendingContentComparison),
            ("unreadable", S::Unreadable),
            ("error", S::Error),
        ] {
            state.model.entries.insert(
                path.into(),
                FolderEntry {
                    relative_path: path.into(),
                    left: None,
                    right: None,
                    metadata_status: status,
                    effective_status: status,
                    content_checked: true,
                },
            );
        }
        state.selected_paths = ["left-only", "right-newer"].map(PathBuf::from).into_iter().collect();
        state.primary_selection = Some("right-newer".into());
        state.scroll_anchor = Some("left-only".into());
        let original = state.clone();
        let all = [
            "same", "different", "left-only", "right-only", "left-newer", "right-newer",
            "pending", "unreadable", "error",
        ];
        let different = &all[1..];
        let expected: [(&str, F, &[&str]); 12] = [
            ("All", F::All, &all),
            ("Differences", F::Differences, different),
            ("Identical", F::Identical, &["same"]),
            ("Left only", F::LeftOnly, &["left-only"]),
            ("Right only", F::RightOnly, &["right-only"]),
            ("Left newer", F::LeftNewer, &["left-newer"]),
            ("Right newer", F::RightNewer, &["right-newer"]),
            ("Errors", F::Errors, &["unreadable", "error"]),
            ("Left changes", F::LeftChanges, &["left-only", "left-newer"]),
            ("Right changes", F::RightChanges, &["right-only", "right-newer"]),
            ("Orphans", F::Orphans, &["left-only", "right-only"]),
            ("All changes", F::Changes, different),
        ];
        let counts = super::LoadedFolder::new(&state).counts;
        for (((label, filter), count), (expected_label, expected_filter, paths)) in
            FOLDER_DISPLAY_FILTERS.into_iter().zip(counts).zip(expected)
        {
            assert_eq!(count, paths.len());
            assert_eq!(label, expected_label);
            assert_eq!(filter, expected_filter);
            let mut rows: Vec<_> = apply_display_filter(&mut state, filter)
                .into_iter()
                .map(|row| row.path)
                .collect();
            rows.sort();
            let mut paths: Vec<_> = paths.iter().map(|path| PathBuf::from(*path)).collect();
            paths.sort();
            assert_eq!(rows, paths, "{label}");
            assert_eq!(state.model, original.model);
            assert_eq!(state.selected_paths, original.selected_paths);
            assert_eq!(state.primary_selection, original.primary_selection);
            assert_eq!(state.scroll_anchor, original.scroll_anchor);
        }
        state.path_filter = "LEFT".into();
        let rows = apply_display_filter(&mut state, F::Changes);
        assert_eq!(
            rows.into_iter().map(|row| row.path).collect::<Vec<_>>(),
            vec![PathBuf::from("left-newer"), PathBuf::from("left-only")]
        );
        assert_eq!(state.selected_paths, original.selected_paths);
        assert_eq!(state.primary_selection, original.primary_selection);
    }
}

impl WatchRefresh {
    pub(super) fn ready(&mut self, now: std::time::Instant, revision: u64) -> bool {
        if revision != self.observed {
            self.observed = revision;
            self.changed_at = Some(now);
        }
        self.observed != self.attempted
            && self
                .changed_at
                .is_some_and(|changed| now.duration_since(changed) >= Duration::from_millis(120))
    }

    pub(super) fn mark_attempted(&mut self, revision: u64) {
        self.attempted = revision;
    }
}

impl FolderPresentation {
    pub(super) fn new(
        loaded: LoadedFolder,
        roots: Option<FolderRoots>,
        watch: Option<Result<Box<FolderWatch>, String>>,
        table_focus: FocusHandle,
    ) -> Self {
        let mut presentation = Self {
            rows: loaded.rows,
            counts: loaded.counts,
            scroll: gpui_kit::UniformListScrollHandle::default(),
            table_focus,
            roots,
            watch: None,
            watch_error: None,
            refresh: WatchRefresh::default(),
            next_root_check: std::time::Instant::now() + Duration::from_secs(2),
            watch_generation: 0,
            generation: next_operation_id(),
            root_check_pending: false,
            path_filter: None,
            alignment_review_open: false,
            resize: None,
        };
        if let Some(watch) = watch {
            presentation.set_watch(watch);
        }
        presentation
    }

    pub(super) fn set_watch(&mut self, watch: Result<Box<FolderWatch>, String>) {
        self.refresh = WatchRefresh::default();
        self.next_root_check = std::time::Instant::now() + Duration::from_secs(2);
        self.watch_generation = self.watch_generation.wrapping_add(1);
        (self.watch, self.watch_error) = match watch {
            Ok(watch) => (Some(watch), None),
            Err(error) => (None, Some(format!("Folder watcher unavailable: {error}"))),
        };
    }

    pub(super) fn needs_watch(&self) -> bool {
        self.watch.is_none()
    }

    pub(super) fn acknowledge_refresh_attempt(&mut self) {
        if let Some(watch) = &self.watch {
            self.refresh.attempted = watch.revision();
        }
    }

    pub(super) fn replace_rows(&mut self, loaded: LoadedFolder, view: &DomainView) {
        self.generation = next_operation_id();
        self.rows = loaded.rows;
        self.counts = loaded.counts;
        if let DomainView::FolderCompare(state) = view {
            self.reveal_anchor(state);
        }
    }

    fn reveal_anchor(&self, state: &FolderCompareState) {
        let position = self
            .rows
            .iter()
            .position(|row| state.scroll_anchor.as_ref() == Some(&row.path));
        if !self.rows.is_empty() {
            self.scroll
                .scroll_to_item(position.unwrap_or(0), ScrollStrategy::Nearest);
        }
    }
}

impl DiffView {
    fn open_folder_path_filter(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.current_view.id != id
            || !matches!(
                self.workspace.current_view.view,
                DomainView::FolderCompare(_)
            )
            || self.folder_rescan_pending()
        {
            return;
        }
        let Some(presentation) = self.folders.get_mut(&id) else {
            return;
        };
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(state.path_filter.clone(), window, cx)
        });
        let subscription = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
            if !view.receipt.is_current() || !view.folders.get(&id).and_then(|p| p.path_filter.as_ref())
                .is_some_and(|f| f.input.entity_id() == input.entity_id()) { return; }
            if matches!(event, InputEvent::Focus | InputEvent::Blur)
                && let Some(filter) = view
                    .folders
                    .get_mut(&id)
                    .and_then(|p| p.path_filter.as_mut())
            {
                filter.focused = matches!(event, InputEvent::Focus);
                return;
            }
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let text = input.read(cx).value().to_string();
            view.update_folder(id, |state, presentation| {
                if state.path_filter != text {
                    state.path_filter = text;
                    presentation.rows = project(state);
                    presentation.reveal_anchor(state);
                }
            });
            cx.notify();
        });
        input.focus_handle(cx).focus(window, cx);
        presentation.path_filter = Some(FolderPathFilter {
            input,
            _subscription: subscription,
            focused: true,
        });
        cx.notify();
    }

    fn folder_rescan_pending(&self) -> bool {
        matches!(
            self.path_request.as_ref().map(|request| &request.target),
            Some(PathTarget::FolderRescan(..))
        )
    }

    pub(super) fn observe_folder_changes(&mut self, cx: &mut Context<Self>) {
        if self.watching_folders {
            return;
        }
        self.watching_folders = true;
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let active = owner.update(cx, |view, cx| {
                    if view.folders.is_empty() {
                        view.watching_folders = false;
                        return false;
                    }
                    view.poll_folder_changes(cx);
                    view.schedule_folder_root_check(cx);
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // Windows can stop delivering root notifications when the watched
    // directory itself is replaced. Recheck only the retained identity off
    // the UI thread, without running an idle tree scan.
    fn schedule_folder_root_check(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.running.get() {
            return;
        }
        let now = std::time::Instant::now();
        let Some((&id, presentation)) = self.folders.iter_mut().find(|(_, presentation)| {
            presentation.watch.is_some()
                && !presentation.root_check_pending
                && now >= presentation.next_root_check
        }) else {
            return;
        };
        let Some(roots) = presentation.roots.clone() else {
            return;
        };
        let generation = presentation.watch_generation;
        presentation.root_check_pending = true;
        presentation.next_root_check = now + Duration::from_secs(2);
        let expected = roots.clone();
        let task = cx
            .background_executor()
            .spawn(async move { roots.recheck() });
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                let Some(presentation) = view.folders.get_mut(&id) else {
                    return;
                };
                if presentation.watch_generation != generation { return; }
                presentation.root_check_pending = false;
                if let Err(error) = result
                    && presentation.roots.as_ref() == Some(&expected)
                    && presentation.watch_generation == generation
                {
                    presentation.watch = None;
                    presentation.watch_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn poll_folder_changes(&mut self, cx: &mut Context<Self>) {
        if !self.open { return; }
        let id = self.workspace.current_view.id;
        let now = std::time::Instant::now();
        let mut refresh = false;
        for (&owner, presentation) in &mut self.folders {
            let Some(watch) = &presentation.watch else {
                continue;
            };
            if watch.failed() {
                presentation.watch = None;
                presentation.watch_error =
                    Some("Folder watcher stopped. Rescan to refresh these results.".into());
                cx.notify();
                continue;
            }
            if presentation.refresh.ready(now, watch.revision())
                && id == owner
                && !presentation
                    .path_filter
                    .as_ref()
                    .is_some_and(|filter| filter.focused)
            {
                refresh = true;
            }
        }
        if refresh && !self.running.get() && !mutation_active() && self.folder_rules.is_none() {
            self.rescan_folder(id, cx);
        }
    }
    fn folder_selection_key(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_rescan_pending()
            || self
                .folders
                .get(&id)
                .and_then(|p| p.path_filter.as_ref())
                .is_some_and(|filter| filter.input.focus_handle(cx).is_focused(window))
        {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let gesture = match event.keystroke.key.as_str() {
            "up" if modifiers == Modifiers::default() => SelectionGesture::MoveUp,
            "down" if modifiers == Modifiers::default() => SelectionGesture::MoveDown,
            "a" if (modifiers.control || modifiers.platform)
                && !modifiers.alt
                && !modifiers.shift =>
            {
                SelectionGesture::SelectAll
            }
            _ => return,
        };
        self.update_folder(id, |state, presentation| {
            apply_selection(state, &presentation.rows, None, gesture);
            presentation.reveal_anchor(state);
        });
        if let Some(presentation) = self.folders.get(&id) {
            presentation.table_focus.focus(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn update_folder(
        &mut self,
        id: u64,
        update: impl FnOnce(&mut FolderCompareState, &mut FolderPresentation),
    ) {
        if self.workspace.current_view.id == id
            && !self.folder_rescan_pending()
            && let DomainView::FolderCompare(state) = &mut self.workspace.current_view.view
            && let Some(presentation) = self.folders.get_mut(&id)
        {
            update(state, presentation);
        }
    }
}

#[derive(Clone)]
struct PathCell {
    mount: MountIdentity,
    id: u64,
    generation: u64,
    index: usize,
    path: PathBuf,
    directory: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathActivation { Toggle, Open }

fn folder_surface_blocked(view: &DiffView, window: &Window) -> bool {
    view.folder_transfer_blocked()
        || view.folder_rules.is_some()
        || view.text_rules.is_some()
        || view.edit_inputs.is_some()
        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
}

impl PathCell {
    fn action(&self) -> PathActivation {
        if self.directory { PathActivation::Toggle } else { PathActivation::Open }
    }

    fn activation(&self, click_count: usize) -> Option<PathActivation> {
        (click_count == 2).then_some(self.action())
    }

    fn matches(&self, id: u64, generation: u64, rows: &[Row]) -> bool {
        self.id == id && self.generation == generation
            && rows.get(self.index).is_some_and(|row| row.path == self.path && row.directory == self.directory)
    }

    fn current(&self, view: &DiffView) -> bool {
        view.mount == self.mount && !view.folder_rescan_pending()
            && view.folders.get(&self.id).is_some_and(|p| {
                self.matches(view.current_view_id(), p.generation, &p.rows)
            })
    }

    fn press(&self, view: &mut DiffView, selection: Option<Modifiers>, activation: Option<PathActivation>,
        window: &mut Window, cx: &mut Context<DiffView>) {
        if folder_surface_blocked(view, window)
            || !self.current(view) || !view.callback_current(self.mount, window, cx) {
            return;
        }
        if let Some(modifiers) = selection {
            let gesture = if modifiers.shift { SelectionGesture::Range }
                else if modifiers.control || modifiers.platform { SelectionGesture::Toggle }
                else { SelectionGesture::Click };
            view.update_folder(self.id, |state, p| {
                apply_selection(state, &p.rows, Some(&self.path), gesture);
                p.table_focus.focus(window, cx);
            });
            cx.notify();
        }
        let Some(activation) = activation else { return };
        if view.action_blocked(cx) { return; }
        if activation == PathActivation::Toggle {
            view.update_folder(self.id, |state, p| {
                if !state.expanded_nodes.remove(&self.path) {
                    state.expanded_nodes.insert(self.path.clone());
                }
                p.rows = project(state);
            });
            cx.notify();
        } else {
            view.open_folder_row(&self.path, cx);
        }
    }

    fn button(&self, owner: WeakEntity<DiffView>, left: bool, label: String, selected: bool) -> AnyElement {
        let index = self.index;
        let (side, id) = if left { ("left", "diff-folder-entry") } else { ("right", "diff-folder-right-entry") };
        let cell = self.clone();
        let menu_cell = self.clone();
        let menu_owner = owner.clone();
        let button = Button::new((id, index)).label(label)
            .w_full().min_w(px(0.0)).small().tab_stop(true).selected(selected)
            .debug_selector(|| format!("diff-folder-{side}-path-{index}"))
            .on_click(move |event, window, app| {
                let _ = owner.update(app, |view, cx| {
                    cell.press(view, Some(event.modifiers()), cell.activation(event.click_count()), window, cx);
                });
            });
        div().id((if left { "diff-left-cell" } else { "diff-right-cell" }, index))
            .min_w(px(0.)).when(left, |cell| cell.flex_1()).when(!left, |cell| cell.w_full())
            .child(button)
            .context_menu(move |menu, _, cx| {
                organization::path_menu(menu, &menu_owner, &menu_cell, left, cx)
            })
            .into_any_element()
    }
}

fn status_label(status: FolderStatus) -> &'static str {
    match status {
        FolderStatus::Identical => "Identical",
        FolderStatus::Different => "Different",
        FolderStatus::LeftOnly => "Left only",
        FolderStatus::RightOnly => "Right only",
        FolderStatus::LeftNewer => "Left newer",
        FolderStatus::RightNewer => "Right newer",
        FolderStatus::PendingContentComparison => "Pending",
        FolderStatus::Unreadable => "Unreadable",
        FolderStatus::Error => "Error",
    }
}

#[inline(never)]
pub(super) fn render(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let owner = cx.weak_entity();
    let mount = view.mount;
    let widths = state.column_widths.validated().as_array();
    let table_width = table::width(widths);
    let header = table::header(view, state, id, presentation.generation, cx);
    let rows = gpui_kit::uniform_list(
        "diff-folder-rows",
        presentation.rows.len(),
        move |range, _, app| {
            let Some(owner) = owner.upgrade() else {
                return Vec::new();
            };
            let view = owner.read(app);
            let (Some(presentation), DomainView::FolderCompare(state)) =
                (view.folders.get(&id), &view.workspace.current_view.view)
            else {
                return Vec::new();
            };
            range
                .filter_map(|index| {
                    let row = presentation.rows.get(index)?;
                    let generation = presentation.generation;
                    let path = row.path.clone();
                    let mapping = state.alignment_overrides.iter()
                        .find(|mapping| mapping.left_relative == path);
                    let label = if row.sides[0] { path.display().to_string() } else { "—".into() };
                    let right_path = if row.sides[1] {
                        mapping.map_or(&path, |m| &m.right_relative).display().to_string()
                    } else { "—".into() };
                    let expanded = state.expanded_nodes.contains(&path);
                    let selected = state.selected_paths.contains(&path);
                    let expand_owner = owner.downgrade();
                    let action_owner = owner.downgrade();
                    let directory = row.directory;
                    let cell = PathCell { mount, id, generation, index, path: path.clone(), directory };
                    let left_select = cell.button(owner.downgrade(), true, label, selected);
                    let right_select = cell.button(owner.downgrade(), false, right_path, selected);
                    let expansion = row.branch.then(|| {
                        Button::new(("diff-folder-expand", index))
                            .label(if expanded { "▾" } else { "▸" })
                            .small()
                            .tab_stop(true)
                            .on_click(move |_, window, app| {
                                let _ = expand_owner.update(app, |view, cx| {
                                    if !view.callback_current(mount, window, cx)
                                        || !view.folders.get(&id).is_some_and(|p| p.generation == generation)
                                    { return; }
                                    view.update_folder(id, |state, presentation| {
                                        if !presentation.rows.iter().any(|row| row.path == path && row.branch) {
                                            return;
                                        }
                                        if !state.expanded_nodes.remove(&path) {
                                            state.expanded_nodes.insert(path.clone());
                                        }
                                        presentation.rows = project(state);
                                    });
                                    cx.notify();
                                });
                            })
                    });
                    let action = Button::new(("diff-folder-row-action", index))
                        .label(if directory { "Toggle" } else { "Open" }).small().tab_stop(true)
                        .on_click(move |_, window, app| {
                            let _ = action_owner.update(app, |view, cx| {
                                cell.press(view, None, Some(cell.action()), window, cx);
                            });
                        });
                    let row_element = div()
                            .id(("diff-folder-row", index))
                            .h(px(28.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(table::cell(widths[0], div()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .pl(px(row.depth.min(40) as f32 * 12.0))
                                    .children(expansion)
                                    .child(left_select)))
                            .child(table::cell(widths[1], Label::new(row.sizes[0].map_or_else(|| "—".into(), table::size))))
                            .child(table::cell(widths[2], Label::new(table::modified(row.modified[0]))))
                            .child(table::cell(widths[3], Label::new(status_label(row.status))))
                            .child(table::cell(widths[4], right_select))
                            .child(table::cell(widths[5], Label::new(row.sizes[1].map_or_else(|| "—".into(), table::size))))
                            .child(table::cell(widths[6], Label::new(table::modified(row.modified[1]))))
                            .child(table::cell(widths[7], action));
                    #[cfg(debug_assertions)]
                    let row_element = match index {
                        0 => row_element.debug_selector(|| "diff-folder-row-0".into()),
                        1 => row_element.debug_selector(|| "diff-folder-row-1".into()),
                        2 => row_element.debug_selector(|| "diff-folder-row-2".into()),
                        _ => row_element,
                    };
                    Some(row_element.into_any_element())
                })
                .collect::<Vec<_>>()
        },
    )
    .track_scroll(&presentation.scroll)
    .flex_1()
    .min_h(px(0.0))
    .w_full();

    let roots = div().h(px(30.0)).flex_shrink_0().child(
        div().id("diff-folder-roots").size_full().min_w(px(0.0)).overflow_x_scrollbar()
            .child(div().flex().gap_2()
                .child(Label::new(format!("Left: {}", state.left_root.display()))
                    .id("diff-folder-left").whitespace_nowrap().flex_shrink_0())
                .child(Label::new(format!("Right: {}", state.right_root.display()))
                    .id("diff-folder-right").whitespace_nowrap().flex_shrink_0())),
    );
    #[cfg(debug_assertions)]
    let roots = roots.debug_selector(|| "diff-folder-roots-viewport".into());
    let table = div().w(px(table_width)).flex_shrink_0().h_full().flex().flex_col()
        .child(header).child(rows);
    let table_viewport = div().id("diff-folder-table-horizontal").flex_1().h_full()
        .min_w(px(0.0)).min_h(px(0.0));
    #[cfg(debug_assertions)]
    let table_viewport = table_viewport.debug_selector(|| "diff-folder-table-viewport".into());
    let table_viewport = table_viewport.overflow_x_scrollbar().child(table);
    let (organization, review) = organization::render(view, presentation, state, id, cx);
    let path_filter = render_path_filter(view, presentation, state, id, cx);
    // Keep the same viewport throughout a double-click, including the last
    // visible row. Selection changes only the contents of this fixed strip.
    let footer = div().flex().items_center().gap_1().h(px(32.)).flex_shrink_0()
        .child(div().flex_shrink_0()
            .when(presentation.path_filter.is_some(), |filter| filter.w(px(240.)))
            .child(path_filter))
        .child(div().id("diff-folder-organization").flex_1().min_w(px(0.)).h_full()
            .overflow_x_scrollbar()
            .child(div().flex().h_full().items_center().child(organization)));

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .gap_1()
        .children(
            presentation
                .watch_error
                .as_ref()
                .filter(|error| Some(*error) != view.error.as_ref())
                .cloned()
                .map(|error| Label::new(error).id("diff-folder-watch-error")),
        )
        .child(roots)
        .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if view.callback_current(mount, window, cx) { view.folder_selection_key(id, event, window, cx); }
        }))
        .child(render_filters(state, presentation, id, view.mount, cx))
        .child(render_actions(view, presentation, state, id, cx))
        .children(view.folder_operations.feedback.as_ref().map(|feedback| {
            Label::new(feedback.clone()).id("diff-folder-operation-feedback")
        }))
        .when(presentation.rows.is_empty(), |panel| {
            panel.child(Label::new("No matching entries."))
        })
        .child(
            div()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .track_focus(&presentation.table_focus)
                .child(table_viewport),
        )
        .child(footer)
        .children(review)
        .into_any_element()
}

#[inline(never)]
fn render_path_filter(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let view_mount = view.mount;
    if let Some(filter) = &presentation.path_filter {
        if view.folder_rescan_pending() {
            return Label::new(format!("Filter paths: {}", state.path_filter))
                .id("diff-folder-current-path-filter")
                .into_any_element();
        }
        return div()
            .flex()
            .gap_2()
            .items_center()
            .child(Label::new("Filter paths").id("diff-folder-path-filter-label"))
            .child(
                div().flex_1().child(
                    Input::new(&filter.input)
                        .aria_label("Filter paths")
                        .tab_index(0),
                ),
            )
            .into_any_element();
    }
    Button::new("diff-folder-open-path-filter")
        .label("Filter paths")
        .small()
        .tab_stop(true)
        .disabled(view.folder_rescan_pending())
        .on_click(
            cx.listener(move |state, _, window, cx| {
                if state.callback_current(view_mount, window, cx) { state.open_folder_path_filter(id, window, cx); }
            }),
        )
        .into_any_element()
}

// Keep the labels and order aligned with the stock View menu.
const FOLDER_DISPLAY_FILTERS: [(&str, FolderDisplayFilter); 12] = [
    ("All", FolderDisplayFilter::All),
    ("Differences", FolderDisplayFilter::Differences),
    ("Identical", FolderDisplayFilter::Identical),
    ("Left only", FolderDisplayFilter::LeftOnly),
    ("Right only", FolderDisplayFilter::RightOnly),
    ("Left newer", FolderDisplayFilter::LeftNewer),
    ("Right newer", FolderDisplayFilter::RightNewer),
    ("Errors", FolderDisplayFilter::Errors),
    ("Left changes", FolderDisplayFilter::LeftChanges),
    ("Right changes", FolderDisplayFilter::RightChanges),
    ("Orphans", FolderDisplayFilter::Orphans),
    ("All changes", FolderDisplayFilter::Changes),
];

fn apply_display_filter(state: &mut FolderCompareState, filter: FolderDisplayFilter) -> Vec<Row> {
    state.display_filter = filter;
    project(state)
}

#[inline(never)]
fn render_filters(state: &FolderCompareState, presentation: &FolderPresentation, id: u64, mount: MountIdentity, cx: &Context<DiffView>) -> AnyElement {
    let filters = FOLDER_DISPLAY_FILTERS
        .into_iter()
        .enumerate()
        .map(|(index, (label, filter))| {
            Button::new(("diff-folder-filter", index))
                .label(format!("{label}: {}", presentation.counts[index]))
                .small()
                .tab_stop(true)
                .disabled(state.display_filter == filter)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx) { return; }
                    view.update_folder(id, |state, presentation| {
                        presentation.rows = apply_display_filter(state, filter.clone());
                        if !presentation.rows.is_empty() {
                            presentation.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                    });
                    cx.notify();
                }))
        });
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(filters)
        .into_any_element()
}

#[inline(never)]
fn render_actions(
    view: &DiffView,
    presentation: &FolderPresentation,
    state: &FolderCompareState,
    id: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let mount = view.mount;
    let generation = presentation.generation;
    let open_path = state.primary_selection.clone();
    let can_open = open_path.as_ref().is_some_and(|path| {
        presentation.rows.iter().any(|row| &row.path == path)
            && view.workspace.folder_child_source(path).is_some()
    });
    let open_file = Button::new("diff-folder-open-file")
        .label("Compare selected file")
        .small()
        .tab_stop(true)
        .disabled(!can_open || view.running.get())
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.callback_current(mount, window, cx) { return; }
            if let Some(path) = &open_path
                && view.workspace.current_view.id == id
                && let DomainView::FolderCompare(state) = &view.workspace.current_view.view
                && state.primary_selection.as_ref() == Some(path)
                && view.folders.get(&id).is_some_and(|presentation| {
                    presentation.generation == generation
                        && presentation.rows.iter().any(|row| &row.path == path)
                })
            {
                view.open_folder_row(path, cx);
            }
        }));
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .child(render_difference_navigation(id, mount, cx))
        .child(render_operation_actions(view, state, id, generation, cx))
        .child(open_file)
        .child(
            Button::new("diff-folder-rules")
                .label("Folder Rules")
                .small()
                .tab_stop(true)
                .disabled(view.running.get())
                .on_click(
                    cx.listener(move |view, _, window, cx| {
                        if view.callback_current(mount, window, cx) { view.edit_folder_rules(id, window, cx); }
                    }),
                ),
        )
        .child(
            Button::new("diff-folder-swap-sides")
                .label("Swap Sides")
                .small()
                .tab_stop(true)
                .disabled(view.action_blocked(cx) || view.folder_rescan_pending())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.callback_current(mount, window, cx)
                        && !view.action_blocked(cx)
                        && view.workspace.current_view.id == id
                        && view.folders.get(&id).is_some_and(|p| p.generation == generation)
                    {
                        view.swap_folder(id, cx);
                    }
                })),
        )
        .child(
            Button::new("diff-folder-rescan")
                .label("Rescan")
                .small()
                .tab_stop(true)
                .disabled(view.running.get())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.callback_current(mount, window, cx) { view.rescan_folder(id, cx); }
                })),
        )
        .into_any_element()
}

const FOLDER_ACTIONS: [(&str, OperationKind, bool); 4] = [
    ("Copy to left", OperationKind::CopyLeft, false),
    ("Copy to right", OperationKind::CopyRight, true),
    ("Delete left", OperationKind::DeleteLeft, true),
    ("Delete right", OperationKind::DeleteRight, false),
];

fn operation_available(state: &FolderCompareState, left: bool) -> bool {
    state.model.entries.values().any(|entry| {
        state.selected_paths.contains(&entry.relative_path)
            && if left { entry.left.is_some() } else { entry.right.is_some() }
    })
}

fn render_operation_actions(
    view: &DiffView,
    state: &FolderCompareState,
    id: u64,
    generation: u64,
    cx: &Context<DiffView>,
) -> AnyElement {
    let mount = view.mount;
    let target = std::rc::Rc::new(organization::Target::capture(id, state, generation));
    let busy = view.running.get()
        || MUTATION_ACTIVE.load(Ordering::Acquire)
        || view.folder_rescan_pending()
        || view.folder_operations.planning.is_some();
    let aligned = organization::blocks_operation(state);
    let buttons = FOLDER_ACTIONS
        .into_iter()
        .enumerate()
        .map(|(index, (label, kind, left))| {
            let available = operation_available(state, left);
            let target = target.clone();
            Button::new(("diff-folder-operation", index))
                .label(label)
                .small()
                .tab_stop(true)
                .disabled(busy || aligned || !available)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.preview_toolbar_selection(mount, target.clone(), kind, window, cx);
                }))
        });
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(buttons)
        .into_any_element()
}

/// The review owns the available pane height. Only its details scroll, so
/// neither the normal comparison toolbar nor a long plan can hide the footer.
#[inline(never)]
pub(super) fn render_operation_review(view: &DiffView, cx: &Context<DiffView>) -> AnyElement {
    let mount = view.mount;
    let panel = div()
        .id("diff-folder-review")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .gap_2();
    if let Some(planning) = view.folder_operations.planning {
        return panel.child(Label::new("Checking folder operation…")).child(
            Button::new("diff-folder-cancel-planning")
                .label("Cancel")
                .small()
                .tab_stop(true)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx) { return; }
                    view.cancel_folder_review(Review::Checking(planning), window, cx);
                })),
        ).into_any_element();
    }
    if let Some(active) = &view.folder_operations.active {
        let operation_id = active.id;
        return panel
            .child(Label::new("Folder operation in progress"))
            .child(
                Button::new("diff-folder-cancel-operation")
                    .label("Cancel operation")
                    .small()
                    .tab_stop(true)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.callback_current(mount, window, cx) { return; }
                        if let Some(active) = view
                            .folder_operations
                            .active
                            .as_ref()
                            .filter(|active| active.id == operation_id)
                            && let Some(handle) = &active.handle
                        {
                            handle.cancel();
                        }
                    })),
            ).into_any_element();
    }
    let Some(preview) = view
        .folder_operations
        .preview
        .as_ref()
    else {
        return panel.into_any_element();
    };
    let mut details = Vec::new();
    let heading = match &preview.plan {
        Plan::Copy(plan) => {
            let (copy_bytes, overwrite_bytes, replaced_bytes) = copy_byte_totals(plan);
            details.push(format!(
                "Copy bytes: {copy_bytes} · Overwrite source bytes: {overwrite_bytes} · Replaced bytes: {replaced_bytes}"
            ));
            for item in &plan.copies {
                details.push(format!(
                    "{}: {}",
                    item.relative.display(),
                    if item.overwrite { "overwrite" } else { "copy" }
                ));
            }
            for item in &plan.directories {
                details.push(format!("{}: create directory", item.relative.display()));
            }
            for item in &plan.conflicts {
                details.push(format!(
                    "{}: conflict, {}",
                    item.relative.display(),
                    item.message
                ));
            }
            for item in &plan.skipped {
                details.push(format!(
                    "{}: skipped, {}",
                    item.relative.display(),
                    item.reason
                ));
            }
            for error in &plan.errors {
                details.push(format!(
                    "{}: {}",
                    error
                        .relative
                        .as_deref()
                        .map_or_else(|| "root".into(), |p| p.display().to_string()),
                    error.message
                ));
            }
            let direction = match plan.direction {
                CopyDirection::LeftToRight => "left to right",
                CopyDirection::RightToLeft => "right to left",
            };
            details.insert(0, format!(
                "Files {} · Overwrites {} · Directories {} · Conflicts {} · Skipped {} · Errors {}",
                plan.totals.files_copied,
                plan.totals.overwrites,
                plan.totals.directories_created,
                plan.totals.conflicts,
                plan.totals.skips,
                plan.totals.errors
            ));
            format!("Confirm copy {direction}")
        }
        Plan::Delete(plan) => {
            for item in &plan.items {
                details.push(format!("{}: recycle", item.relative.display()));
            }
            for error in &plan.errors {
                details.push(format!(
                    "{}: {}",
                    error
                        .relative
                        .as_deref()
                        .map_or_else(|| "root".into(), |p| p.display().to_string()),
                    error.message
                ));
            }
            details.insert(0, format!(
                "Paths {} · Errors {}",
                plan.items.len(),
                plan.errors.len()
            ));
            format!("Confirm delete {}", plan.side)
        }
    };
    let blocked = preview.blocked;
    if blocked {
        details.push("Blocked by validation errors or unsaved Diff changes.".into());
    }
    details.push(format!(
        "Left: {} · Right: {}",
        preview.paths[0].display(),
        preview.paths[1].display()
    ));
    details.push(format!(
        "Selected source paths: {}",
        preview.source_selection.len()
    ));
    for path in &preview.blocked_paths {
        details.push(format!("Unsaved: {}", path.display()));
    }
    let operation_id = preview.id;
    panel
        .child(div().flex_shrink_0().child(Label::new(heading)))
        .child(
            div()
                .id("diff-folder-operation-details")
                .debug_selector(|| "diff-folder-operation-details".into())
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .children(details.into_iter().enumerate().map(|(index, detail)| {
                    Label::new(detail).id(("diff-folder-operation-detail", index))
                })),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .gap_1()
                .child(
                    Button::new("diff-folder-execute")
                        .debug_selector(|| "diff-folder-execute".into())
                        .label("Execute")
                        .small()
                        .tab_stop(true)
                        .disabled(
                            blocked
                                || !view.folder_preview_current(preview)
                                || view.running.get()
                                || MUTATION_ACTIVE.load(Ordering::Acquire),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.callback_current(mount, window, cx) { view.execute_folder_operation(operation_id, window, cx); }
                        })),
                )
                .child(
                    Button::new("diff-folder-cancel-preview")
                        .debug_selector(|| "diff-folder-cancel-preview".into())
                        .label("Cancel")
                        .small()
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.callback_current(mount, window, cx) { return; }
                            view.cancel_folder_review(Review::Confirm(operation_id), window, cx);
                        })),
                ),
        )
        .into_any_element()
}

#[inline(never)]
fn render_difference_navigation(id: u64, mount: MountIdentity, cx: &Context<DiffView>) -> AnyElement {
    let directions = [
        ("First difference", DifferenceNavigation::First),
        ("Previous difference", DifferenceNavigation::Previous),
        ("Next difference", DifferenceNavigation::Next),
        ("Last difference", DifferenceNavigation::Last),
    ];
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(
            directions
                .into_iter()
                .enumerate()
                .map(|(index, (label, direction))| {
                    Button::new(("diff-folder-nav", index))
                        .label(label)
                        .small()
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.callback_current(mount, window, cx) { return; }
                            view.update_folder(id, |state, presentation| {
                                let rows = &presentation.rows;
                                let differences: Vec<_> = rows
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, row)| row.status.is_different())
                                    .collect();
                                let at = differences.iter().position(|(_, row)| {
                                    state.primary_selection.as_ref() == Some(&row.path)
                                });
                                if let Some(target) =
                                    difference_index(differences.len(), at, direction)
                                {
                                    let (index, row) = differences[target];
                                    apply_selection(
                                        state,
                                        rows,
                                        Some(&row.path),
                                        SelectionGesture::Click,
                                    );
                                    presentation
                                        .scroll
                                        .scroll_to_item(index, ScrollStrategy::Nearest);
                                    presentation.table_focus.focus(window, cx);
                                }
                            });
                            cx.notify();
                        }))
                }),
        )
        .into_any_element()
}
