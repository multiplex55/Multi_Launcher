//! Ephemeral resources used while a retained folder comparison is alive.
//!
//! This type deliberately lives outside `FolderCompareState`: retained views
//! may be cloned or persisted, while receivers and operation handles may not.

use crate::activity::{
    ActivityCenter, ActivityDiagnostic, ActivityIncarnation, ActivityOperation, ActivityOutcome,
    ActivityOwner, ActivityRetirement, ActivitySlot, ActivityTask,
};
use crate::diff::file_ops::{ExecutionReport, ItemOutcome, OperationEvent, OperationHandle};
use crate::diff::folder_compare::{EntryMetadata, FolderEntry, FolderModel, FolderStatus};
use crate::diff::folder_scan::{RootIdentity, ScanEvent, ScanHandle};
use crate::diff::model::FolderCompareState;
use crate::diff::text_compare::{CompiledRules, TextComparisonRules, project};
use crate::diff::text_file::{LoadedContent, read_checked_text};
use crate::diff::worker::CancellationToken;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Seek};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Ordered identities retained without holding the directories open for the
/// lifetime of a Folder view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRoots {
    pub(crate) paths: [PathBuf; 2],
    identities: [super::source::DirectoryIdentity; 2],
}

impl FolderRoots {
    /// Keep each checked identity paired with its path when changing direction.
    pub fn swap_sides(&mut self) {
        self.paths.swap(0, 1);
        self.identities.swap(0, 1);
    }

    pub(crate) fn capture(paths: [PathBuf; 2]) -> Result<Self, String> {
        let handles = Self::open(&paths)?;
        let identities = handles
            .each_ref()
            .map(super::source::CheckedDirectory::identity);
        Ok(Self { paths, identities })
    }

    fn open(paths: &[PathBuf; 2]) -> Result<[super::source::CheckedDirectory; 2], String> {
        let open = |path: &PathBuf| {
            super::source::CheckedDirectory::open(path)
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        Ok([open(&paths[0])?, open(&paths[1])?])
    }

    pub fn recheck(&self) -> Result<(), String> {
        if Self::capture(self.paths.clone())? != *self {
            return Err("A comparison directory changed. Compare both folders again.".into());
        }
        Ok(())
    }
}

/// Latest work observed by the shared scan and content workers. A scan
/// does not know the total number of entries before traversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderScanProgress {
    Scanning {
        visited: [u64; 2],
        complete: [bool; 2],
    },
    ComparingContents {
        checked: u64,
        remaining: usize,
    },
}

pub(super) fn scan_prepared(
    state: &mut FolderCompareState,
    token: &CancellationToken,
    mut report: impl FnMut(FolderScanProgress),
    expected: Option<&FolderRoots>,
    activity_center: Option<&ActivityCenter>,
) -> Result<FolderRoots, String> {
    let checkpoint = || {
        token
            .checkpoint()
            .map_err(|_| "Comparison canceled.".to_owned())
    };
    checkpoint()?;
    let starting = FolderScanProgress::Scanning {
        visited: [0; 2],
        complete: [false; 2],
    };
    report(starting);
    let mut candidate = FolderCompareState {
        model: FolderModel::default(),
        ..state.clone()
    };
    let paths = [candidate.left_root.clone(), candidate.right_root.clone()];
    let [left, right] = FolderRoots::open(&paths)?;
    let roots = FolderRoots {
        paths,
        identities: [left.identity(), right.identity()],
    };
    if expected.is_some_and(|expected| *expected != roots) {
        return Err("A comparison directory changed. Compare both folders again.".into());
    }
    let mut runtime = FolderRuntime::default();
    runtime.checked_sources = true;
    if let Some(center) = activity_center {
        runtime.attach_activity_center(center.clone());
    }
    let left_root = RootIdentity::new(candidate.left_root.clone());
    let right_root = RootIdentity::new(candidate.right_root.clone());
    runtime.ensure_scans(&mut candidate, left_root, right_root);
    let wait = || std::thread::sleep(std::time::Duration::from_millis(5));
    let mut last = starting;
    let mut publish = |progress| {
        if last != progress {
            last = progress;
            report(progress);
        }
    };
    loop {
        if let Err(error) = checkpoint() {
            runtime.stop_prepared();
            return Err(error);
        }
        runtime.drain_scans(&mut candidate);
        if let Some(error) = runtime
            .left_error
            .as_ref()
            .map(|error| format!("Left folder: {error}"))
            .or_else(|| {
                runtime
                    .right_error
                    .as_ref()
                    .map(|error| format!("Right folder: {error}"))
            })
        {
            runtime.stop_prepared();
            return Err(error);
        }
        publish(FolderScanProgress::Scanning {
            visited: [runtime.left_visited, runtime.right_visited],
            complete: [candidate.left_scan_complete, candidate.right_scan_complete],
        });
        if candidate.left_scan_complete && candidate.right_scan_complete {
            break;
        }
        wait();
    }
    checkpoint()?;
    runtime.pump_comparison(&mut candidate, &[]);
    while runtime.is_active() {
        publish(FolderScanProgress::ComparingContents {
            checked: runtime.completed_comparisons,
            remaining: runtime.comparison_queue.len() + runtime.in_flight.len(),
        });
        if let Err(error) = checkpoint() {
            runtime.stop_prepared();
            return Err(error);
        }
        wait();
        runtime.pump(&mut candidate.model, &candidate.text_rules);
    }
    if runtime.completed_comparisons > 0 {
        publish(FolderScanProgress::ComparingContents {
            checked: runtime.completed_comparisons,
            remaining: 0,
        });
    }
    left.recheck()
        .and_then(|_| right.recheck())
        .map_err(|error| error.to_string())?;
    checkpoint()?;
    *state = candidate;
    Ok(roots)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderComparisonIdentity {
    pub view_id: u64,
    pub left_root: RootIdentity,
    pub right_root: RootIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderOperationContext {
    pub comparison: FolderComparisonIdentity,
    pub generation: u64,
}

struct ActiveFolderOperation {
    context: FolderOperationContext,
    handle: OperationHandle,
}

pub(crate) const MAX_OPERATION_FAILURE_DETAILS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderOperationFailure {
    pub relative: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderOperationFeedback {
    pub completed: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub failures: Vec<FolderOperationFailure>,
    pub omitted_failures: usize,
}

impl FolderOperationFeedback {
    fn from_report(report: &ExecutionReport) -> Self {
        let mut feedback = Self {
            completed: 0,
            failed: 0,
            cancelled: report.cancelled,
            failures: Vec::new(),
            omitted_failures: 0,
        };
        for item in &report.items {
            match &item.outcome {
                ItemOutcome::Copied | ItemOutcome::Overwritten | ItemOutcome::CreatedDirectory => {
                    feedback.completed += 1;
                }
                ItemOutcome::Failed(message) => {
                    feedback.failed += 1;
                    if feedback.failures.len() < MAX_OPERATION_FAILURE_DETAILS {
                        feedback.failures.push(FolderOperationFailure {
                            relative: item.relative.clone(),
                            message: message.clone(),
                        });
                    } else {
                        feedback.omitted_failures += 1;
                    }
                }
                ItemOutcome::Cancelled => feedback.cancelled = true,
            }
        }
        feedback
    }
}

pub struct FolderRuntime {
    checked_sources: bool,
    checked_refinements: HashMap<PathBuf, std::thread::JoinHandle<()>>,
    use_text_rules: bool,
    pub left_scan: Option<ScanHandle>,
    pub right_scan: Option<ScanHandle>,
    pub generation: u64,
    pub left_root: Option<RootIdentity>,
    pub right_root: Option<RootIdentity>,
    pub left_visited: u64,
    pub right_visited: u64,
    pub comparison_queue: VecDeque<PathBuf>,
    queued: HashSet<PathBuf>,
    in_flight: HashSet<PathBuf>,
    refinement_cancel: CancellationToken,
    result_tx: Sender<RefinementResult>,
    result_rx: Receiver<RefinementResult>,
    pub completed_comparisons: u64,
    active_operation: Option<ActiveFolderOperation>,
    // Scan identities are cleared on rescan; this identity owns retained feedback.
    comparison: Option<FolderComparisonIdentity>,
    pub(crate) operation_feedback: Option<FolderOperationFeedback>,
    activity_center: Option<ActivityCenter>,
    refinement_slots: HashMap<PathBuf, (u64, ActivitySlot)>,
    pub left_error: Option<String>,
    pub right_error: Option<String>,
    pub restart_prepared: bool,
    // Filesystem watchers belong here when live refresh is implemented.
}

const MAX_IN_FLIGHT: usize = 2;
const MAX_CONTENT_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct RefinementJob {
    pub left_root: RootIdentity,
    pub right_root: RootIdentity,
    pub relative_path: PathBuf,
    pub left_path: PathBuf,
    pub right_path: PathBuf,
    pub left_identity: EntryMetadata,
    pub right_identity: EntryMetadata,
    pub generation: u64,
    pub rules: TextComparisonRules,
    pub rules_revision: u64,
}

#[derive(Debug)]
struct RefinementResult {
    job: RefinementJob,
    status: FolderStatus,
}

impl Default for FolderRuntime {
    fn default() -> Self {
        let (result_tx, result_rx) = mpsc::channel();
        Self {
            checked_sources: false,
            checked_refinements: HashMap::new(),
            use_text_rules: true,
            left_scan: None,
            right_scan: None,
            generation: 0,
            left_root: None,
            right_root: None,
            left_visited: 0,
            right_visited: 0,
            comparison_queue: VecDeque::new(),
            queued: HashSet::new(),
            in_flight: HashSet::new(),
            refinement_cancel: CancellationToken::default(),
            result_tx,
            result_rx,
            completed_comparisons: 0,
            active_operation: None,
            comparison: None,
            operation_feedback: None,
            activity_center: None,
            refinement_slots: HashMap::new(),
            left_error: None,
            right_error: None,
            restart_prepared: false,
        }
    }
}

impl FolderRuntime {
    fn stop_prepared(&mut self) {
        self.cancel();
        for scan in [self.left_scan.take(), self.right_scan.take()]
            .into_iter()
            .flatten()
        {
            scan.cancel_and_wait();
        }
        for (_, worker) in self.checked_refinements.drain() {
            let _ = worker.join();
        }
    }
    pub fn attach_activity_center(&mut self, center: ActivityCenter) {
        self.activity_center = Some(center);
    }

    pub fn spawn_scan(
        &self,
        root: PathBuf,
        generation: u64,
        rules: crate::diff::folder_scan::ScanRules,
        slot: ActivitySlot,
    ) -> ScanHandle {
        let fs: Arc<dyn crate::diff::folder_scan::FileSystem> = if self.checked_sources {
            Arc::new(crate::diff::folder_scan::CheckedFileSystem)
        } else {
            Arc::new(crate::diff::folder_scan::RealFileSystem)
        };
        if let Some(activity_center) = self.activity_center.as_ref() {
            crate::diff::folder_scan::spawn_scan_with_activity(
                fs,
                root,
                generation,
                rules,
                128,
                activity_center.clone(),
                slot,
            )
        } else {
            crate::diff::folder_scan::spawn_scan_with(fs, root, generation, rules, 128)
        }
    }

    /// Starts a generation once for these ordered scan identities.
    pub fn ensure_scans(
        &mut self,
        state: &mut FolderCompareState,
        left: RootIdentity,
        right: RootIdentity,
    ) {
        if self.left_root.as_ref() == Some(&left) && self.right_root.as_ref() == Some(&right) {
            return;
        }
        if !self.restart_prepared {
            self.prepare_rescan();
        }
        self.restart_prepared = false;
        self.use_text_rules = state.use_text_compare_rules;
        self.left_root = Some(left);
        self.right_root = Some(right);
        state.left_scan_complete = false;
        state.right_scan_complete = false;
        self.left_scan = Some(self.spawn_scan(
            state.left_root.clone(),
            self.generation,
            state.applied_scan_rules.clone(),
            ActivitySlot::Primary,
        ));
        self.right_scan = Some(self.spawn_scan(
            state.right_root.clone(),
            self.generation,
            state.applied_scan_rules.clone(),
            ActivitySlot::Secondary,
        ));
    }

    pub fn drain_scans(&mut self, state: &mut FolderCompareState) {
        use mpsc::TryRecvError;
        for left in [true, false] {
            let (handle, expected) = if left {
                (&self.left_scan, &self.left_root)
            } else {
                (&self.right_scan, &self.right_root)
            };
            let (Some(handle), Some(expected)) = (handle, expected.clone()) else {
                continue;
            };
            let mut events = Vec::new();
            let mut disconnected = false;
            for _ in 0..64 {
                match handle.receiver.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            process_scan_events(state, self, left, &expected, events);
            let active = if left {
                self.left_scan.is_some()
            } else {
                self.right_scan.is_some()
            };
            if disconnected && active {
                self.end_scan(
                    state,
                    left,
                    "Folder scan stopped without a completion result.".into(),
                );
            }
        }
    }

    fn end_scan(&mut self, state: &mut FolderCompareState, left: bool, error: String) {
        if left {
            self.left_error = Some(error);
            self.left_scan = None;
            state.left_scan_complete = false;
        } else {
            self.right_error = Some(error);
            self.right_scan = None;
            state.right_scan_complete = false;
        }
        self.refinement_cancel.cancel();
        self.comparison_queue.clear();
        self.queued.clear();
    }

    pub fn pump_comparison(&mut self, state: &mut FolderCompareState, visible: &[PathBuf]) {
        if state.left_scan_complete && state.right_scan_complete {
            let surviving: HashSet<_> = state
                .model
                .entries
                .values()
                .map(|entry| &entry.relative_path)
                .collect();
            state.selected_paths.retain(|path| surviving.contains(path));
            if state
                .primary_selection
                .as_ref()
                .is_some_and(|path| !surviving.contains(path))
            {
                state.primary_selection = state.selected_paths.iter().next().cloned();
            }
            if state
                .scroll_anchor
                .as_ref()
                .is_some_and(|path| !surviving.contains(path))
            {
                state.scroll_anchor = state.primary_selection.clone();
            }
        }
        if !self.refinement_cancel.is_cancelled() {
            self.prioritize(state.primary_selection.as_ref(), visible, &state.model);
        }
        self.pump(&mut state.model, &state.text_rules);
    }

    pub fn next_generation() -> u64 {
        Self::next_generation_after(0)
    }

    fn next_generation_after(current: u64) -> u64 {
        let mut observed = NEXT_GENERATION.load(Ordering::Relaxed);
        loop {
            let next = observed
                .max(current)
                .checked_add(1)
                .expect("folder scan generation exhausted");
            match NEXT_GENERATION.compare_exchange_weak(
                observed,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(actual) => observed = actual,
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.left_scan.is_some()
            || self.right_scan.is_some()
            || !self.comparison_queue.is_empty()
            || !self.in_flight.is_empty()
            || self.mutation_active()
    }

    /// Mutation plans live in dialog state; dispatch ownership and delivered
    /// feedback remain with the retained comparison's ephemeral runtime.
    pub fn mutation_active(&self) -> bool {
        self.active_operation.is_some()
    }

    pub(crate) fn belongs_to(&self, comparison: &FolderComparisonIdentity) -> bool {
        self.comparison
            .as_ref()
            .is_none_or(|current| current == comparison)
    }

    pub(crate) fn reconcile_comparison(&mut self, comparison: FolderComparisonIdentity) {
        if !self.belongs_to(&comparison) {
            self.prepare_rescan();
            self.active_operation = None;
            self.operation_feedback = None;
        }
        self.comparison = Some(comparison);
    }

    pub(crate) fn start_operation(
        &mut self,
        context: FolderOperationContext,
        handle: OperationHandle,
    ) {
        self.comparison = Some(context.comparison.clone());
        self.operation_feedback = None;
        self.active_operation = Some(ActiveFolderOperation { context, handle });
    }

    pub(crate) fn operation_events(&self) -> Option<(FolderOperationContext, Vec<OperationEvent>)> {
        self.active_operation.as_ref().map(|operation| {
            (
                operation.context.clone(),
                operation.handle.receiver.try_iter().collect(),
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn wait_for_operation_event(&self) -> OperationEvent {
        self.active_operation
            .as_ref()
            .expect("test dispatched an operation")
            .handle
            .receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("task-owned operation must finish before fixture cleanup")
    }

    /// A terminal acknowledgement releases only its own dispatch. A rescan may
    /// have advanced the generation while cancellation was still pending.
    /// Return true only when current-generation feedback was adopted.
    pub(crate) fn finish_operation(
        &mut self,
        context: &FolderOperationContext,
        report: &ExecutionReport,
    ) -> bool {
        if report.generation != context.generation
            || !self
                .active_operation
                .as_ref()
                .is_some_and(|operation| operation.context == *context)
        {
            return false;
        }
        self.active_operation = None;
        if context.generation != self.generation {
            return false;
        }
        self.operation_feedback = Some(FolderOperationFeedback::from_report(report));
        true
    }

    /// Rebuild the deduplicated queue in user-visible priority order.
    pub fn prioritize(
        &mut self,
        selected: Option<&PathBuf>,
        visible: &[PathBuf],
        model: &FolderModel,
    ) {
        let pending: HashSet<_> = model
            .entries
            .values()
            .filter(|entry| entry.effective_status == FolderStatus::PendingContentComparison)
            .map(|entry| &entry.relative_path)
            .collect();
        let order = selected
            .into_iter()
            .chain(visible)
            .chain(model.entries.values().map(|entry| &entry.relative_path));
        let mut queue = VecDeque::new();
        let mut queued = HashSet::new();
        for path in order {
            if pending.contains(path)
                && !self.in_flight.contains(path)
                && queued.insert(path.clone())
            {
                queue.push_back(path.clone());
            }
        }
        self.comparison_queue = queue;
        self.queued = queued;
    }

    pub fn pump(&mut self, model: &mut FolderModel, rules: &TextComparisonRules) {
        while let Ok(result) = self.result_rx.try_recv() {
            if self.generation != result.job.generation {
                continue;
            }
            self.in_flight.remove(&result.job.relative_path);
            self.checked_refinements.remove(&result.job.relative_path);
            if self
                .refinement_slots
                .get(&result.job.relative_path)
                .is_some_and(|(generation, _)| *generation == result.job.generation)
            {
                self.refinement_slots.remove(&result.job.relative_path);
            }
            if !self.refinement_cancel.is_cancelled()
                && self.result_is_current(&result.job, model, rules)
                && let Some(entry) = find_entry_mut(model, &result.job.relative_path)
            {
                entry.content_checked = true;
                entry.effective_status = result.status;
                self.completed_comparisons += 1;
                model.revision = model.revision.wrapping_add(1);
            }
        }
        if self.refinement_cancel.is_cancelled() {
            return;
        }
        while self.in_flight.len() < MAX_IN_FLIGHT {
            let Some(path) = self.comparison_queue.pop_front() else {
                break;
            };
            self.queued.remove(&path);
            let Some(entry) = model.entries.values().find(|e| e.relative_path == path) else {
                continue;
            };
            let Some(job) = self.make_job(entry, rules) else {
                continue;
            };
            let slot = if self
                .refinement_slots
                .values()
                .any(|(_, slot)| *slot == ActivitySlot::Primary)
            {
                ActivitySlot::Secondary
            } else {
                ActivitySlot::Primary
            };
            self.in_flight.insert(path.clone());
            self.refinement_slots.insert(path, (job.generation, slot));
            let activity = self.activity_center.as_ref().and_then(|center| {
                center.start(
                    ActivityOwner::FolderCompare,
                    slot,
                    ActivityIncarnation::new(job.generation),
                    ActivityOperation::CompareFolders,
                )
            });
            let tx = self.result_tx.clone();
            let token = self.refinement_cancel.clone();
            let checked_sources = self.checked_sources;
            let use_text_rules = self.use_text_rules;
            let checked_path = checked_sources.then(|| job.relative_path.clone());
            let worker = std::thread::spawn(move || {
                let activity = activity.map(FolderRefinementActivity::new);
                let status = compare_job_cancellable(&job, &token, checked_sources, use_text_rules);
                if let Some(activity) = activity {
                    activity.finish(status, token.is_cancelled());
                }
                let _ = tx.send(RefinementResult { job, status });
            });
            if let Some(path) = checked_path {
                self.checked_refinements.insert(path, worker);
            }
        }
    }

    fn make_job(&self, e: &FolderEntry, rules: &TextComparisonRules) -> Option<RefinementJob> {
        let (left, right) = (e.left.as_ref()?, e.right.as_ref()?);
        Some(RefinementJob {
            left_root: self.left_root.clone()?,
            right_root: self.right_root.clone()?,
            relative_path: e.relative_path.clone(),
            left_path: left.path.clone(),
            right_path: right.path.clone(),
            left_identity: left.metadata.clone()?,
            right_identity: right.metadata.clone()?,
            generation: self.generation,
            rules: rules.clone(),
            rules_revision: rules.revision,
        })
    }

    fn result_is_current(
        &self,
        job: &RefinementJob,
        model: &FolderModel,
        rules: &TextComparisonRules,
    ) -> bool {
        self.generation == job.generation
            && self.left_root.as_ref() == Some(&job.left_root)
            && self.right_root.as_ref() == Some(&job.right_root)
            && rules.revision == job.rules_revision
            && model
                .entries
                .values()
                .find(|e| e.relative_path == job.relative_path)
                .is_some_and(|e| {
                    e.effective_status == FolderStatus::PendingContentComparison
                        && e.left.as_ref().and_then(|s| s.metadata.as_ref())
                            == Some(&job.left_identity)
                        && e.right.as_ref().and_then(|s| s.metadata.as_ref())
                            == Some(&job.right_identity)
                })
    }
    pub fn cancel(&self) {
        self.refinement_cancel.cancel();
        if let Some(scan) = &self.left_scan {
            scan.cancel();
        }
        if let Some(scan) = &self.right_scan {
            scan.cancel();
        }
        if let Some(operation) = &self.active_operation {
            operation.handle.cancel();
        }
    }

    /// Cancel every class of work and establish a new generation before a
    /// replacement scan can emit events. Keep the mutation gate until its
    /// terminal acknowledgement: cancellation alone does not finish an effect.
    pub fn prepare_rescan(&mut self) {
        self.cancel();
        self.refinement_cancel = CancellationToken::default();
        self.generation = Self::next_generation_after(self.generation);
        self.restart_prepared = true;
        self.left_root = None;
        self.right_root = None;
        self.left_scan = None;
        self.right_scan = None;
        self.comparison_queue.clear();
        self.queued.clear();
        self.in_flight.clear();
        self.checked_refinements.clear();
        self.refinement_slots.clear();
        self.left_visited = 0;
        self.right_visited = 0;
        self.completed_comparisons = 0;
        self.left_error = None;
        self.right_error = None;
    }
}

/// Deterministic controller seam: production passes events drained from scan
/// handles; tests inject the same event stream without threads or egui.
pub(crate) fn process_scan_events(
    state: &mut FolderCompareState,
    runtime: &mut FolderRuntime,
    left: bool,
    expected: &RootIdentity,
    events: impl IntoIterator<Item = ScanEvent>,
) {
    use crate::diff::folder_compare::PathKeyPolicy;
    for event in events {
        if !event.is_current(runtime.generation, expected) {
            continue;
        }
        match event {
            ScanEvent::ScanStarted { .. } => {}
            ScanEvent::EntriesDiscovered { entries, .. }
            | ScanEvent::EntriesUpdated { entries, .. } => {
                let policy = state.entry_policy();
                for item in entries {
                    let _ = state.model.upsert_with(
                        &item.relative_path,
                        item.side,
                        left,
                        PathKeyPolicy::Platform,
                        &policy,
                    );
                }
            }
            ScanEvent::Progress { visited, .. } => {
                if left {
                    runtime.left_visited = visited
                } else {
                    runtime.right_visited = visited
                }
            }
            ScanEvent::Completed { visited, .. } => {
                if left {
                    runtime.left_visited = visited;
                    state.left_scan_complete = true;
                    runtime.left_scan = None;
                } else {
                    runtime.right_visited = visited;
                    state.right_scan_complete = true;
                    runtime.right_scan = None;
                }
                break;
            }
            ScanEvent::Cancelled { visited, .. } => {
                if left {
                    runtime.left_visited = visited;
                } else {
                    runtime.right_visited = visited;
                }
                runtime.end_scan(state, left, "Folder scan canceled.".into());
                break;
            }
            ScanEvent::Failed { error, .. } => {
                runtime.end_scan(state, left, error);
                break;
            }
        }
    }
}

struct FolderRefinementActivity(Option<ActivityTask>);

impl FolderRefinementActivity {
    fn new(task: ActivityTask) -> Self {
        task.mark_running();
        Self(Some(task))
    }

    fn finish(mut self, status: FolderStatus, cancelled: bool) {
        if let Some(task) = self.0.take() {
            let failed =
                !cancelled && matches!(status, FolderStatus::Error | FolderStatus::Unreadable);
            task.finish(
                if cancelled {
                    ActivityOutcome::Cancelled
                } else if failed {
                    ActivityOutcome::Failed
                } else {
                    ActivityOutcome::Completed
                },
                failed.then_some(ActivityDiagnostic::WorkerFailed),
                ActivityRetirement::Unavailable,
            );
        }
    }
}

impl Drop for FolderRefinementActivity {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.finish(
                ActivityOutcome::Failed,
                Some(ActivityDiagnostic::WorkerFailed),
                ActivityRetirement::Unavailable,
            );
        }
    }
}

fn find_entry_mut<'a>(model: &'a mut FolderModel, path: &PathBuf) -> Option<&'a mut FolderEntry> {
    model
        .entries
        .values_mut()
        .find(|e| &e.relative_path == path)
}

#[cfg(test)]
fn compare_job(job: &RefinementJob) -> FolderStatus {
    compare_job_cancellable(job, &CancellationToken::default(), false, true)
}

fn compare_job_cancellable(
    job: &RefinementJob,
    token: &CancellationToken,
    checked_sources: bool,
    use_text_rules: bool,
) -> FolderStatus {
    if job.left_identity.size > MAX_CONTENT_BYTES || job.right_identity.size > MAX_CONTENT_BYTES {
        return FolderStatus::Error;
    }
    let open = |path: &PathBuf, identity: &EntryMetadata| {
        use super::source::CheckedSource;
        let source = if checked_sources {
            CheckedSource::open_folder_entry(path)?
        } else {
            CheckedSource::open(path)?
        };
        if !source.matches_folder_metadata(identity) {
            return Err(io::Error::other("File changed since the folder scan"));
        }
        Ok(source)
    };
    let load = |path: &PathBuf, identity: &EntryMetadata| {
        let mut source = open(path, identity)?;
        let loaded = read_checked_text(&mut source, token)?;
        source.recheck()?;
        Ok((source, loaded))
    };
    if !use_text_rules {
        return match (|| {
            let mut left = open(&job.left_path, &job.left_identity)?;
            let mut right = open(&job.right_path, &job.right_identity)?;
            checked_byte_status(&mut left, &mut right, token)
        })() {
            Ok(status) => status,
            Err(error) => io_status(&error),
        };
    }
    match (
        load(&job.left_path, &job.left_identity),
        load(&job.right_path, &job.right_identity),
    ) {
        (Ok((mut left, a)), Ok((mut right, b))) => match (&a.content, &b.content) {
            (LoadedContent::Text(a), LoadedContent::Text(b)) => {
                match CompiledRules::compile(&job.rules) {
                    Ok(c) => {
                        if project(a, &c)
                            .lines
                            .iter()
                            .map(|l| &l.significance_key)
                            .eq(project(b, &c).lines.iter().map(|l| &l.significance_key))
                        {
                            FolderStatus::Identical
                        } else {
                            FolderStatus::Different
                        }
                    }
                    Err(_) => FolderStatus::Error,
                }
            }
            (LoadedContent::Binary { .. }, LoadedContent::Binary { .. }) => {
                match checked_byte_status(&mut left, &mut right, token) {
                    Ok(status) => status,
                    Err(e) => io_status(&e),
                }
            }
            _ => FolderStatus::Different,
        },
        (Err(e), _) | (_, Err(e)) => io_status(&e),
    }
}

fn checked_byte_status(
    left: &mut super::source::CheckedSource,
    right: &mut super::source::CheckedSource,
    token: &CancellationToken,
) -> io::Result<FolderStatus> {
    left.file_mut().rewind()?;
    right.file_mut().rewind()?;
    let equal = super::worker::byte_equal_cancellable(left.file_mut(), right.file_mut(), token)?;
    left.recheck()?;
    right.recheck()?;
    Ok(if equal {
        FolderStatus::Identical
    } else {
        FolderStatus::Different
    })
}

fn io_status(error: &io::Error) -> FolderStatus {
    match error.kind() {
        io::ErrorKind::NotFound
        | io::ErrorKind::PermissionDenied
        | io::ErrorKind::UnexpectedEof => FolderStatus::Unreadable,
        _ => FolderStatus::Error,
    }
}

impl Drop for FolderRuntime {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::folder_compare::{EntryKind, EntrySide};
    use std::time::SystemTime;

    fn metadata(path: &std::path::Path) -> EntryMetadata {
        EntryMetadata::from_fs(&std::fs::metadata(path).unwrap(), EntryKind::File)
    }
    fn entry(relative: &str, left: PathBuf, right: PathBuf) -> FolderEntry {
        FolderEntry {
            relative_path: relative.into(),
            left: Some(EntrySide {
                metadata: Some(metadata(&left)),
                path: left,
                error: None,
            }),
            right: Some(EntrySide {
                metadata: Some(metadata(&right)),
                path: right,
                error: None,
            }),
            metadata_status: FolderStatus::PendingContentComparison,
            effective_status: FolderStatus::PendingContentComparison,
            content_checked: false,
        }
    }
    fn job(left: PathBuf, right: PathBuf, rules: TextComparisonRules) -> RefinementJob {
        RefinementJob {
            left_root: RootIdentity::new(left.parent().unwrap().into()),
            right_root: RootIdentity::new(right.parent().unwrap().into()),
            relative_path: "file".into(),
            left_identity: metadata(&left),
            right_identity: metadata(&right),
            left_path: left,
            right_path: right,
            generation: 1,
            rules_revision: rules.revision,
            rules,
        }
    }

    #[test]
    fn text_and_binary_equality_and_read_errors_are_statuses() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "Hello  world\n").unwrap();
        std::fs::write(&b, "hello world\n").unwrap();
        let rules = TextComparisonRules {
            ignore_all_whitespace: true,
            case_sensitive: false,
            revision: 3,
            ..Default::default()
        };
        assert_eq!(
            compare_job(&job(a.clone(), b.clone(), rules)),
            FolderStatus::Identical
        );
        std::fs::write(&b, "different").unwrap();
        assert_eq!(
            compare_job(&job(a.clone(), b.clone(), Default::default())),
            FolderStatus::Different
        );
        std::fs::write(&a, [0xff, 0, 1, 2]).unwrap();
        std::fs::write(&b, [0xff, 0, 1, 2]).unwrap();
        assert_eq!(
            compare_job(&job(a.clone(), b.clone(), Default::default())),
            FolderStatus::Identical
        );
        std::fs::write(&b, [0xff, 0, 1, 3]).unwrap();
        assert_eq!(
            compare_job(&job(a.clone(), b.clone(), Default::default())),
            FolderStatus::Different
        );
        let missing = dir.path().join("missing");
        let mut bad = job(a, b, Default::default());
        bad.left_path = missing;
        assert_eq!(compare_job(&bad), FolderStatus::Unreadable);
    }

    #[test]
    fn priority_queue_is_selected_visible_background_and_deduplicated() {
        let dir = tempfile::tempdir().unwrap();
        let mut model = FolderModel::default();
        for name in ["background", "visible", "selected"] {
            let l = dir.path().join(format!("{name}-l"));
            let r = dir.path().join(format!("{name}-r"));
            std::fs::write(&l, name).unwrap();
            std::fs::write(&r, name).unwrap();
            model.entries.insert(name.into(), entry(name, l, r));
        }
        let mut runtime = FolderRuntime::default();
        let selected = PathBuf::from("selected");
        runtime.prioritize(Some(&selected), &["visible".into()], &model);
        runtime.prioritize(Some(&selected), &["visible".into()], &model);
        let queued: Vec<_> = runtime.comparison_queue.iter().cloned().collect();
        assert_eq!(
            queued,
            vec![
                PathBuf::from("selected"),
                PathBuf::from("visible"),
                PathBuf::from("background")
            ]
        );
    }

    #[test]
    fn prepare_rescan_cancels_work_clears_progress_and_increments_generation() {
        let mut runtime = FolderRuntime::default();
        runtime.generation = 10;
        runtime.left_visited = 5;
        runtime.right_visited = 6;
        runtime.comparison_queue.push_back("queued".into());
        runtime.in_flight.insert("running".into());
        runtime.completed_comparisons = 2;
        runtime.prepare_rescan();
        assert!(runtime.generation > 10);
        assert!(runtime.restart_prepared);
        assert_eq!((runtime.left_visited, runtime.right_visited), (0, 0));
        assert!(runtime.comparison_queue.is_empty() && runtime.in_flight.is_empty());
        assert_eq!(runtime.completed_comparisons, 0);
    }

    #[test]
    fn cancelled_scan_preserves_progress_without_completing() {
        let mut state = FolderCompareState::default();
        let mut runtime = FolderRuntime::default();
        let root = RootIdentity::new("folder".into());
        let generation = runtime.generation;
        process_scan_events(
            &mut state,
            &mut runtime,
            true,
            &root,
            [
                ScanEvent::Cancelled {
                    generation,
                    root: root.clone(),
                    visited: 2,
                },
                ScanEvent::Completed {
                    generation,
                    root: root.clone(),
                    visited: 4,
                },
            ],
        );
        assert_eq!(runtime.left_visited, 2);
        assert!(runtime.left_error.is_some());
        assert!(!state.left_scan_complete);
    }

    #[test]
    fn stale_generation_identity_and_rules_are_rejected_and_completion_updates_one_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (l, r) = (dir.path().join("l"), dir.path().join("r"));
        std::fs::write(&l, "same").unwrap();
        std::fs::write(&r, "same").unwrap();
        let mut model = FolderModel::default();
        model.entries.insert("file".into(), entry("file", l, r));
        let mut runtime = FolderRuntime::default();
        runtime.generation = 9;
        runtime.left_root = Some(RootIdentity::new(dir.path().into()));
        runtime.right_root = runtime.left_root.clone();
        let rules = TextComparisonRules {
            revision: 4,
            ..Default::default()
        };
        let j = runtime
            .make_job(model.entries.get("file").unwrap(), &rules)
            .unwrap();
        assert!(runtime.result_is_current(&j, &model, &rules));
        let mut stale = j.clone();
        stale.generation -= 1;
        assert!(!runtime.result_is_current(&stale, &model, &rules));
        runtime.in_flight.insert(j.relative_path.clone());
        runtime
            .result_tx
            .send(RefinementResult {
                job: stale,
                status: FolderStatus::Different,
            })
            .unwrap();
        runtime.pump(&mut model, &rules);
        assert!(runtime.in_flight.contains(&j.relative_path));
        stale = j.clone();
        stale.left_identity.modified = Some(SystemTime::UNIX_EPOCH);
        assert!(!runtime.result_is_current(&stale, &model, &rules));
        let changed_rules = TextComparisonRules {
            revision: 5,
            ..Default::default()
        };
        assert!(!runtime.result_is_current(&j, &model, &changed_rules));
        runtime
            .result_tx
            .send(RefinementResult {
                job: j,
                status: FolderStatus::Identical,
            })
            .unwrap();
        runtime.pump(&mut model, &rules);
        let e = model.entries.get("file").unwrap();
        assert!(e.content_checked);
        assert_eq!(e.effective_status, FolderStatus::Identical);
    }
}
