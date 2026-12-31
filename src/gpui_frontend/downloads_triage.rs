//! Retained Downloads scan and checked review actions.
mod host;
mod jump;
use host::{Presentation, Handoff};
use jump::Paint;
use super::*;
use multi_launcher::downloads_triage::{ExtractionHistory, Row};
use gpui_kit::base::Selectable;
use multi_launcher::{
    downloads_triage::{Category, Origin, Scan, is_zip, scan_profile_with_locations, set_profile_destination, set_profile_root, set_profile_reviewed},
    file_operations::ScanCancellation,
    file_transfer::{DownloadsScanCompletion, EntryKind, EntrySnapshot, TransferLeaf, recheck_source_metadata, rename_downloads_entry},
    platform::app_data::AppDataRoot,
};
use std::time::SystemTime;
use std::collections::BTreeSet;
#[cfg(test)]
use multi_launcher::downloads_triage::scan_profile;
use multi_launcher::file_transfer::{MAX_RECYCLE_SELECTION, RecycleReport, recycle_downloads};
use multi_launcher::batch_rename::ExplicitDirectoryRoot;
use multi_launcher::file_transfer::{compare_downloads_pair, with_downloads_entry_path};

#[derive(Clone, Copy)]
enum EntryAction {
    Open,
    Reveal,
    Compare,
}

fn entry_action_allowed(action: EntryAction, entries: &[EntrySnapshot]) -> bool {
    match action {
        EntryAction::Open | EntryAction::Reveal => entries.len() == 1,
        EntryAction::Compare => entries.len() == 2
            && entries.iter().all(|entry| entry.metadata().kind == EntryKind::File)
            && entries[0].identity() != entries[1].identity()
            && entries[0].metadata().byte_len.is_some()
            && entries[0].metadata().byte_len == entries[1].metadata().byte_len,
    }
}

const PAGE_SIZE: usize = 100;
const RECYCLE_PAGE_SIZE: usize = 50;

struct RecycleConfirmation {
    generation: u64,
    revision: u64,
    entries: Vec<EntrySnapshot>,
    host: NativeWindow,
    page: usize,
}

#[derive(Clone)]
struct ReviewReceipt {
    owner: EntityId,
    generation: u64,
    revision: u64,
    entries: Vec<EntrySnapshot>,
}

enum DownloadsMutation {
    Suggestion(PathBuf),
    Rename(EntrySnapshot, TransferLeaf),
    Review(Vec<EntrySnapshot>, bool),
}

#[derive(Clone, Copy)]
enum FolderChoice {
    Root,
    Suggestion,
}

fn take_picker_result(
    active: &mut Option<Arc<AtomicBool>>,
    lease: &Arc<AtomicBool>,
    current: bool,
    result: Option<PathBuf>,
) -> Option<PathBuf> {
    if !active.as_ref().is_some_and(|token| Arc::ptr_eq(token, lease)) { return None; }
    *active = None;
    result.filter(|_| current && lease.load(Ordering::Acquire))
}

fn recycle_page_count(count: usize) -> Option<usize> {
    (1..=MAX_RECYCLE_SELECTION)
        .contains(&count)
        .then(|| count.div_ceil(RECYCLE_PAGE_SIZE))
}

fn restored_selection(scan: &Scan, entries: &[EntrySnapshot]) -> BTreeSet<usize> {
    let expected: std::collections::HashMap<_, _> = entries.iter()
        .map(|entry| (entry.path(), entry)).collect();
    scan.rows().iter().enumerate().filter_map(|(index, row)| {
        expected.get(&row.entry().path())
            .is_some_and(|entry| *entry == row.entry()).then_some(index)
    }).collect()
}

impl RecycleConfirmation {
    fn is_current(
        &self,
        open: bool,
        generation: u64,
        revision: u64,
        host: Option<NativeWindow>,
        entries: Option<&[EntrySnapshot]>,
    ) -> bool {
        open && self.generation == generation && self.revision == revision
            && host == Some(self.host) && entries == Some(self.entries.as_slice())
    }
}

fn current_row(
    open: bool,
    generation: u64,
    row_generation: u64,
    index: usize,
    visible: impl IntoIterator<Item = usize>,
) -> bool {
    open && generation == row_generation && visible.into_iter().any(|item| item == index)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Unreviewed,
    Reviewed,
    Incomplete,
    Large,
    Installer,
    Archive,
    SameSize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Group {
    #[default]
    Type,
    Modified,
    Size,
    Origin,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RowSort {
    #[default]
    Name,
    Modified,
    Size,
}

fn group_label(row: &multi_launcher::downloads_triage::Row, group: Group, now: Option<i64>) -> String {
    match group {
        Group::Type => format!("{:?}", row.category()),
        Group::Modified => {
            let modified = row.entry().metadata().modified;
            match now.and_then(|n| n.checked_sub(modified)).filter(|age| modified > 0 && *age >= 0) {
                Some(age) if age < 86_400 * 10_000_000_i64 => "Last 24 hours".into(),
                Some(age) if age < 7 * 86_400 * 10_000_000_i64 => "Last 7 days".into(),
                Some(age) if age < 30 * 86_400 * 10_000_000_i64 => "Last 30 days".into(),
                Some(_) => "Older".into(),
                None => "Age unknown".into(),
            }
        }
        Group::Size => match row.entry().metadata().byte_len {
            None => "Folders".into(),
            Some(n) if n >= 100 * 1024 * 1024 => "100 MiB or more".into(),
            Some(_) => "Under 100 MiB".into(),
        },
        Group::Origin => match row.origin() {
            Origin::Unknown => "Origin unknown".into(),
            Origin::WebHost(host) => host.clone(),
        },
    }
}

fn review_date(ticks: i64) -> String {
    chrono::DateTime::from_timestamp(ticks / 10_000_000 - 11_644_473_600, 0)
        .map(|date| date.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "Unknown".into())
}

fn review_metadata(row: &Row) -> String {
    let meta = row.entry().metadata();
    format!("Created: {} · Modified: {} · Size: {} · {}",
        review_date(meta.created), review_date(meta.modified),
        meta.byte_len.map_or_else(|| "—".into(), |n| format!("{n} bytes")),
        if row.reviewed() { "Reviewed" } else { "Not reviewed" })
}

fn review_flags(row: &Row, verified: bool) -> String {
    let mut labels = Vec::new();
    if row.incomplete() { labels.push("Possibly incomplete"); }
    if row.large() { labels.push("Large (100 MiB+)"); }
    if row.older_installer() { labels.push("Installer older than 30 days"); }
    if verified {
        labels.push("Verified duplicate content");
    } else if row.suspected_same_size() {
        labels.push("Same-size suspect (not verified)");
    }
    if row.category() == Category::Archive { labels.push("Archive"); }
    match row.extraction() {
        Some(ExtractionHistory::Full) => labels.push("Previously fully extracted"),
        Some(ExtractionHistory::Selection) => labels.push("Previously extracted selection"),
        None => {}
    }
    labels.join(" · ")
}

fn visible_rows(
    scan: &Scan, filter: Filter, group: Group, sort: RowSort, query: &str, now: Option<i64>,
) -> Vec<(String, usize)> {
    let query = query.to_lowercase();
    let mut rows: Vec<_> = scan.rows().iter().enumerate().filter(|(_, row)| {
        let matches = match filter {
            Filter::All => true,
            Filter::Unreviewed => !row.reviewed(),
            Filter::Reviewed => row.reviewed(),
            Filter::Incomplete => row.incomplete(),
            Filter::Large => row.large(),
            Filter::Installer => row.older_installer(),
            Filter::Archive => row.category() == Category::Archive,
            Filter::SameSize => row.suspected_same_size(),
        };
        matches && row.entry().leaf().as_os_str().to_string_lossy().to_lowercase().contains(&query)
    }).map(|(index, row)| (group_label(row, group, now), index)).collect();
    rows.sort_by(|(a_group, a), (b_group, b)| {
        let a = scan.rows()[*a].entry();
        let b = scan.rows()[*b].entry();
        let order = match sort {
            RowSort::Name => std::cmp::Ordering::Equal,
            RowSort::Modified => b.metadata().modified.cmp(&a.metadata().modified),
            RowSort::Size => b.metadata().byte_len.cmp(&a.metadata().byte_len),
        };
        a_group.cmp(b_group).then(order)
            .then_with(|| a.leaf().as_os_str().cmp(b.leaf().as_os_str()))
    });
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InspectReceipt {
    pub owner: EntityId,
    pub generation: u64,
    pub revision: u64,
    pub index: usize,
    pub entry: EntrySnapshot,
}

pub(super) struct DirectoryOrigin {
    pub(super) receipt: InspectReceipt,
    pub(super) source: InspectSource,
    pub(super) target: ExplicitDirectoryRoot,
    pub(super) fresh: bool,
}

pub(super) struct InspectSource {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) native: NativeWindow,
    pub(super) root_revision: u64,
    pub(super) popout: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum InspectTarget {
    Hash(PathBuf),
    FolderSize(ExplicitDirectoryRoot),
}

fn checked_target(entry: &EntrySnapshot, cancel: &ScanCancellation) -> Result<InspectTarget, String> {
    recheck_source_metadata(entry, cancel).map_err(|error| error.to_string())?;
    match entry.metadata().kind {
        EntryKind::File => Ok(InspectTarget::Hash(entry.path())),
        EntryKind::Directory => ExplicitDirectoryRoot::new(entry.path())
            .map(InspectTarget::FolderSize)
            .map_err(|_| "Invalid folder path.".into()),
    }
}

fn inspect_modal_clear(window: &mut Window, cx: &mut App) -> bool {
    if window.has_active_dialog(cx) || window.has_active_prompt() { return false; }
    let contexts = window.context_stack();
    !context_stack_has_primary(&contexts, "PopupMenu")
        && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
}

fn inspect_selection_current(
    open: bool,
    generation: u64,
    revision: u64,
    selected: Option<usize>,
    expected_generation: u64,
    expected_revision: u64,
    index: usize,
) -> bool {
    open && generation == expected_generation && revision == expected_revision
        && selected == Some(index)
}

pub(super) struct DownloadsTriageView {
    pub open: bool,
    presentation: Presentation,
    root: WeakEntity<RootWindow>,
    profile: AppDataRoot,
    admission: Arc<RestartAdmission>,
    focus: FocusHandle,
    refresh_focus: FocusHandle,
    inspect_focus: FocusHandle,
    zip_focus: FocusHandle,
    selection_revision: u64,
    inspect_owner: utility_mount::MountOwner,
    inspect_cancel: Option<ScanCancellation>,
    inspect_error: Option<String>,
    zip_error: Option<String>,
    generation: u64,
    cancellation: Option<ScanCancellation>,
    changing_root: bool,
    scan: Option<Arc<Scan>>,
    // Indices belong to this immutable scan only. Retire them with the scan.
    verified_pairs: BTreeSet<(usize, usize)>,
    proposed_root: Option<PathBuf>,
    suggestion: Option<PathBuf>,
    status: String,
    selected: Option<usize>,
    recycle_selected: BTreeSet<usize>,
    recycle_confirmation: Option<RecycleConfirmation>,
    page: usize,
    skipped_page: usize,
    scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    jump: Paint,
    search: Option<Entity<InputState>>,
    _search_subscription: Option<Subscription>,
    query_text: String,
    filter: Filter,
    group: Group,
    sort: RowSort,
    picker: Option<Arc<AtomicBool>>,
    preferences_write: Arc<std::sync::Mutex<()>>,
    mutation: Option<ScanCancellation>,
    rename_edit: Option<(InspectReceipt, Entity<InputState>)>,
    restore_selection: Vec<EntrySnapshot>,
    mutation_notice: Option<String>,
    now: Option<i64>,
}

impl DownloadsTriageView {
    fn apply_locations(&mut self, locations: multi_launcher::downloads_triage::ProfileScan) -> anyhow::Result<Scan> {
        self.proposed_root = locations.proposed_root;
        self.suggestion = locations.suggested_destination;
        locations.scan
    }

    pub fn new(
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        profile: AppDataRoot,
    ) -> Self {
        Self {
            open: false,
            presentation: Presentation::default(),
            root,
            profile,
            admission,
            focus: cx.focus_handle(),
            refresh_focus: cx.focus_handle(),
            inspect_focus: cx.focus_handle(),
            zip_focus: cx.focus_handle(),
            selection_revision: 0,
            inspect_owner: utility_mount::MountOwner::default(),
            inspect_cancel: None,
            inspect_error: None,
            zip_error: None,
            generation: 0,
            cancellation: None,
            changing_root: false,
            scan: None,
            verified_pairs: BTreeSet::new(),
            proposed_root: None,
            suggestion: None,
            status: String::new(),
            selected: None,
            recycle_selected: BTreeSet::new(),
            recycle_confirmation: None,
            page: 0,
            skipped_page: 0,
            scroll: ScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
            jump: Paint::default(),
            search: None,
            _search_subscription: None,
            query_text: String::new(),
            filter: Filter::default(),
            group: Group::default(),
            sort: RowSort::default(),
            picker: None,
            preferences_write: Arc::new(std::sync::Mutex::new(())),
            mutation: None,
            rename_edit: None,
            restore_selection: Vec::new(),
            mutation_notice: None,
            now: None,
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            // A new dialog session starts with the stock view defaults. Refresh
            // and host transfers retain the current session's view settings.
            self.query_text.clear();
            self.filter = Filter::default();
            self.group = Group::default();
            self.sort = RowSort::default();
            self.set_page(0);
            self.skipped_page = 0;
            self.body_scroll.set_offset(point(px(0.0), px(0.0)));
            self.presentation.attach(window);
            self.bind_search(None, window, cx);
            self.open = true;
            self.refresh(cx);
        }
        self.focus_host(window, cx);
        cx.notify();
    }

    fn bind_search(&mut self, existing: Option<Entity<InputState>>, window: &mut Window, cx: &mut Context<Self>) {
        let search = existing.unwrap_or_else(|| cx.new(|cx| InputState::new(window, cx).default_value(self.query_text.clone())));
        let mount = self.presentation.mount.clone();
        self._search_subscription = Some(cx.subscribe(&search, move |view: &mut Self, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && mount.is_current()
                && !view.presentation.rehosting && view.search.as_ref() == Some(&input) {
                view.query_text = input.read(cx).value().to_string();
                view.set_page(0);
                cx.notify();
            }
        }));
        self.search = Some(search);
    }

    fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancellation.is_some() {
            self.focus.focus(window, cx);
        } else {
            self.refresh_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && self.presentation.host == Some(window.window_handle()) && self.focus.contains_focused(window, cx)
    }

    fn retire_inspect(&mut self) {
        self.rename_edit = None;
        self.recycle_confirmation = None;
        self.inspect_owner.retire();
        self.selection_revision = self.selection_revision.wrapping_add(1).max(1);
        self.inspect_error = None;
        self.zip_error = None;
        if let Some(cancel) = self.inspect_cancel.take() {
            cancel.cancel();
        }
    }

    fn receipt(&self, owner: EntityId) -> Option<InspectReceipt> {
        if self.mutation.is_some() || self.recycle_selected.len() != 1 {
            return None;
        }
        let index = self.selected?;
        if !self.recycle_selected.contains(&index) { return None; }
        if !self.open { return None; }
        let entry = self.scan.as_ref()?.rows().get(index)?.entry();
        Some(InspectReceipt {
            owner,
            generation: self.generation,
            revision: self.selection_revision,
            index,
            entry: entry.clone(),
        })
    }

    pub fn receipt_is_current(&self, receipt: &InspectReceipt, owner: EntityId) -> bool {
        self.mutation.is_none() && self.recycle_selected.len() == 1
            && self.recycle_selected.contains(&receipt.index) && receipt.owner == owner
            && inspect_selection_current(
                self.open,
                self.generation,
                self.selection_revision,
                self.selected,
                receipt.generation,
                receipt.revision,
                receipt.index,
            )
            && self
                .scan
                .as_ref()
                .and_then(|scan| scan.rows().get(receipt.index))
                .is_some_and(|row| row.entry() == &receipt.entry)
    }

    pub fn inspect_is_focused(&self, window: &Window) -> bool {
        self.inspect_focus.is_focused(window)
    }

    pub fn restore_receipt_focus(
        &self,
        receipt: &InspectReceipt,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.receipt_is_current(receipt, owner) || self.presentation.host != Some(window.window_handle()) {
            return false;
        }
        self.inspect_focus.focus(window, cx);
        true
    }

    pub fn finish_inspect(
        &mut self,
        receipt: &InspectReceipt,
        owner: EntityId,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.receipt_is_current(receipt, owner) || self.inspect_cancel.is_none() {
            return false;
        }
        self.inspect_cancel = None;
        cx.notify();
        true
    }

    pub fn report_inspect_error(&mut self, error: String, cx: &mut Context<Self>) {
        let kind = self.receipt(cx.entity_id()).map_or("file", |receipt| match receipt.entry.metadata().kind {
            EntryKind::Directory => "folder",
            EntryKind::File => "file",
        });
        self.inspect_error = Some(format!("Could not inspect {kind}: {error}"));
        cx.notify();
    }

    fn inspect(&mut self, receipt: InspectReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect_cancel.is_some()
            || !window.is_window_active()
            || !inspect_modal_clear(window, cx)
            || !self.receipt_is_current(&receipt, cx.entity_id())
        {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(native) = self.current_native(state, window) else { return; };
        let popout = self.presentation.popout;
        let host = window.window_handle();
        let issued = InspectSource { popout,
            mount: self.inspect_owner.attach(), host, native,
            root_revision: state.root_visibility.request_revision.load(Ordering::Acquire),
        };
        self.inspect_error = None;
        self.inspect_focus.focus(window, cx);
        let cancellation = ScanCancellation::new();
        let worker_cancel = cancellation.clone();
        self.inspect_cancel = Some(cancellation);
        let entry = receipt.entry.clone();
        let task = cx.background_executor().spawn(async move {
            let result = checked_target(&entry, &worker_cancel);
            (result, permit)
        });
        let root = self.root.clone();
        let source = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (result, permit) = task.await;
            let handle = issued.host;
            let Some(root_view) = root.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(handle, &root_view, cx, |root, window, cx| {
                root.finish_downloads_inspect(source, receipt, issued, result, permit, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn extract_zip(&mut self, receipt: InspectReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect_cancel.is_some() || !window.is_window_active() || window.has_active_dialog(cx)
            || !self.receipt_is_current(&receipt, cx.entity_id()) || !is_zip(&receipt.entry)
        {
            return;
        }
        self.zip_error = None;
        self.zip_focus.focus(window, cx);
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.open_zip_from_triage(receipt, window, cx));
        });
        cx.notify();
    }

    fn entry_action(
        &mut self,
        receipt: ReviewReceipt,
        action: EntryAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inspect_cancel.is_some() || self.cancellation.is_some() || self.picker.is_some()
            || self.rename_edit.is_some() || self.recycle_confirmation.is_some()
            || !self.review_is_current(&receipt, cx.entity_id())
            || !window.is_window_active() || !inspect_modal_clear(window, cx)
        { return; }
        let entries = &receipt.entries;
        if !entry_action_allowed(action, entries) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(native) = self.current_native(state, window) else { return; };
        let popout = self.presentation.popout;
        let host = window.window_handle();
        let revision = state.root_visibility.request_revision.load(Ordering::Acquire);
        let visibility = state.root_visibility.clone();

        let mount = self.inspect_owner.attach();
        let cancel = ScanCancellation::new();
        self.inspect_cancel = Some(cancel.clone());
        self.inspect_error = None;
        self.inspect_focus.focus(window, cx);
        let worker_cancel = cancel.clone();
        let worker_mount = mount.clone();
        let admission = self.admission.clone();
        let worker_visibility = visibility.clone();
        let entries = receipt.entries.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || !worker_cancel.is_cancelled() && worker_mount.is_current()
                && !admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&worker_visibility, revision, Some(native), popout);
            let result = (|| -> anyhow::Result<(String, Option<bool>)> {
                anyhow::ensure!(current(), "Selection changed.");
                match action {
                    EntryAction::Open | EntryAction::Reveal => {
                        with_downloads_entry_path(&entries[0], &worker_cancel, |path| {
                            anyhow::ensure!(current(), "Selection changed.");
                            match action {
                                EntryAction::Open => multi_launcher::file_search::actions::open_path(path),
                                _ => multi_launcher::file_search::actions::reveal_path(path),
                            }
                        })?;
                        Ok(("Requested Windows action.".into(), None))
                    }
                    EntryAction::Compare => {
                        let identical = compare_downloads_pair(&entries[0], &entries[1], &worker_cancel)?;
                        Ok((format!("{} and {} {}.", entries[0].leaf().as_os_str().to_string_lossy(),
                            entries[1].leaf().as_os_str().to_string_lossy(),
                            if identical { "are identical" } else { "differ" }), Some(identical)))
                    }
                }
            })();
            result.map_err(|error| error.to_string())
        });
        let view = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = view.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !mount.is_current() || cancel.is_cancelled() { return; }
                view.inspect_cancel = None;
                if !view.review_is_current(&receipt, cx.entity_id()) {
                    cx.notify();
                    return;
                }
                let host_current = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    view.presentation.tracks(root, host, native)
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(&root.root_visibility, revision, Some(native), popout)
                });
                if host_current && checked_native_window(window).ok().flatten() == Some(native)
                    && window.is_window_active() && view.inspect_focus.is_focused(window) {
                    view.inspect_error = Some(match result {
                        Ok((message, identical)) => {
                            if let Some(identical) = identical {
                                view.record_comparison(&receipt, cx.entity_id(), identical);
                            }
                            message
                        }
                        Err(error) => format!("Downloads action failed: {error}"),
                    });
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn transfer_selection(&mut self, receipt: ReviewReceipt, moving: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect_cancel.is_some() || self.cancellation.is_some() || self.picker.is_some()
            || self.mutation.is_some() || self.rename_edit.is_some() || self.recycle_confirmation.is_some()
            || receipt.entries.is_empty() || !self.review_is_current(&receipt, cx.entity_id())
            || !window.is_window_active() || !inspect_modal_clear(window, cx)
        { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(native) = self.current_native(state, window) else { return; };
        let popout = self.presentation.popout;
        let host = window.window_handle();
        let revision = state.root_visibility.request_revision.load(Ordering::Acquire);

        let mount = self.inspect_owner.attach();
        let cancel = ScanCancellation::new();
        self.inspect_cancel = Some(cancel.clone());
        self.inspect_error = None;
        self.inspect_focus.focus(window, cx);
        let worker_cancel = cancel.clone();
        let worker_mount = mount.clone();
        let entries = receipt.entries.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            for entry in &entries {
                anyhow::ensure!(worker_mount.is_current() && !worker_cancel.is_cancelled(), "Selection changed.");
                with_downloads_entry_path(entry, &worker_cancel, |_| Ok(()))?;
            }
            Ok::<_, anyhow::Error>(())
        });
        let source = cx.entity().downgrade();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let result = task.await;

            let Some(source) = source.upgrade() else { return; };
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !mount.is_current() || cancel.is_cancelled() { return; }
                let current = root.downloads_triage.as_ref().is_some_and(|view| view.entity_id() == receipt.owner)
                    && source.read(cx).presentation.tracks(root, host, native)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), popout)
                    && window.is_window_active() && inspect_modal_clear(window, cx)
                    && source.read(cx).inspect_focus.is_focused(window)
                    && source.read(cx).review_is_current(&receipt, source.entity_id());
                source.update(cx, |view, cx| { view.inspect_cancel = None; cx.notify(); });
                if !current { return; }
                if popout && result.is_ok() {
                    root.dispatch_downloads_handoff(Handoff::Transfer(receipt, moving), window, cx);
                    return;
                }
                let outcome = result.map_err(|error| error.to_string()).and_then(|()| {
                    let suggestion = source.read(cx).suggestion.clone();
                    root.open_downloads_transfer(receipt.entries.clone(), moving, suggestion, window, cx)
                });
                if let Err(error) = outcome {
                    source.update(cx, |view, cx| { view.inspect_error = Some(error); cx.notify(); });
                }
            });
        }).detach();
        cx.notify();
    }

    fn retire(&mut self) {
        self.changing_root = false;
        self.retire_inspect();
        self.recycle_selected.clear();
        self.generation = self.generation.wrapping_add(1).max(1);
        if let Some(cancel) = self.cancellation.take() {
            cancel.cancel();
        }
        self.scan = None;
        self.verified_pairs.clear();
        self.selected = None;
        self.page = 0;
        self.skipped_page = 0;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
    }

    pub fn shutdown(&mut self) {
        self.open = false;
        self.presentation.retire();
        self._search_subscription = None;
        self.search = None;
        self.restore_selection.clear();
        if let Some(cancel) = &self.mutation {
            cancel.cancel();
        }
        if let Some(picker) = self.picker.take() {
            picker.store(false, Ordering::Release);
        }
        self.retire();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.presentation.rehosting { return; }
        if self.cancel_recycle_before_close(cx) { return; }
        if self.presentation.popout {
            if !self.busy_for_move(cx) {
                window.remove_window();
            }
            return;
        }
        self.shutdown();
        let _ = self.root.update(cx, |root, cx| {
            root.root_scroll
                .scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM);
            root.query.focus_handle(cx).focus(window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn cancel_recycle_before_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.recycle_confirmation.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_with_root(None, cx);
    }

    fn refresh_with_root(&mut self, root: Option<Option<PathBuf>>, cx: &mut Context<Self>) {
        if !self.open || self.cancellation.is_some() || self.picker.is_some() || self.mutation.is_some() {
            return;
        }
        self.retire();
        let Some(permit) = self.admission.admit() else {
            self.status = "Application is closing.".into();
            cx.notify();
            return;
        };
        let cancellation = ScanCancellation::new();
        let worker_cancel = cancellation.clone();
        self.cancellation = Some(cancellation);
        self.changing_root = root.is_some();
        self.status = "Scanning Downloads…".into();
        let generation = self.generation;
        let profile = self.profile.clone();
        let preferences_write = self.preferences_write.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let _write = preferences_write.lock().map_err(|_| anyhow::anyhow!("Downloads preferences are unavailable."))?;
            anyhow::ensure!(!worker_cancel.is_cancelled(), "Downloads scan cancelled.");
            let change = match root {
                Some(root) => set_profile_root(&profile, root.as_deref()),
                None => Ok(()),
            };
            let locations = scan_profile_with_locations(&profile, &worker_cancel, SystemTime::now());
            Ok::<_, anyhow::Error>((change, locations))
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |this, cx| {
                if !this.open || this.generation != generation || this.admission.is_fenced() {
                    return;
                }
                this.cancellation = None;
                this.changing_root = false;
                let (change, result) = match result {
                    Ok((change, Ok(locations))) => {
                        (change, this.apply_locations(locations))
                    }
                    Ok((change, Err(error))) => {
                        this.proposed_root = None;
                        this.suggestion = None;
                        (change, Err(error))
                    }
                    Err(error) => {
                        this.proposed_root = None;
                        this.suggestion = None;
                        (Ok(()), Err(error))
                    }
                };
                match result {
                    Ok(scan) => {
                        this.recycle_selected = restored_selection(&scan, &std::mem::take(&mut this.restore_selection));
                        this.selected = if this.recycle_selected.len() == 1 {
                            this.recycle_selected.first().copied()
                        } else { None };
                        let completion = match scan.completion() {
                            DownloadsScanCompletion::Complete => "Complete".to_owned(),
                            DownloadsScanCompletion::Limited => "Limited".to_owned(),
                            DownloadsScanCompletion::Cancelled => "Cancelled".to_owned(),
                            DownloadsScanCompletion::Io(error) => format!("I/O error: {error}"),
                        };
                        this.status = format!(
                            "{completion} · {} entries · {} skipped",
                            scan.rows().len(),
                            scan.skipped().len()
                        );
                        if let Some(error) = scan.history_error() {
                            this.status.push_str(&format!(" · Could not read prior ZIP extraction records ({error})."));
                        }
                        this.scan = Some(Arc::new(scan));
                        this.now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
                            .and_then(|d| d.as_secs().checked_add(11_644_473_600))
                            .and_then(|s| s.checked_mul(10_000_000))
                            .and_then(|n| i64::try_from(n).ok());
                    }
                    Err(error) => {
                        this.restore_selection.clear();
                        this.status = format!("Scan failed: {error:#}");
                    }
                }
                if let Err(error) = change {
                    this.status = format!("Could not change Downloads location: {error:#}. {}", this.status);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selected_entries(&self) -> Option<Vec<EntrySnapshot>> {
        if !self.open || self.recycle_selected.is_empty() { return None; }
        let scan = self.scan.as_ref()?;
        self.recycle_selected.iter()
            .map(|index| scan.rows().get(*index).map(|row| row.entry().clone()))
            .collect()
    }

    fn recycle_entries(&self) -> Option<Vec<EntrySnapshot>> {
        recycle_page_count(self.recycle_selected.len())?;
        self.selected_entries()
    }

    fn review_receipt(&self, owner: EntityId) -> Option<ReviewReceipt> {
        if self.mutation.is_some() { return None; }
        Some(ReviewReceipt {
            owner, generation: self.generation, revision: self.selection_revision,
            entries: self.selected_entries()?,
        })
    }

    fn review_is_current(&self, receipt: &ReviewReceipt, owner: EntityId) -> bool {
        receipt.owner == owner && receipt.generation == self.generation
            && receipt.revision == self.selection_revision
            && self.selected_entries().as_deref() == Some(receipt.entries.as_slice())
    }

    fn record_comparison(&mut self, receipt: &ReviewReceipt, owner: EntityId, identical: bool) {
        if !self.review_is_current(receipt, owner)
            || !entry_action_allowed(EntryAction::Compare, &receipt.entries)
        { return; }
        let mut indices = self.recycle_selected.iter().copied();
        if let (Some(a), Some(b)) = (indices.next(), indices.next()) {
            if identical {
                self.verified_pairs.insert((a, b));
            } else {
                self.verified_pairs.remove(&(a, b));
            }
        }
    }

    fn toggle_recycle(&mut self, index: usize, generation: u64, cx: &mut Context<Self>) {
        if self.mutation.is_some() || !current_row(self.open, self.generation, generation, index, self.visible()) {
            return;
        }
        self.retire_inspect();
        if !self.recycle_selected.remove(&index) {
            self.recycle_selected.insert(index);
        }
        self.selected = if self.recycle_selected.len() == 1 {
            self.recycle_selected.first().copied()
        } else { None };
        cx.notify();
    }

    fn select_row(&mut self, index: usize, generation: u64, cx: &mut Context<Self>) {
        if self.mutation.is_some() || !current_row(self.open, self.generation, generation, index, self.visible()) {
            return;
        }
        if self.recycle_selected.len() == 1 && self.recycle_selected.contains(&index) { return; }
        self.retire_inspect();
        self.recycle_selected.clear();
        self.recycle_selected.insert(index);
        self.selected = Some(index);
        cx.notify();
    }

    fn review_recycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation.is_some() || self.cancellation.is_some() || self.picker.is_some()
            || self.inspect_cancel.is_some()
            || !window.is_window_active() || !inspect_modal_clear(window, cx)
        {
            return;
        }
        let Ok(Some(host)) = checked_native_window(window) else { return; };
        let Some(entries) = self.recycle_entries() else { return; };
        self.selection_revision = self.selection_revision.wrapping_add(1).max(1);
        self.recycle_confirmation = Some(RecycleConfirmation {
            generation: self.generation,
            revision: self.selection_revision,
            entries,
            host,
            page: 0,
        });
        cx.notify();
    }

    fn confirm_recycle(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || !inspect_modal_clear(window, cx)
            || self.mutation.is_some() || self.cancellation.is_some() || self.picker.is_some()
        {
            return;
        }
        if !self.recycle_confirmation.as_ref().is_some_and(|current| current.revision == revision) {
            return;
        }
        let Some(confirmation) = self.recycle_confirmation.take() else { return; };
        let entries = self.recycle_entries();
        if !confirmation.is_current(self.open, self.generation, self.selection_revision,
            checked_native_window(window).ok().flatten(), entries.as_deref()) {
            cx.notify();
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let cancellation = ScanCancellation::new();
        let worker_cancel = cancellation.clone();
        self.mutation = Some(cancellation);
        self.retire_inspect();
        self.mutation_notice = None;
        self.status = "Sending selected items to Recycle Bin…".into();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            recycle_downloads(&confirmation.entries, confirmation.host.identity.hwnd, &worker_cancel)
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result: anyhow::Result<RecycleReport> = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.mutation = None;
                view.mutation_notice = Some(match result {
                    Ok(report) => {
                        let mut notice = format!("Recycled {} of {} attempted items.{}", report.recycled, report.attempted,
                            if report.stopped { " Operation stopped." } else { "" });
                        for (path, issue) in report.issues {
                            notice.push_str(&format!("\n{}: {issue}", path.display()));
                        }
                        notice
                    }
                    Err(error) => format!("Recycle Bin request failed: {error:#}. Refresh to check the folder."),
                });
                if view.open { view.refresh(cx); }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn run_mutation(
        &mut self,
        mutation: DownloadsMutation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match &mutation {
            DownloadsMutation::Rename(entry, _) => self.selected_entries().is_some_and(|entries| entries.as_slice() == std::slice::from_ref(entry)),
            DownloadsMutation::Review(_, _) | DownloadsMutation::Suggestion(_) => false,
        };
        if !current { return; }
        self.start_mutation(mutation, window, cx);
    }

    fn run_review(&mut self, receipt: ReviewReceipt, reviewed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.review_is_current(&receipt, cx.entity_id()) { return; }
        self.start_mutation(DownloadsMutation::Review(receipt.entries, reviewed), window, cx);
    }

    fn start_mutation(&mut self, mutation: DownloadsMutation, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || window.has_active_dialog(cx)
            || self.mutation.is_some() || self.cancellation.is_some() || self.picker.is_some()
            || self.inspect_cancel.is_some() || window.has_active_prompt()
        {
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let cancellation = ScanCancellation::new();
        let worker_cancel = cancellation.clone();
        self.mutation = Some(cancellation);
        self.retire_inspect();
        self.mutation_notice = None;
        self.status = "Updating Downloads…".into();
        let profile = self.profile.clone();
        let write = self.preferences_write.clone();
        let suggestion = match &mutation {
            DownloadsMutation::Suggestion(path) => Some(path.clone()),
            _ => None,
        };
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let _write = write.lock().map_err(|_| anyhow::anyhow!("Downloads preferences are unavailable."))?;
            match mutation {
            DownloadsMutation::Suggestion(path) => {
                set_profile_destination(&profile, &path, &worker_cancel)?;
                Ok(("Saved destination suggestion.".to_owned(), Vec::new()))
            }
            DownloadsMutation::Rename(entry, leaf) => {
                let path = rename_downloads_entry(&entry, &leaf, &worker_cancel)?;
                Ok((format!("Renamed to {}.", path.display()), Vec::new()))
            }
            DownloadsMutation::Review(entries, reviewed) => {
                set_profile_reviewed(&profile, &entries, reviewed, &worker_cancel)?;
                Ok((if reviewed { "Marked reviewed." } else { "Marked unreviewed." }.to_owned(), entries))
            }
            }
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result: anyhow::Result<(String, Vec<EntrySnapshot>)> = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.mutation = None;
                if let Some(path) = suggestion {
                    if !view.accepts_generation(generation) {
                        if view.open { view.refresh(cx); }
                        return;
                    }
                    // This preference does not change source observations or selection.
                    view.status = match result {
                        Ok((notice, _)) => { view.suggestion = Some(path); notice }
                        Err(error) => format!("Could not save destination suggestion: {error:#}"),
                    };
                    cx.notify();
                    return;
                }
                match result {
                    Ok((notice, entries)) => {
                        view.mutation_notice = Some(notice);
                        if view.open { view.restore_selection = entries; }
                        else { view.restore_selection.clear(); }
                    }
                    Err(error) => {
                        view.mutation_notice = Some(format!("Downloads update failed: {error:#}. Refresh to check the current folder."));
                        view.restore_selection.clear();
                    }
                }
                if view.open {
                    view.refresh(cx);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn begin_rename(&mut self, receipt: InspectReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation.is_some() || self.picker.is_some() || self.cancellation.is_some()
            || self.inspect_cancel.is_some()
            || !self.receipt_is_current(&receipt, cx.entity_id())
        {
            return;
        }
        let initial = receipt.entry.leaf().as_os_str().to_string_lossy().into_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        self.rename_edit = Some((receipt, input));
        cx.notify();
    }

    fn confirm_rename(
        &mut self,
        receipt: InspectReceipt,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.rename_edit.as_ref().is_some_and(|(_, current)| current.entity_id() == input.entity_id())
            || !self.receipt_is_current(&receipt, cx.entity_id())
        {
            return;
        }
        let name = input.read(cx).value().to_string();
        match TransferLeaf::new(std::ffi::OsStr::new(&name)) {
            Ok(leaf) if self.receipt_is_current(&receipt, cx.entity_id()) =>
                self.run_mutation(DownloadsMutation::Rename(receipt.entry, leaf), window, cx),
            Ok(_) => {},
            Err(error) => {
                self.mutation_notice = Some(format!("Invalid name: {error}"));
                cx.notify();
            }
        }
    }

    fn cancel_rename(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        if self.rename_edit.as_ref().is_some_and(|(_, current)| current.entity_id() == input.entity_id()) {
            self.rename_edit = None;
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.mutation {
            cancel.cancel();
            self.status = "Cancellation requested. Checking the operation outcome…".into();
            cx.notify();
        } else if self.cancellation.is_some() {
            self.retire();
            self.status = "Downloads scan cancelled.".into();
            cx.notify();
        }
    }

    fn choose_folder(&mut self, choice: FolderChoice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.picker.is_some() || self.cancellation.is_some() || self.mutation.is_some()
            || self.inspect_cancel.is_some() || self.rename_edit.is_some() || self.recycle_confirmation.is_some()
            || !inspect_modal_clear(window, cx) {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else {
            self.status = "Activate Downloads Triage before choosing a folder.".into();
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let popout = self.presentation.popout;
        if self.current_native(root, window) != Some(native) {
            return;
        }
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&visibility, revision, Some(native), popout) {
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        self.picker = Some(lease.clone());
        let generation = self.generation;
        let worker_lease = lease.clone();
        let admission = self.admission.clone();
        let worker_visibility = visibility.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_lease.load(Ordering::Acquire) || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&worker_visibility, revision, Some(native), popout)
            {
                return None;
            }
            Some(picker.pick_folder())
        });
        let weak = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await.flatten();
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                let current = view.accepts_generation(generation) && !view.admission.is_fenced()
                    && window.is_window_active() && inspect_modal_clear(window, cx)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout)
                    && view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        view.presentation.tracks(root, host, native)
                            && root.downloads_triage.as_ref().is_some_and(|v| v.entity_id() == cx.entity_id())
                    });
                if let Some(path) = take_picker_result(&mut view.picker, &lease, current, result) {
                    match choice {
                        FolderChoice::Root => view.refresh_with_root(Some(Some(path)), cx),
                        FolderChoice::Suggestion => view.start_mutation(DownloadsMutation::Suggestion(path), window, cx),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn accepts_generation(&self, generation: u64) -> bool {
        self.open && self.generation == generation
    }

    fn rows(&self) -> Vec<(String, usize)> {
        self.scan.as_ref().map_or_else(Vec::new, |scan| {
            visible_rows(scan, self.filter, self.group, self.sort, &self.query_text, self.now)
        })
    }

    fn visible(&self) -> Vec<usize> {
        let start = self.page.saturating_mul(PAGE_SIZE);
        self.rows().into_iter().skip(start).take(PAGE_SIZE).map(|(_, index)| index).collect()
    }

    fn set_page(&mut self, page: usize) {
        self.page = page;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
    }
}

impl Drop for DownloadsTriageView {
    fn drop(&mut self) {
        self.inspect_owner.retire();
        if let Some(cancel) = self.cancellation.take() {
            cancel.cancel();
        }
        if let Some(cancel) = self.inspect_cancel.take() {
            cancel.cancel();
        }
    }
}

impl Render for DownloadsTriageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || self.presentation.host != Some(window.window_handle()) {
            return Empty.into_any_element();
        }
        let generation = self.generation;
        let jump_publisher = self.prepare_jump(window, cx);
        let jump = self.jump.clone();
        let inspect_receipt = self
            .inspect_cancel
            .is_none()
            .then(|| self.receipt(cx.entity_id()))
            .flatten();
        let review_receipt = self.review_receipt(cx.entity_id());
        let can_inspect = inspect_receipt.is_some();
        let can_review = review_receipt.is_some();
        let zip_receipt = inspect_receipt.as_ref().filter(|receipt| is_zip(&receipt.entry)).cloned();
        let can_zip = zip_receipt.is_some();
        let visible = self.rows();
        let count = visible.len();
        let selected_count = self.scan.as_ref().map_or(0, |scan| {
            self.recycle_selected.iter().filter(|&&index| index < scan.rows().len()).count()
        });
        let selected_in_results = visible.iter().filter(|(_, index)| self.recycle_selected.contains(index)).count();
        let hidden_selection_count = selected_count.saturating_sub(selected_in_results);
        let start = self.page.saturating_mul(PAGE_SIZE);
        let end = start.saturating_add(PAGE_SIZE).min(count);
        let root = self.proposed_root.as_ref().map(|path| path.display().to_string());
        let selected = self
            .scan
            .as_ref()
            .and_then(|scan| self.selected.and_then(|i| scan.rows().get(i)))
            .map(|row| row.entry().path().display().to_string());
        let skipped_count = self.scan.as_ref().map_or(0, |scan| scan.skipped().len());
        let skipped_start = self.skipped_page.saturating_mul(PAGE_SIZE);
        let skipped_end = skipped_start.saturating_add(PAGE_SIZE).min(skipped_count);
        let skipped = self
            .scan
            .as_ref()
            .map(|scan| {
                scan.skipped()
                    .iter()
                    .skip(skipped_start)
                    .take(PAGE_SIZE)
                    .map(|item| {
                        format!(
                            "Skipped {}: {}",
                            item.name().to_string_lossy(),
                            item.reason()
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let rows = self
            .scan
            .as_ref()
            .map(|scan| {
                visible.iter()
                    .skip(start)
                    .take(PAGE_SIZE)
                    .enumerate()
                    .map(|(offset, (group, index))| {
                        let index = *index;
                        let row = &scan.rows()[index];
                        let heading = offset == 0 || visible[start + offset - 1].0 != *group;
                        let verified = self.verified_pairs.iter().any(|&(a, b)| a == index || b == index);
                        let flags = review_flags(row, verified);
                        let label = row.entry().path().display().to_string();
                        let button = jump.button(
                                Button::new(SharedString::from(format!(
                                    "downloads-triage-row-{generation}-{index}"
                                )))
                                .accessibility_label(format!("Downloads entry: {label}"))
                                .label(
                                    row.entry()
                                        .leaf()
                                        .as_os_str()
                                        .to_string_lossy()
                                        .into_owned(),
                                )
                                .tab_stop(true)
                                .selected(self.recycle_selected.contains(&index))
                                .on_click(self.host_listener(cx, move |this, _, _, cx| {
                                    this.select_row(index, generation, cx);
                                })),
                                format!("row/{index}/select"),
                                &format!("Select {label}"),
                                101 + (offset as u64) * 2,
                                self.mutation.is_none(),
                                cx,
                            );
                        let marked = self.recycle_selected.contains(&index);
                        let controls = div().flex().items_center().gap_2()
                            .child(jump.button(
                                        Button::new(SharedString::from(format!(
                                            "downloads-recycle-select-{generation}-{index}"
                                        )))
                                        .label(if marked { "✓" } else { "+" })
                                        .accessibility_label(format!(
                                            "Select Downloads entry: {}",
                                            row.entry().path().display()
                                        ))
                                        .selected(marked)
                                        .on_click(
                                            self.host_listener(cx, move |view, _, _, cx| {
                                                view.toggle_recycle(index, generation, cx)
                                            }),
                                        ),
                                        format!("row/{index}/recycle"),
                                        &format!("Select {label}"),
                                        100 + (offset as u64) * 2,
                                        self.mutation.is_none(),
                                        cx,
                                    ))
                            .child(button);
                        div()
                            .id(SharedString::from(format!("downloads-review-row-{generation}-{index}")))
                            .flex_shrink_0().flex().flex_col().gap_1().pb_2()
                            .when(heading, |item| item.child(Label::new(group.clone())))
                            .child(controls)
                            .child(Label::new(review_metadata(row)))
                            .when(!flags.is_empty(), |item| item.child(Label::new(flags)))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        div()
            .id("downloads-triage-pane")
            .key_context("DownloadsTriagePane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .p_3()
            .when(self.presentation.popout, |pane| pane.size_full().overflow_y_scroll().track_scroll(&self.body_scroll))
            .child(Label::new("Downloads Triage"))
            .child(jump.button(
                    Button::new("downloads-presentation")
                        .label(if self.presentation.popout {
                            "Dock"
                        } else {
                            "Pop Out"
                        })
                        .disabled(self.presentation.rehosting || self.busy_for_move(cx))
                        .on_click(self.host_listener(cx, |view, _, window, cx| {
                            view.request_rehost(window, cx)
                        })),
                    "presentation",
                    if self.presentation.popout {
                        "Dock"
                    } else {
                        "Pop Out"
                    },
                    0,
                    !self.presentation.rehosting && !self.busy_for_move(cx),
                    cx,
                ))
            .children(self.presentation.error.clone().map(Label::new))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(jump.button(
                            Button::new("downloads-triage-root")
                                .label("Choose root…")
                                .tab_stop(true)
                                .disabled(
                                    self.picker.is_some()
                                        || self.cancellation.is_some()
                                        || self.mutation.is_some()
                                        || self.inspect_cancel.is_some()
                                        || self.rename_edit.is_some()
                                        || self.recycle_confirmation.is_some(),
                                )
                                .on_click(self.host_listener(cx, |view, _, window, cx| {
                                    view.choose_folder(FolderChoice::Root, window, cx)
                                })),
                            "root",
                            "Choose root…",
                            1,
                            self.picker.is_none()
                                && self.cancellation.is_none()
                                && self.mutation.is_none()
                                && self.inspect_cancel.is_none()
                                && self.rename_edit.is_none()
                                && self.recycle_confirmation.is_none(),
                            cx,
                        ))
                    .child(jump.button(
                            Button::new("downloads-triage-windows-root")
                                .label("Use Windows Downloads")
                                .tab_stop(true)
                                .disabled(
                                    self.picker.is_some()
                                        || self.cancellation.is_some()
                                        || self.mutation.is_some(),
                                )
                                .on_click(self.host_listener(cx, |view, _, _, cx| {
                                    view.refresh_with_root(Some(None), cx)
                                })),
                            "windows-root",
                            "Use Windows Downloads",
                            2,
                            self.picker.is_none()
                                && self.cancellation.is_none()
                                && self.mutation.is_none(),
                            cx,
                        ))
                    .child(
                        jump.fixed_button(
                            Button::new("downloads-triage-refresh")
                                .track_focus(&self.refresh_focus)
                                .tab_stop(true)
                                .label("Refresh")
                                .disabled(
                                    self.cancellation.is_some()
                                        || self.picker.is_some()
                                        || self.mutation.is_some(),
                                )
                                .on_click(
                                    self.host_listener(cx, |this, _, _, cx| this.refresh(cx)),
                                ),
                            "refresh",
                            "Refresh",
                            3,
                            self.cancellation.is_none()
                                && self.picker.is_none()
                                && self.mutation.is_none(),
                            &self.refresh_focus,
                            cx,
                        ),
                    )
                    .child(jump.button(
                            Button::new("downloads-triage-suggestion")
                                .label("Set destination suggestion…")
                                .tab_stop(true)
                                .disabled(
                                    self.picker.is_some()
                                        || self.cancellation.is_some()
                                        || self.mutation.is_some()
                                        || self.inspect_cancel.is_some()
                                        || self.rename_edit.is_some()
                                        || self.recycle_confirmation.is_some(),
                                )
                                .on_click(self.host_listener(cx, |view, _, window, cx| {
                                    view.choose_folder(FolderChoice::Suggestion, window, cx)
                                })),
                            "suggestion",
                            "Set destination suggestion…",
                            4,
                            self.picker.is_none()
                                && self.cancellation.is_none()
                                && self.mutation.is_none()
                                && self.inspect_cancel.is_none()
                                && self.rename_edit.is_none()
                                && self.recycle_confirmation.is_none(),
                            cx,
                        ))
                    .child(
                        jump.button(
                            Button::new("downloads-triage-cancel")
                                .tab_stop(true)
                                .label(if self.mutation.is_some() {
                                    "Cancel update"
                                } else {
                                    "Cancel scan"
                                })
                                .disabled(self.cancellation.is_none() && self.mutation.is_none())
                                .on_click(self.host_listener(cx, |this, _, _, cx| this.cancel(cx))),
                            "cancel",
                            if self.mutation.is_some() {
                                "Cancel update"
                            } else {
                                "Cancel scan"
                            },
                            5,
                            self.cancellation.is_some() || self.mutation.is_some(),
                            cx,
                        ),
                    )
                    .child(
                        jump.fixed_button(
                            Button::new("downloads-triage-inspect")
                                .track_focus(&self.inspect_focus)
                                .tab_stop(true)
                                .label("Inspect")
                                .disabled(inspect_receipt.is_none())
                                .on_click(self.host_listener(cx, {
                                    let receipt = inspect_receipt.clone();
                                    move |this, _, window, cx| {
                                        if let Some(receipt) = receipt.clone() {
                                            this.inspect(receipt, window, cx);
                                        }
                                    }
                                })),
                            "inspect",
                            "Inspect",
                            6,
                            can_inspect,
                            &self.inspect_focus,
                            cx,
                        ),
                    )
                    .child(
                        jump.fixed_button(
                            Button::new("downloads-triage-extract-zip")
                                .track_focus(&self.zip_focus)
                                .tab_stop(true)
                                .label("Extract ZIP…")
                                .disabled(zip_receipt.is_none())
                                .on_click(self.host_listener(cx, move |this, _, window, cx| {
                                    if let Some(receipt) = zip_receipt.clone() {
                                        this.extract_zip(receipt, window, cx);
                                    }
                                })),
                            "extract",
                            "Extract ZIP…",
                            7,
                            can_zip,
                            &self.zip_focus,
                            cx,
                        ),
                    )
                    .child(
                        jump.button(
                            Button::new("downloads-triage-close")
                                .tab_stop(true)
                                .label("Close")
                                .on_click(self.host_listener(cx, |this, _, window, cx| {
                                    this.close(window, cx)
                                })),
                            "close",
                            "Close",
                            8,
                            true,
                            cx,
                        ),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_2()
                    .child(Label::new(if hidden_selection_count == 0 {
                        format!("{selected_count} selected")
                    } else {
                        format!("{selected_count} selected · {hidden_selection_count} outside the current filter or search")
                    }).id("downloads-triage-selection-count"))
                    .children([
                        ("downloads-triage-open", "Open", EntryAction::Open),
                        ("downloads-triage-reveal", "Reveal", EntryAction::Reveal),
                        ("downloads-triage-compare", "Compare", EntryAction::Compare),
                    ].into_iter().map(|(id, label, action)| {
                        let receipt = review_receipt.clone()
                            .filter(|receipt| entry_action_allowed(action, &receipt.entries));
                        let enabled = receipt.is_some() && self.inspect_cancel.is_none() && self.picker.is_none();
                        jump.button(
                                Button::new(id)
                                    .label(label)
                                    .tab_stop(true)
                                    .disabled(
                                        receipt.is_none()
                                            || self.inspect_cancel.is_some()
                                            || self.picker.is_some(),
                                    )
                                    .on_click(self.host_listener(
                                        cx,
                                        move |view, _, window, cx| {
                                            if let Some(receipt) = receipt.clone() {
                                                view.entry_action(receipt, action, window, cx);
                                            }
                                        },
                                    )),
                                id,
                                label,
                                match id {
                                    "downloads-triage-open" => 10,
                                    "downloads-triage-reveal" => 11,
                                    "downloads-triage-compare" => 12,
                                    _ => 14,
                                },
                                enabled,
                                cx,
                            )
                    }))
                    .children([
                        ("downloads-triage-copy", "Copy…", false),
                        ("downloads-triage-move", "Move…", true),
                    ].into_iter().map(|(id, label, moving)| {
                        let receipt = review_receipt.clone().filter(|receipt| !receipt.entries.is_empty());
                        let enabled = receipt.is_some() && self.inspect_cancel.is_none() && self.picker.is_none();
                        jump.button(
                                Button::new(id)
                                    .label(label)
                                    .tab_stop(true)
                                    .disabled(
                                        receipt.is_none()
                                            || self.inspect_cancel.is_some()
                                            || self.picker.is_some(),
                                    )
                                    .on_click(self.host_listener(
                                        cx,
                                        move |view, _, window, cx| {
                                            if let Some(receipt) = receipt.clone() {
                                                view.transfer_selection(
                                                    receipt, moving, window, cx,
                                                );
                                            }
                                        },
                                    )),
                                id,
                                label,
                                if moving { 14 } else { 13 },
                                enabled,
                                cx,
                            )
                    }))
                    .child(jump.button(
                            Button::new("downloads-triage-recycle")
                                .label(format!(
                                    "Recycle selected ({})…",
                                    self.recycle_selected.len()
                                ))
                                .tab_stop(true)
                                .disabled(
                                    self.mutation.is_some()
                                        || self.cancellation.is_some()
                                        || self.picker.is_some()
                                        || self.inspect_cancel.is_some()
                                        || recycle_page_count(self.recycle_selected.len())
                                            .is_none(),
                                )
                                .on_click(self.host_listener(cx, |view, _, window, cx| {
                                    view.review_recycle(window, cx)
                                })),
                            "action/recycle",
                            "Recycle selected…",
                            20,
                            self.mutation.is_none()
                                && self.cancellation.is_none()
                                && self.picker.is_none()
                                && self.inspect_cancel.is_none()
                                && recycle_page_count(self.recycle_selected.len()).is_some(),
                            cx,
                        ))
                    .child(jump.button(
                            Button::new("downloads-triage-reviewed")
                                .label("Mark reviewed")
                                .tab_stop(true)
                                .disabled(review_receipt.is_none() || self.inspect_cancel.is_some())
                                .on_click(self.host_listener(cx, {
                                    let receipt = review_receipt.clone();
                                    move |view, _, window, cx| {
                                        if let Some(receipt) = receipt.clone() {
                                            view.run_review(receipt, true, window, cx);
                                        }
                                    }
                                })),
                            "action/reviewed",
                            "Mark reviewed",
                            21,
                            can_review && self.inspect_cancel.is_none(),
                            cx,
                        ))
                    .child(jump.button(
                            Button::new("downloads-triage-unreviewed")
                                .label("Mark unreviewed")
                                .tab_stop(true)
                                .disabled(review_receipt.is_none() || self.inspect_cancel.is_some())
                                .on_click(self.host_listener(cx, {
                                    let receipt = review_receipt.clone();
                                    move |view, _, window, cx| {
                                        if let Some(receipt) = receipt.clone() {
                                            view.run_review(receipt, false, window, cx);
                                        }
                                    }
                                })),
                            "action/unreviewed",
                            "Mark unreviewed",
                            22,
                            can_review && self.inspect_cancel.is_none(),
                            cx,
                        ))
                    .child(jump.button(
                            Button::new("downloads-triage-rename")
                                .label("Rename…")
                                .tab_stop(true)
                                .disabled(inspect_receipt.is_none() || self.mutation.is_some())
                                .on_click(self.host_listener(cx, {
                                    let receipt = inspect_receipt.clone();
                                    move |view, _, window, cx| {
                                        if let Some(receipt) = receipt.clone() {
                                            view.begin_rename(receipt, window, cx);
                                        }
                                    }
                                })),
                            "action/rename",
                            "Rename…",
                            23,
                            can_inspect && self.mutation.is_none(),
                            cx,
                        ))
            )
            .children(self.recycle_confirmation.as_ref().map(|confirmation| {
                let revision = confirmation.revision;
                let page = confirmation.page;
                let pages = recycle_page_count(confirmation.entries.len()).unwrap_or(1);
                let paths = confirmation.entries.iter().skip(page * RECYCLE_PAGE_SIZE).take(RECYCLE_PAGE_SIZE)
                    .map(|entry| Label::new(entry.path().display().to_string())).collect::<Vec<_>>();
                div().flex().flex_col().gap_2()
                    .child(Label::new(format!("Send {} selected items to Recycle Bin? Page {} of {}",
                        confirmation.entries.len(), page + 1, pages)))
                    .children(paths)
                    .child(div().flex().gap_2()
                        .child(jump.button(
                                    Button::new("downloads-recycle-prev")
                                        .label("Previous")
                                        .disabled(page == 0)
                                        .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                            if let Some(current) = view
                                                .recycle_confirmation
                                                .as_mut()
                                                .filter(|c| c.revision == revision)
                                            {
                                                current.page = current.page.saturating_sub(1);
                                                cx.notify();
                                            }
                                        })),
                                    "recycle/previous",
                                    "Previous",
                                    401,
                                    page > 0,
                                    cx,
                                ))
                        .child(jump.button(
                                    Button::new("downloads-recycle-next")
                                        .label("Next")
                                        .disabled(page + 1 >= pages)
                                        .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                            if let Some(current) = view
                                                .recycle_confirmation
                                                .as_mut()
                                                .filter(|c| c.revision == revision)
                                            {
                                                current.page = (current.page + 1).min(pages - 1);
                                                cx.notify();
                                            }
                                        })),
                                    "recycle/next",
                                    "Next",
                                    402,
                                    page + 1 < pages,
                                    cx,
                                ))
                        .child(jump.button(
                                    Button::new("downloads-recycle-cancel")
                                        .label("Cancel")
                                        .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                            if view
                                                .recycle_confirmation
                                                .as_ref()
                                                .is_some_and(|c| c.revision == revision)
                                            {
                                                view.recycle_confirmation = None;
                                                cx.notify();
                                            }
                                        })),
                                    "recycle/cancel",
                                    "Cancel",
                                    403,
                                    true,
                                    cx,
                                ))
                        .child(jump.button(
                                    Button::new("downloads-recycle-confirm")
                                        .label("Send to Recycle Bin")
                                        .on_click(self.host_listener(
                                            cx,
                                            move |view, _, window, cx| {
                                                view.confirm_recycle(revision, window, cx)
                                            },
                                        )),
                                    "recycle/confirm",
                                    "Send to Recycle Bin",
                                    404,
                                    true,
                                    cx,
                                )))
            }))
            .children(self.rename_edit.as_ref().filter(|_| !self.presentation.rehosting).map(|(receipt, input)| {
                let receipt = receipt.clone();
                let input = input.clone();
                let confirm_input = input.clone();
                let cancel_input = input.clone();
                div().flex().flex_col().gap_2()
                    .child(Label::new(format!("Rename {} to", receipt.entry.path().display())))
                    .child(jump.field(
                                Input::new(&input).aria_label("New name"),
                                &input,
                                "rename",
                                "New name",
                                410,
                                cx,
                            ))
                    .child(jump.button(
                                    Button::new("downloads-triage-confirm-rename")
                                        .label("Confirm rename")
                                        .tab_stop(true)
                                        .on_click(self.host_listener(
                                            cx,
                                            move |view, _, window, cx| {
                                                view.confirm_rename(
                                                    receipt.clone(),
                                                    confirm_input.clone(),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        )),
                                    "rename/confirm",
                                    "Confirm rename",
                                    411,
                                    true,
                                    cx,
                                ))
                    .child(jump.button(
                                    Button::new("downloads-triage-cancel-rename")
                                        .label("Cancel rename")
                                        .tab_stop(true)
                                        .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                            view.cancel_rename(&cancel_input, cx);
                                        })),
                                    "rename/cancel",
                                    "Cancel rename",
                                    412,
                                    true,
                                    cx,
                                ))
            }))
            .child(Label::new(self.status.clone()).id("downloads-triage-status"))
            .children(self.mutation_notice.as_ref().map(|notice| Label::new(notice.clone())))
            .children(self.search.as_ref().filter(|_| !self.presentation.rehosting).map(|search| jump.field(
                            Input::new(search).aria_label("Search names"),
                            search,
                            "search",
                            "Search names",
                            30,
                            cx,
                        )))
            .child(div().flex().flex_wrap().gap_2().children([
                (Filter::All, "All"), (Filter::Unreviewed, "Unreviewed"), (Filter::Reviewed, "Reviewed"),
                (Filter::Incomplete, "Possibly incomplete"), (Filter::Large, "Large"),
                (Filter::Installer, "Old installers"), (Filter::Archive, "Archives"), (Filter::SameSize, "Same-size suspects"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                jump.button(
                            Button::new(SharedString::from(format!("downloads-filter-{id}")))
                                .label(label)
                                .selected(self.filter == value)
                                .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                    view.filter = value;
                                    view.set_page(0);
                                    cx.notify();
                                })),
                            format!("filter/{id}"),
                            label,
                            40 + id as u64,
                            true,
                            cx,
                        )
            })))
            .child(div().flex().flex_wrap().gap_2().children([
                (Group::Type, "Type"), (Group::Modified, "Modified age"), (Group::Size, "Size"), (Group::Origin, "Origin"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                jump.button(
                            Button::new(SharedString::from(format!("downloads-group-{id}")))
                                .label(label)
                                .selected(self.group == value)
                                .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                    view.group = value;
                                    view.set_page(0);
                                    cx.notify();
                                })),
                            format!("group/{id}"),
                            label,
                            50 + id as u64,
                            true,
                            cx,
                        )
            })))
            .child(div().flex().flex_wrap().gap_2().child(Label::new("Sort by")).children([
                (RowSort::Name, "Name"), (RowSort::Modified, "Most recently modified"), (RowSort::Size, "Largest"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                jump.button(
                                Button::new(SharedString::from(format!("downloads-sort-{id}")))
                                    .label(label)
                                    .selected(self.sort == value)
                                    .on_click(self.host_listener(cx, move |view, _, _, cx| {
                                        view.sort = value;
                                        view.set_page(0);
                                        cx.notify();
                                    })),
                                format!("sort/{id}"),
                                label,
                                60 + id as u64,
                                true,
                                cx,
                            )
            })))
            .children(
                self.inspect_error
                    .as_ref()
                    .map(|error| Label::new(error.clone()).id("downloads-triage-inspect-error")),
            )
            .children(
                self.zip_error.as_ref().map(|error| Label::new(error.clone()).id("downloads-triage-zip-error")),
            )
            .when(self.inspect_cancel.is_some(), |pane| {
                pane.child(
                    Label::new("Checking selected entry…").id("downloads-triage-inspect-status"),
                )
            })
            .when_some(root, |pane, path| {
                pane.child(Label::new(format!("Downloads location: {path}")))
            })
            .when(self.proposed_root.is_none(), |pane| {
                pane.child(Label::new(if self.cancellation.is_some() {
                    "Resolving Downloads location…"
                } else {
                    "Downloads location is unavailable."
                }))
            })
            .children(self.suggestion.as_ref().map(|path| {
                Label::new(format!("Suggested destination: {}", path.display()))
                    .id("downloads-triage-suggested-destination").whitespace_normal()
            }))
            .when_some(selected, |pane, path| {
                pane.child(Label::new(format!("Selected: {path}")))
            })
            .when(count > PAGE_SIZE, |pane| {
                pane.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            jump.button(
                                Button::new("downloads-triage-previous")
                                    .tab_stop(true)
                                    .label("Previous page")
                                    .disabled(self.page == 0)
                                    .on_click(self.host_listener(cx, move |this, _, _, cx| {
                                        if this.accepts_generation(generation) && this.page > 0 {
                                            this.set_page(this.page - 1);
                                            cx.notify();
                                        }
                                    })),
                                "previous",
                                "Previous page",
                                70,
                                self.page > 0,
                                cx,
                            ),
                        )
                        .child(Label::new(format!(
                            "Entries {}–{} of {count}",
                            start + 1,
                            end
                        )))
                        .child(
                            jump.button(
                                Button::new("downloads-triage-next")
                                    .tab_stop(true)
                                    .label("Next page")
                                    .disabled(end >= count)
                                    .on_click(self.host_listener(cx, move |this, _, _, cx| {
                                        if this.accepts_generation(generation)
                                            && (this.page + 1).saturating_mul(PAGE_SIZE)
                                                < this.rows().len()
                                        {
                                            this.set_page(this.page + 1);
                                            cx.notify();
                                        }
                                    })),
                                "next",
                                "Next page",
                                71,
                                end < count,
                                cx,
                            ),
                        ),
                )
            })
            .child(
                div()
                    .id("downloads-triage-results")
                    .flex()
                    .flex_col()
                    .max_h(px(300.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows)
                    .vertical_scrollbar(&self.scroll),
            )
            .when(skipped_count > PAGE_SIZE, |pane| {
                pane.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            jump.button(
                                Button::new("downloads-triage-skipped-previous")
                                    .tab_stop(true)
                                    .label("Previous skipped page")
                                    .disabled(self.skipped_page == 0)
                                    .on_click(self.host_listener(cx, move |this, _, _, cx| {
                                        if this.accepts_generation(generation)
                                            && this.skipped_page > 0
                                        {
                                            this.skipped_page -= 1;
                                            cx.notify();
                                        }
                                    })),
                                "skipped/previous",
                                "Previous skipped page",
                                350,
                                self.skipped_page > 0,
                                cx,
                            ),
                        )
                        .child(Label::new(format!(
                            "Skipped {}–{} of {skipped_count}",
                            skipped_start + 1,
                            skipped_end
                        )))
                        .child(
                            jump.button(
                                Button::new("downloads-triage-skipped-next")
                                    .tab_stop(true)
                                    .label("Next skipped page")
                                    .disabled(skipped_end >= skipped_count)
                                    .on_click(self.host_listener(cx, move |this, _, _, cx| {
                                        let count = this
                                            .scan
                                            .as_ref()
                                            .map_or(0, |scan| scan.skipped().len());
                                        if this.accepts_generation(generation)
                                            && (this.skipped_page + 1).saturating_mul(PAGE_SIZE)
                                                < count
                                        {
                                            this.skipped_page += 1;
                                            cx.notify();
                                        }
                                    })),
                                "skipped/next",
                                "Next skipped page",
                                351,
                                skipped_end < skipped_count,
                                cx,
                            ),
                        ),
                )
            })
            .children(skipped.into_iter().enumerate().map(|(index, text)| {
                Label::new(text).id(SharedString::from(format!(
                    "downloads-triage-skipped-{}",
                    skipped_start + index
                )))
            })).children(jump_publisher).into_any_element()
    }
}

impl RootWindow {
    pub(super) fn triage_zip_receipt_is_current(&self, receipt: &InspectReceipt, cx: &App) -> bool {
        self.downloads_triage.as_ref().is_some_and(|view| {
            let current = view.read(cx);
            current.inspect_cancel.is_none() && current.receipt_is_current(receipt, view.entity_id()) && is_zip(&receipt.entry)
                && current.presentation.host.zip(current.presentation.native).is_some_and(|(host, native)| {
                    current.presentation.tracks(self, host, native) && checked_hash_popup_visible(native)
                })
        })
    }

    fn open_zip_from_triage(&mut self, receipt: InspectReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.triage_zip_receipt_is_current(&receipt, cx) { return; }
        let Some(view) = self.downloads_triage.clone() else { return; };
        let triage = view.read(cx);
        if !triage.zip_focus.is_focused(window)
            || triage.current_native(self, window).is_none()
        {
            return;
        }
        if triage.presentation.popout {
            self.dispatch_downloads_handoff(Handoff::Zip(receipt), window, cx);
            return;
        }
        let suggestion = triage.suggestion.clone();
        let result = self.open_zip_extractor_from_downloads(receipt, suggestion, window, cx);
        if let Err(error) = result {
            view.update(cx, |view, cx| {
                view.zip_error = Some(format!("Could not open ZIP Extractor: {error}"));
                cx.notify();
            });
        }
    }

    pub(super) fn downloads_origin_current(
        &self, origin: &DirectoryOrigin, foreground: ForegroundIdentity, cx: &mut Context<Self>,
    ) -> bool {
        let source = &origin.source;
        if !source.mount.is_current() || self.restart_admission.is_fenced()
            || self.action_sheet.is_some() || self.context_favorite_popup.is_some()
            || !self.downloads_triage.as_ref().is_some_and(|view| view.read(cx).presentation.tracks(self, source.host, source.native))
            || current_foreground_identity() != Some(foreground)
            || !(if source.popout { checked_hash_popup_visible(source.native) } else {
                json_utility::native_host_current(&self.root_visibility, source.root_revision, Some(source.native), false)
            })
            || origin.receipt.entry.metadata().kind != EntryKind::Directory
            || origin.receipt.entry.path() != origin.target.as_path()
        { return false; }
        let Some(view) = self.downloads_triage.clone() else { return false; };
        view.read(cx).receipt_is_current(&origin.receipt, view.entity_id())
            && source.host.update(cx, |_, window, app| {
                checked_native_window(window).ok().flatten() == Some(source.native)
                    && inspect_modal_clear(window, app) && view.read(app).inspect_is_focused(window)
            }).unwrap_or(false)
    }

    fn finish_downloads_inspect(
        &mut self,
        source: WeakEntity<DownloadsTriageView>,
        receipt: InspectReceipt,
        issued: InspectSource,
        result: Result<InspectTarget, String>,
        operation: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = source.upgrade() else {
            return;
        };
        if !self
            .downloads_triage
            .as_ref()
            .is_some_and(|mounted| mounted.entity_id() == receipt.owner)
            || view.entity_id() != receipt.owner
            || !view.update(cx, |view, cx| {
                view.finish_inspect(&receipt, cx.entity_id(), cx)
            })
        {
            return;
        }
        let current = issued.mount.is_current()
            && view.read(cx).presentation.tracks(self, issued.host, issued.native)
            && issued.host.window_id() == window.window_handle().window_id()
            && inspect_modal_clear(window, cx)
            && checked_native_window(window).ok().flatten() == Some(issued.native)
            && window.is_window_active()
            && self.action_sheet.is_none()
            && self.context_favorite_popup.is_none()
            && native_window_is_valid(issued.native)
            && json_utility::native_host_current(&self.root_visibility, issued.root_revision, Some(issued.native), issued.popout)
            && current_foreground_identity() == Some(issued.native.identity)
            && !self.restart_admission.is_fenced()
            && view.read(cx).inspect_is_focused(window)
            && view.read(cx).receipt_is_current(&receipt, view.entity_id());
        if !current {
            return;
        }
        let path = match result {
            Err(error) => {
                view.update(cx, |view, cx| view.report_inspect_error(error, cx));
                return;
            }
            Ok(InspectTarget::FolderSize(target)) => {
                let fresh = self.folder_size_view.as_ref().is_none_or(|view| !view.read(cx).open);
                let origin = DirectoryOrigin {
                    receipt, source: issued, target, fresh,
                };
                if let Err(message) = self.open_inherited_folder_size(
                    utility_host::InheritedOrigin::Downloads(origin), operation, window, cx,
                ) {
                    view.update(cx, |view, cx| view.report_inspect_error(message.into(), cx));
                }
                return;
            }
            Ok(InspectTarget::Hash(path)) => path,
        };
        if issued.popout {
            self.dispatch_downloads_handoff(Handoff::Hash(receipt, path, operation), window, cx);
            return;
        }
        let outcome = self.open_hash_generator_window(
            HashOpenIntent::File(path),
            operation,
            window,
            cx,
        );
        match outcome {
            Ok(()) => {
                self.hash_return = Some(HashReturnReceipt::Downloads(receipt));
                if self.hash_window.mode() == Some(HashPresentationMode::Docked) {
                    self.floating_workspace
                        .raise(floating_workspace::HASH_GENERATOR_WINDOW);
                }
            }
            Err(error) => view.update(cx, |view, cx| view.report_inspect_error(error, cx)),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn downloads_fresh_open_resets_view_but_existing_open_and_refresh_retirement_keep_it() {
        use super::*;
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(size(px(800.), px(650.)), |_, cx| {
            DownloadsTriageView::new(cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile)
        });
        handle.update(&mut app, |view, window, cx| {
            // Suppress the external scan in this view-state test.
            view.cancellation = Some(ScanCancellation::new());
            view.show(window, cx);
            view.query_text = "draft".into();
            view.search.as_ref().unwrap().clone().update(cx, |input, cx| input.set_value("draft", window, cx));
            view.filter = Filter::Archive;
            view.group = Group::Origin;
            view.sort = RowSort::Size;
            view.page = 2;
            view.skipped_page = 1;
            let search = view.search.clone().unwrap();
            view.show(window, cx);
            assert_eq!(view.search.as_ref(), Some(&search));
            assert_eq!(view.query_text, "draft");
            assert!(view.filter == Filter::Archive && view.group == Group::Origin && view.sort == RowSort::Size);
            view.retire();
            assert_eq!(view.query_text, "draft", "refresh retirement preserves the view");
            assert!(view.filter == Filter::Archive && view.group == Group::Origin && view.sort == RowSort::Size);
            view.shutdown();
            view.cancellation = Some(ScanCancellation::new());
            view.show(window, cx);
            assert!(view.query_text.is_empty());
            assert!(view.search.as_ref().unwrap().read(cx).value().is_empty());
            assert!(view.filter == Filter::All && view.group == Group::Type && view.sort == RowSort::Name);
            assert_eq!((view.page, view.skipped_page), (0, 0));
            assert_ne!(view.search.as_ref(), Some(&search));
            view.shutdown();
        }).unwrap();
    }

    #[test]
    fn downloads_folder_picker_rejects_cancelled_replaced_and_stale_results() {
        use super::*;
        let lease = Arc::new(AtomicBool::new(true));
        let replacement = Arc::new(AtomicBool::new(true));
        let mut active = Some(replacement.clone());
        let path = Some(PathBuf::from("fixture"));
        assert!(take_picker_result(&mut active, &lease, true, path.clone()).is_none());
        assert!(Arc::ptr_eq(active.as_ref().unwrap(), &replacement));
        assert!(take_picker_result(&mut active, &replacement, false, path.clone()).is_none());
        assert!(active.is_none());
        active = Some(lease.clone());
        assert!(take_picker_result(&mut active, &lease, true, None).is_none());
        assert!(active.is_none());
        active = Some(lease.clone());
        assert_eq!(take_picker_result(&mut active, &lease, true, path.clone()), path);
        assert!(take_picker_result(&mut active, &lease, true, path.clone()).is_none());
        lease.store(false, Ordering::Release);
        active = Some(lease.clone());
        assert!(take_picker_result(&mut active, &lease, true, path).is_none());
    }

    use super::{current_row, inspect_selection_current, visible_rows, Filter, Group, RowSort};

    #[::core::prelude::v1::test]
    fn downloads_locations_are_retained_when_the_configured_root_disappears() {
        use super::*;
        let profile_dir = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let root = profile_dir.path().join("downloads");
        std::fs::create_dir(&root).unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        set_profile_root(&profile, Some(&root)).unwrap();
        let cancel = ScanCancellation::new();
        set_profile_destination(&profile, destination.path(), &cancel).unwrap();
        std::fs::remove_dir(&root).unwrap();
        let locations = scan_profile_with_locations(&profile, &cancel, SystemTime::now()).unwrap();
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let view = cx.new(|cx| DownloadsTriageView::new(
                cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile,
            ));
            view.update(cx, |view, _| {
                assert!(view.apply_locations(locations).is_err());
                assert_eq!(view.proposed_root.as_deref(), Some(root.as_path()));
                assert_eq!(view.suggestion.as_deref(), Some(destination.path()));
                assert!(view.scan.is_none());
            });
        });
        assert!(!root.exists());
    }

    #[test]
    fn downloads_review_metadata_and_verified_pairs_follow_the_exact_scan() {
        use super::*;
        assert_eq!(review_date(116_444_736_000_000_000), "1970-01-01 00:00 UTC");
        let directory = tempfile::tempdir().unwrap();
        let profiles = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profiles.path().join("settings.json")).unwrap();
        set_profile_root(&profile, Some(directory.path())).unwrap();
        let changed = directory.path().join("first.zip");
        std::fs::write(&changed, b"abc").unwrap();
        std::fs::write(directory.path().join("second.part"), b"abc").unwrap();
        let scan = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        for row in scan.rows() {
            let metadata = review_metadata(row);
            assert!(metadata.contains("Created: ") && metadata.contains("Modified: "));
            assert!(metadata.contains("3 bytes · Not reviewed"));
            let flags = review_flags(row, false);
            assert!(flags.contains("Same-size suspect"));
            assert!(flags.contains(if is_zip(row.entry()) { "Archive" } else { "Possibly incomplete" }));
            assert!(review_flags(row, true).contains("Verified duplicate content"));
        }
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let entity = cx.new(|cx| DownloadsTriageView::new(
                cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile,
            ));
            entity.update(cx, |view, cx| {
                let owner = cx.entity_id();
                view.open = true;
                view.scan = Some(Arc::new(scan));
                view.recycle_selected.extend([0, 1]);
                let receipt = view.review_receipt(owner).unwrap();
                view.record_comparison(&receipt, owner, true);
                assert!(view.verified_pairs.contains(&(0, 1)));
                view.record_comparison(&receipt, owner, false);
                assert!(view.verified_pairs.is_empty());
                view.record_comparison(&receipt, owner, true);
                view.retire();
                assert!(view.verified_pairs.is_empty());
                std::fs::write(&changed, b"changed").unwrap();
                view.scan = Some(Arc::new(scan_profile(&view.profile, &ScanCancellation::new(), SystemTime::now()).unwrap()));
                view.recycle_selected.extend([0, 1]);
                let mut stale = receipt;
                stale.generation = view.generation;
                stale.revision = view.selection_revision;
                view.record_comparison(&stale, owner, true);
                assert!(view.verified_pairs.is_empty());
            });
        });
    }

    #[test]
    fn downloads_entry_actions_require_distinct_equal_length_files_for_compare() {
        use super::*;
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        let longer = directory.path().join("longer.txt");
        std::fs::write(&first, b"abc").unwrap();
        std::fs::write(&second, b"abc").unwrap();
        std::fs::write(&longer, b"longer").unwrap();
        let cancel = ScanCancellation::new();
        let capture = |path: &std::path::Path| multi_launcher::file_transfer::inspect_source(path, &cancel).unwrap();
        let a = capture(&first);
        let b = capture(&second);
        let c = capture(&longer);
        assert!(entry_action_allowed(EntryAction::Open, std::slice::from_ref(&a)));
        assert!(!entry_action_allowed(EntryAction::Reveal, &[]));
        assert!(!entry_action_allowed(EntryAction::Compare, &[a.clone(), a.clone()]));
        assert!(!entry_action_allowed(EntryAction::Compare, &[a.clone(), c]));
        assert!(entry_action_allowed(EntryAction::Compare, &[a.clone(), b.clone()]));
        assert!(compare_downloads_pair(&a, &b, &cancel).unwrap());
        std::fs::write(&second, b"changed").unwrap();
        assert!(compare_downloads_pair(&a, &b, &cancel).is_err());
        std::fs::remove_file(&first).unwrap();
        assert!(with_downloads_entry_path(&a, &cancel, |_| Ok(())).is_err());
    }

    #[test]
    fn downloads_recycle_confirmation_pages_respect_selection_limit() {
        use super::recycle_page_count;
        assert_eq!(recycle_page_count(0), None);
        assert_eq!(recycle_page_count(50), Some(1));
        assert_eq!(recycle_page_count(51), Some(2));
        assert_eq!(recycle_page_count(128), Some(3));
        assert_eq!(recycle_page_count(129), None);
    }

    #[test]
    fn downloads_recycle_confirmation_rejects_retired_selection_and_host() {
        use super::*;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.txt");
        std::fs::write(&path, b"fixture").unwrap();
        let entry = multi_launcher::file_transfer::inspect_source(&path, &ScanCancellation::new()).unwrap();
        let host = NativeWindow {
            identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 },
        };
        let confirmation = RecycleConfirmation {
            generation: 4, revision: 5, entries: vec![entry.clone()], host, page: 0,
        };
        assert!(confirmation.is_current(true, 4, 5, Some(host), Some(std::slice::from_ref(&entry))));
        assert!(!confirmation.is_current(false, 4, 5, Some(host), Some(std::slice::from_ref(&entry))));
        assert!(!confirmation.is_current(true, 6, 5, Some(host), Some(std::slice::from_ref(&entry))));
        assert!(!confirmation.is_current(true, 4, 6, Some(host), Some(std::slice::from_ref(&entry))));
        assert!(!confirmation.is_current(true, 4, 5, None, Some(std::slice::from_ref(&entry))));
        assert!(!confirmation.is_current(true, 4, 5, Some(host), Some(&[])));
    }

    #[test]
    fn downloads_hidden_selection_remains_actionable_without_admitting_hidden_row_clicks() {
        use super::*;
        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        std::fs::write(root.path().join("selected.zip"), b"archive").unwrap();
        std::fs::write(root.path().join("visible.txt"), b"text").unwrap();
        set_profile_root(&profile, Some(root.path())).unwrap();
        let scan = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        let selected = scan.rows().iter().position(|row| row.entry().leaf().as_os_str() == "selected.zip").unwrap();
        let other = scan.rows().iter().position(|row| row.entry().leaf().as_os_str() == "visible.txt").unwrap();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            super::super::appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
        });
        let handle = app.open_window(size(px(800.), px(650.)), |_, cx| {
            DownloadsTriageView::new(cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile)
        });
        handle.update(&mut app, |view, window, cx| {
                view.open = true;
                view.generation = 1;
                view.scan = Some(Arc::new(scan));
                view.select_row(selected, 1, cx);
                let receipt = view.receipt(cx.entity_id()).unwrap();
                let review = view.review_receipt(cx.entity_id()).unwrap();
                assert!(is_zip(&receipt.entry));
                view.query_text = "visible".into();
                view.set_page(0);
                assert!(!view.visible().contains(&selected));
                assert!(view.receipt_is_current(&receipt, cx.entity_id()));
                assert!(view.receipt(cx.entity_id()).is_some());
                assert!(view.review_is_current(&review, cx.entity_id()));
                view.begin_rename(receipt.clone(), window, cx);
                assert!(view.rename_edit.is_some());
                view.rename_edit = None;
                view.toggle_recycle(selected, 1, cx);
                view.select_row(selected, 1, cx);
                assert!(view.receipt_is_current(&receipt, cx.entity_id()));
                view.select_row(other, 1, cx);
                assert!(!view.receipt_is_current(&receipt, cx.entity_id()));
                assert!(!view.review_is_current(&review, cx.entity_id()));
        }).unwrap();
    }

    #[test]
    fn downloads_close_cancels_recycle_before_closing_either_host() {
        use super::*;
        use super::super::utility_host::HostedUtility;
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            super::super::appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
        });
        let handle = app.open_window(size(px(800.), px(650.)), |_, cx| {
            DownloadsTriageView::new(cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile)
        });
        handle.update(&mut app, |view, window, cx| {
            view.open = true;
            let host = NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } };
            let arm = || RecycleConfirmation { generation: 1, revision: 2, entries: Vec::new(), host, page: 0 };
            view.recycle_confirmation = Some(arm());
            view.close(window, cx);
            assert!(view.open);
            assert!(view.recycle_confirmation.is_none());
            view.presentation.popout = true;
            view.recycle_confirmation = Some(arm());
            assert!(!view.allow_native_close(window.window_handle().window_id(), cx));
            assert!(view.open);
            assert!(view.recycle_confirmation.is_none());
            assert!(view.allow_native_close(window.window_handle().window_id(), cx));
        }).unwrap();
    }

    #[test]
    fn downloads_review_refresh_restores_only_unchanged_snapshots() {
        use super::*;

        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        std::fs::write(root.path().join("unchanged.txt"), b"one").unwrap();
        std::fs::write(root.path().join("changed.txt"), b"two").unwrap();
        set_profile_root(&profile, Some(root.path())).unwrap();
        let before = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        let entries: Vec<_> = before.rows().iter().map(|row| row.entry().clone()).collect();
        std::fs::write(root.path().join("changed.txt"), b"different length").unwrap();
        std::fs::write(root.path().join("new.txt"), b"new").unwrap();
        let after = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        let restored = restored_selection(&after, &entries);
        assert_eq!(restored.len(), 1);
        let index = *restored.first().unwrap();
        assert_eq!(after.rows()[index].entry().leaf().as_os_str(), "unchanged.txt");
    }

    #[test]
    fn downloads_triage_hosted_rename_rejects_retired_confirmation_and_occupied_name() {
        use super::*;

        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        std::fs::write(root.path().join("alpha.txt"), b"alpha").unwrap();
        std::fs::write(root.path().join("occupied.txt"), b"occupied").unwrap();
        set_profile_root(&profile, Some(root.path())).unwrap();
        let scan = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        let index = scan.rows().iter().position(|row| row.entry().leaf().as_os_str() == "alpha.txt").unwrap();
        let other = scan.rows().iter().position(|row| row.entry().leaf().as_os_str() == "occupied.txt").unwrap();
        let entry = scan.rows()[index].entry().clone();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            super::super::appearance::apply_saved_theme(
                &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
            );
        });
        let handle = app.open_window(size(px(800.), px(650.)), |_, cx| {
            DownloadsTriageView::new(cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()), profile)
        });
        handle.update(&mut app, |view, window, cx| {
            window.activate_window();
            view.open = true;
            view.generation = 1;
            view.scan = Some(Arc::new(scan));
            view.select_row(index, 1, cx);
            let pending = ScanCancellation::new();
            view.inspect_cancel = Some(pending.clone());
            let revision = view.selection_revision;
            view.review_recycle(window, cx);
            assert!(view.recycle_confirmation.is_none());
            assert_eq!(view.selection_revision, revision);
            assert!(!pending.is_cancelled());
            view.retire_inspect();
            assert!(pending.is_cancelled());
            view.toggle_recycle(other, 1, cx);
            let review = view.review_receipt(cx.entity_id()).expect("batch review receipt");
            assert_eq!(review.entries.len(), 2);
            assert!(view.review_is_current(&review, cx.entity_id()));
            assert!(view.receipt(cx.entity_id()).is_none());
            view.toggle_recycle(other, 1, cx);
            assert!(!view.review_is_current(&review, cx.entity_id()));
            let receipt = view.receipt(cx.entity_id()).unwrap();
            view.begin_rename(receipt.clone(), window, cx);
            let (_, input) = view.rename_edit.clone().expect("rename confirmation");
            input.update(cx, |input, cx| input.set_value("occupied.txt", window, cx));
            view.cancel_rename(&input, cx);
            view.confirm_rename(receipt.clone(), input, window, cx);
            assert!(view.mutation.is_none());

            view.begin_rename(receipt.clone(), window, cx);
            let (_, input) = view.rename_edit.clone().unwrap();
            view.retire_inspect();
            view.selected = None;
            view.confirm_rename(receipt, input, window, cx);
            assert!(view.mutation.is_none());
        }).unwrap();
        let occupied = TransferLeaf::new(std::ffi::OsStr::new("occupied.txt")).unwrap();
        assert!(rename_downloads_entry(&entry, &occupied, &ScanCancellation::new()).is_err());
        let cancelled = ScanCancellation::new();
        cancelled.cancel();
        let vacant = TransferLeaf::new(std::ffi::OsStr::new("vacant.txt")).unwrap();
        assert!(rename_downloads_entry(&entry, &vacant, &cancelled).is_err());
        assert_eq!(std::fs::read(root.path().join("alpha.txt")).unwrap(), b"alpha");
        assert_eq!(std::fs::read(root.path().join("occupied.txt")).unwrap(), b"occupied");
        assert!(!root.path().join("vacant.txt").exists());
    }

    #[test]
    fn downloads_triage_filters_keep_original_scan_indices() {
        use multi_launcher::{
            downloads_triage::{scan_profile, set_profile_root},
            file_operations::ScanCancellation,
            platform::app_data::AppDataRoot,
        };
        let profile_dir = tempfile::tempdir().unwrap();
        let root_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        std::fs::write(root_dir.path().join("alpha.zip"), b"zip").unwrap();
        std::fs::write(root_dir.path().join("beta.txt"), b"text").unwrap();
        std::fs::write(root_dir.path().join("partial.crdownload"), b"partial").unwrap();
        set_profile_root(&profile, Some(root_dir.path())).unwrap();
        let scan = scan_profile(&profile, &ScanCancellation::new(), std::time::SystemTime::now()).unwrap();
        let all = visible_rows(&scan, Filter::All, Group::Type, RowSort::Size, "", None);
        assert_eq!(all.len(), 3);
        let archives = visible_rows(&scan, Filter::Archive, Group::Type, RowSort::Name, "ALPHA", None);
        assert_eq!(archives.len(), 1);
        assert_eq!(scan.rows()[archives[0].1].entry().leaf().as_os_str(), "alpha.zip");
        assert!(all.iter().any(|(_, index)| *index == archives[0].1));
        let incomplete = visible_rows(&scan, Filter::Incomplete, Group::Origin, RowSort::Modified, "", None);
        assert_eq!(incomplete.len(), 1);
        assert!(!current_row(true, 2, 1, archives[0].1, [archives[0].1]));
        assert!(visible_rows(&scan, Filter::Reviewed, Group::Size, RowSort::Name, "", None).is_empty());
    }

    #[test]
    fn inspect_checks_exact_directory_identity_and_keeps_zip_file_only() {
        use super::{InspectTarget, ScanCancellation, checked_target, is_zip};
        use multi_launcher::file_transfer::inspect_source;
        let fixture = tempfile::tempdir().unwrap();
        let folder = fixture.path().join("Measure this folder.zip");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("five.txt"), b"12345").unwrap();
        let archive = fixture.path().join("sibling.zip");
        std::fs::write(&archive, b"file").unwrap();
        let cancel = ScanCancellation::new();
        let directory = inspect_source(&folder, &cancel).unwrap();
        let file = inspect_source(&archive, &cancel).unwrap();
        assert!(!is_zip(&directory));
        assert!(is_zip(&file));
        assert_eq!(checked_target(&file, &cancel).unwrap(), InspectTarget::Hash(archive));
        let InspectTarget::FolderSize(root) = checked_target(&directory, &cancel).unwrap() else {
            panic!("directory Inspect must stage Folder Size");
        };
        assert_eq!(root.as_path(), folder);
        std::fs::rename(&folder, fixture.path().join("original")).unwrap();
        std::fs::create_dir(&folder).unwrap();
        assert!(checked_target(&directory, &cancel).is_err());
        let replacement = inspect_source(&folder, &cancel).unwrap();
        cancel.cancel();
        assert!(checked_target(&replacement, &cancel).is_err());
    }

    #[test]
    fn inspect_receipt_requires_exact_active_selection() {
        assert!(inspect_selection_current(
            true,
            7,
            4,
            Some(3),
            7,
            4,
            3
        ));
        assert!(!inspect_selection_current(
            false,
            7,
            4,
            Some(3),
            7,
            4,
            3
        ));
        assert!(!inspect_selection_current(
            true,
            8,
            4,
            Some(3),
            7,
            4,
            3
        ));
        assert!(!inspect_selection_current(
            true,
            7,
            5,
            Some(3),
            7,
            4,
            3
        ));
        assert!(!inspect_selection_current(
            true,
            7,
            4,
            Some(4),
            7,
            4,
            3
        ));
    }

    #[test]
    fn selection_requires_current_open_generation_and_page() {
        assert!(current_row(true, 3, 3, 101, 100..200));
        assert!(!current_row(false, 3, 3, 101, 100..200));
        assert!(!current_row(true, 4, 3, 101, 100..200));
        assert!(!current_row(true, 3, 3, 99, 100..200));
    }
}
