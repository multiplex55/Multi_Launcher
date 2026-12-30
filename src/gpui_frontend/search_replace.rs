//! Search and Replace. The shared engine owns snapshots, proposed bytes and recovery.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    batch_rename::ExplicitDirectoryRoot,
    commands::SearchReplaceCommand,
    plugin::Plugin,
    replace_executor::{
        ConfirmedReplacementRequest, ReplaceExecutor, ReplaceExecutorWorker, ReplaceRecoveryReceipt,
        ReplaceTransactionStatus, REPLACE_RECOVERY_DIRECTORY,
    },
    plugins::search_replace::SearchReplacePlugin,
    search_replace::{
        MatchId, ReplacementCandidate, ReplacementCandidateReadiness, ReplacementFileCandidate, ReplacementFileReadiness,
        ReplacementMode, ReplacementRevision, ReplacementSpec,
        SearchCoordinator, SearchFilterSpec, SearchGeneration, SearchLimits, SearchPattern,
        SearchPatternMode, SearchRevision, SearchStatus, SearchTicket, TextSearchRequest,
        TextSearchResult,
    },
};
mod jump;
pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::SearchReplace;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.,
    height: 360.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1120.,
    height: 820.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::SearchReplace(SearchReplaceCommand::Open))
    ) && search_providers::search_routed(
        [&SearchReplacePlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == "search_replace" && current == *action)
}

const EXTENSIONS: &str = "rs, txt, md, toml, json";
const CONFIRMATION_PAGE_SIZE: usize = 32;

fn confirmation_page_range(total: usize, page: usize) -> std::ops::Range<usize> {
    let start = page.min(total.saturating_sub(1) / CONFIRMATION_PAGE_SIZE) * CONFIRMATION_PAGE_SIZE;
    start..start.saturating_add(CONFIRMATION_PAGE_SIZE).min(total)
}

fn confirmation_files(candidate: &ReplacementCandidate) -> impl Iterator<Item = &ReplacementFileCandidate> {
    candidate.files().iter().filter(|file| {
        !file.selected_match_ids().is_empty() && file.readiness() == ReplacementFileReadiness::Ready
    })
}

fn check_indicator(
    checked: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> impl IntoElement {
    CheckboxIndicator::new()
        .checked(checked)
        .size(px(18.))
        .flex_shrink_0()
        .rounded(px(3.))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .bg(appearance::to_hsla(if checked {
            palette.accent
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .items_center()
        .justify_center()
        .child(if checked { "✓" } else { "" })
}

#[derive(Default)]
struct Scope {
    root: Option<ExplicitDirectoryRoot>,
    recursive: bool,
    generation: u64,
    regex: bool,
    case_sensitive: bool,
    filters: Option<SearchFilterSpec>,
}

impl Scope {
    fn request(&mut self, query: &str) -> Result<TextSearchRequest, String> {
        let root = self
            .root
            .clone()
            .ok_or("Choose an explicit folder before searching.")?;
        let mode = if self.regex { SearchPatternMode::RustRegex } else { SearchPatternMode::Literal };
        let pattern = SearchPattern::compile(query, mode, self.case_sensitive)
            .map_err(|e| e.to_string())?;
        let filters = self.filters.clone().unwrap_or_else(|| SearchFilterSpec {
            include_extensions: EXTENSIONS.split(", ").map(str::to_owned).collect(),
            ..Default::default()
        });
        self.generation = self.generation.saturating_add(1);
        TextSearchRequest::new(
            vec![root],
            filters,
            pattern,
            SearchRevision(self.generation),
            SearchGeneration(self.generation),
            SearchLimits::default(),
        )
        .map(|r| r.with_recursive(self.recursive))
        .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SearchReceipt {
    mount: MountIdentity,
    generation: SearchGeneration,
}
impl SearchReceipt {
    fn current(
        self,
        active: bool,
        mount: MountIdentity,
        pending: Option<SearchGeneration>,
    ) -> bool {
        active && self.mount == mount && pending == Some(self.generation)
    }
}

struct Review {
    result: Arc<TextSearchResult>,
    approved: Arc<HashSet<MatchId>>,
    file: usize,
    inspected: Option<usize>,
    candidate: Option<ReplacementCandidate>,
    preview_error: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FileSort {
    #[default]
    Path,
    MatchCount,
}

impl Review {
    fn visible_files(&self, filter: &str, sort: FileSort) -> Vec<usize> {
        let filter = filter.trim().to_lowercase();
        let files = self.result.matched_files();
        let mut indices: Vec<_> = files.iter().enumerate()
            .filter(|(_, file)| filter.is_empty() || file.display_path().to_lowercase().contains(&filter))
            .map(|(index, _)| index)
            .collect();
        indices.sort_by(|&left, &right| {
            let path_order = || files[left].path().cmp(files[right].path());
            match sort {
                FileSort::Path => path_order(),
                FileSort::MatchCount => files[right].matches().len().cmp(&files[left].matches().len()).then_with(path_order),
            }
        });
        indices
    }

    fn approve_visible(&mut self, generation: SearchGeneration, files: &[usize], checked: bool) -> bool {
        if self.result.generation() != generation {
            return false;
        }
        let approved = Arc::make_mut(&mut self.approved);
        let mut changed = false;
        for index in files {
            if let Some(file) = self.result.matched_files().get(*index) {
                for span in file.matches() {
                    changed |= if checked { approved.insert(span.id().clone()) } else { approved.remove(span.id()) };
                }
            }
        }
        if changed {
            self.discard_preview();
        }
        changed
    }

    fn accept(result: TextSearchResult, generation: SearchGeneration) -> Result<Self, String> {
        if result.status() == SearchStatus::Cancelled
            || result.revision() != SearchRevision(generation.0)
        {
            return Err("Search canceled or replaced.".into());
        }
        let result = result
            .accept(generation)
            .map_err(|_| "Search was replaced.")?;
        Ok(Self {
            result: Arc::new(result),
            approved: Default::default(),
            file: 0,
            inspected: None,
            candidate: None,
            preview_error: None,
        })
    }

    fn approve(&mut self, file: usize, row: usize, id: &MatchId, checked: bool) -> bool {
        if self.file != file
            || self
                .result
                .matched_files()
                .get(file)
                .and_then(|f| f.matches().get(row))
                .is_none_or(|s| s.id() != id)
        {
            return false;
        }
        let approved = Arc::make_mut(&mut self.approved);
        let changed = if checked {
            approved.insert(id.clone())
        } else {
            approved.remove(id)
        };
        if changed {
            self.discard_preview();
        }
        changed
    }

    fn discard_preview(&mut self) {
        self.candidate = None;
        self.preview_error = None;
    }
}

fn preview(
    result: &TextSearchResult,
    approved: &HashSet<MatchId>,
    text: String,
    mode: ReplacementMode,
    revision: u64,
) -> Result<ReplacementCandidate, String> {
    let selected: Vec<_> = result
        .matched_files()
        .iter()
        .flat_map(|f| f.matches())
        .map(|s| s.id())
        .filter(|id| approved.contains(*id))
        .cloned()
        .collect();
    if selected.len() != approved.len() {
        return Err("Approvals no longer match this search.".into());
    }
    let spec = ReplacementSpec::new(
        text,
        mode,
        ReplacementRevision(revision),
    );
    let compiled = spec.compile(result.pattern()).map_err(|e| e.to_string())?;
    result
        .preview_replacement(&compiled, &selected)
        .map_err(|e| e.to_string())
}

pub(super) type ReplaceSlot = Arc<Mutex<ReplaceRuntime>>;

pub(super) struct ReplaceRuntime {
    worker: Option<ReplaceExecutorWorker>,
    directory: PathBuf,
    receipts: Vec<ReplaceRecoveryReceipt>,
    error: Option<String>,
    busy: bool,
}

impl ReplaceRuntime {
    fn accept_receipt(&mut self, receipt: ReplaceRecoveryReceipt) {
        // The executor reports a refusal as an operation result, without
        // journaling it. The caller displays its message separately. A cancelled
        // Restore or Recover must leave the original transaction actionable.
        if receipt.status() == ReplaceTransactionStatus::Refused {
            return;
        }
        if let Some(existing) = self.receipts.iter_mut().find(|existing| existing.id() == receipt.id()) {
            *existing = receipt;
        } else {
            self.receipts.push(receipt);
        }
    }

    fn merge_loaded_receipts(&mut self, receipts: Vec<ReplaceRecoveryReceipt>) {
        for receipt in receipts {
            if !self.receipts.iter().any(|existing| existing.id() == receipt.id()) {
                self.receipts.push(receipt);
            }
        }
    }

    fn blocks_apply(&self) -> bool {
        self.receipts.iter().any(|receipt| receipt.status().blocks_new_apply())
    }
}

pub(super) fn start_replace_runtime(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    activity: multi_launcher::activity::ActivityCenter,
) -> ReplaceSlot {
    let directory = root.path().join(REPLACE_RECOVERY_DIRECTORY);
    let initialized = (|| -> Result<_, String> {
        let executor = ReplaceExecutor::new(directory.clone())?;
        let receipts = executor.receipts()?;
        let mut worker = ReplaceExecutorWorker::new(executor).map_err(|e| e.to_string())?;
        worker.attach_activity_center(activity);
        Ok((worker, receipts))
    })();
    let (worker, receipts, error) = match initialized {
        Ok((worker, receipts)) => (Some(worker), receipts, None),
        Err(error) => (None, Vec::new(), Some(error)),
    };
    Arc::new(Mutex::new(ReplaceRuntime { worker, directory, receipts, error, busy: false }))
}

pub(super) fn shutdown_replace_runtime(slot: &ReplaceSlot) {
    let worker = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).worker.take();
    if let Some(worker) = worker {
        worker.request_shutdown();
        if let Err(error) = worker.shutdown() {
            tracing::error!(%error, "Replace worker shutdown failed");
        }
    }
}

enum Confirmation {
    Apply { mount: MountIdentity, revision: u64, candidate: ReplacementCandidate },
    Restore { mount: MountIdentity, receipt: Arc<ReplaceRecoveryReceipt>, recovery: bool },
}

#[derive(Clone, PartialEq, Eq)]
struct ApplyBasis {
    revision: u64,
    search_revision: SearchRevision,
    generation: SearchGeneration,
    replacement_revision: ReplacementRevision,
    selected: Vec<MatchId>,
}

impl ApplyBasis {
    fn capture(revision: u64, candidate: &ReplacementCandidate) -> Self {
        Self {
            revision,
            search_revision: candidate.search_revision(),
            generation: candidate.search_generation(),
            replacement_revision: candidate.replacement_revision(),
            selected: candidate.selected_match_ids().to_vec(),
        }
    }
}

pub(super) struct SearchReplaceView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    pub(super) focus: FocusHandle,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) host_mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    runtime: ReplaceSlot,
    confirmation: Option<Confirmation>,
    confirmation_revision: u64,
    confirmation_page: usize,
    confirmation_scroll: ScrollHandle,
    confirmation_cancel_focus: FocusHandle,
    confirming: bool,
    scope: Scope,
    query: Entity<InputState>,
    arrival_focus: Option<Option<FocusHandle>>,
    replacement: Entity<InputState>,
    file_filter: Entity<InputState>,
    file_sort: FileSort,
    file_view_revision: u64,
    filter_inputs: [Entity<TextareaState>; 4],
    replacement_captures: bool,
    advanced: bool,
    _subscriptions: Vec<Subscription>,
    picker: Option<Arc<AtomicBool>>,
    worker: Option<SearchCoordinator>,
    pending: Option<Rc<SearchTicket>>,
    status: String,
    error: Option<String>,
    review: Option<Review>,
    revision: u64,
    preview_running: bool,
    files_scroll: UniformListScrollHandle,
    matches_scroll: UniformListScrollHandle,
    body_scroll: ScrollHandle,
    jump: jump::Paint,
}

impl SearchReplaceView {
    fn apply_basis(&self) -> Option<ApplyBasis> {
        self.review.as_ref()?.candidate.as_ref().map(|candidate| ApplyBasis::capture(self.revision, candidate))
    }

    fn begin_apply(&mut self, mount: MountIdentity, cx: &mut Context<Self>) {
        let runtime = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.current(mount) || self.confirmation.is_some() || self.confirming || self.picker.is_some()
            || runtime.busy || runtime.error.is_some() || runtime.worker.is_none()
            || runtime.blocks_apply()
        { return; }
        let Some(candidate) = self.review.as_ref().and_then(|r| r.candidate.as_ref())
            .filter(|c| c.readiness() == ReplacementCandidateReadiness::Ready && !c.selected_match_ids().is_empty())
        else { return; };
        self.confirmation = Some(Confirmation::Apply { mount, revision: self.revision, candidate: candidate.clone() });
        self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        self.confirmation_page = 0;
        self.confirmation_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn begin_restore(&mut self, mount: MountIdentity, id: &str, recovery: bool, cx: &mut Context<Self>) {
        let runtime = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.current(mount) || self.confirmation.is_some() || self.confirming || self.picker.is_some()
            || runtime.busy || runtime.error.is_some() { return; }
        let Some(receipt) = runtime.receipts.iter().find(|r| r.id() == id) else { return; };
        let status = receipt.status();
        if if recovery { !status.blocks_new_apply() } else {
            !matches!(status, ReplaceTransactionStatus::Applied | ReplaceTransactionStatus::Partial)
        } { return; }
        self.confirmation = Some(Confirmation::Restore { mount, receipt: Arc::new(receipt.clone()), recovery });
        self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        self.confirmation_page = 0;
        self.confirmation_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn confirm_operation(&mut self, mount: MountIdentity, revision: u64, cx: &mut Context<Self>) {
        if !self.current(mount) || self.confirming || self.confirmation_revision != revision { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(confirmation) = self.confirmation.take() else { return; };
        match confirmation {
            Confirmation::Apply { mount: owner, revision, candidate } => {
                if owner != mount || self.revision != revision { return; }
                let search_revision = candidate.search_revision();
                let generation = candidate.search_generation();
                let replacement_revision = candidate.replacement_revision();
                let selected = candidate.selected_match_ids().to_vec();
                let confirmation_revision = self.confirmation_revision;
                self.confirming = true;
                let task = cx.background_executor().spawn(async move { ConfirmedReplacementRequest::confirm(candidate) });
                cx.spawn(async move |weak, cx| {
                    let request = task.await;
                    let _ = weak.update(cx, |view, cx| {
                        // A cancelled review must never submit or clear a newer review.
                        if !view.confirming || view.confirmation_revision != confirmation_revision { return; }
                        view.confirming = false;
                        let matches = view.review.as_ref().and_then(|review| review.candidate.as_ref())
                            .is_some_and(|current| current.search_revision() == search_revision
                                && current.search_generation() == generation
                                && current.replacement_revision() == replacement_revision
                                && current.selected_match_ids() == selected);
                        let blocked = view.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).blocks_apply();
                        if !view.current(mount) || view.revision != revision || !matches || blocked { cx.notify(); return; }
                        match request {
                            Ok(request) => view.submit_operation(permit, |worker| worker.submit_apply(request), cx),
                            Err(error) => { view.error = Some(error.to_string()); cx.notify(); }
                        }
                    });
                }).detach();
            }
            Confirmation::Restore { mount: owner, receipt, recovery } => {
                if owner != mount { return; }
                let current = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                    .receipts.iter().any(|r| r == receipt.as_ref());
                if !current { return; }
                let id = receipt.id().to_owned();
                self.submit_operation(permit, |worker| if recovery { worker.submit_recovery(id) } else { worker.submit_restore(id) }, cx);
            }
        }
        cx.notify();
    }

    fn cancel_pending_confirmation(&mut self, mount: MountIdentity, revision: u64, cx: &mut Context<Self>) -> bool {
        if !self.current(mount) || !self.confirming || self.confirmation_revision != revision { return false; }
        self.confirming = false;
        self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        self.status = "Replacement confirmation cancelled before submission.".into();
        cx.notify();
        true
    }

    fn pending_confirmation_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let revision = self.confirmation_revision;
        let cancel = self.jump.fixed_button(Button::new("replace-cancel-before-submission").label("Cancel before submission")
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.cancel_pending_confirmation(mount, revision, cx) { view.focus.focus(window, cx); }
            })), "confirmation/pending-cancel", "Cancel before submission", 0, &self.confirmation_cancel_focus, cx);
        div().flex().flex_col().gap_2()
            .child(Label::new("Confirm Search and Replace"))
            .child(Label::new("Freezing the reviewed candidate on a worker before submitting it to the guarded executor…"))
            .child(cancel).into_any_element()
    }

    fn submit_operation(&mut self, permit: EffectPermit, submit: impl FnOnce(&ReplaceExecutorWorker) -> std::io::Result<()>, cx: &mut Context<Self>) {
        let mut runtime = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if runtime.busy || runtime.error.is_some() { return; }
        let Some(worker) = runtime.worker.as_ref() else { return; };
        if let Err(error) = submit(worker) {
            self.error = Some(format!("Operation was not started: {error}"));
            cx.notify();
            return;
        }
        runtime.busy = true;
        let slot = self.runtime.clone();
        drop(runtime);
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            loop {
                let (active, result, directory) = {
                    let slot = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let Some(worker) = slot.worker.as_ref() else { break; };
                    let state = worker.snapshot();
                    let result = if state.active { None } else { worker.take_result() };
                    (state.active, result, slot.directory.clone())
                };
                if !active {
                    let message = {
                        let mut runtime = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        match result {
                            Some(result) => {
                                runtime.accept_receipt(result.receipt);
                                Some(result.message)
                            }
                            None => {
                                runtime.error = Some("The replacement worker stopped without returning a receipt.".into());
                                None
                            }
                        }
                    };
                    let loaded = cx.background_executor().spawn(async move {
                        ReplaceExecutor::new(directory).and_then(|executor| executor.receipts())
                    }).await;
                    let mut runtime = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    match loaded {
                        Ok(receipts) => {
                            runtime.merge_loaded_receipts(receipts);
                            if message.is_some() { runtime.error = None; }
                        }
                        Err(error) => runtime.error = Some(error),
                    }
                    runtime.busy = false;
                    drop(runtime);
                    let _ = weak.update(cx, |view, cx| {
                        if let Some(message) = message { view.status = message; }
                        cx.notify();
                    });
                    break;
                }
                let _ = weak.update(cx, |_, cx| cx.notify());
                cx.background_executor().timer(Duration::from_millis(150)).await;
            }
        }).detach();
        cx.notify();
    }

    fn operations(&self, cx: &mut Context<Self>) -> AnyElement {
        let runtime = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mount = self.mount;
        let can_apply = !runtime.busy && runtime.error.is_none() && runtime.worker.is_some()
            && !runtime.blocks_apply()
            && self.review.as_ref().and_then(|r| r.candidate.as_ref())
                .is_some_and(|c| c.readiness() == ReplacementCandidateReadiness::Ready && !c.selected_match_ids().is_empty());
        let painted_basis = self.apply_basis();
        let apply = Button::new("replace-review-apply").label("Review Apply…").disabled(!can_apply)
            .on_click(cx.listener(move |view, _, window, cx| {
                if painted_basis.is_none() || view.apply_basis() != painted_basis { return; }
                view.begin_apply(mount, cx);
                if view.confirmation.is_some() { view.confirmation_cancel_focus.focus(window, cx); }
            }));
        let mut panel = div().flex().flex_col().gap_2().w_full().min_w_0()
            .child(self.jump.button(apply, "review-apply", "Review Apply", 9000, can_apply, cx));
        if let Some(error) = &runtime.error {
            panel = panel.child(Label::new(format!("Recovery journal unavailable: {error}")));
        }
        if runtime.busy {
            let progress = runtime.worker.as_ref().and_then(|worker| worker.snapshot().progress);
            panel = panel.child(Label::new(progress.map(|p| format!("{} — {}/{}", p.message, p.completed, p.total))
                .unwrap_or_else(|| "Replacement operation running…".into())));
            panel = panel.child(self.jump.button(Button::new("replace-cancel-operation").label("Cancel operation")
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.current(mount) && let Some(worker) = view.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).worker.as_ref() {
                        worker.cancel_active();
                    }
                    cx.notify();
                })), "cancel-operation", "Cancel operation", 9001, true, cx));
        }
        for (index, receipt) in runtime.receipts.iter().enumerate() {
            let id = receipt.id().to_owned();
            let recovery = receipt.status().blocks_new_apply();
            let eligible = recovery || matches!(receipt.status(), ReplaceTransactionStatus::Applied | ReplaceTransactionStatus::Partial);
            let parent_count = receipt.entries().iter().map(|entry| {
                entry.path().parent().unwrap_or(std::path::Path::new(".")).to_path_buf()
            }).collect::<HashSet<_>>().len();
            let mut row = div().id(("replace-receipt", index)).flex().flex_col().gap_1().w_full().min_w_0()
                .child(Label::new(format!("{} — {:?}", receipt.id(), receipt.status())).id("summary").w_full().min_w_0().whitespace_normal());
            if eligible {
                row = row.child(self.jump.button(Button::new(("replace-receipt-action", index))
                    .label(if recovery { "Recover…" } else { "Restore…" }).disabled(runtime.busy)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.begin_restore(mount, &id, recovery, cx);
                        if view.confirmation.is_some() { view.confirmation_cancel_focus.focus(window, cx); }
                    })), format!("receipt/{index}/action"), if recovery { "Recover receipt" } else { "Restore receipt" },
                    9100 + index as u64, !runtime.busy, cx));
            }
            row = row.child(Label::new(receipt.message().to_owned()).id("message").w_full().min_w_0().whitespace_normal())
                .child(Label::new(format!("Recorded parent folders: {parent_count}")).id("parents").w_full().min_w_0().whitespace_normal());
            for (entry_index, entry) in receipt.entries().iter().enumerate() {
                row = row.child(Label::new(format!("{} — {:?}", entry.path().display(), entry.outcome()))
                    .id(("replace-receipt-entry", entry_index)).w_full().min_w_0().whitespace_normal());
            }
            panel = panel.child(row);
        }
        panel.into_any_element()
    }

    fn set_confirmation_page(&mut self, mount: MountIdentity, revision: u64, from: usize, to: usize, total: usize, cx: &mut Context<Self>) {
        if !self.current(mount) || self.confirmation.is_none() || self.confirmation_revision != revision
            || self.confirmation_page != from || confirmation_page_range(total, to).is_empty()
        { return; }
        self.confirmation_page = confirmation_page_range(total, to).start / CONFIRMATION_PAGE_SIZE;
        self.confirmation_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn confirmation_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(confirmation) = &self.confirmation else { return div().into_any_element(); };
        let mount = self.mount;
        let revision = self.confirmation_revision;
        let total = match confirmation {
            Confirmation::Apply { candidate, .. } => confirmation_files(candidate).count(),
            Confirmation::Restore { receipt, .. } => receipt.entries().len(),
        };
        let range = confirmation_page_range(total, self.confirmation_page);
        let mut pagination = div().flex().flex_wrap().gap_2().items_center().w_full().min_w_0();
        if total > CONFIRMATION_PAGE_SIZE {
            let page = self.confirmation_page;
            let previous = page > 0;
            let next = range.end < total;
            pagination = pagination
                .child(Label::new(format!("Files {}–{} of {total}", range.start + 1, range.end)))
                .child(self.jump.button(Button::new("replace-confirm-prev").label("Previous").disabled(!previous)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_confirmation_page(mount, revision, page, page.saturating_sub(1), total, cx);
                    })), "confirmation/previous", "Previous files", 0, previous, cx))
                .child(self.jump.button(Button::new("replace-confirm-next").label("Next").disabled(!next)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_confirmation_page(mount, revision, page, page.saturating_add(1), total, cx);
                    })), "confirmation/next", "Next files", 1, next, cx));
        }
        let mut details = div().flex().flex_col().gap_2().w_full().min_w_0();
        let confirm_label = match confirmation {
            Confirmation::Apply { candidate, .. } => {
                let summary = candidate.summary();
                let directory = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).directory.clone();
                details = details
                    .child(Label::new("This confirmation freezes the exact candidate bytes and approved matches.").w_full().min_w_0().whitespace_normal())
                    .child(Label::new(format!("Files: {} · approved matches: {} · estimated changed bytes: {} · search generation: {} · replacement revision: {}",
                        summary.affected_files(), summary.approved_matches(), summary.estimated_changed_bytes(),
                        candidate.search_generation().0, candidate.replacement_revision().0)).w_full().min_w_0().whitespace_normal())
                    .child(Label::new(format!("Recovery storage: {}", directory.display())).w_full().min_w_0().whitespace_normal())
                    .child(Label::new("Apply rechecks source identities and bytes. Stale files are skipped. Recovery copies and durable receipts are recorded before changes. Cancellation and failures can leave a partial batch.").w_full().min_w_0().whitespace_normal());
                let mut roots = HashSet::new();
                for (index, file) in confirmation_files(candidate).enumerate().skip(range.start).take(range.len()) {
                    let original = file.original_snapshot();
                    if roots.insert(original.root()) {
                        details = details.child(Label::new(format!("Root: {}", original.root().display()))
                            .id(("replace-confirm-root", index)).w_full().min_w_0().whitespace_normal());
                    }
                    let selected: HashSet<_> = file.selected_match_ids().iter().collect();
                    let lines: Vec<_> = original.matches().iter()
                        .filter(|span| selected.contains(span.id()))
                        .map(|span| span.first_line().to_string()).collect();
                    details = details.child(div().id(("replace-confirm-file", index)).flex().flex_col().w_full().min_w_0()
                        .child(Label::new(original.path().display().to_string()).id("path").w_full().min_w_0().whitespace_normal())
                        .child(Label::new(format!("{} approved matches · lines {} · source {} bytes · proposed {} bytes",
                            file.selected_match_ids().len(), lines.join(", "), original.length(), file.output_bytes().len())).id("summary").w_full().min_w_0().whitespace_normal())
                        .child(Label::new(format!("Source SHA-256 {:02x?} · proposed SHA-256 {:02x?}",
                            original.content_sha256(), file.output_sha256())).id("hashes").w_full().min_w_0().whitespace_normal()));
                }
                "Confirm and Apply"
            }
            Confirmation::Restore { receipt, recovery, .. } => {
                details = details
                    .child(Label::new(format!("Receipt: {} · {:?} · {} file entries", receipt.id(), receipt.status(), receipt.entries().len())).w_full().min_w_0().whitespace_normal())
                    .child(Label::new(if *recovery {
                        "Recovery reconciles only recorded staging names and identities. Conflicting occupants are retained and reported."
                    } else {
                        "Restore checks recorded post-write identities and restores only matching files. Edited or replaced files are refused."
                    }).w_full().min_w_0().whitespace_normal())
                    .child(Label::new("Per-file outcomes and partial results remain in the receipt.").w_full().min_w_0().whitespace_normal());
                for (index, entry) in receipt.entries().iter().enumerate().skip(range.start).take(range.len()) {
                    details = details.child(Label::new(format!("{} · {:?}", entry.path().display(), entry.outcome()))
                        .id(("replace-restore-entry", index)).w_full().min_w_0().whitespace_normal());
                }
                if *recovery { "Confirm Recovery" } else { "Confirm Restore" }
            }
        };
        let confirm = self.jump.button(Button::new("replace-confirm").label(confirm_label)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.confirm_operation(mount, revision, cx);
                if view.confirming { view.confirmation_cancel_focus.focus(window, cx); }
                else if view.confirmation.is_none() { view.focus.focus(window, cx); }
            })), "confirmation/confirm", confirm_label, 2, true, cx);
        let cancel = self.jump.fixed_button(Button::new("replace-cancel-confirm").label("Cancel")
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.current(mount) && view.confirmation_revision == revision {
                    view.confirmation = None;
                    view.focus.focus(window, cx);
                    cx.notify();
                }
            })), "confirmation/cancel", "Cancel", 3, &self.confirmation_cancel_focus, cx);
        div().flex().flex_col().gap_2().min_h(px(0.)).flex_1()
            .child(Label::new("Confirm Search and Replace"))
            .when(total > CONFIRMATION_PAGE_SIZE, |panel| panel.child(pagination))
            .child(div().id("replace-confirmation-details").flex_1().min_h(px(0.)).min_w_0().w_full()
                .overflow_y_scroll().track_scroll(&self.confirmation_scroll).child(details))
            .child(div().flex().flex_wrap().gap_2().child(confirm).child(cancel)).into_any_element()
    }

    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        runtime: ReplaceSlot,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let replacement = cx.new(|cx| InputState::new(window, cx));
        let file_filter = cx.new(|cx| InputState::new(window, cx));
        let filter_inputs = [
            cx.new(|cx| TextareaState::new(window, cx).default_value(EXTENSIONS)),
            cx.new(|cx| TextareaState::new(window, cx)),
            cx.new(|cx| TextareaState::new(window, cx)),
            cx.new(|cx| TextareaState::new(window, cx)),
        ];
        let subscriptions = Self::subscribe_editors(&query, &replacement, &file_filter, &filter_inputs, cx);
        cx.on_release(|view, app| {
            view.retire();
            if let Some(worker) = view.worker.take() {
                worker.request_shutdown();
                app.background_executor()
                    .spawn(async move {
                        if let Err(error) = worker.shutdown() {
                            tracing::warn!(%error,"Search and Replace worker shutdown failed");
                        }
                    })
                    .detach();
            }
        })
        .detach();
        let owner = utility_mount::MountOwner::default();
        let host_mount = owner.attach();
        Self {
            owner, host_mount, host: window.window_handle(), native: checked_active_dialog_owner(window).ok().flatten(),
            popout: false, rehosting: false, presentation_error: None, geometry_error: None,
            open: true,
            mount,
            root,
            admission,
            runtime,
            confirmation: None,
            confirmation_revision: 0,
            confirmation_page: 0,
            confirmation_scroll: ScrollHandle::new(),
            confirmation_cancel_focus: cx.focus_handle(),
            confirming: false,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            scope: Default::default(),
            query,
            arrival_focus: None,
            replacement,
            file_filter,
            file_sort: FileSort::default(),
            file_view_revision: 0,
            filter_inputs,
            replacement_captures: false,
            advanced: false,
            _subscriptions: subscriptions,
            picker: None,
            worker: None,
            pending: None,
            status: "Choose an explicit folder before searching.".into(),
            error: None,
            review: None,
            revision: 0,
            preview_running: false,
            files_scroll: Default::default(),
            matches_scroll: Default::default(),
            body_scroll: ScrollHandle::new(),
            jump: Default::default(),
        }
    }

    pub(super) fn host_close_blocked(&self) -> bool { self.picker.is_some() || self.rehosting || self.confirmation.is_some() || self.confirming }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.host_mount.is_current() && self.popout == popout && self.host.window_id() == id
    }

    fn subscribe_editors(
        query: &Entity<InputState>, replacement: &Entity<InputState>, file_filter: &Entity<InputState>,
        filter_inputs: &[Entity<TextareaState>; 4], cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe(file_filter, |view: &mut Self, input, event: &InputEvent, cx| {
                if input == view.file_filter && matches!(event, InputEvent::Change) {
                    view.file_view_revision = view.file_view_revision.wrapping_add(1);
                    view.files_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }),
            cx.subscribe(
                replacement,
                |view: &mut Self, input, event: &InputEvent, cx| {
                    if view.open && input == view.replacement && matches!(event, InputEvent::Change) {
                        view.request_preview(cx);
                    }
                },
            ),
        ];
        for input in filter_inputs {
            subscriptions.push(cx.subscribe(input, |view: &mut Self, input, event: &InputEvent, cx| {
                if view.open && view.filter_inputs.contains(&input) && matches!(event, InputEvent::Change) {
                    view.invalidate("Search filters changed. Run Search to refresh.");
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.subscribe(query, |view, input, event: &InputEvent, cx| {
            if view.open && input == view.query && matches!(event, InputEvent::Change) {
                view.invalidate("Search pattern changed. Run Search to refresh.");
                cx.notify();
            }
        }));
        subscriptions
    }

    pub(super) fn editors_ready(&self, cx: &App) -> bool {
        [&self.query, &self.replacement, &self.file_filter].iter().all(|input| {
            let state = input.read(cx);
            state.preflight_transfer_to(state).is_ok()
        }) && self.filter_inputs.iter().all(|input| {
            let state = input.read(cx);
            state.preflight_transfer_to(state).is_ok()
        })
    }

    fn transfer_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        // Kit binds focus observers to a window. Validate every editor before moving
        // any editing history, then install all subscriptions on the new mount.
        macro_rules! prepare {
            ($sources:expr, $state:ty) => {{
                let mut prepared = Vec::new();
                for source in $sources {
                    let value = source.read(cx).value().to_string();
                    let target = cx.new(|cx| <$state>::new(window, cx).default_value(value));
                    let old = source.read(cx);
                    let new = target.read(cx);
                    let receipt = old.preflight_transfer_to(new)
                        .and_then(|receipt| old.validate_transfer_to(new, receipt))
                        .map_err(|error| format!("{error:?}"))?;
                    prepared.push((source, target, receipt));
                }
                prepared
            }};
        }
        let singles = prepare!([&self.query, &self.replacement, &self.file_filter], InputState);
        let scopes = prepare!(&self.filter_inputs, TextareaState);
        macro_rules! apply {
            ($prepared:expr) => {{
                let mut inputs = Vec::new();
                for (source, target, receipt) in $prepared {
                    source.update(cx, |source, cx| target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, receipt, cx)
                    })).map_err(|error| format!("{error:?}"))?;
                    inputs.push(target);
                }
                inputs
            }};
        }
        let [query, replacement, file_filter]: [_; 3] = apply!(singles).try_into()
            .map_err(|_| "Incomplete Search and Replace fields")?;
        let filters: [_; 4] = apply!(scopes).try_into()
            .map_err(|_| "Incomplete Search and Replace filters")?;
        self._subscriptions = Self::subscribe_editors(&query, &replacement, &file_filter, &filters, cx);
        self.query = query;
        self.replacement = replacement;
        self.file_filter = file_filter;
        self.filter_inputs = filters;
        Ok(())
    }

    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.transfer_editors(window, cx) {
            tracing::warn!(%error, "Keeping Search and Replace drafts after a refused editor transfer");
        }
        self.arrival_focus = Some(window.focused(cx));
        self.host_mount = self.owner.attach();
        self.mount.generation = self.mount.generation.wrapping_add(1).max(1);
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        cx.notify();
    }

    pub(super) fn focus_arrival(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            return;
        }
        let Some(baseline) = self.arrival_focus.take() else {
            SearchReplaceView::focus(self, window, cx);
            return;
        };
        // Dock acknowledges the destination by focusing this mount's pane
        // before the old popup retires. A child chosen meanwhile keeps focus.
        let dock_acknowledged = !self.popout && self.focus.is_focused(window);
        if self.host_close_blocked() || self.admission.is_fenced()
            || window.has_active_prompt() || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || (!dock_acknowledged && window.focused(cx) != baseline)
            || self.native.is_some_and(|native| !native_window_is_valid(native)
                || current_foreground_identity() != Some(native.identity))
        {
            return;
        }
        self.query.update(cx, |input, cx| input.focus(window, cx));
    }

    fn can_restore_popup(&self, mount: MountIdentity, host: WindowId) -> bool {
        self.current(mount) && self.is_mounted_in(host, false) && !self.host_close_blocked()
    }

    pub(super) fn request_rehost(&mut self, target: bool, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.picker.is_some() || self.confirmation.is_some() || self.confirming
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
            let _ = root.update(cx, |root, cx| root.start_search_replace_rehost(target, gesture, mount, cx));
        }).detach();
        cx.notify();
    }

    fn invalidate(&mut self, message: &str) {
        self.confirmation = None;
        if self.confirming {
            self.confirming = false;
            self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        }
        if let Some(ticket) = self.pending.take() {
            ticket.cancel();
            if let Some(worker) = &self.worker {
                worker.cancel_generation(ticket.generation());
            }
        }
        self.review = None;
        self.revision = self.revision.wrapping_add(1);
        self.status = message.into();
        self.error = None;
        self.files_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.matches_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn retire(&mut self) {
        self.jump = Default::default();
        self.owner.retire();
        self.arrival_focus = None;
        self.open = false;
        if let Some(lease) = self.picker.take() {
            lease.store(false, Ordering::Release);
        }
        self.invalidate("Run Search to capture a new snapshot.");
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.query.focus_handle(cx).is_focused(window)
                || self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn current(&self, mount: MountIdentity) -> bool {
        self.open && !self.rehosting && self.host_mount.is_current() && self.mount == mount && !self.admission.is_fenced()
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
        if !self.is_mounted_in(host.window_id(), self.popout)
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|n| Some(*n) == self.native)
        else {
            self.error = Some("Activate Search and Replace before choosing a folder.".into());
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
        let mut picker = rfd::FileDialog::new().set_parent(&*window);
        if let Some(root) = &self.scope.root {
            picker = picker.set_directory(root.as_path());
        }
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
                        view.is_mounted_in(host.window_id(), popout) && view.native == Some(native)
                    })
                {
                    return;
                }
                if let Some(path) = path {
                    match ExplicitDirectoryRoot::new(path) {
                        Ok(root) => {
                            view.scope.root = Some(root);
                            view.invalidate("Root changed. Run Search to capture a new snapshot.");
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

    fn search(&mut self, cx: &mut Context<Self>) {
        if self.picker.is_some() || !self.open {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.invalidate("Searching only the selected root…");
        cx.notify();
        let started = (|| -> Result<_, String> {
            let values = self.filter_inputs.each_ref().map(|input| input.read(cx).value().to_string());
            let lines = |value: &str| value.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>();
            self.scope.filters = Some(SearchFilterSpec {
                include_extensions: values[0].split([',', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
                include_path_globs: lines(&values[1]),
                exclude_paths: lines(&values[2]).into_iter().map(std::path::PathBuf::from).collect(),
                exclude_path_globs: lines(&values[3]),
            });
            let request = self.scope.request(self.query.read(cx).value().as_str())?;
            if self.worker.is_none() {
                self.worker = Some(SearchCoordinator::new().map_err(|e| e.to_string())?);
            }
            self.worker
                .as_ref()
                .ok_or("Search worker unavailable.")?
                .submit(request)
                .map_err(|e| e.to_string())
        })();
        let ticket = match started {
            Ok(ticket) => Rc::new(ticket),
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let issued = SearchReceipt {
            mount: self.mount,
            generation: ticket.generation(),
        };
        self.pending = Some(ticket.clone());
        // Keep restart admission until the worker acknowledges cancellation.
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match ticket.try_recv() {
                    Ok(Some(result)) => break Ok(result),
                    Err(e) => break Err(format!("Search worker disconnected. {e}")),
                    Ok(None) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(75))
                            .await;
                        let _ = weak.update(cx, |view, cx| {
                            if view
                                .pending
                                .as_ref()
                                .is_some_and(|p| Rc::ptr_eq(p, &ticket))
                            {
                                cx.notify();
                            }
                        });
                    }
                }
            };
            let _ = weak.update(cx, |view, cx| {
                let pending = view.pending.as_ref().map(|t| t.generation());
                // A search belongs to the retained session across a host transfer.
                let same_session = issued.mount.session_epoch == view.mount.session_epoch;
                if !view.open || !same_session || pending != Some(issued.generation) || view.admission.is_fenced() {
                    return;
                }
                view.pending = None;
                match result.and_then(|r| Review::accept(r, issued.generation)) {
                    Ok(review) => {
                        let s = review.result.summary();
                        view.status = format!(
                            "{:?} · {} files searched · {} files with matches · {} matches · \
                             {} skipped · {} unfinished · {} issues. {}",
                            review.result.status(),
                            s.files_searched(),
                            s.files_matched(),
                            s.matches_found(),
                            s.files_skipped(),
                            s.files_unfinished(),
                            s.issue_count(),
                            s.issues().first().map_or("", |i| i.message())
                        );
                        view.review = Some(review);
                    }
                    Err(e) => view.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_preview(&mut self, cx: &mut Context<Self>) {
        self.confirmation = None;
        if self.confirming {
            self.confirming = false;
            self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        }
        self.revision = self.revision.wrapping_add(1);
        if let Some(review) = &mut self.review {
            review.discard_preview();
        }
        self.launch_preview(cx);
        cx.notify();
    }

    fn launch_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_running || !self.open {
            return;
        }
        let Some(review) = &self.review else {
            return;
        };
        if review.approved.is_empty() {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let result = review.result.clone();
        let approved = review.approved.clone();
        let mount = self.mount;
        let revision = self.revision;
        let replacement = self.replacement.read(cx).value().to_string();
        let mode = if self.replacement_captures { ReplacementMode::RustRegexCaptures } else { ReplacementMode::Literal };
        self.preview_running = true;
        let task = cx
            .background_executor()
            .spawn(async move { preview(&result, &approved, replacement, mode, revision) });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let outcome = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.preview_running = false;
                if view.open && !view.admission.is_fenced() && view.mount.session_epoch == mount.session_epoch && view.revision == revision {
                    if let Some(review) = &mut view.review {
                        match outcome {
                            Ok(candidate) => review.candidate = Some(candidate),
                            Err(e) => review.preview_error = Some(e),
                        }
                    }
                    cx.notify();
                } else {
                    // Only the latest draft and approvals need another job.
                    view.launch_preview(cx);
                }
            });
        })
        .detach();
    }

    #[inline(never)]
    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let weak = cx.weak_entity();
        let picking = self.picker.is_some();
        let path = self
            .scope
            .root
            .as_ref()
            .map(|p| p.as_path().display().to_string())
            .unwrap_or_else(|| "No root selected".into());
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .flex_wrap()
            .gap_2()
            .child(self.jump.button(
                Button::new("replace-root")
                    .label("Choose root folder…")
                    .disabled(picking)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.current(mount) {
                            view.choose_root(window, cx)
                        }
                    })),
                "root", "Choose root folder", 0, !picking, cx,
            ))
            .child(self.jump.button(
                Button::new("replace-search")
                    .label("Search / Refresh")
                    .disabled(
                        picking
                            || self.scope.root.is_none()
                            || self.query.read(cx).value().is_empty(),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.current(mount) {
                            view.search(cx)
                        }
                    })),
                "search", "Search / Refresh", 1,
                !picking && self.scope.root.is_some() && !self.query.read(cx).value().is_empty(), cx,
            ))
            .child(Label::new(path).id("replace-root-path").truncate())
            .child(self.jump.checkbox(
                Checkbox::new("replace-recursive")
                    .checked(self.scope.recursive)
                    .disabled(picking)
                    .min_h(px(26.))
                    .items_center()
                    .accessibility_label("Include subfolders")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(check_indicator(
                                self.scope.recursive,
                                appearance::current(cx).palette,
                            ))
                            .child(Label::new("Include subfolders")),
                    )
                    .on_change(move |state, _, _, app| {
                        let _ = weak.update(app, |view, cx| {
                            if view.current(mount) && view.picker.is_none() {
                                view.scope.recursive = state == CheckboxState::Checked;
                                view.invalidate("Search scope changed. Run Search to refresh.");
                                cx.notify();
                            }
                        });
                    }),
                "recursive".into(), "Include subfolders", 2, !picking, cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn results(&self, review: &Review, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let generation = review.result.generation();
        let file_index = review.file;
        let files = review.result.matched_files();
        let filter = self.file_filter.read(cx).value().to_string();
        let visible = review.visible_files(&filter, self.file_sort);
        let view_revision = self.file_view_revision;
        let Some(file) = files.get(file_index) else {
            return Label::new("No files with matches.").into_any_element();
        };
        let owner = cx.weak_entity();
        let result = review.result.clone();
        let row_indices = visible.clone();
        let file_paint = self.jump.clone();
        let file_approved = review.approved.clone();
        let file_list = gpui_kit::uniform_list("replace-files", visible.len(), move |range, _, app| {
            range
                .filter_map(|visible_index| {
                    let i = *row_indices.get(visible_index)?;
                    let file = result.matched_files().get(i)?;
                    let weak = owner.clone();
                    let approve = owner.clone();
                    let checked = !file.matches().is_empty() && file.matches().iter().all(|span| file_approved.contains(span.id()));
                    let checkbox = Checkbox::new(("replace-file-approve", i)).checked(checked)
                        .accessibility_label("Approve file matches")
                        .child(check_indicator(checked, appearance::current(app).palette))
                        .on_change(move |state, _, _, app| {
                            let _ = approve.update(app, |view, cx| {
                                if view.current(mount) && view.file_view_revision == view_revision
                                    && view.review.as_mut().is_some_and(|r| r.approve_visible(
                                        generation, &[i], state == CheckboxState::Checked))
                                { view.request_preview(cx); }
                            });
                        });
                    let checkbox = file_paint.checkbox(checkbox, format!("file/{generation:?}/{i}/approve"),
                        "Approve file matches", 100 + visible_index as u64 * 2, true, app);
                    let button = Button::new(("replace-file", i))
                        .label(format!(
                            "{}{} · {} matches",
                            if i == file_index { "› " } else { "" },
                            file.display_path(), file.matches().len()
                        ))
                        .on_click(move |_, _, app| {
                            let _ = weak.update(app, |view, cx| {
                                if view.current(mount) && view.file_view_revision == view_revision
                                    && let Some(review) = &mut view.review
                                    && review.result.generation() == generation && review.file != i
                                {
                                    review.file = i;
                                    review.inspected = None;
                                    view.matches_scroll.scroll_to_item(0, ScrollStrategy::Top);
                                    cx.notify();
                                }
                            });
                        });
                    let button = file_paint.button(button, format!("file/{generation:?}/{i}/inspect"),
                        "Inspect file result", 101 + visible_index as u64 * 2, true, app);
                    Some(
                        div()
                            .id(SharedString::from(format!(
                                "replace-file-row-{}-{i}",
                                generation.0
                            )))
                            .flex()
                            .items_center()
                            .h(px(34.))
                            .child(checkbox).child(button)
                            .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.files_scroll)
        .h(px((visible.len().min(4) * 34) as f32))
        .w_full();
        let owner = cx.weak_entity();
        let result = review.result.clone();
        let approved = review.approved.clone();
        let inspected = review.inspected;
        let palette = appearance::current(cx).palette;
        let match_paint = self.jump.clone();
        let matches = gpui_kit::uniform_list(
            "replace-matches",
            file.matches().len(),
            move |range, _, app| {
                range
                    .filter_map(|i| {
                        let span = result.matched_files().get(file_index)?.matches().get(i)?;
                        let id = span.id().clone();
                        let checked = approved.contains(&id);
                        let weak = owner.clone();
                        let inspect = owner.clone();
                        let text = format!(
                            "{}line {} · match {} · byte range {:?}    {}⟦{}⟧{}",
                            if inspected == Some(i) { "› " } else { "" },
                            span.first_line(),
                            id.ordinal() + 1,
                            span.raw_byte_range(),
                            span.before_context(),
                            span.matched_preview(),
                            span.after_context()
                        )
                        .replace(['\r', '\n'], " ");
                        let checkbox = Checkbox::new(("replace-approve", i))
                            .checked(checked).size(px(26.)).flex_shrink_0().items_center().justify_center()
                            .accessibility_label(format!("Approve match {}", id.ordinal() + 1))
                            .child(check_indicator(checked, palette))
                            .on_change(move |state, _, _, app| {
                                let _ = weak.update(app, |view, cx| {
                                    if view.current(mount) && view.review.as_mut().is_some_and(|r| {
                                        r.result.generation() == generation
                                            && r.approve(file_index, i, &id, state == CheckboxState::Checked)
                                    }) { view.request_preview(cx); }
                                });
                            });
                        let checkbox = match_paint.checkbox(checkbox, format!("match/{generation:?}/{file_index}/{i}/approve"),
                            "Approve match", 5000 + i as u64 * 2, true, app);
                        let inspect_button = Button::new(("replace-inspect", i)).label(text).on_click(
                            move |_, _, app| {
                                let _ = inspect.update(app, |view, cx| {
                                    if view.current(mount) && let Some(review) = &mut view.review
                                        && review.result.generation() == generation && review.file == file_index
                                    {
                                        review.inspected = Some(i);
                                        cx.notify();
                                    }
                                });
                            });
                        let inspect_button = match_paint.button(inspect_button, format!("match/{generation:?}/{file_index}/{i}/inspect"),
                            "Inspect match", 5001 + i as u64 * 2, true, app);
                        Some(
                            div()
                                .id(SharedString::from(format!(
                                    "replace-match-row-{}-{file_index}-{i}",
                                    generation.0
                                )))
                                .flex()
                                .items_center()
                                .h(px(34.))
                                .gap_2()
                                .child(checkbox).child(inspect_button)
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.matches_scroll)
        .h(px((file.matches().len().min(5) * 34) as f32))
        .w_full();

        let selected = file
            .matches()
            .iter()
            .filter(|s| review.approved.contains(s.id()))
            .count();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_shrink_0()
            .min_w(px(0.))
            .child(Label::new(format!(
                "Files with Matches ({} files, {} approved matches)",
                files.len(),
                review.approved.len()
            )))
            .child(div().max_w(px(520.)).child(self.jump.field(Input::new(&self.file_filter).aria_label("Filter files by path"),
                "file-filter", "Filter files", 20, self.file_filter.read(cx).focus_handle(cx), cx)))
            .child(self.jump.button(Button::new("replace-file-sort").label(match self.file_sort {
                FileSort::Path => "Sort: Path order",
                FileSort::MatchCount => "Sort: Match count",
            }).on_click(cx.listener(|view, _, _, cx| {
                view.file_sort = match view.file_sort {
                    FileSort::Path => FileSort::MatchCount,
                    FileSort::MatchCount => FileSort::Path,
                };
                view.file_view_revision = view.file_view_revision.wrapping_add(1);
                view.files_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            })), "file-sort", "Sort files", 21, true, cx))
            .child(div().flex().gap_2().children([true, false].into_iter().map(|checked| {
                let indices = visible.clone();
                let owner = cx.weak_entity();
                let button = Button::new(if checked { "replace-select-visible" } else { "replace-clear-visible" })
                    .label(if checked { "Select visible matches" } else { "Clear visible matches" })
                    .on_click(move |_, _, app| {
                        let _ = owner.update(app, |view, cx| {
                            if view.current(mount) && view.file_view_revision == view_revision
                                && view.review.as_mut().is_some_and(|review| review.approve_visible(generation, &indices, checked))
                            {
                                view.request_preview(cx);
                            }
                        });
                    });
                self.jump.button(button, if checked { "select-visible" } else { "clear-visible" },
                    if checked { "Select visible matches" } else { "Clear visible matches" },
                    if checked { 22 } else { 23 }, true, cx)
            })))
            .child(file_list)
            .child(Label::new(format!(
                "File Approvals ({selected} of {} approved)",
                file.matches().len()
            )))
            .child(Label::new(file.display_path().to_owned()).id("replace-current-path"))
            .child(matches)
            .child(Label::new("Original vs. Proposed Preview"));
        if let Some(error) = &review.preview_error {
            return body.child(Label::new(error.clone())).into_any_element();
        }
        if let Some(candidate) = &review.candidate {
            let output = candidate
                .files()
                .iter()
                .find(|c| c.original_snapshot().path() == file.path());
            if let Some(diff) = output.and_then(|c| c.diff_context()) {
                body = body.child(preview_columns(
                    "replace-original",
                    "replace-proposed",
                    diff.original_excerpt(),
                    diff.candidate_excerpt(),
                ));
                if diff.truncated() {
                    body = body.child(Label::new(
                        "Showing a bounded excerpt around the first change.",
                    ));
                }
            } else if let Some(diagnostic) = output.and_then(|c| c.diagnostic()) {
                body = body.child(Label::new(diagnostic.to_string()));
            } else if selected == 0 {
                body = body.child(Label::new("No matches approved in this file."));
            } else {
                body = body.child(Label::new("The selected text is unchanged."));
            }
            body = body.child(Label::new(format!(
                "{:?} · {} approved matches · {} changes",
                candidate.readiness(),
                candidate.summary().approved_matches(),
                candidate.summary().changed_matches()
            )));
        } else {
            body = body.child(Label::new(if review.approved.is_empty() {
                "Select matches to preview their proposed text."
            } else {
                "Computing preview…"
            }));
        }
        if let Some(span) = review.inspected.and_then(|i| file.matches().get(i)) {
            let proposed = review
                .candidate
                .as_ref()
                .and_then(|c| {
                    c.files()
                        .iter()
                        .find(|f| f.original_snapshot().path() == file.path())
                })
                .and_then(|f| f.match_output(span.id()));
            body = body.child(Label::new(format!(
                "Inspect match {}",
                span.id().ordinal() + 1
            )));
            if let Some(output) = proposed {
                body = body.child(preview_columns(
                    "inspect-original",
                    "inspect-proposed",
                    output.original_text(),
                    output.proposed_text(),
                ));
            } else {
                body = body.child(Label::new(format!(
                    "Original: {} · No proposed output for this match.",
                    span.matched_preview()
                )));
            }
        }
        body.into_any_element()
    }
}

fn preview_columns(
    left: &'static str,
    right: &'static str,
    original: &str,
    proposed: &str,
) -> AnyElement {
    let pane = |id: &'static str, label: &'static str, text: &str| {
        let mut bounded: String = text.chars().take(4096).collect();
        if bounded.len() < text.len() {
            bounded.push_str("… [truncated]");
        }
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .child(Label::new(label).id("heading"))
            .child(
                div()
                    .id("preview-scroll")
                    .h(px(96.))
                    .overflow_y_scroll()
                    .child(Label::new(bounded).id("excerpt")),
            )
    };
    div()
        .flex()
        .gap_2()
        .child(pane(left, "Original", original))
        .child(pane(right, "Proposed", proposed))
        .into_any_element()
}

impl Render for SearchReplaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.prepare_jump(cx);
        if self.confirmation.is_some() || self.confirming {
            return div().id("replace-pane").role(Role::Group).aria_label("Search and Replace")
                .key_context("SearchReplacePane").track_focus(&self.focus)
                .size_full().flex().flex_col().min_h(px(0.)).min_w(px(0.)).gap_2().p_2()
                .child(if self.confirming { self.pending_confirmation_panel(cx) } else { self.confirmation_panel(cx) })
                .children(publisher).into_any_element();
        }
        let mount = self.mount;
        let root = self.root.clone();
        let status = self
            .pending
            .as_ref()
            .and_then(|p| self.worker.as_ref()?.progress(p.generation()))
            .map(|p| {
                format!(
                    "{:?} · {} files examined · {} matches",
                    p.phase(),
                    p.files_examined(),
                    p.matches_found()
                )
            })
            .unwrap_or_else(|| self.status.clone());
        let intro = "Choose a folder explicitly. Opening this dialog does not search; \
                     direct children are included by default.";
        let mut body = div()
            .id("replace-body")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_h(px(0.))
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.body_scroll)
            .child(Label::new(intro))
            .child(self.jump.button(Button::new("replace-advanced").label(if self.advanced { "Hide Advanced Filters" } else { "Advanced Filters" }).on_click(cx.listener(|view, _, _, cx| {
                view.advanced = !view.advanced;
                cx.notify();
            })), "advanced", "Advanced filters", 3, true, cx))
            .child(Label::new("Search for"))
            .child(
                div()
                    .max_w(px(520.))
                    .flex_shrink_0()
                    .child(self.jump.field(Input::new(&self.query).aria_label("Search pattern"),
                        "pattern", "Search pattern", 4, self.query.read(cx).focus_handle(cx), cx)),
            )
            .child(self.jump.button(Button::new("replace-pattern-mode").label(if self.scope.regex { "Search mode: Rust regex" } else { "Search mode: Literal" }).on_click(cx.listener(|view, _, _, cx| {
                view.scope.regex = !view.scope.regex;
                view.invalidate("Search mode changed. Run Search to refresh.");
                cx.notify();
            })), "pattern-mode", "Search pattern mode", 5, true, cx))
            .child(self.jump.button(Button::new("replace-case").label(if self.scope.case_sensitive { "Case sensitive: On" } else { "Case sensitive: Off" }).on_click(cx.listener(|view, _, _, cx| {
                view.scope.case_sensitive = !view.scope.case_sensitive;
                view.invalidate("Case sensitivity changed. Run Search to refresh.");
                cx.notify();
            })), "case-sensitive", "Case sensitive", 6, true, cx))
            .child(Label::new("Replace with"))
            .child(
                div()
                    .max_w(px(520.))
                    .flex_shrink_0()
                    .child(self.jump.field(Input::new(&self.replacement).aria_label("Replacement text"),
                        "replacement", "Replacement text", 7, self.replacement.read(cx).focus_handle(cx), cx)),
            )
            .child(self.jump.button(Button::new("replace-replacement-mode").label(if self.replacement_captures { "Rust capture substitution" } else { "Literal replacement" }).on_click(cx.listener(|view, _, _, cx| {
                view.replacement_captures = !view.replacement_captures;
                view.request_preview(cx);
            })), "replacement-mode", "Replacement mode", 8, true, cx))
            .when(self.replacement_captures, |body| body.child(Label::new("Capture syntax: $1, ${name}, $$")))
            .when(self.advanced, |mut body| {
                for (index, (input, label, hint)) in [
                    (&self.filter_inputs[0], "Extensions", "Comma separated; empty means all supported text extensions"),
                    (&self.filter_inputs[1], "Include globs", "One root-relative path glob per line"),
                    (&self.filter_inputs[2], "Exclude paths", "Root-relative file or folder paths, one per line"),
                    (&self.filter_inputs[3], "Exclude globs", "One root-relative path glob per line"),
                ].into_iter().enumerate() {
                    body = body.child(Label::new(label).id(("replace-filter-label", index)))
                        .child(self.jump.field(Textarea::new(input).aria_label(label),
                        &format!("filter/{index}"), label, 9 + index as u64, input.read(cx).focus_handle(cx), cx))
                        .child(Label::new(hint).id(("replace-filter-hint", index)));
                }
                body
            })
            .child(Label::new(status))
            .when_some(self.error.clone(), |body, error| {
                body.child(Label::new(error))
            });
        if let Some(ticket) = &self.pending {
            let rendered = SearchReceipt {
                mount,
                generation: ticket.generation(),
            };
            body = body.child(
                self.jump.button(Button::new("replace-cancel")
                    .label("Cancel Search")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let pending = view.pending.as_ref().map(|ticket| ticket.generation());
                        let owned = view.current(mount)
                            && view.host_mount.is_current();
                        if rendered.current(owned, view.mount, pending) {
                            view.invalidate("Search canceled. No files were changed.");
                            cx.notify();
                        }
                    })), "cancel-search", "Cancel search", 13, true, cx),
            );
        }
        if let Some(review) = &self.review {
            body = body.child(self.results(review, cx));
        }
        body = body.child(self.operations(cx));
        div()
            .id("replace-pane")
            .role(Role::Group)
            .aria_label("Search and Replace")
            .key_context("SearchReplacePane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .when_some(self.presentation_error.as_ref().or(self.geometry_error.as_ref()), |row, error| row.child(Label::new(error.clone())))
            .child(self.toolbar(cx))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .pr_5()
                    .when(self.popout, |row| row.child(self.jump.button(Button::new("replace-dock").label("Dock").disabled(self.rehosting || self.picker.is_some()).on_click(cx.listener(move |view, _, window, cx| {
                        if view.current(mount) && view.is_mounted_in(window.window_handle().window_id(), true) { view.request_rehost(false, cx); }
                    })), "dock", "Dock", 10000, !self.rehosting && self.picker.is_none(), cx)))
                    .child(self.jump.button(Button::new("replace-close").label("Close").on_click(
                        move |_, window, app| {
                            let root = root.clone();
                            window.defer(app, move |window, app| {
                                let _ = root.update(app, |root, cx| {
                                    root.close_search_replace_view(mount, window, cx)
                                });
                            });
                        },
                    ), "close", "Close", 10001, true, cx))
                    .child(Label::new("Apply requires confirmation. Recovery receipts retain backups.").min_w_0().whitespace_normal()),
            )
            .children(publisher)
            .into_any_element()
    }
}

fn restore_popup_on_open(
    already_open: bool,
    preference: Option<multi_launcher::settings::RememberedPresentation>,
) -> bool {
    !already_open && preference == Some(multi_launcher::settings::RememberedPresentation::Popout)
}

impl RootWindow {
    pub(super) fn sync_search_replace_workspace_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let mount = self.root_window.and_then(|host| {
            let view = self.search_replace_view.as_ref()?.read(cx);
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
    pub(super) fn open_search_replace_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        if self.search_replace_popup.is_some() { self.reveal_hosted_popup::<SearchReplaceView>(window, cx); return; }
        let already_open = self.search_replace_view.as_ref().is_some_and(|view| view.read(cx).open);
        let mount = if let Some(view) = &self.search_replace_view {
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
            let runtime = self.replace_runtime.clone();
            self.search_replace_view =
                Some(cx.new(|cx| SearchReplaceView::new(root, admission, runtime, mount, window, cx)));
            mount
        };
        self.sync_search_replace_workspace_mount(cx);
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        let preference = multi_launcher::settings::UtilityToolKey::parse(
            <SearchReplaceView as utility_host::HostedUtility>::KEY,
        ).ok().and_then(|key| self.utility_presentations.preference(key));
        if restore_popup_on_open(already_open, preference)
            && let Some(view) = &self.search_replace_view
            && view.read(cx).owns_focus(window, cx)
            && let Some(origin) = self.raised_file_origin(window, cx)
        {
            let id = view.entity_id();
            let receipt = view.read(cx).host_mount.clone();
            cx.spawn(async move |root, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.cold_utility_origin_current::<SearchReplaceView>(&origin, cx)
                        || !root.floating_workspace.is_mounted(KEY, mount)
                        || root.search_replace_popup.is_some() { return; }
                    let Some(view) = root.search_replace_view.clone().filter(|view| view.entity_id() == id) else { return };
                    if !view.update(cx, |view, cx| {
                        if !view.can_restore_popup(mount, origin.host.window_id())
                            || view.native != Some(origin.native) || !receipt.matches(&view.host_mount) { return false; }
                        view.rehosting = true;
                        cx.notify();
                        true
                    }) { return; }
                    root.start_hosted_rehost::<SearchReplaceView>(true, None, receipt, None, Some(origin), cx);
                });
            }).detach();
        }
        cx.notify();
    }

    pub(super) fn close_search_replace_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search_replace_view.as_ref().is_some_and(|view| { let view = view.read(cx); view.mount == mount && view.is_mounted_in(window.window_handle().window_id(), view.popout) && !view.host_close_blocked() }) {
            return;
        }
        if let Some(view) = &self.search_replace_view {
            view.update(cx, |view, cx| {
                view.retire();
                cx.notify();
            });
        }
        if self.search_replace_popup.take().is_some() { window.remove_window(); }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_search_replace_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some((mount, focused, mounted, confirming)) = self.search_replace_view.as_ref().map(|v| {
            let view = v.read(cx);
            (view.mount, view.owns_focus(window, cx), view.is_mounted_in(window.window_handle().window_id(), view.popout),
                view.confirmation.is_some() || view.confirming)
        }) else {
            return false;
        };
        if !focused
            || !mounted
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            self.pane_escape_latched = true;
            if confirming {
                if let Some(entity) = &self.search_replace_view {
                    entity.update(cx, |view, cx| {
                        if view.confirming {
                            view.cancel_pending_confirmation(mount, view.confirmation_revision, cx);
                        } else {
                            view.confirmation = None;
                        }
                        view.focus.focus(window, cx);
                        cx.notify();
                    });
                }
            } else {
                self.close_search_replace_view(mount, window, cx);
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
    let view = root.search_replace_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    if root.sync_search_replace_workspace_mount(cx).is_none() { return None; }
    let mount = root.search_replace_view.as_ref()?.read(cx).mount;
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
    let view = root.search_replace_view.clone()?;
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
        .id("search-replace-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Search and Replace").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(Button::new("search-replace-popout").label("Pop Out")
            .disabled(view.read(cx).rehosting || view.read(cx).picker.is_some())
            .on_click(cx.listener(move |_, _, window, cx| {
                let view = rehost_view.downgrade();
                window.defer(cx, move |window, app| {
                    let _ = view.update(app, |view, cx| {
                        if view.current(mount) && view.is_mounted_in(window.window_handle().window_id(), false) { view.request_rehost(true, cx); }
                    });
                });
            })))
        .child(
            Button::new("search-replace-close")
                .label("×")
                .accessibility_label("Close Search and Replace")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_search_replace_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("search-replace-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Search and Replace")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("SearchReplacePane")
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
            "search-replace-floating-frame".into(),
            "Search and Replace",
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
    use super::{provider_is_current, search_providers};
    use std::collections::{HashMap, HashSet};

    #[test]
    fn search_replace_confirmation_pages_cover_every_file() {
        use super::confirmation_page_range;
        assert_eq!(confirmation_page_range(0, 0), 0..0);
        assert_eq!(confirmation_page_range(32, 0), 0..32);
        assert_eq!(confirmation_page_range(33, 0), 0..32);
        assert_eq!(confirmation_page_range(33, 1), 32..33);
        assert_eq!(confirmation_page_range(128, 3), 96..128);
        assert_eq!(confirmation_page_range(33, usize::MAX), 32..33);
    }

    #[test]
    fn replacement_interrupted_statuses_require_recovery() {
        use multi_launcher::replace_executor::ReplaceTransactionStatus as Status;
        for status in [Status::Applying, Status::Restoring, Status::RecoveryRequired] {
            assert!(status.blocks_new_apply());
        }
        for status in [Status::Applied, Status::Partial, Status::Restored, Status::Failed, Status::Cancelled, Status::Refused] {
            assert!(!status.blocks_new_apply());
        }
    }
    #[test]
    fn search_replace_refusal_preserves_retry_and_recovery_gates_on_reload() {
        use super::*;
        let receipt = |id: &str, status: ReplaceTransactionStatus| -> ReplaceRecoveryReceipt {
            serde_json::from_value(serde_json::json!({
                "id": id, "search_revision": 1, "search_generation": 1,
                "replacement_revision": 1, "status": status, "entries": [],
                "message": format!("{status:?}")
            })).unwrap()
        };
        let mut runtime = ReplaceRuntime {
            worker: None, directory: PathBuf::new(), receipts: Vec::new(), error: None, busy: false,
        };
        use ReplaceTransactionStatus as Status;
        runtime.accept_receipt(receipt("", Status::Refused));
        assert!(runtime.receipts.is_empty());
        for status in [Status::Applied, Status::Partial, Status::Applying, Status::Restoring, Status::RecoveryRequired] {
            let original = receipt("transaction", status);
            runtime.accept_receipt(original.clone());
            runtime.accept_receipt(receipt("transaction", Status::Refused));
            assert_eq!(runtime.receipts, [original.clone()]);
            runtime.merge_loaded_receipts(vec![original.clone()]);
            assert_eq!(runtime.receipts, [original]);
            assert_eq!(runtime.blocks_apply(), status.blocks_new_apply());
        }
        runtime.accept_receipt(receipt("transaction", Status::Restored));
        runtime.merge_loaded_receipts(vec![receipt("transaction", Status::Applied)]);
        assert_eq!(runtime.receipts[0].status(), Status::Restored);
    }

    #[test]
    fn search_replace_remembers_popup_only_on_fresh_open() {
        use super::{SearchReplaceView, utility_host::HostedUtility};
        use multi_launcher::settings::RememberedPresentation::{Docked, Popout};
        assert_eq!(<SearchReplaceView as HostedUtility>::INITIAL, (1120., 820.));
        assert!(super::restore_popup_on_open(false, Some(Popout)));
        assert!(!super::restore_popup_on_open(false, Some(Docked)));
        assert!(!super::restore_popup_on_open(false, None));
        assert!(!super::restore_popup_on_open(true, Some(Popout)));
    }

    #[test]
    fn search_replace_host_transfer_checks_composition_in_every_editor() {
        use super::*;
        use gpui_kit::EntityInputHandler;
        let temp = tempfile::tempdir().unwrap();
        let runtime = Arc::new(Mutex::new(ReplaceRuntime {
            worker: None, directory: temp.path().to_owned(), receipts: Vec::new(), error: None, busy: false,
        }));
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            SearchReplaceView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), runtime, mount, window, cx)
        });
        handle.update(&mut app, |view, window, cx| {
            macro_rules! exercise {
                ($editors:expr) => {
                    for editor in $editors {
                        editor.update(cx, |input, cx| {
                            input.replace_and_mark_text_in_range(None, "試", None, window, cx);
                        });
                        assert!(!view.editors_ready(cx));
                        editor.update(cx, |input, cx| input.unmark_text(window, cx));
                        assert!(view.editors_ready(cx));
                    }
                };
            }
            exercise!([&view.query, &view.replacement, &view.file_filter]);
            exercise!(&view.filter_inputs);
            let singles = [view.query.clone(), view.replacement.clone(), view.file_filter.clone()];
            let scopes = view.filter_inputs.clone();
            view.transfer_editors(window, cx).unwrap();
            for (old, new) in singles.iter().zip([&view.query, &view.replacement, &view.file_filter]) {
                assert_ne!(old.entity_id(), new.entity_id());
                assert_eq!(old.read(cx).value(), new.read(cx).value());
            }
            for (old, new) in scopes.iter().zip(&view.filter_inputs) {
                assert_ne!(old.entity_id(), new.entity_id());
                assert_eq!(old.read(cx).value(), new.read(cx).value());
            }
        }).unwrap();
    }

    #[test]
    fn search_replace_host_transfer_preserves_draft_and_revokes_old_mount() {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("example.txt"), "needle needle").unwrap();
        let mut scope = Scope { root: Some(ExplicitDirectoryRoot::new(temp.path().to_owned()).unwrap()), ..Default::default() };
        let worker = SearchCoordinator::new().unwrap();
        let ticket = worker.submit(scope.request("needle").unwrap()).unwrap();
        let start = std::time::Instant::now();
        let result = loop {
            if let Some(result) = ticket.try_recv().unwrap() { break result; }
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        worker.shutdown().unwrap();
        let mut review = Review::accept(result, ticket.generation()).unwrap();
        let id = review.result.matched_files()[0].matches()[0].id().clone();
        assert!(review.approve(0, 0, &id, true));
        review.candidate = Some(preview(&review.result, &review.approved, "replacement".into(), ReplacementMode::Literal, 1).unwrap());
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let directory = temp.path().join("journal");
        let runtime = Arc::new(Mutex::new(ReplaceRuntime {
            worker: Some(ReplaceExecutorWorker::new(ReplaceExecutor::new(directory.clone()).unwrap()).unwrap()),
            directory: directory.clone(), receipts: Vec::new(), error: None, busy: false,
        }));
        let test_runtime = runtime.clone();
        let (handle, content) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| SearchReplaceView::new(
                    WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), runtime, mount, window, cx,
                ))
            }).unwrap()
        });
        update_kit_window_content(handle, &content, &mut app, |view, window, cx| {
            view.query.update(cx, |input, cx| input.set_value("needle", window, cx));
            let original_editor = view.query.entity_id();
            view.scope.recursive = true;
            view.scope.regex = true;
            view.review = Some(review);
            let old = view.host_mount.clone();
            let host_id = window.window_handle().window_id();
            assert!(view.can_restore_popup(mount, host_id));
            view.picker = Some(Arc::new(AtomicBool::new(true)));
            assert!(!view.can_restore_popup(mount, host_id));
            view.request_rehost(true, cx);
            assert!(!view.rehosting);
            view.picker = None;
            let host = window.window_handle();
            view.replace_mount(host, None, window, cx);
            assert_ne!(view.query.entity_id(), original_editor);
            assert_eq!(view.query.read(cx).value().as_str(), "needle");
            assert!(!old.is_current());
            assert!(!view.current(mount));
            assert!(!view.can_restore_popup(mount, host_id));
            assert!(view.scope.recursive && view.scope.regex);
            assert!(view.review.as_ref().unwrap().approved.contains(&id));
            assert!(view.review.as_ref().unwrap().candidate.is_some());
            view.focus(window, cx);
            assert!(view.focus.is_focused(window));
            view.focus_arrival(window, cx);
            assert!(view.query.focus_handle(cx).is_focused(window));
            assert!(view.owns_focus(window, cx));
            let destination = view.host_mount.clone();
            view.replace_mount(host, None, window, cx);
            view.replacement.focus_handle(cx).focus(window, cx);
            view.focus_arrival(window, cx);
            assert!(view.replacement.focus_handle(cx).is_focused(window));
            assert!(!destination.is_current());
            assert!(view.scope.recursive && view.scope.regex);
            view.begin_apply(mount, cx);
            assert!(view.confirmation.is_none()); // old mount cannot authorize an operation
            let current = view.mount;
            view.begin_apply(current, cx);
            assert!(view.confirmation.is_some());
            assert!(!view.can_restore_popup(current, host_id));
            let revision = view.confirmation_revision;
            view.request_rehost(true, cx);
            assert!(!view.rehosting);
            view.confirmation = None; // cancel revokes the confirmation
            view.confirm_operation(current, revision, cx);
            assert!(!view.confirming);
            view.begin_apply(current, cx);
            let revision = view.confirmation_revision;
            view.revision = view.revision.wrapping_add(1);
            view.confirm_operation(current, revision, cx);
            assert!(!view.confirming && view.confirmation.is_none());
            view.begin_apply(current, cx);
            let pending_revision = view.confirmation_revision;
            view.confirm_operation(current, pending_revision, cx);
            assert!(view.confirming);
            view.cancel_pending_confirmation(mount, pending_revision, cx);
            view.cancel_pending_confirmation(current, pending_revision.wrapping_add(1), cx);
            assert!(view.confirming, "stale cancellation cannot revoke a pending review");
            view.cancel_pending_confirmation(current, pending_revision, cx);
            assert!(!view.confirming);
            view.begin_apply(current, cx);
            assert!(view.confirmation.is_some(), "a new review can be opened after cancellation");
        }).unwrap();
        app.run_until_parked();
        update_kit_window_content(handle, &content, &mut app, |view, _, cx| {
            assert!(view.confirmation.is_some(), "the cancelled worker cannot dismiss a newer review");
            assert!(!view.confirming);
            assert!(test_runtime.lock().unwrap().receipts.is_empty());
            view.confirmation = None;
            cx.notify();
        }).unwrap();
        #[cfg(windows)]
        {
            let wait = |app: &gpui_test::TestAppContext, ready: &dyn Fn() -> bool| {
                let start = std::time::Instant::now();
                loop {
                    app.run_until_parked();
                    if ready() { return; }
                    assert!(start.elapsed() < Duration::from_secs(10));
                    app.background_executor.advance_clock(Duration::from_millis(150));
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            update_kit_window_content(handle, &content, &mut app, |view, _, cx| {
                view.begin_apply(view.mount, cx);
                view.confirm_operation(view.mount, view.confirmation_revision, cx);
                view.revision = view.revision.wrapping_add(1); // stale while freezing
            }).unwrap();
            app.run_until_parked();
            update_kit_window_content(handle, &content, &mut app, |view, _, cx| {
                assert!(!view.confirming);
                assert!(test_runtime.lock().unwrap().receipts.is_empty());
                view.begin_apply(view.mount, cx);
                let revision = view.confirmation_revision;
                view.confirm_operation(view.mount, revision, cx);
                view.confirm_operation(view.mount, revision, cx); // duplicate
            }).unwrap();
            wait(&app, &|| {
                let slot = test_runtime.lock().unwrap();
                slot.busy || !slot.receipts.is_empty()
            });
            update_kit_window_content(handle, &content, &mut app, |view, _, cx| {
                view.retire(); // the operation and journal survive closing the view
                cx.notify();
            }).unwrap();
            wait(&app, &|| {
                let slot = test_runtime.lock().unwrap();
                !slot.busy && !slot.receipts.is_empty()
            });
            let applied = {
                let slot = test_runtime.lock().unwrap();
                assert!(slot.error.is_none(), "{:?}", slot.error);
                assert_eq!(slot.receipts.len(), 1);
                assert_eq!(slot.receipts[0].status(), ReplaceTransactionStatus::Applied);
                slot.receipts[0].clone()
            };
            let id = applied.id().to_owned();
            update_kit_window_content(handle, &content, &mut app, |view, _, cx| {
                let old = view.mount;
                view.open = true;
                view.host_mount = view.owner.attach();
                view.mount.generation += 1;
                view.mount.session_epoch += 1;
                view.begin_restore(old, &id, false, cx);
                assert!(view.confirmation.is_none());
                view.begin_restore(view.mount, &id, true, cx);
                assert!(view.confirmation.is_none());
                view.begin_restore(view.mount, &id, false, cx);
                assert!(view.confirmation.is_some());
                let revision = view.confirmation_revision;
                view.confirm_operation(old, revision, cx);
                assert!(view.confirmation.is_some());
                let original = test_runtime.lock().unwrap().receipts[0].clone();
                let mut changed = serde_json::to_value(&original).unwrap();
                changed["message"] = serde_json::Value::String("changed after review".into());
                test_runtime.lock().unwrap().accept_receipt(serde_json::from_value(changed).unwrap());
                view.confirm_operation(view.mount, revision, cx);
                assert!(!test_runtime.lock().unwrap().busy, "a changed receipt cannot authorize Restore");
                test_runtime.lock().unwrap().accept_receipt(original);
                view.begin_restore(view.mount, &id, false, cx);
                let revision = view.confirmation_revision;
                view.confirm_operation(view.mount, revision, cx);
                view.confirm_operation(view.mount, revision, cx);
            }).unwrap();
            wait(&app, &|| {
                let slot = test_runtime.lock().unwrap();
                !slot.busy && slot.receipts.iter().any(|r| r.id() == id && r.status() == ReplaceTransactionStatus::Restored)
            });
            {
                let mut slot = test_runtime.lock().unwrap();
                slot.merge_loaded_receipts(vec![applied]);
                assert_eq!(slot.receipts[0].status(), ReplaceTransactionStatus::Restored);
            }
            assert_eq!(std::fs::read(temp.path().join("example.txt")).unwrap(), b"needle needle");
        }
        #[cfg(not(windows))]
        let _ = directory;
        shutdown_replace_runtime(&test_runtime);
    }

    #[test]
    fn search_replace_requires_the_exact_enabled_provider_result() {
        let enabled = HashSet::from(["search_replace".to_owned()]);
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let rows =
            search_providers::search_routed(installed.plugins(), " RePlAcE ", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "search_replace");
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(
            " RePlAcE ",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "replace extra",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "replace",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let disabled = HashMap::from([("search_replace".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            "replace",
            &action,
            Some(&enabled),
            Some(&disabled)
        ));
        action.args = Some("untrusted".into());
        assert!(!provider_is_current(
            "replace",
            &action,
            Some(&enabled),
            None
        ));
    }

    #[test]
    fn explicit_scope_and_search_receipts_retire_on_cancel_close_and_reopen() {
        use super::{MountIdentity, Scope, SearchGeneration, SearchReceipt};
        let mut scope = Scope::default();
        assert!(scope.root.is_none() && !scope.recursive);
        assert!(scope.request("needle").is_err());
        assert_eq!(scope.generation, 0);
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 1,
        };
        let generation = SearchGeneration(1);
        let receipt = SearchReceipt { mount, generation };
        assert!(receipt.current(true, mount, Some(generation)));
        assert!(!receipt.current(false, mount, Some(generation)));
        assert!(!receipt.current(true, mount, None));
        assert!(!receipt.current(true, mount, Some(SearchGeneration(2))));
        assert!(!receipt.current(
            true,
            MountIdentity {
                generation: 2,
                session_epoch: 2
            },
            Some(generation)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn literal_preview_keeps_unapproved_crlf_bytes_and_never_retraverses_or_writes() {
        use super::{ExplicitDirectoryRoot, Review, Scope, SearchCoordinator, preview};
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("direct.txt");
        let bytes = b"start Needle end\r\nsecond needle here\r\n";
        std::fs::write(&path, bytes).unwrap();
        std::fs::write(temp.path().join("ignored.log"), bytes).unwrap();
        std::fs::create_dir(temp.path().join("Nested")).unwrap();
        std::fs::write(temp.path().join("Nested/nested.txt"), bytes).unwrap();
        let mut scope = Scope {
            root: Some(ExplicitDirectoryRoot::new(temp.path().to_owned()).unwrap()),
            ..Default::default()
        };
        assert_eq!(scope.generation, 0);
        assert!(scope.request("").is_err());
        let request = scope.request("needle").unwrap();
        assert!(!request.recursive() && !request.pattern().case_sensitive());
        let worker = SearchCoordinator::new().unwrap();
        let ticket = worker.submit(request).unwrap();
        let mount = super::MountIdentity {
            generation: 1,
            session_epoch: 1,
        };
        let rendered_cancel = super::SearchReceipt {
            mount,
            generation: ticket.generation(),
        };
        assert!(rendered_cancel.current(true, mount, Some(ticket.generation())));
        let ticket = worker.submit(scope.request("needle").unwrap()).unwrap();
        assert!(!rendered_cancel.current(true, mount, Some(ticket.generation())));
        let start = Instant::now();
        let result = loop {
            if let Some(result) = ticket.try_recv().unwrap() {
                break result;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "search did not complete"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        worker.shutdown().unwrap();
        let mut review = Review::accept(result, ticket.generation()).unwrap();
        assert!(!rendered_cancel.current(true, mount, None));
        assert_eq!(review.result.matched_files().len(), 1);
        let spans = review.result.matched_files()[0].matches();
        assert_eq!(spans.len(), 2);
        let second = spans[1].id().clone();
        review.inspected = Some(0);
        assert!(review.approved.is_empty());
        assert!(!review.approve(0, 0, &second, true));
        assert!(review.approve(0, 1, &second, true));
        assert_eq!(review.inspected, Some(0));
        let candidate = preview(&review.result, &review.approved, "$1".into(), super::ReplacementMode::Literal, 1).unwrap();
        assert_eq!(
            candidate.selected_match_ids(),
            std::slice::from_ref(&second)
        );
        assert_eq!(
            candidate.files()[0].output_bytes().as_ref(),
            b"start Needle end\r\nsecond $1 here\r\n"
        );
        let painted = super::ApplyBasis::capture(1, &candidate);
        assert!(painted == super::ApplyBasis::capture(1, &candidate));
        assert!(painted != super::ApplyBasis::capture(2, &candidate));
        let mut changed_selection = painted.clone();
        changed_selection.selected.clear();
        assert!(painted != changed_selection);
        review.candidate = Some(candidate);
        assert!(review.approve(0, 1, &second, false));
        assert!(review.candidate.is_none() && review.approved.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[cfg(windows)]
    #[test]
    fn search_replace_visible_file_approvals_preserve_hidden_matches() {
        use super::{ExplicitDirectoryRoot, FileSort, Review, Scope, SearchCoordinator, SearchGeneration};
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir().unwrap();
        for (name, contents) in [("a.txt", "needle"), ("b.txt", "needle needle"), ("c.txt", "needle")] {
            std::fs::write(temp.path().join(name), contents).unwrap();
        }
        let mut scope = Scope { root: Some(ExplicitDirectoryRoot::new(temp.path().to_owned()).unwrap()), ..Default::default() };
        let worker = SearchCoordinator::new().unwrap();
        let ticket = worker.submit(scope.request("needle").unwrap()).unwrap();
        let start = Instant::now();
        let result = loop {
            if let Some(result) = ticket.try_recv().unwrap() { break result; }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        };
        worker.shutdown().unwrap();
        let mut review = Review::accept(result, ticket.generation()).unwrap();
        let path_order = review.visible_files("", FileSort::Path);
        let count_order = review.visible_files("", FileSort::MatchCount);
        assert_eq!(count_order[0], path_order[1]);
        review.file = path_order[0];
        review.inspected = Some(0);
        assert!(review.approve_visible(ticket.generation(), &[path_order[0]], true));
        let visible = review.visible_files("B.TXT", FileSort::MatchCount);
        assert_eq!(visible, vec![path_order[1]]);
        assert!(!review.approve_visible(SearchGeneration(ticket.generation().0 + 1), &visible, true));
        assert!(review.approve_visible(ticket.generation(), &visible, true));
        assert_eq!(review.approved.len(), 3);
        assert!(!review.approve_visible(ticket.generation(), &visible, true));
        assert!(review.approve_visible(ticket.generation(), &visible, false));
        assert_eq!(review.approved.len(), 1);
        assert_eq!(review.file, path_order[0]);
        assert_eq!(review.inspected, Some(0));
        let candidate = super::preview(&review.result, &review.approved, "changed".into(),
            super::ReplacementMode::Literal, 1).unwrap();
        assert_eq!(candidate.files().len(), 3);
        let files: Vec<_> = super::confirmation_files(&candidate).collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].original_snapshot().relative_path(), std::path::Path::new("a.txt"));
        let noop = super::preview(&review.result, &review.approved, "needle".into(),
            super::ReplacementMode::Literal, 2).unwrap();
        assert_eq!(super::confirmation_files(&noop).count(), 0);
        for (name, contents) in [("a.txt", "needle"), ("b.txt", "needle needle"), ("c.txt", "needle")] {
            assert_eq!(std::fs::read_to_string(temp.path().join(name)).unwrap(), contents);
        }
    }

    #[cfg(windows)]
    #[test]
    fn search_replace_regex_filters_and_capture_preview_are_checked() {
        use super::{ExplicitDirectoryRoot, ReplacementMode, Review, Scope, SearchCoordinator, SearchFilterSpec, preview};
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("direct.txt");
        std::fs::write(&path, "Needle 42\r\nneedle 7\r\n").unwrap();
        std::fs::write(temp.path().join("excluded.txt"), "Needle 9").unwrap();
        let mut scope = Scope {
            root: Some(ExplicitDirectoryRoot::new(temp.path().to_owned()).unwrap()),
            regex: true,
            case_sensitive: true,
            filters: Some(SearchFilterSpec {
                include_extensions: vec!["txt".into()],
                exclude_paths: vec!["excluded.txt".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(scope.request("[").is_err());
        let request = scope.request(r"Needle (\d+)").unwrap();
        assert!(request.pattern().case_sensitive());
        let worker = SearchCoordinator::new().unwrap();
        let ticket = worker.submit(request).unwrap();
        let start = Instant::now();
        let result = loop {
            if let Some(result) = ticket.try_recv().unwrap() {
                break result;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        };
        worker.shutdown().unwrap();
        let mut review = Review::accept(result, ticket.generation()).unwrap();
        assert_eq!(review.result.matched_files().len(), 1);
        let id = review.result.matched_files()[0].matches()[0].id().clone();
        assert!(review.approve(0, 0, &id, true));
        let candidate = preview(&review.result, &review.approved, "Value $1".into(), ReplacementMode::RustRegexCaptures, 1).unwrap();
        assert_eq!(candidate.files()[0].output_bytes().as_ref(), b"Value 42\r\nneedle 7\r\n");
        assert!(preview(&review.result, &review.approved, "$9".into(), ReplacementMode::RustRegexCaptures, 2).is_err());
        assert!(review.approve(0, 0, &id, false));
        assert!(review.candidate.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), b"Needle 42\r\nneedle 7\r\n");
    }
}
