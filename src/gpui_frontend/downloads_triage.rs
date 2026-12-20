//! Retained, read-only Downloads scan pane.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::{
    downloads_triage::{Category, Origin, Scan, is_zip, scan_profile, set_profile_root, set_profile_reviewed},
    file_operations::ScanCancellation,
    file_transfer::{DownloadsScanCompletion, EntryKind, EntrySnapshot, TransferLeaf, recheck_source_metadata, rename_downloads_entry},
    platform::app_data::AppDataRoot,
};
use std::time::SystemTime;
use multi_launcher::batch_rename::ExplicitDirectoryRoot;

const PAGE_SIZE: usize = 100;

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
    visible: impl IntoIterator<Item = usize>,
) -> bool {
    current_row(open, generation, expected_generation, index, visible)
        && revision == expected_revision
        && selected == Some(index)
}

pub(super) struct DownloadsTriageView {
    pub open: bool,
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
    scan: Option<Arc<Scan>>,
    status: String,
    selected: Option<usize>,
    page: usize,
    skipped_page: usize,
    scroll: ScrollHandle,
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
    restore_selection: Option<PathBuf>,
    mutation_notice: Option<String>,
    now: Option<i64>,
}

impl DownloadsTriageView {
    pub fn new(
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        profile: AppDataRoot,
    ) -> Self {
        Self {
            open: false,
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
            scan: None,
            status: String::new(),
            selected: None,
            page: 0,
            skipped_page: 0,
            scroll: ScrollHandle::new(),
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
            restore_selection: None,
            mutation_notice: None,
            now: None,
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx));
            self._search_subscription = Some(cx.subscribe(&search, |view: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.query_text = input.read(cx).value().to_string();
                    view.set_page(0);
                    cx.notify();
                }
            }));
            self.search = Some(search);
        }
        if !self.open {
            self.open = true;
            self.refresh(cx);
        }
        if self.cancellation.is_some() {
            self.focus.focus(window, cx);
        } else {
            self.refresh_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && self.focus.contains_focused(window, cx)
    }

    fn retire_inspect(&mut self) {
        self.rename_edit = None;
        self.inspect_owner.retire();
        self.selection_revision = self.selection_revision.wrapping_add(1).max(1);
        self.inspect_error = None;
        self.zip_error = None;
        if let Some(cancel) = self.inspect_cancel.take() {
            cancel.cancel();
        }
    }

    fn receipt(&self, owner: EntityId) -> Option<InspectReceipt> {
        if self.mutation.is_some() {
            return None;
        }
        let index = self.selected?;
        if !current_row(
            self.open,
            self.generation,
            self.generation,
            index,
            self.visible(),
        ) {
            return None;
        }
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
        self.mutation.is_none() && receipt.owner == owner
            && inspect_selection_current(
                self.open,
                self.generation,
                self.selection_revision,
                self.selected,
                receipt.generation,
                receipt.revision,
                receipt.index,
                self.visible(),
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
        if !self.receipt_is_current(receipt, owner) {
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
        let Some(native) = state.native_window else { return; };
        let host = window.window_handle();
        if state.root_window.is_none_or(|window| window.window_id() != host.window_id())
            || current_foreground_identity() != Some(native.identity)
        { return; }
        let issued = InspectSource {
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
            let Ok(Some(handle)) = root.update(cx, |root, _| root.root_window) else {
                return;
            };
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

    fn retire(&mut self) {
        self.retire_inspect();
        self.generation = self.generation.wrapping_add(1).max(1);
        if let Some(cancel) = self.cancellation.take() {
            cancel.cancel();
        }
        self.scan = None;
        self.selected = None;
        self.page = 0;
        self.skipped_page = 0;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
    }

    pub fn shutdown(&mut self) {
        self.open = false;
        if let Some(cancel) = &self.mutation {
            cancel.cancel();
        }
        if let Some(picker) = self.picker.take() {
            picker.store(false, Ordering::Release);
        }
        self.retire();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shutdown();
        let _ = self.root.update(cx, |root, cx| {
            root.root_scroll
                .scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM);
            root.query.focus_handle(cx).focus(window, cx);
            cx.notify();
        });
        cx.notify();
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
        self.status = "Scanning Downloads…".into();
        let generation = self.generation;
        let profile = self.profile.clone();
        let preferences_write = self.preferences_write.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let _write = preferences_write.lock().map_err(|_| anyhow::anyhow!("Downloads preferences are unavailable."))?;
            anyhow::ensure!(!worker_cancel.is_cancelled(), "Downloads scan cancelled.");
            if let Some(root) = root {
                set_profile_root(&profile, root.as_deref())?;
            }
            scan_profile(&profile, &worker_cancel, SystemTime::now())
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |this, cx| {
                if !this.open || this.generation != generation || this.admission.is_fenced() {
                    return;
                }
                this.cancellation = None;
                match result {
                    Ok(scan) => {
                        if let Some(path) = this.restore_selection.take() {
                            this.selected = scan.rows().iter().position(|row| row.entry().path() == path);
                        }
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
                        this.scan = Some(Arc::new(scan));
                        this.now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
                            .and_then(|d| d.as_secs().checked_add(11_644_473_600))
                            .and_then(|s| s.checked_mul(10_000_000))
                            .and_then(|n| i64::try_from(n).ok());
                    }
                    Err(error) => this.status = format!("Scan failed: {error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn run_mutation(
        &mut self,
        receipt: InspectReceipt,
        rename: Option<TransferLeaf>,
        reviewed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.is_window_active() || window.has_active_dialog(cx)
            || self.mutation.is_some() || self.cancellation.is_some() || self.picker.is_some()
            || self.inspect_cancel.is_some() || !self.receipt_is_current(&receipt, cx.entity_id())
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
        let entry = receipt.entry;
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let _write = write.lock().map_err(|_| anyhow::anyhow!("Downloads preferences are unavailable."))?;
            if let Some(leaf) = rename {
                let path = rename_downloads_entry(&entry, &leaf, &worker_cancel)?;
                Ok((format!("Renamed to {}.", path.display()), None))
            } else {
                let path = entry.path();
                set_profile_reviewed(&profile, &[entry], reviewed, &worker_cancel)?;
                Ok((if reviewed { "Marked reviewed." } else { "Marked unreviewed." }.to_owned(), Some(path)))
            }
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result: anyhow::Result<(String, Option<PathBuf>)> = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.mutation = None;
                match result {
                    Ok((notice, path)) => {
                        view.mutation_notice = Some(notice);
                        view.restore_selection = path;
                    }
                    Err(error) => {
                        view.mutation_notice = Some(format!("Downloads update failed: {error:#}. Refresh to check the current folder."));
                        view.restore_selection = None;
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
            Ok(leaf) => self.run_mutation(receipt, Some(leaf), false, window, cx),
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

    fn choose_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.picker.is_some() || self.cancellation.is_some() || self.mutation.is_some() {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else {
            self.status = "Activate the launcher before choosing a folder.".into();
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        if root.native_window != Some(native) {
            return;
        }
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&visibility, revision, Some(native), false) {
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        self.picker = Some(lease.clone());
        let worker_lease = lease.clone();
        let admission = self.admission.clone();
        let worker_visibility = visibility.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_lease.load(Ordering::Acquire) || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&worker_visibility, revision, Some(native), false)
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
            let _ = update_kit_window_content(host, &view, cx, |view, _, cx| {
                if !view.picker.as_ref().is_some_and(|current| Arc::ptr_eq(current, &lease)) {
                    return;
                }
                view.picker = None;
                if view.open && !view.admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && let Some(path) = result
                {
                    view.refresh_with_root(Some(Some(path)), cx);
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
        self.retire_inspect();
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let generation = self.generation;
        let inspect_receipt = self
            .inspect_cancel
            .is_none()
            .then(|| self.receipt(cx.entity_id()))
            .flatten();
        let zip_receipt = inspect_receipt.as_ref().filter(|receipt| is_zip(&receipt.entry)).cloned();
        let visible = self.rows();
        let count = visible.len();
        let start = self.page.saturating_mul(PAGE_SIZE);
        let end = start.saturating_add(PAGE_SIZE).min(count);
        let root = self
            .scan
            .as_ref()
            .map(|scan| scan.root().path().display().to_string());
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
                    .map(|(group, index)| {
                        let index = *index;
                        let row = &scan.rows()[index];
                        let label = row.entry().path().display().to_string();
                        let button = Button::new(SharedString::from(format!(
                            "downloads-triage-row-{generation}-{index}"
                        )))
                        .accessibility_label(format!("Downloads entry: {label}"))
                        .label(label)
                        .tab_stop(true)
                        .selected(self.selected == Some(index))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if current_row(
                                this.open,
                                this.generation,
                                generation,
                                index,
                                this.visible(),
                            ) && this
                                .scan
                                .as_ref()
                                .is_some_and(|scan| index < scan.rows().len())
                            {
                                if this.selected != Some(index) {
                                    this.retire_inspect();
                                    this.selected = Some(index);
                                    cx.notify();
                                }
                            }
                        }));
                        div().flex_shrink_0().child(Label::new(group.clone())).child(button)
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
            .child(Label::new("Downloads Triage"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Button::new("downloads-triage-root").label("Choose root…").tab_stop(true)
                        .disabled(self.picker.is_some() || self.cancellation.is_some() || self.mutation.is_some())
                        .on_click(cx.listener(|view, _, window, cx| view.choose_root(window, cx))))
                    .child(Button::new("downloads-triage-windows-root").label("Use Windows Downloads").tab_stop(true)
                        .disabled(self.picker.is_some() || self.cancellation.is_some() || self.mutation.is_some())
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_with_root(Some(None), cx))))
                    .child(
                        Button::new("downloads-triage-refresh")
                            .track_focus(&self.refresh_focus)
                            .tab_stop(true)
                            .label("Refresh")
                            .disabled(self.cancellation.is_some() || self.picker.is_some() || self.mutation.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(
                        Button::new("downloads-triage-cancel")
                            .tab_stop(true)
                            .label(if self.mutation.is_some() { "Cancel update" } else { "Cancel scan" })
                            .disabled(self.cancellation.is_none() && self.mutation.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("downloads-triage-inspect")
                            .track_focus(&self.inspect_focus)
                            .tab_stop(true)
                            .label("Inspect")
                            .disabled(inspect_receipt.is_none())
                            .on_click(cx.listener({
                                let receipt = inspect_receipt.clone();
                                move |this, _, window, cx| {
                                    if let Some(receipt) = receipt.clone() {
                                        this.inspect(receipt, window, cx);
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new("downloads-triage-extract-zip")
                            .track_focus(&self.zip_focus)
                            .tab_stop(true)
                            .label("Extract ZIP…")
                            .disabled(zip_receipt.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(receipt) = zip_receipt.clone() {
                                    this.extract_zip(receipt, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("downloads-triage-close")
                            .tab_stop(true)
                            .label("Close")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_2()
                    .child(Button::new("downloads-triage-reviewed").label("Mark reviewed").tab_stop(true)
                        .disabled(inspect_receipt.is_none() || self.mutation.is_some())
                        .on_click(cx.listener({
                            let receipt = inspect_receipt.clone();
                            move |view, _, window, cx| {
                                if let Some(receipt) = receipt.clone() {
                                    view.run_mutation(receipt, None, true, window, cx);
                                }
                            }
                        })))
                    .child(Button::new("downloads-triage-unreviewed").label("Mark unreviewed").tab_stop(true)
                        .disabled(inspect_receipt.is_none() || self.mutation.is_some())
                        .on_click(cx.listener({
                            let receipt = inspect_receipt.clone();
                            move |view, _, window, cx| {
                                if let Some(receipt) = receipt.clone() {
                                    view.run_mutation(receipt, None, false, window, cx);
                                }
                            }
                        })))
                    .child(Button::new("downloads-triage-rename").label("Rename…").tab_stop(true)
                        .disabled(inspect_receipt.is_none() || self.mutation.is_some())
                        .on_click(cx.listener({
                            let receipt = inspect_receipt.clone();
                            move |view, _, window, cx| {
                                if let Some(receipt) = receipt.clone() {
                                    view.begin_rename(receipt, window, cx);
                                }
                            }
                        })))
            )
            .children(self.rename_edit.as_ref().map(|(receipt, input)| {
                let receipt = receipt.clone();
                let input = input.clone();
                let confirm_input = input.clone();
                let cancel_input = input.clone();
                div().flex().flex_col().gap_2()
                    .child(Label::new(format!("Rename {} to", receipt.entry.path().display())))
                    .child(Input::new(&input).aria_label("New name"))
                    .child(Button::new("downloads-triage-confirm-rename").label("Confirm rename").tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.confirm_rename(receipt.clone(), confirm_input.clone(), window, cx);
                        })))
                    .child(Button::new("downloads-triage-cancel-rename").label("Cancel rename").tab_stop(true)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.cancel_rename(&cancel_input, cx);
                        })))
            }))
            .child(Label::new(self.status.clone()).id("downloads-triage-status"))
            .children(self.mutation_notice.as_ref().map(|notice| Label::new(notice.clone())))
            .children(self.search.as_ref().map(|search| Input::new(search).aria_label("Search names")))
            .child(div().flex().flex_wrap().gap_2().children([
                (Filter::All, "All"), (Filter::Unreviewed, "Unreviewed"), (Filter::Reviewed, "Reviewed"),
                (Filter::Incomplete, "Possibly incomplete"), (Filter::Large, "Large"),
                (Filter::Installer, "Old installers"), (Filter::Archive, "Archives"), (Filter::SameSize, "Same-size suspects"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                Button::new(SharedString::from(format!("downloads-filter-{id}"))).label(label).selected(self.filter == value)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.filter = value;
                        view.set_page(0);
                        cx.notify();
                    }))
            })))
            .child(div().flex().flex_wrap().gap_2().children([
                (Group::Type, "Type"), (Group::Modified, "Modified age"), (Group::Size, "Size"), (Group::Origin, "Origin"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                Button::new(SharedString::from(format!("downloads-group-{id}"))).label(label).selected(self.group == value)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.group = value;
                        view.set_page(0);
                        cx.notify();
                    }))
            })))
            .child(div().flex().flex_wrap().gap_2().child(Label::new("Sort by")).children([
                (RowSort::Name, "Name"), (RowSort::Modified, "Most recently modified"), (RowSort::Size, "Largest"),
            ].into_iter().enumerate().map(|(id, (value, label))| {
                Button::new(SharedString::from(format!("downloads-sort-{id}"))).label(label).selected(self.sort == value)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.sort = value;
                        view.set_page(0);
                        cx.notify();
                    }))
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
                pane.child(Label::new(format!("Root: {path}")))
            })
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
                            Button::new("downloads-triage-previous")
                                .tab_stop(true)
                                .label("Previous page")
                                .disabled(self.page == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.accepts_generation(generation) && this.page > 0 {
                                        this.set_page(this.page - 1);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(Label::new(format!(
                            "Entries {}–{} of {count}",
                            start + 1,
                            end
                        )))
                        .child(
                            Button::new("downloads-triage-next")
                                .tab_stop(true)
                                .label("Next page")
                            .disabled(end >= count)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.accepts_generation(generation)
                                        && (this.page + 1).saturating_mul(PAGE_SIZE) < this.rows().len()
                                    {
                                        this.set_page(this.page + 1);
                                        cx.notify();
                                    }
                                })),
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
                            Button::new("downloads-triage-skipped-previous")
                                .tab_stop(true)
                                .label("Previous skipped page")
                                .disabled(self.skipped_page == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.accepts_generation(generation) && this.skipped_page > 0
                                    {
                                        this.skipped_page -= 1;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(Label::new(format!(
                            "Skipped {}–{} of {skipped_count}",
                            skipped_start + 1,
                            skipped_end
                        )))
                        .child(
                            Button::new("downloads-triage-skipped-next")
                                .tab_stop(true)
                                .label("Next skipped page")
                                .disabled(skipped_end >= skipped_count)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let count =
                                        this.scan.as_ref().map_or(0, |scan| scan.skipped().len());
                                    if this.accepts_generation(generation)
                                        && (this.skipped_page + 1).saturating_mul(PAGE_SIZE) < count
                                    {
                                        this.skipped_page += 1;
                                        cx.notify();
                                    }
                                })),
                        ),
                )
            })
            .children(skipped.into_iter().enumerate().map(|(index, text)| {
                Label::new(text).id(SharedString::from(format!(
                    "downloads-triage-skipped-{}",
                    skipped_start + index
                )))
            }))
    }
}

impl RootWindow {
    pub(super) fn triage_zip_receipt_is_current(&self, receipt: &InspectReceipt, cx: &App) -> bool {
        self.downloads_triage.as_ref().is_some_and(|view| {
            let current = view.read(cx);
            current.inspect_cancel.is_none() && current.receipt_is_current(receipt, view.entity_id()) && is_zip(&receipt.entry)
        })
    }

    fn open_zip_from_triage(&mut self, receipt: InspectReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.triage_zip_receipt_is_current(&receipt, cx) { return; }
        let Some(view) = self.downloads_triage.clone() else { return; };
        let triage = view.read(cx);
        if !triage.zip_focus.is_focused(window)
            || self.root_window.is_none_or(|root| root.window_id() != window.window_handle().window_id())
        {
            return;
        }
        let suggestion = triage.scan.as_ref().and_then(|scan| scan.suggested_destination()).map(std::path::Path::to_path_buf);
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
            || self.native_window != Some(source.native)
            || !self.root_window.is_some_and(|host| host.window_id() == source.host.window_id())
            || current_foreground_identity() != Some(foreground)
            || !json_utility::native_host_current(&self.root_visibility, source.root_revision, Some(source.native), false)
            || origin.receipt.entry.metadata().kind != EntryKind::Directory
            || origin.receipt.entry.path() != origin.target.as_path()
        { return false; }
        let Some(view) = self.downloads_triage.clone() else { return false; };
        view.read(cx).receipt_is_current(&origin.receipt, view.entity_id())
            && source.host.update(cx, |_, window, app| {
                inspect_modal_clear(window, app) && view.read(app).inspect_is_focused(window)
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
            && self.native_window == Some(issued.native)
            && issued.host.window_id() == window.window_handle().window_id()
            && inspect_modal_clear(window, cx)
            && self.root_window.is_some_and(|root| root.window_id() == issued.host.window_id())
            && window.is_window_active()
            && self.action_sheet.is_none()
            && self.context_favorite_popup.is_none()
            && native_window_is_valid(issued.native)
            && json_utility::native_host_current(&self.root_visibility, issued.root_revision, Some(issued.native), false)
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
    use super::{current_row, inspect_selection_current, visible_rows, Filter, Group, RowSort};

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
            view.selected = Some(index);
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
            3,
            0..100
        ));
        assert!(!inspect_selection_current(
            false,
            7,
            4,
            Some(3),
            7,
            4,
            3,
            0..100
        ));
        assert!(!inspect_selection_current(
            true,
            8,
            4,
            Some(3),
            7,
            4,
            3,
            0..100
        ));
        assert!(!inspect_selection_current(
            true,
            7,
            5,
            Some(3),
            7,
            4,
            3,
            0..100
        ));
        assert!(!inspect_selection_current(
            true,
            7,
            4,
            Some(4),
            7,
            4,
            3,
            0..100
        ));
        assert!(!inspect_selection_current(
            true,
            7,
            4,
            Some(3),
            7,
            4,
            3,
            100..200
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
