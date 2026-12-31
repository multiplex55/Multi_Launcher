//! Retained File Search workspace and native host.
use super::*;
use gpui_kit::{Axis, KeyUpEvent, base::Selectable};
use multi_launcher::settings::UtilitySizeRevision;
use multi_launcher::file_search::{
    coordinator::SearchCoordinator,
    model::{
        ContentFileResult, ContentMatch, FileKind, FileSearchResultKey, FilenameResult, PathIdentity,
        SearchEvent, SearchId, SearchKind, SearchResult, SearchStatus,
    },
    request::{RequestInput, RootScope},
    settings::FileSearchSettings,
};

fn activity_coordinator(settings: FileSearchSettings, activity: &multi_launcher::activity::ActivityCenter) -> SearchCoordinator {
    let mut coordinator = SearchCoordinator::from_settings(settings);
    coordinator.attach_activity_center(activity.clone());
    coordinator
}

mod diagnostics;
mod jump;
mod rg_recovery;
mod export_results;
mod filename_columns;
mod floating;
mod form;
mod matching_modes;
mod search_source;
mod result_navigation;
mod metadata_filters;
mod radio_options;
mod refinement;
mod request_filters;

static NEXT_FILE_SEARCH_INSTANCE: AtomicU64 = AtomicU64::new(1);
mod row_menu;
mod result_sort;

#[cfg(windows)]
#[derive(Clone)]
pub(super) struct OperationsGesture(row_menu::OperationsOrigin);

#[cfg(windows)]
impl OperationsGesture {
    pub(super) fn feedback_current(&self, view: &FileSearchView, receipt: &SelectionReceipt) -> bool {
        self.0.retained_source(view, receipt.owner) == Some(receipt)
    }

    pub(super) fn current(&self, view: &FileSearchView, receipt: &SelectionReceipt, window: &Window) -> bool {
        !view.form.picker_pending && !view.rehosting && view.pending_launch.is_none()
            && self.0.current_source(view, receipt.owner, window) == Some(receipt)
    }
}
pub(super) use floating::{
    DEFAULT_SIZE as FLOATING_DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE as FLOATING_MAX_SIZE,
    MIN_SIZE as FLOATING_MIN_SIZE, render_current_frame,
};

const EVENT_BATCH: usize = 128;
const MOUNTED_ROWS: usize = 100;
pub(super) const PREVIEW_CLIENT_SIZE: (f32, f32) = (860.0, 620.0);
pub(super) const PREVIEW_MINIMUM: (i32, i32) = (320, 240);

fn preview_popup_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(PREVIEW_CLIENT_SIZE.0), px(PREVIEW_CLIENT_SIZE.1)),
            cx,
        )),
        window_min_size: Some(size(
            px(PREVIEW_MINIMUM.0 as f32),
            px(PREVIEW_MINIMUM.1 as f32),
        )),
        titlebar: Some(TitlebarOptions {
            title: Some("File Search Preview".into()),
            ..Default::default()
        }),
        show: false,
        focus: false,
        ..Default::default()
    }
}

fn restore_preview_popup_geometry(
    native: NativeWindow,
    saved_geometry: Option<NativeWindowGeometry>,
) -> Result<(), String> {
    let target = checked_geometry_target(native)
        .ok_or_else(|| "Preview HWND could not be checked.".to_owned())?;
    // Showing the native HWND bypasses GPUI's deferred placement for a hidden window.
    let geometry = saved_geometry
        .or_else(|| {
            native_window_metrics(target, 1.0).ok().flatten().and_then(|metrics| {
                utility_host::default_popup_geometry(metrics, PREVIEW_CLIENT_SIZE)
            })
        })
        .ok_or_else(|| "Could not bound the Preview window geometry.".to_owned())?;
    restore_native_window_geometry(target, Some(geometry), PREVIEW_MINIMUM, 1.0)?;
    Ok(())
}

pub(super) fn current_row(
    open: bool,
    current_generation: u64,
    current_search: Option<SearchId>,
    row_generation: u64,
    row_search: Option<SearchId>,
    index: usize,
    visible: std::ops::Range<usize>,
) -> bool {
    open && row_search.is_some()
        && current_search == row_search
        && current_generation == row_generation
        && visible.contains(&index)
}

fn preview_prefers_popup(preference: Option<multi_launcher::settings::RememberedPresentation>) -> bool {
    preference == Some(multi_launcher::settings::RememberedPresentation::Popout)
}

fn preview_host_transition_current(pending: bool, current_ticket: u64, ticket: u64, mount: bool, load: bool) -> bool {
    pending && current_ticket == ticket && mount && load
}

fn popup_return_allowed<T: PartialEq>(
    retired_child: T,
    child_still_current: bool,
    parent_current: bool,
    foreground: Option<T>,
) -> bool {
    child_still_current && parent_current && foreground == Some(retired_child)
}

fn popup_intent_current(intent: &AtomicBool, revision: &AtomicU64, issued: u64, typed: Option<&ScopedReceipt>) -> bool {
    intent.load(Ordering::Acquire) && revision.load(Ordering::Acquire) == issued
        && typed.is_none_or(ScopedReceipt::current)
}

fn preview_reveal_live(parent: &utility_mount::MountReceipt, child: &utility_mount::MountReceipt,
    revision: &AtomicU64, issued: u64, fenced: bool) -> bool {
    !fenced && revision.load(Ordering::Acquire) == issued && parent.is_current() && child.is_current()
}

fn mounted_search_row_current(
    mount: &utility_mount::MountReceipt, open: bool, generation: u64, search: Option<SearchId>,
    rendered_generation: u64, rendered_search: Option<SearchId>, index: usize, visible: std::ops::Range<usize>,
) -> bool {
    mount.is_current() && current_row(open, generation, search, rendered_generation, rendered_search, index, visible)
}

pub(super) fn eligible_file_row(row: &FilenameResult, expected: &std::path::Path) -> bool {
    row.kind == FileKind::File && row.path == expected
}
fn eligible_single_file_candidate(kind: FileKind, has_content: bool, current: bool, row: Option<&FilenameResult>, path: &std::path::Path) -> bool {
    kind == FileKind::File && !has_content && current && row.is_some_and(|row| eligible_file_row(row, path))
}

fn exact_inspection_file(issued: &SelectionReceipt, selected: Option<&SelectionReceipt>) -> bool {
    issued.kind == FileKind::File && selected.is_some_and(|live| {
        issued == live && issued.path.as_os_str() == live.path.as_os_str()
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SelectionReceipt {
    pub owner: EntityId,
    pub search: SearchId,
    pub generation: u64,
    selection_revision: u64,
    pub index: usize,
    pub path: PathBuf,
    pub kind: FileKind,
    pub content_key: Option<FileSearchResultKey>,
    // A file heading addresses the file, even when anchored to a content match.
    file_group: bool,
}

fn known_result_kind(kind: FileKind) -> bool {
    matches!(kind, FileKind::File | FileKind::Directory)
}

impl SelectionReceipt {
    fn addresses_content_match(&self) -> bool {
        self.content_key.is_some() && !self.file_group
    }

    pub(super) fn is_file_group(&self) -> bool { self.file_group }

    fn matches_current(&self, other: &Self) -> bool {
        self == other && self.path.as_os_str() == other.path.as_os_str()
    }

    fn same_result(&self, other: &Self) -> bool {
        self.owner == other.owner
            && self.search == other.search
            && self.generation == other.generation
            && self.index == other.index
            && self.path.as_os_str() == other.path.as_os_str()
            && self.kind == other.kind
            && self.content_key == other.content_key
            && self.file_group == other.file_group
    }
}

fn receipt_matches_sources(
    receipt: &SelectionReceipt,
    selected: Option<&SelectionReceipt>,
    menu_target: Option<&SelectionReceipt>,
) -> bool {
    selected.into_iter().chain(menu_target).any(|live| receipt.matches_current(live))
}

fn inspection_uses_row_focus(kind: SearchKind, selected: Option<&SelectionReceipt>, receipt: &SelectionReceipt) -> bool {
    kind == SearchKind::Content || selected.is_none_or(|selected| !selected.matches_current(receipt))
}

fn preview_reset_mount_current(issued: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt) -> bool {
    issued.is_current() && current.is_current() && issued.matches(current)
}

#[derive(Clone)]
pub(super) struct PreviewResetReceipt {
    child: EntityId,
    source: SelectionReceipt,
    parent: utility_mount::MountReceipt,
    load: utility_mount::MountReceipt,
    host: utility_mount::MountReceipt,
    ticket: u64,
    pub(super) window: AnyWindowHandle,
    pub(super) native: NativeWindow,
}

impl PreviewResetReceipt {
    pub(super) fn load(&self) -> &utility_mount::MountReceipt { &self.load }

    pub(super) fn matches_current(&self, current: &Self) -> bool {
        self.child == current.child && self.source == current.source && self.ticket == current.ticket
            && self.window.window_id() == current.window.window_id() && self.native == current.native
            && preview_reset_mount_current(&self.parent, &current.parent)
            && preview_reset_mount_current(&self.load, &current.load)
            && preview_reset_mount_current(&self.host, &current.host)
    }
}

pub(super) type PreviewGeometrySample = (
    UtilityNativeGeometrySample, Option<PreferredWindowSize>, NativeWindow,
);

fn manual_arrival_defers_entry_focus(
    rehosting: bool, manual: bool, destination: Option<&utility_mount::MountReceipt>,
    current: &utility_mount::MountReceipt,
) -> bool {
    rehosting && manual
        && destination.is_some_and(|mount| mount.is_current() && mount.matches(current))
}

fn installed_preview_source_current(
    installed_source: Option<&SelectionReceipt>,
    current_child: bool,
    raw_row: Option<&SelectionReceipt>,
    source: &SelectionReceipt,
) -> bool {
    current_child
        && installed_source.is_some_and(|installed| installed.same_result(source))
        && raw_row.is_some_and(|row| row.same_result(source))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DefaultResultAction { Explorer, Preview }

#[derive(Clone)]
enum ResultLaunch {
    Explorer(SelectionReceipt),
    Configured(row_menu::ConfiguredRequest),
    ContainingDirectory(row_menu::ContainingDirectoryRequest),
}

impl ResultLaunch {
    fn row(&self) -> &SelectionReceipt {
        match self {
            Self::Explorer(row) => row,
            Self::Configured(request) => request.row(),
            Self::ContainingDirectory(request) => request.row(),
        }
    }

    fn current(&self, view: &FileSearchView, owner: EntityId) -> bool {
        match self {
            Self::Explorer(row) => view.receipt_is_current(row, owner),
            Self::Configured(request) => request.is_current(view, owner),
            Self::ContainingDirectory(request) => request.is_current(view, owner),
        }
    }

    fn pending_message(&self) -> &'static str {
        match self {
            Self::Explorer(_) => "Opening in Explorer…",
            Self::Configured(request) => request.pending_message(),
            Self::ContainingDirectory(_) => "Opening containing directory…",
        }
    }

    fn run(self, current: impl Fn() -> bool) -> anyhow::Result<()> {
        anyhow::ensure!(current(), "File Search result is no longer current.");
        match self {
            Self::Configured(request) => request.run(current),
            Self::ContainingDirectory(request) => request.run(current),
            Self::Explorer(receipt) => {
                #[cfg(windows)]
                {
                    let directory = receipt.kind == FileKind::Directory;
                    anyhow::ensure!(directory || receipt.kind == FileKind::File, "Unsupported result type");
                    if directory {
                        let target = multi_launcher::file_search::actions::checked_explorer_target(&receipt.path, true)?;
                        multi_launcher::actions::exec::launch_association_if_current(target.as_os_str(), current)
                    } else {
                        multi_launcher::file_search::actions::reveal_checked_file_if_current(&receipt.path, current)
                    }
                }
                #[cfg(not(windows))]
                { let _ = receipt; anyhow::bail!("Explorer requires Windows"); }
            }
        }
    }
}

fn default_result_action(kind: SearchKind) -> DefaultResultAction {
    match kind {
        SearchKind::Filename => DefaultResultAction::Explorer,
        SearchKind::Content => DefaultResultAction::Preview,
    }
}

#[derive(Clone, Debug)]
struct ContentRow {
    path: PathBuf,
    key: FileSearchResultKey,
    found: ContentMatch,
    heading: String,
    group_start: usize,
}

fn preview_match(receipt: &SelectionReceipt, rows: &[ContentRow]) -> Option<Option<ContentMatch>> {
    let Some(key) = receipt.content_key.as_ref() else {
        return (!receipt.file_group).then_some(None);
    };
    let row = rows.get(receipt.index)?;
    if row.key != *key || row.path.as_os_str() != receipt.path.as_os_str() { return None; }
    Some((!receipt.file_group).then(|| row.found.clone()))
}

pub(super) fn sorted_preview_source_matches(
    previous: &SelectionReceipt, current: &SelectionReceipt,
    previous_found: Option<&ContentMatch>, found: &ContentMatch,
) -> bool {
    let same_location = matches!((&previous.content_key, &current.content_key), (
        Some(FileSearchResultKey::Content { path: a, line_number: al, byte_start: as_, byte_end: ae, .. }),
        Some(FileSearchResultKey::Content { path: b, line_number: bl, byte_start: bs, byte_end: be, .. }),
    ) if a == b && al == bl && as_ == bs && ae == be);
    same_location && previous.kind == FileKind::File && current.kind == FileKind::File
        && previous.file_group == current.file_group
        && previous.path.as_os_str() == current.path.as_os_str()
        && previous.owner == current.owner && previous.search == current.search
        && previous.generation == current.generation && previous.kind == current.kind
        && if previous.file_group {
            previous.content_key == current.content_key && previous_found.is_none()
        } else { previous_found == Some(found) }
}

fn match_excerpt(found: &ContentMatch) -> String {
    let line = &found.line;
    let mut split = found.byte_start.min(line.len());
    while !line.is_char_boundary(split) { split -= 1; }
    let left_reversed: String = line[..split].chars().rev().take(60).collect();
    let left: String = left_reversed.chars().rev().collect();
    let right: String = line[split..].chars().take(120).collect();
    let mut excerpt = String::new();
    if left.len() < split { excerpt.push('…'); }
    excerpt.extend(left.chars().map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch }));
    excerpt.extend(right.chars().map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch }));
    if right.len() < line.len() - split { excerpt.push('…'); }
    excerpt
}

fn append_content_rows(rows: &mut Vec<ContentRow>, occurrences: &mut HashMap<(PathIdentity, usize, usize, usize), usize>, mut file: ContentFileResult) -> result_sort::ContentGroup {
    let identity = PathIdentity::from_path(&file.path);
    let heading = format!("{} — {} · {} {}{}", file.file_name, file.path.display(), file.total_matches,
        if file.total_matches == 1 { "match" } else { "matches" },
        if file.truncated { " (per-file limit reached)" } else { "" });
    let group_start = rows.len();
    let matches = std::mem::take(&mut file.matches);
    let count = matches.len();
    for found in matches {
        let count = occurrences.entry((identity.clone(), found.line_number, found.byte_start, found.byte_end)).or_default();
        let occurrence = *count;
        *count = count.saturating_add(1);
        let key = FileSearchResultKey::Content { path: identity.clone(), line_number: found.line_number,
            byte_start: found.byte_start, byte_end: found.byte_end, occurrence };
        rows.push(ContentRow { path: file.path.clone(), key, found, heading: heading.clone(), group_start });
    }
    result_sort::ContentGroup { file, count }
}

struct SearchSource {
    term: String,
    scope: RootScope,
    roots: Vec<PathBuf>,
    kind: SearchKind,
    scope_check: search_source::ScopeCheck,
}

fn typed_source(
    draft: multi_launcher::file_search::query::SearchRequestDraft,
    canonical_root: Option<PathBuf>, current_scope: RootScope, current_roots: Vec<PathBuf>,
) -> Option<SearchSource> {
    let (scope, roots) = match (draft.root, canonical_root.as_ref()) {
        (Some(directory), Some(_)) => (RootScope::Directory, vec![directory]),
        (None, None) => (current_scope, current_roots),
        _ => return None,
    };
    let scope_check = canonical_root.map_or(search_source::ScopeCheck::Form, search_source::ScopeCheck::Typed);
    Some(SearchSource { term: draft.search_text, scope, roots, kind: draft.kind, scope_check })
}

#[derive(Clone)]
enum PreviewReturnRole { Open, Toolbar, Content(FileSearchResultKey), FileGroup(usize), Other }

struct PopupPreviewReturn {
    source: SelectionReceipt,
    selection_revision: u64,
    host: AnyWindowHandle,
    native: NativeWindow,
    mount: utility_mount::MountReceipt,
    root_visibility_revision: Option<u64>,
    focus: FocusHandle,
    baseline: Option<FocusHandle>,
}

struct GestureColdFileSearch {
    owner: EntityId,
    previous: Option<Entity<FileSearchView>>,
    receipt: ScopedReceipt,
    origin: utility_host::ColdUtilityOrigin,
    source: utility_mount::MountReceipt,
}

fn gesture_cold_commit_allowed(source: bool, destination: bool, owned: bool, current: bool) -> bool {
    source && destination && owned && current
}

fn gesture_cold_rollback_allowed<T: PartialEq>(issued: T, current: Option<T>, closed: bool, same_mount: bool, popup: bool) -> bool {
    current == Some(issued) && closed && same_mount && !popup
}

struct PreviewDockStage {
    host: utility_mount::MountReceipt,
    action: utility_mount::MountReceipt,
    parent: utility_mount::MountReceipt,
    child: EntityId,
    source: AnyWindowHandle,
    source_native: NativeWindow,
    target: AnyWindowHandle,
    target_native: NativeWindow,
}

impl PopupPreviewReturn {
    fn focus_unchanged(&self, window: &mut Window, app: &mut App) -> bool {
        window.window_handle().window_id() == self.host.window_id()
            && !window.has_active_dialog(app)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && window.focused(app) == self.baseline
    }
}

pub(super) struct FileSearchView {
    jump: Option<jump::Jump>,
    row_menu: row_menu::RowMenuState,
    pub open: bool,
    owner: EntityId,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    settings: FileSearchSettings,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) host_rehost_error: Option<String>,
    manual_rehost: bool,
    manual_destination_focus: Option<(utility_mount::MountReceipt, Option<FocusHandle>)>,
    pub(super) geometry_error: Option<String>,
    pub(super) activation_revision: Arc<AtomicU64>,
    gesture_cold: Option<GestureColdFileSearch>,
    mount_owner: utility_mount::MountOwner,
    mount_receipt: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    pub(super) outer_scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    form_focus: std::rc::Rc<std::cell::RefCell<Option<FocusHandle>>>,
    radio_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    collapsed: bool,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    coordinator: SearchCoordinator,
    activity_center: multi_launcher::activity::ActivityCenter,
    term: Entity<InputState>,
    filter: Entity<InputState>,
    refinement: refinement::Refinement,
    form: form::SearchForm,
    mode_preferences: matching_modes::ModePreferences,
    instance: u64,
    applied_matching_modes: Option<matching_modes::MatchingModes>,
    request_filters: request_filters::FilterState,
    focus: FocusHandle,
    calculate_focus: FocusHandle,
    folder_size_focus: FocusHandle,
    file_lock_focus: FocusHandle,
    #[cfg(windows)]
    file_operations_focus: FocusHandle,
    explorer_focus: FocusHandle,
    open_focus: FocusHandle,
    preview_focus: FocusHandle,
    filename_focus: HashMap<usize, FocusHandle>,
    content_focus: HashMap<FileSearchResultKey, FocusHandle>,
    content_group_focus: HashMap<usize, FocusHandle>,
    preview: Option<Entity<file_search_preview::FileSearchPreview>>,
    preview_source: Option<SelectionReceipt>,
    preview_popup: Option<AnyWindowHandle>,
    preview_reveal: Option<(u64, utility_host::ForegroundDelivery)>,
    preview_geometry: Option<utility_host::ShellGeometry>,
    preview_host_pending: bool,
    preview_host_ticket: u64,
    preview_dock: Option<PreviewDockStage>,
    preview_return_role: PreviewReturnRole,
    preview_needs_baseline: bool,
    preview_retiring: Vec<RetiringHashWindow>,
    preview_owner: utility_mount::MountOwner,
    launch_authority: Arc<AtomicBool>,
    pending_launch: Option<ResultLaunch>,
    escape_waiting_for_release: bool,
    generation: u64,
    active: Option<SearchId>,
    validating: bool,
    pending_row_search: Option<search_source::RowSearchOwner>,
    applied_metadata: Option<multi_launcher::file_search::predicate::ResolvedMetadata>,
    status: String,
    diagnostics: diagnostics::DiagnosticsState,
    export_state: export_results::ExportState,
    filename_columns: filename_columns::ColumnState,
    file_lock_error: Option<(SelectionReceipt, String)>,
    results: Vec<FilenameResult>,
    content_rows: Vec<ContentRow>,
    content_groups: Vec<result_sort::ContentGroup>,
    content_files: usize,
    content_total_matches: usize,
    content_occurrences: HashMap<(PathIdentity, usize, usize, usize), usize>,
    kind: SearchKind,
    selected: Option<usize>,
    selection_revision: u64,
    page: usize,
    results_scroll: ScrollHandle,
    arrow_reveal: Option<(u64, usize)>,
    _subscriptions: Vec<Subscription>,
}

impl FileSearchView {
    pub(super) fn has_gesture_cold(&self) -> bool { self.gesture_cold.is_some() }

    pub(super) fn apply_configuration(&mut self, settings: FileSearchSettings, cx: &mut Context<Self>) {
        self.cancel_search(cx);
        self.coordinator.reconfigure_from_settings(settings.clone());
        self.form.match_options.case_sensitive = settings.case_sensitive;
        self.form.match_options.include_hidden = settings.include_hidden_files;
        self.settings = settings;
        cx.notify();
    }

    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        activity: multi_launcher::activity::ActivityCenter,
        settings: FileSearchSettings,
        native: Option<NativeWindow>,
    ) -> Self {
        let term = cx.new(|cx| InputState::new(window, cx).placeholder("Search text"));
        let filter = refinement::input(window, cx);
        let focus = cx.focus_handle();
        let explorer_focus = cx.focus_handle();
        let mut subscriptions = vec![
            cx.on_focus_out(&focus, window, |this, _, _, _| {
                this.escape_waiting_for_release = false;
            }),
            cx.observe_window_activation(window, |this, window, _| {
                if !window.is_window_active() {
                    this.escape_waiting_for_release = false;
                    this.launch_authority.store(false, Ordering::Release);
                }
            }),
            cx.on_blur(&explorer_focus, window, |this, _, _| {
                this.launch_authority.store(false, Ordering::Release);
            }),
        ];
        {
            subscriptions.push(cx.subscribe(
                &term,
                |this, _, event: &InputEvent, cx| { if this.rehosting || this.form.picker_pending { return; } match event {
                    InputEvent::Change => {
                        this.invalidate("Search changed. Search again.", cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        this.start(cx);
                    }
                    _ => {}
                } },
            ));
        }
        let mount_owner = utility_mount::MountOwner::default();
        let mount_receipt = mount_owner.attach();
        let host = window.window_handle();
        let form = form::SearchForm::new(&settings);
        let mode_preferences = matching_modes::ModePreferences::new(&settings.ui_preferences);
        let request_filters = request_filters::FilterState::new(&settings.ui_preferences);
        let mut view = Self {
            jump: None,
            open: true,
            owner: cx.entity_id(),
            popout: false, rehosting: false, presentation_error: None, host_rehost_error: None, manual_rehost: false, manual_destination_focus: None, geometry_error: None,
            activation_revision: Arc::new(AtomicU64::new(0)), gesture_cold: None, mount_owner, mount_receipt, host, native,
            outer_scroll: ScrollHandle::new(),
            form_scroll: ScrollHandle::new(),
            form_focus: Default::default(),
            radio_focus: Default::default(),
            collapsed: false, title_focus: cx.focus_handle(), resize_focus: cx.focus_handle(),
            root,
            admission,
            coordinator: activity_coordinator(settings.clone(), &activity),
            activity_center: activity,
            settings,
            term,
            filter,
            refinement: refinement::Refinement::default(),
            row_menu: row_menu::RowMenuState::default(),
            form,
            mode_preferences,
            instance: NEXT_FILE_SEARCH_INSTANCE.fetch_add(1, Ordering::Relaxed),
            applied_matching_modes: None,
            request_filters,
            focus,
            calculate_focus: cx.focus_handle(),
            folder_size_focus: cx.focus_handle(),
            file_lock_focus: cx.focus_handle(),
            #[cfg(windows)]
            file_operations_focus: cx.focus_handle(),
            explorer_focus,
            open_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            filename_focus: HashMap::new(),
            content_focus: HashMap::new(),
            content_group_focus: HashMap::new(),
            preview: None,
            preview_source: None,
            preview_popup: None,
            preview_reveal: None,
            preview_geometry: None,
            preview_host_pending: false,
            preview_host_ticket: 0,
            preview_dock: None,
            preview_return_role: PreviewReturnRole::Other,
            preview_needs_baseline: false,
            preview_retiring: Vec::new(),
            preview_owner: utility_mount::MountOwner::default(),
            launch_authority: Arc::new(AtomicBool::new(false)),
            pending_launch: None,
            escape_waiting_for_release: false,
            generation: 0,
            active: None,
            validating: false,
            pending_row_search: None,
            applied_metadata: None,
            status: String::new(),
            diagnostics: diagnostics::DiagnosticsState::new(cx),
            export_state: export_results::ExportState::new(cx.focus_handle()),
            filename_columns: filename_columns::ColumnState::default(),
            file_lock_error: None,
            results: Vec::new(),
            content_rows: Vec::new(),
            content_groups: Vec::new(),
            content_files: 0,
            content_total_matches: 0,
            content_occurrences: HashMap::new(),
            kind: SearchKind::Filename,
            selected: None,
            selection_revision: 0,
            page: 0,
            results_scroll: ScrollHandle::new(),
            arrow_reveal: None,
            _subscriptions: subscriptions,
        };
        let subscription = view.subscribe_refinement(cx);
        view._subscriptions.push(subscription);
        view.initialize_request_filters(cx);
        view
    }

    pub(super) fn native_title(&self) -> SharedString {
        format!("File Search — {}", self.instance).into()
    }

    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt { self.mount_receipt.clone() }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount_receipt.is_current() && self.host.window_id() == id
    }
    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_reveal = None;
        let term_value = self.term.read(cx).value().to_string();
        let roots = self.directory_draft(cx);
        let term = cx.new(|cx| InputState::new(window, cx).placeholder("Search text"));
        term.update(cx, |input, cx| input.set_value(term_value, window, cx));
        self.replace_refinement_input(window, cx);
        if self.rehosting {
            term.update(cx, |input, cx| input.set_readonly(true, cx));
        }
        self.retire_explorer();
        self.mount_receipt = self.mount_owner.attach();
        self.filename_columns.cancel_resize();
        self.manual_destination_focus = self.manual_rehost.then(|| {
            (self.mount_receipt.clone(), window.focused(cx))
        });
        self.host = host;
        self.native = native;
        self.jump = None;
        self.radio_focus.get_mut().clear();
        self.focus = cx.focus_handle();
        self.calculate_focus = cx.focus_handle();
        self.folder_size_focus = cx.focus_handle();
        self.file_lock_focus = cx.focus_handle();
        #[cfg(windows)]
        { self.file_operations_focus = cx.focus_handle(); }
        self.explorer_focus = cx.focus_handle();
        self.open_focus = cx.focus_handle();
        self.preview_focus = cx.focus_handle();
        self.filename_focus.clear();
        self.content_focus.clear();
        self.content_group_focus.clear();
        if let PreviewReturnRole::Content(key) = &self.preview_return_role {
            self.content_focus.insert(key.clone(), cx.focus_handle());
        }
        if let PreviewReturnRole::FileGroup(index) = &self.preview_return_role {
            self.content_group_focus.insert(*index, cx.focus_handle());
        }
        self.term = term;
        self.restore_directory_rows(roots, window, cx);
        self.rebind_filter_inputs(window, cx);
        let receipt = self.mount_receipt.clone();
        let mut subscriptions = Vec::new();
        let focus_receipt = receipt.clone();
        subscriptions.push(cx.on_focus_out(&self.focus, window, move |this, _, _, _| {
            if focus_receipt.is_current() { this.escape_waiting_for_release = false; }
        }));
        let activation_receipt = receipt.clone();
        subscriptions.push(cx.observe_window_activation(window, move |this, window, _| {
            if activation_receipt.is_current() && !window.is_window_active() {
                this.escape_waiting_for_release = false; this.retire_explorer();
            }
        }));
        let blur_receipt = receipt.clone();
        subscriptions.push(cx.on_blur(&self.explorer_focus, window, move |this, _, _| {
            if blur_receipt.is_current() { this.retire_explorer(); }
        }));
        {
            let receipt = receipt.clone();
            subscriptions.push(cx.subscribe(&self.term, move |this, _, event: &InputEvent, cx| {
                if !receipt.is_current() || this.rehosting || this.form.picker_pending { return; }
                match event {
                    InputEvent::Change => { this.invalidate("Search changed. Search again.", cx); cx.notify(); }
                    InputEvent::PressEnter { secondary: false, shift: false } => this.start(cx),
                    _ => {}
                }
            }));
        }
        subscriptions.push(self.subscribe_refinement(cx));
        self._subscriptions = subscriptions;
    }
    fn manual_arrival_owns_initial_focus(&self) -> bool {
        manual_arrival_defers_entry_focus(
            self.rehosting, self.manual_rehost,
            self.manual_destination_focus.as_ref().map(|(mount, _)| mount),
            &self.mount_receipt,
        )
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_cold.is_some() { return; }
        if self.manual_arrival_owns_initial_focus() { return; }
        if self.mount_receipt.is_current() && self.host.window_id() == window.window_handle().window_id() {
            if !self.popout && self.collapsed {
                self.collapsed = false;
                cx.notify();
            }
            self.term.focus_handle(cx).focus(window, cx);
        }
    }
    pub(super) fn complete_host_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.host_rehost_error.take().is_some() {
            cx.notify();
        }
        if std::mem::take(&mut self.manual_rehost) {
            // The stock manual transition lands on the pane rather than
            // redirecting the first keystroke to an editor in the new host.
            if self.manual_destination_focus.take().is_some_and(|(mount, focus)| {
                mount.is_current() && mount.matches(&self.mount_receipt)
                    && focus == window.focused(cx)
            }) && self.is_mounted_in(window.window_handle().window_id(), self.popout)
                && window.is_window_active() && !window.has_active_dialog(cx)
            {
                self.focus.focus(window, cx);
            }
            self.settle_preview_focus_baseline(window, cx);
        } else {
            self.settle_host_focus(window, cx);
        }
    }

    pub(super) fn settle_host_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_cold.is_some() { return; }
        // The shown native shell requests interim focus before after_popout;
        // likewise the launcher can reapply its docked top-pane focus.
        if self.manual_arrival_owns_initial_focus() { return; }
        self.focus_host(window, cx);
        self.settle_preview_focus_baseline(window, cx);
    }

    fn settle_preview_focus_baseline(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.preview_needs_baseline {
            let baseline = window.focused(cx);
            if let Some(child) = self.preview.clone().filter(|_| self.preview_popup.is_some()) {
                child.update(cx, |child, _| child.set_return_baseline(baseline));
            }
            self.preview_needs_baseline = false;
        }
    }

    pub(super) fn host_native(&self) -> Option<NativeWindow> { self.native }
    pub(super) fn focus_dock_destination(
        &mut self, destination: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !destination.is_current() || !destination.matches(&self.mount_receipt)
            || !self.is_mounted_in(window.window_handle().window_id(), false)
            || self.admission.is_fenced() || window.has_active_dialog(cx)
        {
            return false;
        }
        if self.manual_rehost {
            if !self.manual_arrival_owns_initial_focus() { return false; }
            if !self.focus.is_focused(window) {
                if !self.manual_destination_focus.as_ref().is_some_and(|(mount, arrival)| {
                    mount.matches(destination) && *arrival == window.focused(cx)
                }) {
                    return false;
                }
                // The transport verifies native activation after this focus
                // delivery. A manual Dock must acknowledge the neutral pane.
                self.focus.focus(window, cx);
            }
            return self.focus.is_focused(window);
        }
        self.focus_host(window, cx);
        self.term.focus_handle(cx).is_focused(window)
    }
    pub(super) fn set_host_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        if value { self.preview_reveal = None; self.retire_explorer(); }
        self.rehosting = value;
        self.term.update(cx, |input, cx| input.set_readonly(value, cx));
        self.filter.update(cx, |input, cx| input.set_readonly(value, cx));
        self.set_directory_readonly(value, cx);
        self.set_request_filter_inputs_readonly(value, cx);
        if !value {
            if !self.popout && self.gesture_cold.is_some() { self.rollback_gesture_cold(cx); }
            self.refresh_scope_roots(cx);
            if let Some(child) = self.preview.clone() {
                let mount = self.mount_receipt.clone();
                let focus = if self.preview_popup.is_none() && self.popout { None } else { match &self.preview_return_role {
                    PreviewReturnRole::Open => Some(self.open_focus.clone()),
                    PreviewReturnRole::Toolbar => Some(self.preview_focus.clone()),
                    PreviewReturnRole::Content(key) => self.content_focus.get(key).cloned(),
                    PreviewReturnRole::FileGroup(index) => self.content_group_focus.get(index).cloned(),
                    PreviewReturnRole::Other => None,
                }};
                self.preview_needs_baseline = !child.read(cx).parent_matches(&mount);
                child.update(cx, |child, cx| { child.bind_parent(mount, focus); cx.notify(); });
            }
        }
    }

    pub(super) fn gesture_transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_cold.as_ref().is_none_or(|open| !modal && !window.has_active_prompt()
            && window.is_window_active() && window.window_handle().window_id() == open.origin.host.window_id()
            && checked_native_window(window).ok().flatten() == Some(open.origin.native)
            && current_foreground_identity() == Some(open.origin.native.identity)
            && !root.root_menu_or_dialog_open(&window.context_stack())
            && window.focused(cx).as_ref() == Some(&open.origin.focus)
            && root.file_search_typed_receipt_current(&open.receipt, cx))
    }

    pub(super) fn gesture_transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_cold.as_ref().is_none_or(|open| self.popout && self.rehosting && self.mount_receipt.is_current()
            && root.file_search.as_ref().is_some_and(|view| view.entity_id() == open.owner)
            && root.file_search_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == self.native)
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && root.file_search_typed_receipt_current(&open.receipt, cx))
    }

    fn rollback_gesture_cold(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_cold.take() else { return; };
        self.shutdown(cx);
        let retired = self.mount_receipt.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let (current, closed, same_mount) = root.file_search.as_ref().map(|view| {
                    let state = view.read(cx);
                    (Some(view.entity_id()), !state.open, !retired.is_current() && state.mount_receipt.matches(&retired))
                }).unwrap_or((None, false, false));
                if gesture_cold_rollback_allowed(open.owner, current, closed, same_mount, root.file_search_popup.is_some()) {
                    root.file_search = open.previous;
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn begin_gesture_transfer(&self, source: &utility_mount::MountReceipt) -> Result<Option<u64>, String> {
        let Some(open) = self.gesture_cold.as_ref() else { return Ok(None); };
        if !source.is_current() || !open.source.matches(source) || !self.mount_receipt.matches(source) {
            return Err("The File Search gesture source changed.".into());
        }
        Ok(Some(1))
    }

    pub(super) fn commit_gesture_transfer(&mut self, ticket: Option<u64>, source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt, native: Option<NativeWindow>, window: &mut Window,
        cx: &mut Context<Self>) -> Result<(), String> {
        let Some(open) = self.gesture_cold.as_ref() else { return Err("The File Search gesture was superseded.".into()); };
        let modal = window.has_active_dialog(cx);
        let destination_current = !modal && !window.has_active_prompt() && window.is_window_active()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && self.popout && self.rehosting && self.is_mounted_in(window.window_handle().window_id(), true)
            && native.is_some_and(|native| self.native == Some(native)
                && checked_native_window(window).ok().flatten() == Some(native)
                && current_foreground_identity() == Some(native.identity));
        let owned = ticket == Some(1) && open.source.matches(source)
            && destination.is_current() && destination.matches(&self.mount_receipt);
        let Some(root) = self.root.upgrade() else { return Err("The launcher is unavailable.".into()); };
        let source_current = open.origin.host.update(cx, |_, source_window, app| {
            let modal = source_window.has_active_dialog(app);
            let root = root.read(app);
            !modal && !source_window.has_active_prompt()
                && root.root_window == Some(open.origin.host) && root.native_window == Some(open.origin.native)
                && checked_native_window(source_window).ok().flatten() == Some(open.origin.native)
                && source_window.focused(app).as_ref() == Some(&open.origin.focus)
                && root.external_owner_is_current(Some(&open.origin.focus), source_window, app)
                && !root.root_menu_or_dialog_open(&source_window.context_stack())
        }).unwrap_or(false);
        let root_current = {
            let root = root.read(cx);
            root.file_search.as_ref().is_some_and(|view| view.entity_id() == open.owner)
                && root.file_search_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == self.native)
                && root.file_search_typed_receipt_current(&open.receipt, cx)
        };
        if !gesture_cold_commit_allowed(source_current, destination_current, owned, root_current) {
            return Err("The File Search gesture source or destination changed.".into());
        }
        let receipt = open.receipt.clone();
        if !self.start_typed(receipt, window, cx) { return Err("The File Search gesture could not start.".into()); }
        self.gesture_cold = None;
        Ok(())
    }
    pub(super) fn host_effect_pending(&self, cx: &App) -> bool {
        self.form.picker_pending || self.pending_launch.is_some() || self.export_state.pending || self.preview_host_pending
            || self.preview_retiring.iter().any(|item| item.native_window.is_none())
            || self.preview.as_ref().is_some_and(|preview| preview.read(cx).effect_pending())
    }
    pub(super) fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_from(popout, false, cx);
    }

    fn request_rehost_from(&mut self, popout: bool, manual: bool, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.form.picker_pending || self.preview_host_pending || self.pending_launch.is_some()
            || self.export_state.pending || self.admission.is_fenced() || self.popout == popout || !self.mount_receipt.is_current() { return; }
        if !self.settle_request_filter_inputs(cx) { return; }
        let filter = self.filter.read(cx);
        if filter.preflight_transfer_to(filter).is_err() {
            self.presentation_error = Some("Finish editing the result filter before moving File Search.".into());
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        if self.preview.as_ref().is_some_and(|child| child.read(cx).effect_pending())
            || root.read(cx).external_launch.auxiliary_effect_pending() { self.status = "Wait for the Preview action to finish.".into(); cx.notify(); return; }
        if let Some(child) = self.preview.clone() {
            child.update(cx, |child, cx| { child.suspend_actions(); cx.notify(); });
        }
        let visibility_revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source, foreground_authorized: native_window_is_valid(source) && current_foreground_identity() == Some(source.identity),
            visibility_revision,
        });
        self.manual_rehost = manual;
        self.retire_explorer();
        self.set_host_rehosting(true, cx);
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let source = self.mount_receipt.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_file_search_rehost(popout, gesture, source, cx)); }).detach();
        cx.notify();
    }

    fn invalidate(&mut self, message: &str, cx: &mut Context<Self>) {
        self.invalidate_export_projection();
        self.set_page(0, cx);
        self.generation = self.generation.wrapping_add(1).max(1);
        if self.active.take().is_some() {
            self.coordinator.cancel_and_retire();
            // Close the retired receiver so queued results cannot delay the next search.
            self.coordinator = activity_coordinator(self.settings.clone(), &self.activity_center);
        }
        self.validating = false;
        self.pending_row_search = None;
        self.applied_matching_modes = None;
        self.request_filters.applied = None;
        self.applied_metadata = None;
        self.results.clear();
        self.content_rows.clear();
        self.content_groups.clear();
        self.refinement.reset_results();
        self.content_files = 0;
        self.content_total_matches = 0;
        self.content_occurrences.clear();
        self.diagnostics.reset();
        self.status = message.to_owned();
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.status = match self.kind {
                SearchKind::Filename => "Enter filename text, then search.",
                SearchKind::Content => "Enter content text, then search.",
            }.to_owned();
        }
        self.open = true;
        self.collapsed = false;
        self.refresh_scope_roots(cx);
        self.term.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && (self.row_menu.owns_focus(window, cx) || (!self.popout && (self.title_focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)))
            || self.focus.contains_focused(window, cx) || (self.preview_popup.is_none()
            && self.preview.as_ref().is_some_and(|child| {
                let child = child.read(cx);
                child.host() == window.window_handle().window_id() && child.owns_focus(window, cx)
            })))
    }

    // Menu actions on an unselected result retain that row's focus.
    fn inspection_focus(&self, receipt: &SelectionReceipt, toolbar: &FocusHandle) -> Option<FocusHandle> {
        if !self.receipt_is_current(receipt, self.owner) { return None; }
        if inspection_uses_row_focus(self.kind, self.selected_receipt(self.owner).as_ref(), receipt) {
            self.row_focus(receipt)
        } else {
            Some(toolbar.clone())
        }
    }

    pub(super) fn hash_action_focus(&self, receipt: &SelectionReceipt, _: &App) -> FocusHandle {
        self.inspection_focus(receipt, &self.calculate_focus).unwrap_or_else(|| self.calculate_focus.clone())
    }
    pub(super) fn hash_action_is_focused(&self, receipt: &SelectionReceipt, window: &Window) -> bool {
        self.inspection_focus(receipt, &self.calculate_focus).is_some_and(|focus| focus.is_focused(window))
    }

    pub(super) fn retire_explorer(&self) {
        if let Some(owner) = &self.pending_row_search { owner.revoke(); }
        self.launch_authority.store(false, Ordering::Release);
        self.row_menu.revoke_copy();
    }

    fn track_retiring_preview(&mut self, popup: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) -> Option<Arc<HashWakeSignal>> {
        let id = popup.window_id();
        if self.preview_retiring.iter().any(|item| item.window.window_id() == id) { return None; }
        self.preview_retiring.push(RetiringHashWindow { window: popup, native_window: native });
        let weak = cx.entity().downgrade();
        if native.is_none() {
            let signal = Arc::new(HashWakeSignal::default());
            let closed_signal = signal.clone();
            let subscription = cx.on_window_closed(move |app, closed| {
                if closed == id {
                    let _ = weak.update(app, |view, _| view.preview_retiring.retain(|item| item.window.window_id() != id));
                    closed_signal.notify();
                }
            });
            let waiter = signal.clone();
            cx.spawn(async move |_, _| { let _subscription = subscription; waiter.wait().await; }).detach();
            Some(signal)
        } else {
            cx.spawn(async move |_, cx| {
                if wait_for_hash_window_retirement(cx, native).await {
                    let _ = weak.update(cx, |view, _| view.preview_retiring.retain(|item| item.window.window_id() != id));
                }
            }).detach();
            None
        }
    }
    fn remove_retiring_preview(&mut self, popup: AnyWindowHandle, signal: Option<Arc<HashWakeSignal>>, cx: &mut Context<Self>) {
        if popup.update(cx, |_, window, _| window.remove_window()).is_err() {
            self.preview_retiring.retain(|item| item.window.window_id() != popup.window_id());
            if let Some(signal) = signal { signal.notify(); }
        }
    }
    pub(super) fn report_preview_presentation_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.status = format!("Could not save Preview presentation: {error}"); cx.notify();
    }
    pub(super) fn set_preview_geometry_error(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if let Some(message) = message { self.status = format!("Preview geometry: {message}"); }
        else if self.status.starts_with("Preview geometry:") { self.status = "Preview geometry saved.".into(); }
        cx.notify();
    }
    pub(super) fn take_preview_retiring(&mut self) -> Vec<RetiringHashWindow> { std::mem::take(&mut self.preview_retiring) }
    pub(super) fn preview_windows_for_restart(&mut self, cx: &App) -> Result<Vec<(AnyWindowHandle, NativeWindow)>, String> {
        if self.preview_host_pending {
            return Err("File Search Preview is changing its host.".into());
        }
        self.preview_retiring.retain(|item| item.native_window.is_none_or(native_window_is_valid));
        if !self.preview_retiring.is_empty() { return Err("A File Search Preview window has not retired.".into()); }
        match (self.preview_popup, self.preview.as_ref()) {
            (Some(host), Some(child)) => child.read(cx).native().map(|native| vec![(host, native)])
                .ok_or_else(|| "File Search Preview has no checked native handle.".to_owned()),
            _ => Ok(Vec::new()),
        }
    }
    pub(super) fn retire_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(retiring) = self.detach_preview(cx) {
            let signal = self.track_retiring_preview(retiring.window, retiring.native_window, cx);
            self.remove_retiring_preview(retiring.window, signal, cx);
        }
    }

    fn detach_preview(&mut self, cx: &mut Context<Self>) -> Option<RetiringHashWindow> {
        self.preview_reveal = None;
        self.preview_dock = None;
        self.preview_source = None;
        if let Some(sample) = self.take_preview_geometry(true) {
            let root = self.root.clone();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.record_file_preview_geometry(sample, cx));
            }).detach();
        }
        let native_window = if let Some(child) = self.preview.take() {
            let native = child.read(cx).transferring_source_native().or_else(|| child.read(cx).native());
            child.update(cx, |child, _| child.retire());
            cx.notify();
            native
        } else {
            // Also revoke a reserved load while a fresh popup is still opening.
            self.preview_owner.retire();
            None
        };
        self.preview_popup.take().map(|window| RetiringHashWindow { window, native_window })
    }

    pub(super) fn native_preview_reset_receipt(&self, cx: &App) -> Option<PreviewResetReceipt> {
        if !self.open || self.rehosting || self.preview_host_pending || self.preview_dock.is_some()
            || !self.mount_receipt.is_current() || self.admission.is_fenced()
        { return None; }
        let child = self.preview_entity(cx)?;
        let preview = child.read(cx);
        let window = self.preview_popup?;
        let native = preview.native()?;
        let load = preview.load_receipt();
        let geometry = self.preview_geometry.as_ref()?;
        if geometry.native != native || !preview_reset_mount_current(&geometry.receipt, &load) { return None; }
        let host = preview.popup_reset_host(window.window_id(), native, &self.mount_receipt)?;
        Some(PreviewResetReceipt {
            child: child.entity_id(), source: preview.receipt().clone(), parent: self.mount_receipt.clone(),
            load, host, ticket: self.preview_host_ticket, window, native,
        })
    }

    pub(super) fn with_preview_geometry<R>(&mut self, f: impl FnOnce(&mut utility_host::ShellGeometry) -> R) -> Option<R> {
        self.preview_geometry.as_mut().map(f)
    }

    pub(super) fn take_ready_preview_reset(&mut self) -> Option<UtilitySizeRevision> {
        self.preview_geometry.as_mut().and_then(utility_host::ShellGeometry::take_ready_reset)
    }

    pub(super) fn take_preview_geometry(&mut self, detach: bool) -> Option<PreviewGeometrySample> {
        let sample = self.preview_geometry.as_ref()
            .and_then(|geometry| geometry.take().map(|(sample, factory)| (sample, factory, geometry.native)));
        if detach { self.preview_geometry = None; }
        sample
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.row_menu.revoke_target();
        self.launch_authority.store(false, Ordering::Release);
        if self.selected == Some(index) && self.preview_source.as_ref().is_some_and(|source| source.index != index) {
            self.retire_preview(cx);
        }
        self.set_selection(Some(index), cx);
        cx.notify();
    }

    fn update_selection(&mut self, selected: Option<usize>) -> bool {
        if self.selected == selected { return false; }
        self.invalidate_export_projection();
        self.retire_explorer();
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.selected = selected;
        true
    }

    fn set_selection(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        if self.update_selection(selected) {
            self.retire_preview(cx);
        }
    }

    fn set_refined_selection(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        if !self.update_selection(selected) { return; }
        if let Some(child) = self.preview.as_ref().filter(|_| {
            self.preview_source.as_ref().is_some_and(|source| selected.is_none_or(|index| index == source.index))
        }) {
            child.update(cx, |child, _| child.revoke_effect_lease());
        } else {
            // A native candidate that has not installed its document still needs a live row.
            self.retire_preview(cx);
        }
    }

    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.invalidate("Search closed.", cx);
        self.escape_waiting_for_release = false;
        self.open = false;
        self.mount_owner.retire();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || self.form.picker_pending || self.pending_launch.is_some() || self.export_state.pending
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || self.root.upgrade().is_some_and(|root| root.read(cx).external_launch.auxiliary_effect_pending()) { return; }
        if self.popout {
            let _ = self.root.update(cx, |root, cx| root.drain_file_search_geometry(cx, true));
            self.shutdown(cx); window.remove_window(); return;
        }
        self.shutdown(cx);
        let _ = self.root.update(cx, |root, cx| {
            root.floating_workspace.unmount(FLOATING_KEY);
            root.query.focus_handle(cx).focus(window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn selected_receipt(&self, owner: EntityId) -> Option<SelectionReceipt> {
        let index = self.selected?;
        self.visible_row_receipt(owner, index)
    }

    fn visible_row_receipt(&self, owner: EntityId, index: usize) -> Option<SelectionReceipt> {
        if owner != self.owner { return None; }
        let position = self.refinement.position(index)?;
        let search = self.active?;
        if !current_row(
            self.open,
            self.generation,
            self.active,
            self.generation,
            Some(search),
            position,
            self.visible_rows(),
        ) {
            return None;
        }
        self.raw_row_receipt(owner, index)
    }

    fn raw_row_receipt(&self, owner: EntityId, index: usize) -> Option<SelectionReceipt> {
        let search = self.active?;
        match self.kind {
            SearchKind::Filename => {
                let row = self.results.get(index)?;
                Some(SelectionReceipt {
                    owner, search, generation: self.generation, selection_revision: self.selection_revision, index, path: row.path.clone(), kind: row.kind, content_key: None, file_group: false,
                })
            }
            SearchKind::Content => {
                let row = self.content_rows.get(index)?;
                Some(SelectionReceipt { owner, search, generation: self.generation, selection_revision: self.selection_revision, index,
                    path: row.path.clone(), kind: FileKind::File, content_key: Some(row.key.clone()), file_group: false })
            }
        }
    }

    fn file_group_heading(&self, index: usize) -> bool {
        if self.kind != SearchKind::Content { return false; }
        let Some(position) = self.refinement.position(index) else { return false; };
        let visible = self.visible_rows();
        if !visible.contains(&position) { return false; }
        let Some(row) = self.content_rows.get(index) else { return false; };
        position == visible.start || self.content_rows
            .get(self.refinement.original_index(position - 1))
            .is_some_and(|previous| previous.group_start != row.group_start)
    }

    fn visible_file_group_heading(&self, index: usize) -> Option<usize> {
        let row = self.content_rows.get(index)?;
        let mut position = self.refinement.position(index)?;
        let visible = self.visible_rows();
        if !visible.contains(&position) { return None; }
        while position > visible.start {
            let previous = self.refinement.original_index(position - 1);
            if self.content_rows.get(previous)?.group_start != row.group_start { break; }
            position -= 1;
        }
        Some(self.refinement.original_index(position))
    }

    fn menu_row_receipt(&self, owner: EntityId, index: usize, file_group: bool) -> Option<SelectionReceipt> {
        if file_group && !self.file_group_heading(index) { return None; }
        let mut row = self.visible_row_receipt(owner, index)?;
        if file_group && row.content_key.is_none() { return None; }
        row.file_group = file_group;
        Some(row)
    }

    fn raw_menu_row_receipt(&self, owner: EntityId, index: usize, file_group: bool) -> Option<SelectionReceipt> {
        let mut row = self.raw_row_receipt(owner, index)?;
        if file_group && row.content_key.is_none() { return None; }
        row.file_group = file_group;
        Some(row)
    }

    pub(super) fn preview_is_current(&self, child: EntityId, receipt: &SelectionReceipt) -> bool {
        self.open && installed_preview_source_current(
            self.preview_source.as_ref(),
            self.preview.as_ref().is_some_and(|preview| preview.entity_id() == child),
            self.raw_menu_row_receipt(self.owner, receipt.index, receipt.file_group).as_ref(),
            receipt,
        )
    }

    fn install_preview(&mut self, preview: Entity<file_search_preview::FileSearchPreview>, cx: &App) {
        self.preview_source = Some(preview.read(cx).receipt().clone());
        self.preview = Some(preview);
    }

    pub(super) fn preview_entity(&self, cx: &App) -> Option<Entity<file_search_preview::FileSearchPreview>> {
        self.preview.as_ref().filter(|child| self.preview_is_current(child.entity_id(), child.read(cx).receipt())).cloned()
    }

    pub(super) fn preview_host_current(&self, child: EntityId, host: WindowId, popup: bool) -> bool {
        self.open && !self.rehosting && !self.preview_host_pending && self.mount_receipt.is_current()
            && self.preview.as_ref().is_some_and(|preview| preview.entity_id() == child)
            && if popup { self.preview_popup.is_some_and(|window| window.window_id() == host) }
               else { self.preview_popup.is_none() }
    }

    pub(super) fn preview_dock_destination(
        &self, receipt: &utility_mount::MountReceipt, window: WindowId, cx: &App,
    ) -> Option<Entity<file_search_preview::FileSearchPreview>> {
        let stage = self.preview_dock.as_ref()?;
        let child = self.preview_entity(cx)?;
        if self.preview_host_pending && !self.rehosting && self.mount_receipt.matches(&stage.parent)
            && stage.parent.is_current() && stage.host.matches(receipt) && stage.target.window_id() == window
            && child.entity_id() == stage.child
            && self.preview_popup.is_some_and(|popup| popup.window_id() == stage.source.window_id())
            && child.read(cx).transferring_source_native() == Some(stage.source_native)
            && child.read(cx).staged_dock_current(receipt, &stage.action, window, stage.target_native)
        {
            Some(child)
        } else {
            None
        }
    }

    pub(super) fn request_child_rehost(
        &mut self, id: EntityId, action: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.rehosting || self.preview_host_pending || !self.mount_receipt.is_current() || window.has_active_dialog(cx) {
            return;
        }
        let Some(child) = self.preview_entity(cx).filter(|child| child.entity_id() == id) else { return };
        let view = child.read(cx);
        let Some(native) = view.native() else { return };
        if !view.action_is_current(action) || !view.scope_current() || view.effect_pending()
            || view.host() != window.window_handle().window_id() || !view.owns_focus(window, cx)
            || !window.is_window_active() || current_foreground_identity() != Some(native.identity)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else { return };
        let Some(focus) = window.focused(cx) else { return };
        if root.read(cx).external_launch.auxiliary_effect_pending()
            || !root.read(cx).external_owner_is_current(Some(&focus), window, cx)
        {
            return;
        }
        if let Some(popup) = self.preview_popup.filter(|popup| popup.window_id() == view.host()) {
            self.dock_popup_preview(child, popup, native, cx);
        } else if self.preview_popup.is_none() {
            let receipt = view.receipt().clone();
            self.promote_inline_preview(child, receipt, focus, window, cx, true);
        }
    }

    fn dock_popup_preview(
        &mut self, child: Entity<file_search_preview::FileSearchPreview>, source: AnyWindowHandle,
        source_native: NativeWindow, cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.upgrade() else { return };
        let state = root.read(cx);
        let (Some(target), Some(target_native)) = (state.root_window, state.native_window) else { return };
        if target_native == source_native || !native_window_is_valid(target_native) { return; }
        let visibility = state.root_visibility.clone();
        let Some(permit) = self.admission.admit() else { return };
        let Some((host, action)) = child.update(cx, |child, cx| {
            let stage = child.stage_dock(target, target_native);
            cx.notify();
            stage
        }) else { return };
        self.preview_reveal = None;
        self.preview_host_pending = true;
        self.preview_host_ticket = self.preview_host_ticket.wrapping_add(1).max(1);
        let ticket = self.preview_host_ticket;
        self.preview_dock = Some(PreviewDockStage {
            host: host.clone(), action, parent: self.mount_receipt.clone(), child: child.entity_id(),
            source, source_native, target, target_native,
        });
        let gesture = hash_dock::Gesture {
            source: source_native,
            foreground_authorized: true,
            visibility_revision: visibility.request_revision.load(Ordering::Acquire),
        };
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let revision = if let Some((ack, accepted)) =
                visibility.request_utility_visible(utility_mount::UtilityKind::FileSearch, gesture, host.clone())
            {
                ack.wait().await;
                accepted.load(Ordering::Acquire)
            } else {
                0
            };
            let committed = weak.update(cx, |view, cx| {
                if view.preview_host_ticket != ticket { return None; }
                let Some(stage) = view.preview_dock.as_ref() else {
                    view.preview_host_pending = false;
                    return None;
                };
                let destination_current = view.preview_dock_destination(&host, stage.target.window_id(), cx).is_some();
                let accepted = revision != 0 && destination_current
                    && json_utility::native_host_current(&visibility, revision, Some(target_native), false)
                    && current_foreground_identity() == Some(target_native.identity);
                view.preview_dock = None;
                view.preview_host_pending = false;
                let committed = if accepted {
                    child.update(cx, |child, cx| { child.finish_dock(true); cx.notify(); });
                    view.preview_popup = None;
                    let sample = view.take_preview_geometry(true);
                    let signal = view.track_retiring_preview(source, Some(source_native), cx);
                    view.remove_retiring_preview(source, signal, cx);
                    Some((view.root.clone(), sample))
                } else if destination_current {
                    child.update(cx, |child, cx| { child.finish_dock(false); cx.notify(); });
                    view.status = "Could not dock Preview.".into();
                    None
                } else {
                    view.retire_preview(cx);
                    None
                };
                cx.notify();
                committed
            });
            if let Ok(Some((root, sample))) = committed {
                let _ = root.update(cx, |root, cx| {
                    if let Some(sample) = sample { root.record_file_preview_geometry(sample, cx); }
                    root.remember_host_presentation("file-preview", RememberedPresentation::Docked, cx);
                });
            }
        }).detach();
        cx.notify();
    }

    fn preview_role_for_focus(&self, focus: &FocusHandle) -> PreviewReturnRole {
        if &self.open_focus == focus { return PreviewReturnRole::Open; }
        if &self.preview_focus == focus { return PreviewReturnRole::Toolbar; }
        if let Some(index) = self.content_group_focus.iter().find_map(|(index, candidate)| (candidate == focus).then_some(*index)) {
            return PreviewReturnRole::FileGroup(index);
        }
        self.content_focus.iter().find_map(|(key, candidate)| (candidate == focus).then(|| PreviewReturnRole::Content(key.clone())))
            .unwrap_or(PreviewReturnRole::Other)
    }

    fn open_preview(&mut self, receipt: SelectionReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || self.preview_host_pending || !matches!(receipt.kind, FileKind::File | FileKind::Directory) || !self.receipt_is_current(&receipt, cx.entity_id())
            || !window.is_window_active() || window.has_active_dialog(cx) || !self.owns_focus(window, cx) { return; }
        let Some(return_focus) = window.focused(cx) else { return; };
        let replacing = self.preview.as_ref().is_some_and(|child| !child.read(cx).receipt().same_result(&receipt));
        let replacing_popup = replacing && self.preview_popup.is_some();
        if replacing {
            if !self.form_gesture_current(&self.mount_receipt, window, cx) { return; }
            let Some(root) = self.root.upgrade() else { return; };
            if self.preview.as_ref().is_some_and(|child| child.read(cx).effect_pending())
                || root.read(cx).external_launch.auxiliary_effect_pending()
            {
                self.status = "Wait for the Preview action to finish.".into();
                cx.notify();
                return;
            }
            self.retire_preview(cx);
        }
        if self.preview.is_none() { self.preview_return_role = self.preview_role_for_focus(&return_focus); }
        let remembered_popup = self.preview.is_none() && self.root.upgrade().is_some_and(|root| {
            UtilityToolKey::parse("file-preview").ok().is_some_and(|key|
                preview_prefers_popup(root.read(cx).utility_presentations.preference(key)))
        });
        if replacing_popup || self.preview_popup.is_some() || self.popout || remembered_popup { self.open_popup_preview(receipt, return_focus, window, cx); return; }
        let Some(root) = self.root.upgrade() else { return; };
        let root_state = root.read(cx);
        let host = window.window_handle();
        let Some(native) = root_state.native_window else { return; };
        if root_state.root_window.is_none_or(|current| current.window_id() != host.window_id())
            || !root_state.external_owner_is_current(Some(&return_focus), window, cx)
            || current_foreground_identity() != Some(native.identity) { return; }
        if let Some(preview) = self.preview.as_ref().cloned() {
            let child = preview.read(cx);
            if !child.receipt().same_result(&receipt) || child.host() != host.window_id() || !child.scope_current() { return; }
            self.preview_return_role = self.preview_role_for_focus(&return_focus);
            preview.update(cx, |child, cx| { child.retarget_return(return_focus); child.expand_and_focus(window, cx); });
            let root = self.root.clone();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    if let Some((current, _)) = root.sync_file_preview_workspace(cx)
                        && current.entity_id() == preview.entity_id()
                        && current.read(cx).owns_focus(window, cx)
                    {
                        root.floating_workspace.raise(file_search_preview::FLOATING_KEY);
                        cx.notify();
                    }
                });
            });
            cx.notify();
            return;
        }
        let Some(found) = preview_match(&receipt, &self.content_rows) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let return_scroll = self.outer_scroll.offset();
        let visibility = root_state.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        if !json_utility::native_host_current(&visibility, revision, Some(native), false) { return; }
        let request = multi_launcher::file_search::preview::PreviewRequest::from_search_result(
            &receipt.path, found.as_ref(), self.settings.max_full_preview_file_size_bytes);
        let parent = cx.entity().downgrade();
        let root_weak = self.root.clone();
        let owner = self.preview_owner.clone();
        let mount = owner.attach();
        let preview = cx.new(|cx| file_search_preview::FileSearchPreview::new(parent, root_weak, receipt, return_focus, return_scroll,
            host, found, owner, mount, visibility, Some(native), self.admission.clone(), self.mount_receipt.clone(), false, cx));
        self.install_preview(preview.clone(), cx);
        preview.update(cx, |preview, cx| { preview.focus(window, cx); preview.load(request, permit, cx); });
        cx.notify();
    }

    fn preview_reuse_origin_current(&self, receipt: &SelectionReceipt, child: EntityId,
        mount: &utility_mount::MountReceipt, focus: &FocusHandle, host: AnyWindowHandle, require_active: bool,
        borrowed_root: Option<&RootWindow>, cx: &mut Context<Self>) -> bool {
        self.preview_is_current(child, receipt)
            && self.preview_source_current(receipt, mount, focus, host, require_active, borrowed_root, cx)
    }

    fn preview_source_current(
        &self,
        receipt: &SelectionReceipt,
        mount: &utility_mount::MountReceipt,
        focus: &FocusHandle,
        host: AnyWindowHandle,
        require_active: bool,
        borrowed_root: Option<&RootWindow>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.rehosting || !mount.matches(&self.mount_receipt)
            || !self.is_mounted_in(host.window_id(), self.popout)
            || !(self.receipt_is_current(receipt, cx.entity_id())
                || self.preview.as_ref().is_some_and(|child| self.preview_is_current(child.entity_id(), receipt)))
            || self.admission.is_fenced()
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        host.update(cx, |_, window, app| {
            if (require_active && !window.is_window_active()) || window.has_active_dialog(app) {
                return false;
            }
            // ForegroundDelivery already holds the root during validation.
            let owner = match borrowed_root {
                Some(owner) => owner,
                None => root.read(app),
            };
            owner.external_owner_is_current(Some(focus), window, app)
        }).unwrap_or(false)
    }

    fn preview_window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.rehosting || self.preview_host_pending
            || self.root.upgrade().is_some_and(|root| root.read(cx).external_launch.auxiliary_effect_pending()) { return false; }
        let Some(child) = self.preview.as_ref()
            .filter(|child| child.read(cx).host() == window.window_handle().window_id())
            .cloned()
        else {
            return true;
        };
        if self.preview_popup.is_none_or(|popup| popup.window_id() != window.window_handle().window_id()) {
            return true;
        }
        self.close_popup_preview(&child, window, cx);
        // The deferred close owns this exact child, including its native retirement.
        false
    }

    fn preview_promotion_origin_current(
        &self, child: &Entity<file_search_preview::FileSearchPreview>, receipt: &SelectionReceipt,
        mount: &utility_mount::MountReceipt, focus: &FocusHandle, host: AnyWindowHandle,
        child_origin: bool, active: bool, cx: &mut Context<Self>,
    ) -> bool {
        if !child_origin {
            return self.preview_reuse_origin_current(receipt, child.entity_id(), mount, focus, host, active, None, cx);
        }
        if self.rehosting || !mount.matches(&self.mount_receipt) || !mount.is_current()
            || !self.preview_is_current(child.entity_id(), receipt) || child.read(cx).host() != host.window_id()
            || self.admission.is_fenced()
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false };
        host.update(cx, |_, window, app| {
            (!active || window.is_window_active()) && !window.has_active_dialog(app)
                && child.read(app).owns_focus(window, app)
                && root.read(app).external_owner_is_current(Some(focus), window, app)
        }).unwrap_or(false)
    }

    fn promote_inline_preview(&mut self, child: Entity<file_search_preview::FileSearchPreview>, receipt: SelectionReceipt,
        return_focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>, child_origin: bool) {
        if self.preview_host_pending || self.rehosting || (!self.popout && !child_origin) || self.preview_popup.is_some()
            || !self.preview_is_current(child.entity_id(), &receipt) || !child.read(cx).inline_promotion_current() { return; }
        if child.read(cx).effect_pending() || self.root.upgrade().is_some_and(|root| root.read(cx).external_launch.auxiliary_effect_pending()) {
            self.status = "Wait for the Preview action to finish.".into(); cx.notify(); return;
        }
        let Some(source_native) = (if child_origin { child.read(cx).native() } else { self.native }) else { return; };
        if !window.is_window_active() || current_foreground_identity() != Some(source_native.identity) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let (geometry, sequence, wake) = {
            let root = root.read(cx);
            let geometry = UtilityToolKey::parse("file-preview").ok().and_then(|key| {
                let mut store = root.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                store.track_key(key); store.effective_native_geometry(key)
            });
            (geometry, root.hash_geometry_sequence.clone(), root.hash_wake_signal.clone())
        };
        let role = self.preview_role_for_focus(&return_focus);
        let parent_mount = self.mount_receipt.clone();
        let source_host = window.window_handle();
        let load_receipt = child.read(cx).load_receipt();
        self.preview_host_pending = true;
        self.preview_host_ticket = self.preview_host_ticket.wrapping_add(1).max(1);
        let ticket = self.preview_host_ticket;
        child.update(cx, |child, cx| { child.suspend_actions(); cx.notify(); });
        let revision = self.activation_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let guard = self.activation_revision.clone(); let admission = self.admission.clone();
        let parent = cx.entity().downgrade(); let close_parent = parent.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let shell_child = child.clone();
            let opened = cx.update(|app| {
                crate::gpui_frontend::open_ordinary_window(preview_popup_options(app), app, move |window, app| {
                    let native = checked_native_window(window).ok().flatten();
                    window.on_window_should_close(app, move |window, app| {
                        close_parent.update(app, |parent, cx| parent.preview_window_should_close(window, cx)).unwrap_or(true)
                    });
                    app.new(|_| file_search_preview::PreviewPopupShell { child: shell_child, native })
                })
            });
            let (popup, shell) = match opened {
                Ok(opened) => opened,
                Err(_) => {
                    let _ = parent.update(cx, |parent, cx| parent.finish_preview_promotion_failure(&child, &receipt, &parent_mount, ticket, cx));
                    return;
                }
            };
            let native = cx.update(|app| shell.read(app).native);
            let mut binding = None;
            if let Some(native) = native {
                if let Err(error) = restore_preview_popup_geometry(native, geometry) {
                    tracing::warn!(%error, "could not restore Preview window geometry");
                }
                if let Ok(key) = UtilityToolKey::parse("file-preview") {
                    binding = utility_host::ShellGeometry::attach(native, key, load_receipt.clone(), sequence, wake).ok();
                }
            }
            let valid = parent.update(cx, |parent, cx| {
                preview_host_transition_current(parent.preview_host_pending, parent.preview_host_ticket, ticket,
                    parent_mount.is_current(), load_receipt.is_current()) && guard.load(Ordering::Acquire) == revision
                    && child.read(cx).inline_promotion_current()
                    && parent.preview_promotion_origin_current(&child, &receipt, &parent_mount, &return_focus, source_host, child_origin, true, cx)
            }).unwrap_or(false);
            let accepted = native.is_some_and(|native| valid && binding.is_some() && native_window_is_valid(native)
                && current_foreground_identity() == Some(source_native.identity)
                && set_native_window_visible(native, true).is_ok()
                && parent_mount.is_current() && load_receipt.is_current() && !admission.is_fenced()
                && current_foreground_identity() == Some(source_native.identity)
                && activate_native_window(native).is_ok() && current_foreground_identity() == Some(native.identity));
            let committed = if let Some(native) = native.filter(|_| accepted) {
                parent.update(cx, |parent, cx| {
                    if !preview_host_transition_current(parent.preview_host_pending, parent.preview_host_ticket, ticket,
                        parent_mount.is_current(), load_receipt.is_current()) || guard.load(Ordering::Acquire) != revision
                        || !child.read(cx).inline_promotion_current() || !native_window_is_valid(native)
                        || current_foreground_identity() != Some(native.identity)
                        || !parent.preview_promotion_origin_current(&child, &receipt, &parent_mount, &return_focus, source_host, child_origin, false, cx) { return false; }
                    if !child_origin { parent.preview_return_role = role; }
                    parent.preview_popup = Some(popup); parent.preview_geometry = binding.take(); parent.preview_host_pending = false;
                    child.update(cx, |child, cx| { child.promote_to_popup(popup, native, parent_mount.clone(),
                        (!child_origin).then(|| return_focus.clone()), cx); cx.notify(); });
                    let _ = parent.root.update(cx, |root, cx| root.remember_host_presentation(
                        "file-preview", multi_launcher::settings::RememberedPresentation::Popout, cx));
                    cx.notify(); true
                }).unwrap_or(false)
            } else { false };
            if committed {
                let _ = update_kit_window_content(popup, &child, cx, |child, window, cx| { if child.scope_current() { child.focus(window, cx); } });
                return;
            }
            drop(binding);
            let _ = parent.update(cx, |parent, cx| {
                let signal = parent.track_retiring_preview(popup, native, cx);
                parent.remove_retiring_preview(popup, signal, cx);
                parent.finish_preview_promotion_failure(&child, &receipt, &parent_mount, ticket, cx);
            });
        }).detach();
        cx.notify();
    }

    fn finish_preview_promotion_failure(&mut self, child: &Entity<file_search_preview::FileSearchPreview>, receipt: &SelectionReceipt,
        mount: &utility_mount::MountReceipt, ticket: u64, cx: &mut Context<Self>) {
        if self.preview_host_ticket != ticket || !self.preview_host_pending { return; }
        self.preview_host_pending = false;
        if mount.is_current() && mount.matches(&self.mount_receipt) && self.preview_is_current(child.entity_id(), receipt)
            && child.read(cx).inline_promotion_current() {
            child.update(cx, |child, cx| { child.bind_parent(mount.clone(), None); cx.notify(); });
            self.status = "Could not open Preview window.".into();
        }
        cx.notify();
    }

    fn open_popup_preview(&mut self, receipt: SelectionReceipt, return_focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout) || self.rehosting { return; }
        let Some(parent_native) = self.native else { return; };
        if !self.popout {
            let Some(root) = self.root.upgrade() else { return; };
            let root = root.read(cx); let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
            if !json_utility::native_host_current(&root.root_visibility, revision, Some(parent_native), false) { return; }
        }
        if !native_window_is_valid(parent_native) || current_foreground_identity() != Some(parent_native.identity) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        if !root.read(cx).external_owner_is_current(Some(&return_focus), window, cx) { return; }
        if let (Some(popup), Some(child)) = (self.preview_popup, self.preview.clone()) {
            if !child.read(cx).receipt().same_result(&receipt) || !child.read(cx).scope_current() { return; }
            let Some(native) = child.read(cx).native() else { return; };
            let parent_mount = self.mount_receipt.clone();
            let action_mount = child.read(cx).action_receipt();
            let admission = self.admission.clone();
            let Some(permit) = self.admission.admit() else { return; };
            let role = self.preview_role_for_focus(&return_focus);
            let parent_host = self.host;
            let parent_id = cx.entity_id();
            let child_id = child.entity_id();
            let finish_parent = cx.weak_entity();
            let revision = self.activation_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let guard = self.activation_revision.clone();
            let live_parent = parent_mount.clone();
            let live_child = action_mount.clone();
            let focus = return_focus.clone();
            let visibility = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
            let request = root.update(cx, |_, cx| utility_host::ForegroundDelivery::start(
                cx, permit, (parent_host, parent_native), (popup, native),
                move |root, expected, cx| {
                    let Some(parent) = root.file_search.as_ref().filter(|p| p.entity_id() == parent_id) else { return false; };
                    parent.update(cx, |view, cx| {
                        view.native == Some(parent_native) && view.host == parent_host
                            && root.file_search_host_current(view, parent_host.window_id())
                            && (view.popout || json_utility::native_host_current(&root.root_visibility, visibility, Some(parent_native), false))
                            && !view.preview_host_pending && view.preview_popup == Some(popup)
                            && view.preview.as_ref().is_some_and(|child| {
                                let state = child.read(cx);
                                child.entity_id() == child_id && state.host() == popup.window_id()
                                    && state.native_matches(native) && state.action_is_current(&action_mount)
                                    && state.scope_current() && state.receipt().same_result(&receipt)
                            })
                            && view.preview_reuse_origin_current(&receipt, child_id, &parent_mount, &focus,
                                parent_host, expected == parent_native.identity, Some(root), cx)
                    })
                },
                move || preview_reveal_live(&live_parent, &live_child, &guard, revision, admission.is_fenced()),
                || true,
                move |root, window, cx| {
                    let Some(parent) = root.file_search.as_ref().filter(|p| p.entity_id() == parent_id) else { return false; };
                    parent.update(cx, |view, cx| {
                        let Some(child) = view.preview.as_ref().filter(|c| c.entity_id() == child_id) else { return false; };
                        view.preview_return_role = role;
                        child.update(cx, |child, cx| {
                            child.retarget_return(return_focus);
                            child.focus(window, cx);
                            cx.notify();
                        });
                        true
                    })
                },
                move |_, _, cx| {
                    let _ = finish_parent.update(cx, |view, _| {
                        if view.preview_reveal.as_ref().is_some_and(|(issued, _)| *issued == revision) {
                            view.preview_reveal = None;
                        }
                    });
                },
            ));
            self.preview_reveal = Some((revision, request));
            return;
        }
        if let Some(child) = self.preview.clone() {
            self.promote_inline_preview(child, receipt, return_focus, window, cx, false); return;
        }
        let Some(found) = preview_match(&receipt, &self.content_rows) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let request = multi_launcher::file_search::preview::PreviewRequest::from_search_result(
            &receipt.path,
            found.as_ref(),
            self.settings.max_full_preview_file_size_bytes,
        );
        let (visibility, saved_geometry, sequence, wake) = {
            let root = root.read(cx);
            let saved_geometry = UtilityToolKey::parse("file-preview").ok().and_then(|key| {
                let mut store = root.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                store.track_key(key);
                store.effective_native_geometry(key)
            });
            (
                root.root_visibility.clone(),
                saved_geometry,
                root.hash_geometry_sequence.clone(),
                root.hash_wake_signal.clone(),
            )
        };
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let parent = cx.entity().downgrade();
        let root_weak = self.root.clone();
        let owner = self.preview_owner.clone();
        let load_mount = owner.attach();
        let parent_mount = self.mount_receipt.clone();
        let parent_host = self.host;
        let admission = self.admission.clone();
        let parent_popup = self.popout;
        let role = self.preview_role_for_focus(&return_focus);
        self.preview_host_pending = true;
        self.preview_host_ticket = self.preview_host_ticket.wrapping_add(1).max(1);
        let ticket = self.preview_host_ticket;

        // USER32 may request a frame synchronously during native placement, show and
        // activation. Run those operations on the GUI thread with no App borrow.
        cx.spawn(async move |_, cx| {
            let failed = |cx: &mut AsyncApp, message: &str| {
                let _ = parent.update(cx, |view, cx| {
                    if view.preview_host_pending && view.preview_host_ticket == ticket {
                        view.preview_host_pending = false;
                        if load_mount.is_current() {
                            view.preview_owner.retire();
                            view.status = message.into();
                        }
                        cx.notify();
                    }
                });
            };
            let source_current = |view: &Self, active, cx: &mut Context<Self>| {
                preview_host_transition_current(
                    view.preview_host_pending,
                    view.preview_host_ticket,
                    ticket,
                    parent_mount.is_current(),
                    load_mount.is_current(),
                ) && view.preview.is_none()
                    && view.preview_popup.is_none()
                    && view.native == Some(parent_native)
                    && native_window_is_valid(parent_native)
                    && (parent_popup || json_utility::native_host_current(
                        &visibility, visibility_revision, Some(parent_native), false,
                    ))
                    && view.preview_source_current(&receipt, &parent_mount, &return_focus, parent_host, active, None, cx)
            };
            let can_show = |cx: &mut AsyncApp| {
                parent.update(cx, |view, cx| source_current(view, true, cx)).unwrap_or(false)
                    && current_foreground_identity() == Some(parent_native.identity)
            };
            if !can_show(cx) {
                failed(cx, "File Search changed before Preview could open.");
                return;
            }

            let close_parent = parent.clone();
            let child_parent = parent.clone();
            let child_receipt = receipt.clone();
            let child_focus = return_focus.clone();
            let child_mount = load_mount.clone();
            let child_parent_mount = parent_mount.clone();
            let child_visibility = visibility.clone();
            let child_admission = admission.clone();
            let opened = cx.update(|app| {
                crate::gpui_frontend::open_ordinary_window(preview_popup_options(app), app, move |child_window, app| {
                    let native = checked_native_window(child_window).ok().flatten();
                    let host = child_window.window_handle();
                    child_window.on_window_should_close(app, move |window, app| {
                        close_parent.update(app, |parent, cx| parent.preview_window_should_close(window, cx)).unwrap_or(true)
                    });
                    let child = app.new(|cx| file_search_preview::FileSearchPreview::new(
                        child_parent, root_weak, child_receipt, child_focus, point(px(0.0), px(0.0)),
                        host, found, owner, child_mount, child_visibility,
                        native, child_admission, child_parent_mount, true, cx,
                    ));
                    app.new(|_| file_search_preview::PreviewPopupShell { child, native })
                })
            });
            let Ok((popup, shell)) = opened else {
                failed(cx, "Could not open Preview window.");
                return;
            };
            let child = cx.update(|app| shell.read(app).child.clone());
            let native = cx.update(|app| {
                let child = child.read(app);
                child.native().filter(|native| {
                    !child.native_matches(parent_native) && native_window_is_valid(*native)
                })
            });
            let mut binding = None;
            let mut geometry_error = None;
            let shown = native.is_some_and(|native| {
                if !can_show(cx) {
                    return false;
                }
                if let Err(error) = restore_preview_popup_geometry(native, saved_geometry) {
                    geometry_error = Some(format!("Could not restore Preview geometry: {error}"));
                }
                if let Ok(key) = UtilityToolKey::parse("file-preview") {
                    match utility_host::ShellGeometry::attach(native, key, load_mount.clone(), sequence, wake) {
                        Ok(geometry) => binding = Some(geometry),
                        Err(error) => geometry_error = Some(format!("Could not observe Preview geometry: {error}")),
                    }
                }
                can_show(cx)
                    && set_native_window_visible(native, true).is_ok()
                    && can_show(cx)
                    && activate_native_window(native).is_ok()
                    && checked_hash_popup_visible(native)
                    && current_foreground_identity() == Some(native.identity)
            });
            let committed = shown && native.is_some_and(|native| {
                parent.update(cx, |view, cx| {
                    if !source_current(view, false, cx)
                        || !checked_hash_popup_visible(native)
                        || current_foreground_identity() != Some(native.identity)
                    {
                        return false;
                    }
                    view.preview_host_pending = false;
                    view.preview_return_role = role;
                    view.install_preview(child.clone(), cx);
                    view.preview_popup = Some(popup);
                    view.preview_geometry = binding.take();
                    if let Some(error) = geometry_error {
                        view.status = error;
                    }
                    cx.notify();
                    true
                }).unwrap_or(false)
            });
            if committed {
                let _ = update_kit_window_content(popup, &child, cx, |child, window, cx| {
                    child.focus(window, cx);
                    child.load(request, permit, cx);
                });
                return;
            }

            drop(binding);
            failed(cx, "Could not present Preview window.");
            if parent.update(cx, |view, cx| {
                let signal = view.track_retiring_preview(popup, native, cx);
                view.remove_retiring_preview(popup, signal, cx);
            }).is_err() {
                let _ = remove_and_wait_for_hash_window(cx, RetiringHashWindow {
                    window: popup,
                    native_window: native,
                }).await;
            }
        }).detach();
    }

    fn popup_return_parent_current(&self, target: &PopupPreviewReturn, cx: &Context<Self>) -> bool {
        let root_visible = target.root_visibility_revision.is_none_or(|revision| {
            self.root.upgrade().is_some_and(|root| {
                json_utility::native_host_current(
                    &root.read(cx).root_visibility, revision, Some(target.native), false,
                )
            })
        });
        !self.rehosting
            && !self.admission.is_fenced()
            && target.mount.matches(&self.mount_receipt)
            && self.is_mounted_in(target.host.window_id(), target.root_visibility_revision.is_none())
            && self.native == Some(target.native)
            && checked_hash_popup_visible(target.native)
            && root_visible
            && self.selection_revision == target.selection_revision
            && self.raw_row_receipt(self.owner, target.source.index)
                .is_some_and(|row| row.same_result(&target.source))
    }

    fn popup_return_host_current(&self, target: &PopupPreviewReturn, cx: &mut Context<Self>) -> bool {
        self.popup_return_parent_current(target, cx)
            && target.host.update(cx, |_, window, app| target.focus_unchanged(window, app)).unwrap_or(false)
    }

    fn close_popup_preview(
        &mut self,
        preview: &Entity<file_search_preview::FileSearchPreview>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let child = preview.read(cx);
            (|| {
                let child_current = self.preview_is_current(preview.entity_id(), child.receipt())
                    && child.scope_current()
                    && child.owns_focus(window, cx)
                    && window.is_window_active()
                    && child.native().is_some_and(|native| {
                        current_foreground_identity() == Some(native.identity)
                    });
                if !child_current { return None; }
                let root_visibility_revision = if self.popout { None } else {
                    let root = self.root.upgrade()?;
                    Some(root.read(cx).root_visibility.request_revision.load(Ordering::Acquire))
                };
                Some(PopupPreviewReturn {
                    source: child.receipt().clone(),
                    selection_revision: self.selection_revision,
                    host: self.host,
                    native: self.native?,
                    mount: self.mount_receipt.clone(),
                    root_visibility_revision,
                    focus: if self.preview_source_is_selected(child.receipt()) {
                        child.return_focus.clone()?
                    } else {
                        self.term.focus_handle(cx)
                    },
                    baseline: child.return_baseline.clone()?,
                })
            })()
        }.filter(|target| self.popup_return_host_current(target, cx));

        let Some(retiring) = self.detach_preview(cx) else { return; };
        let signal = self.track_retiring_preview(retiring.window, retiring.native_window, cx);
        cx.spawn(async move |weak, cx| {
            let return_allowed = target.as_ref().is_some_and(|target| {
                let parent_current = weak.update(cx, |view, cx| {
                    view.preview.is_none() && !view.preview_host_pending
                        && view.preview_retiring.iter().any(|item| {
                            item.window.window_id() == retiring.window.window_id()
                                && item.native_window == retiring.native_window
                        })
                        && view.popup_return_host_current(target, cx)
                }).unwrap_or(false);
                retiring.native_window.is_some_and(|native| {
                    let child_current = native_window_is_valid(native)
                        && retiring.window.update(cx, |_, window, _| {
                            window.is_window_active()
                                && checked_native_window(window).ok().flatten() == Some(native)
                        }).unwrap_or(false);
                    popup_return_allowed(
                        native.identity,
                        child_current,
                        parent_current,
                        current_foreground_identity(),
                    )
                })
            });
            if return_allowed && let Some(target) = &target {
                // SetForegroundWindow can synchronously dispatch input. No App or
                // Window update callback may be live while it runs.
                let _ = activate_native_window(target.native);
            }
            if retiring.window.update(cx, |_, window, _| window.remove_window()).is_err() {
                let _ = weak.update(cx, |view, _| {
                    view.preview_retiring.retain(|item| item.window.window_id() != retiring.window.window_id());
                });
                if let Some(signal) = signal { signal.notify(); }
            }
            let Some(target) = target.filter(|_| return_allowed) else { return; };
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(target.host, &view, cx, |view, window, cx| {
                if view.preview.is_none() && !view.preview_host_pending
                    && view.popup_return_parent_current(&target, cx)
                    && target.focus_unchanged(window, cx)
                    && window.is_window_active()
                    && current_foreground_identity() == Some(target.native.identity)
                {
                    target.focus.focus(window, cx);
                }
            });
        }).detach();
    }

    pub(super) fn close_preview_if_action(&mut self, child: EntityId, receipt: &utility_mount::MountReceipt, escape: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.preview.as_ref().is_some_and(|preview| preview.entity_id() == child
            && preview.read(cx).action_is_current(receipt) && preview.read(cx).scope_current()) { return; }
        if escape { self.escape_waiting_for_release = true; }
        self.close_preview(child, window, cx);
    }

    pub(super) fn park_attached_preview_actions(&mut self, cx: &mut Context<Self>) {
        if let Some(child) = self.preview.as_ref().filter(|_| self.preview_popup.is_none()) {
            child.update(cx, |child, cx| child.park_attached_actions(cx));
        }
    }

    pub(super) fn close_preview(&mut self, child: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.as_ref().filter(|preview| preview.entity_id() == child).cloned() else { return; };
        if self.preview_popup.is_some_and(|popup| popup.window_id() == window.window_handle().window_id()) {
            if self.root.upgrade().is_some_and(|root| root.read(cx).external_launch.auxiliary_effect_pending()) { return; }
            self.close_popup_preview(&preview, window, cx);
            return;
        }
        let view = preview.read(cx);
        let owns_focus = view.owns_focus(window, cx);
        let same_host = view.host() == window.window_handle().window_id() && view.scope_current();
        let current = self.preview_is_current(child, view.receipt());
        let source_selected = self.preview_source_is_selected(view.receipt());
        let return_focus = if source_selected { view.return_focus.clone() } else { Some(self.term.focus_handle(cx)) };
        let return_scroll = view.return_scroll;
        let child_focus = window.focused(cx);
        preview.update(cx, |view, _| view.retire());
        self.preview_source = None;
        self.preview = None;
        if owns_focus && same_host && current && self.popout && window.is_window_active() && !window.has_active_dialog(cx) {
            let root = self.root.clone();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                    let valid = root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                        && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false))
                        && !root.restart_admission.is_fenced() && root.action_sheet.is_none()
                        && root.context_favorite_popup.is_none() && !window.has_active_dialog(cx)
                        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                        && window.focused(cx).is_none_or(|focus| child_focus.as_ref() == Some(&focus));
                    if valid { root.query.focus_handle(cx).focus(window, cx); cx.notify(); }
                });
            });
        }
        if owns_focus && same_host && current && !self.popout && window.is_window_active() && !window.has_active_dialog(cx) {
            let valid = self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                    && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                    && !root.restart_admission.is_fenced()
            });
            if valid {
                if source_selected { self.outer_scroll.set_offset(return_scroll); }
                if let Some(return_focus) = return_focus { return_focus.focus(window, cx); }
            }
        }
        cx.notify();
    }

    pub(super) fn receipt_is_current(&self, receipt: &SelectionReceipt, owner: EntityId) -> bool {
        receipt_matches_sources(receipt, self.selected_receipt(owner).as_ref(), self.row_menu.current_target(self, owner))
    }

    fn preview_source_is_selected(&self, source: &SelectionReceipt) -> bool {
        self.selected_receipt(self.owner).is_some_and(|receipt| receipt.same_result(source))
            || self.row_menu.current_target(self, self.owner).is_some_and(|receipt| receipt.same_result(source))
    }

    pub(super) fn restore_receipt_focus(
        &mut self,
        receipt: &SelectionReceipt,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.eligible_inspection_receipt(receipt, owner) {
            return false;
        }
        let Some(focus) = self.inspection_focus(receipt, &self.calculate_focus) else { return false; };
        if !self.popout {
            self.collapsed = false;
        }
        focus.focus(window, cx);
        true
    }

    pub(super) fn clear_hash_error(&mut self, cx: &mut Context<Self>) {
        if self.status.starts_with("Could not open Hash Generator:") {
            self.status = "Hash Generator opened.".into(); cx.notify();
        }
    }

    pub(super) fn report_hash_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.status = format!("Could not open Hash Generator: {error}");
        cx.notify();
    }

    pub(super) fn folder_action_focus(&self, receipt: &SelectionReceipt) -> FocusHandle {
        self.inspection_focus(receipt, &self.folder_size_focus).unwrap_or_else(|| self.folder_size_focus.clone())
    }
    pub(super) fn folder_action_is_focused(&self, receipt: &SelectionReceipt, window: &Window) -> bool {
        self.inspection_focus(receipt, &self.folder_size_focus).is_some_and(|focus| focus.is_focused(window))
    }
    pub(super) fn report_folder_size_error(&mut self, error: &str, cx: &mut Context<Self>) {
        self.status = format!("Could not open Folder Size: {error}"); cx.notify();
    }
    fn analyze_selected(&mut self, receipt: SelectionReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active() || window.has_active_dialog(cx) || self.admission.is_fenced()
            || receipt.kind != FileKind::Directory || receipt.content_key.is_some()
            || !self.receipt_is_current(&receipt, cx.entity_id())
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity))
            || self.root.upgrade().is_none_or(|root| {
                let root = root.read(cx);
                root.action_sheet.is_some() || root.context_favorite_popup.is_some()
                    || (!self.popout && !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx))
            }) { return; }
        let Some(focus) = self.inspection_focus(&receipt, &self.folder_size_focus) else { return; };
        focus.focus(window, cx);
        let root = self.root.clone(); let source = cx.entity().downgrade();
        window.defer(cx, move |window, app| { let _ = root.update(app, |root, cx| root.open_folder_size_from_file_search(source, receipt, window, cx)); });
    }

    pub(super) fn lock_action_focus(&self, receipt: &SelectionReceipt) -> FocusHandle {
        self.inspection_focus(receipt, &self.file_lock_focus).unwrap_or_else(|| self.file_lock_focus.clone())
    }
    pub(super) fn lock_action_is_focused(&self, receipt: &SelectionReceipt, window: &Window) -> bool {
        self.inspection_focus(receipt, &self.file_lock_focus).is_some_and(|focus| focus.is_focused(window))
    }
    pub(super) fn report_file_lock_error(&mut self, receipt: &SelectionReceipt, error: &str, cx: &mut Context<Self>) {
        if self.receipt_is_current(receipt, cx.entity_id()) {
            self.file_lock_error = Some((receipt.clone(), format!("Could not open File Lock Inspector: {error}"))); cx.notify();
        }
    }
    pub(super) fn clear_file_lock_error(&mut self, receipt: &SelectionReceipt, cx: &mut Context<Self>) {
        if self.file_lock_error.as_ref().is_some_and(|(issued, _)| issued == receipt) {
            self.file_lock_error = None; cx.notify();
        }
    }
    pub(super) fn eligible_lock_receipt(&self, receipt: &SelectionReceipt, owner: EntityId) -> bool {
        self.eligible_inspection_receipt(receipt, owner)
    }
    pub(super) fn eligible_inspection_receipt(&self, receipt: &SelectionReceipt, owner: EntityId) -> bool {
        self.receipt_is_current(receipt, owner)
            && exact_inspection_file(receipt, self.menu_row_receipt(owner, receipt.index, receipt.file_group).as_ref())
            && match &receipt.content_key {
                Some(key @ FileSearchResultKey::Content { .. }) => self.kind == SearchKind::Content
                    && if receipt.file_group { self.content_group_focus.contains_key(&receipt.index) }
                        else { self.content_focus.contains_key(key) },
                None => self.eligible_single_file_receipt(receipt, owner),
                _ => false,
            }
    }
    fn eligible_single_file_receipt(&self, receipt: &SelectionReceipt, owner: EntityId) -> bool {
        eligible_single_file_candidate(receipt.kind, receipt.content_key.is_some(), self.receipt_is_current(receipt, owner),
            self.results.get(receipt.index), &receipt.path)
    }

    #[cfg(windows)]
    pub(super) fn report_operations_error(&mut self, message: &str, cx: &mut Context<Self>) {
        self.status = format!("Could not open File Operations: {message}");
        cx.notify();
    }

    #[cfg(windows)]
    fn stage_file_operations(&mut self, origin: row_menu::OperationsOrigin,
        window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity_id();
        if !self.form_gesture_current(origin.mount(), window, cx)
            || origin.current_source(self, owner, window).is_none() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let destination = root.read(cx).operations_destination(cx);
        let Some(native) = self.native else { return; };
        let popout = self.popout;
        let root = root.downgrade();
        if matches!(&origin, row_menu::OperationsOrigin::Toolbar(..)) {
            self.file_operations_focus.focus(window, cx);
        }
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if window.has_active_prompt() || window.has_active_dialog(cx) { return; }
                let Some(source) = root.file_search.as_ref().filter(|view| view.entity_id() == owner)
                    else { return; };
                let view = source.read(cx);
                let Some(receipt) = origin.current_source(view, owner, window) else { return; };
                let focus = match &origin {
                    row_menu::OperationsOrigin::Toolbar(..) => &view.file_operations_focus,
                    row_menu::OperationsOrigin::Menu(_, focus) => focus,
                };
                let host = window.window_handle();
                if !view.is_mounted_in(host.window_id(), popout)
                    || view.rehosting || view.form.picker_pending || !window.is_window_active()
                    || view.pending_launch.is_some()
                    || root.restart_admission.is_fenced() || root.operations_destination(cx) != destination
                    || !root.external_owner_is_current(Some(focus), window, cx)
                    || view.native != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                    || current_foreground_identity() != Some(native.identity)
                    || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), popout)
                    || !root.file_search_host_current(view, host.window_id())
                { return; }
                if popout || root.file_operations_popup.is_some() {
                    let handoff = file_search_handoff::FileSearchOrigin {
                        receipt: receipt.clone(), mount: origin.mount().clone(), host, native,
                        focus: focus.clone(), popout, root_revision: revision,
                        fresh: root.file_operations_center_view.as_ref().is_none_or(|v| !v.read(cx).open()),
                        target: file_search_handoff::HandoffTarget::Operations(OperationsGesture(origin)),
                    };
                    root.open_operations_from_search(handoff, cx);
                } else {
                    root.open_file_operations_center_view(Some(receipt.path.clone()), window, cx);
                }
            });
        });
    }
    fn inspect_file_users(&mut self, receipt: SelectionReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active() || window.has_active_dialog(cx) || self.admission.is_fenced()
            || !self.eligible_lock_receipt(&receipt, cx.entity_id())
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity))
            || self.root.upgrade().is_none_or(|root| { let root = root.read(cx);
                root.action_sheet.is_some() || root.context_favorite_popup.is_some()
                    || (!self.popout && !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)) }) { return; }
        self.file_lock_focus.focus(window, cx);
        let root = self.root.clone(); let source = cx.entity().downgrade();
        window.defer(cx, move |window, app| { let _ = root.update(app, |root, cx| root.open_file_lock_from_file_search(source, receipt, window, cx)); });
    }

    fn calculate_selected(
        &mut self,
        receipt: SelectionReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout) || !window.is_window_active()
            || self.admission.is_fenced()
            || receipt.kind != FileKind::File || receipt.content_key.is_some() || !self.receipt_is_current(&receipt, cx.entity_id())
            || !self.results.get(receipt.index).is_some_and(|row| eligible_file_row(row, &receipt.path))
        {
            return;
        }
        self.calculate_focus.focus(window, cx);
        let root = self.root.clone();
        let source = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                root.open_hash_from_file_search(source, receipt, window, cx)
            });
        });
    }

    fn open_selected_in_explorer(&mut self, receipt: SelectionReceipt, window: &mut Window, cx: &mut Context<Self>) {
        self.open_result(ResultLaunch::Explorer(receipt), self.explorer_focus.clone(), window, cx);
    }

    fn open_result(&mut self, launch: ResultLaunch, focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_launch.is_some() || self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active() || self.admission.is_fenced() || !launch.current(self, cx.entity_id()) { return; }
        match &launch {
            ResultLaunch::Explorer(_) => focus.focus(window, cx),
            ResultLaunch::Configured(_) if !focus.is_focused(window) => return,
            ResultLaunch::Configured(_) => {},
            ResultLaunch::ContainingDirectory(_) if !focus.is_focused(window) => return,
            ResultLaunch::ContainingDirectory(_) => {}
        }
        let root = self.root.clone();
        let source = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.open_file_search_result(source, launch, focus, window, cx));
        });
    }

    fn open_default_result(&mut self, receipt: SelectionReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.form_gesture_current(&self.mount_receipt, window, cx)
            || !self.receipt_is_current(&receipt, cx.entity_id())
            || !known_result_kind(receipt.kind)
        {
            return;
        }
        match default_result_action(self.kind) {
            DefaultResultAction::Explorer => self.open_selected_in_explorer(receipt, window, cx),
            DefaultResultAction::Preview => self.open_preview(receipt, window, cx),
        }
    }

    fn begin_result_launch(&mut self, launch: ResultLaunch, focus: FocusHandle, visibility: RootVisibility,
        revision: u64, permit: EffectPermit, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_launch.is_some() { return; }
        let authority = Arc::new(AtomicBool::new(true));
        self.launch_authority = authority.clone();
        let blur_lease = authority.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| blur_lease.store(false, Ordering::Release));
        let native = self.native;
        self.pending_launch = Some(launch.clone());
        let admission = self.admission.clone();
        let mount = self.mount_receipt.clone();
        let popout = self.popout;
        let worker_authority = authority.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_authority.load(Ordering::Acquire)
                    && !admission.is_fenced() && mount.is_current() && (popout || visibility.is_current(revision, true))
                    && native.is_some_and(|native| native_window_is_valid(native)
                        && current_foreground_identity() == Some(native.identity))
            };
            let result = launch.run(current);
            drop(permit);
            result
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _blur = blur;
            let result = task.await;
            let _ = owner.update(cx, |this, cx| {
                if !Arc::ptr_eq(&authority, &this.launch_authority) { return; }
                if let Some(launch) = this.pending_launch.take()
                    && authority.load(Ordering::Acquire) && launch.current(this, cx.entity_id())
                {
                    match launch {
                        ResultLaunch::Explorer(_) => this.status = match result {
                            Ok(()) => "Opened in Explorer.".into(),
                            Err(error) => format!("Could not open in Explorer: {error:#}"),
                        },
                        ResultLaunch::Configured(request) => request.finish(this, result),
                        ResultLaunch::ContainingDirectory(request) => request.finish(this, result),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn cancel_search(&mut self, cx: &mut Context<Self>) {
        if self.validating {
            self.invalidate("Search cancelled.", cx);
        } else if self.running() {
            self.coordinator.cancel_active();
        }
    }

    fn running(&self) -> bool {
        self.validating
            || (self.active.is_some() && self.coordinator.active_status() == SearchStatus::Running)
    }

    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: Option<bool>,
    ) -> bool {
        if self.row_menu.owns_focus(window, cx) {
            self.escape_waiting_for_release = true;
            return false;
        }
        if !self.owns_focus(window, cx) || self.rehosting || self.form.picker_pending || self.admission.is_fenced() {
            return false;
        }
        if self.escape_waiting_for_release || held == Some(true) { return true; }
        if let Some(preview) = self.preview.as_ref().filter(|preview| preview.read(cx).owns_focus(window, cx)) {
            let child = preview.entity_id();
            if !(self.popout && self.preview_popup.is_none()) { self.escape_waiting_for_release = true; }
            self.close_preview(child, window, cx);
            return true;
        }
        if !held.unwrap_or(self.escape_waiting_for_release) {
            if self.running() {
                self.escape_waiting_for_release = true;
                self.cancel_search(cx);
                cx.notify();
            } else {
                self.close(window, cx);
            }
        }
        true
    }

    fn row_count(&self) -> usize {
        match self.kind { SearchKind::Filename => self.results.len(), SearchKind::Content => self.content_rows.len() }
    }

    fn visible_rows(&self) -> std::ops::Range<usize> {
        let start = self.page.saturating_mul(MOUNTED_ROWS);
        let end = start.saturating_add(MOUNTED_ROWS).min(self.refinement.count(self.row_count()));
        start..end
    }

    fn page_revision(&self) -> (u64, u64, usize) {
        (self.generation, self.refinement.revision(), self.page)
    }

    fn set_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if !self.update_selection(None) {
            self.retire_explorer();
        }
        self.retire_preview(cx);
        self.page = page;
        self.filename_focus.clear();
        self.content_focus.clear();
        self.content_group_focus.clear();
        self.results_scroll.set_offset(point(px(0.0), px(0.0)));
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.form.picker_pending || self.running()
            || !self.settle_request_filter_inputs(cx)
        {
            return;
        }
        if !self.metadata_allows_search(self.kind, cx) { return; }
        // Roots can appear or disappear outside the launcher. Enter can retry
        // even a previously missing root. Request validation decides admission.
        self.refresh_scope_roots(cx);
        let source = SearchSource { term: self.term.read(cx).value().to_string(),
            scope: self.form.scope, roots: self.directory_draft(cx), kind: self.kind, scope_check: search_source::ScopeCheck::Form };
        self.start_source(source, None, cx);
    }

    fn start_typed(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !typed_file_entry_available(self.form.picker_pending, self.rehosting && receipt.radial_current.is_some(), receipt.current()) { return false; }
        let radial_current = receipt.radial_current.clone();
        let gesture = receipt.gesture.clone();
        let (draft, canonical_root) = match receipt.intent {
            TypedIntent::Open => {
                self.show(window, cx);
                return true;
            }
            TypedIntent::Mode(kind) => {
                if self.kind != kind {
                    self.invalidate("Mode changed. Search again.", cx);
                    self.kind = kind;
                }
                self.show(window, cx);
                return true;
            }
            TypedIntent::Start { draft, canonical_root } => (draft, canonical_root),
        };
        if !self.settle_request_filter_inputs(cx) { return false; }
        let Some(source) = typed_source(draft, canonical_root, self.form.scope, self.directory_draft(cx)) else {
            self.status = "The search directory is unavailable; enter the query again.".into(); cx.notify(); return false;
        };
        if !self.metadata_allows_search(source.kind, cx) { return false; }
        if gesture.as_ref().is_some_and(|gesture| !gesture.claim()) { return false; }
        self.open = true;
        self.collapsed = false;
        self.kind = source.kind;
        self.term.update(cx, |input, cx| input.set_value(source.term.clone(), window, cx));
        self.term.focus_handle(cx).focus(window, cx);
        self.refresh_scope_roots(cx);
        self.start_source_checked(source, None, radial_current, gesture, cx)
    }

    fn start_checked_typed(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let modal = window.has_active_dialog(cx);
        if modal || window.has_active_prompt() || !window.is_window_active() || self.rehosting
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || self.native.is_none_or(|native| checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity)) { return false; }
        let Some(root) = self.root.upgrade() else { return false; };
        let current = root.read(cx);
        if !current.file_search.as_ref().is_some_and(|view| view.entity_id() == self.owner)
            || current.root_menu_or_dialog_open(&window.context_stack())
            || !current.file_search_typed_receipt_current(&receipt, cx) { return false; }
        self.start_typed(receipt, window, cx)
    }

    fn start_source(&mut self, source: SearchSource, row_owner: Option<search_source::RowSearchOwner>, cx: &mut Context<Self>) {
        self.start_source_checked(source, row_owner, None, None, cx);
    }

    fn start_source_checked(&mut self, source: SearchSource, row_owner: Option<search_source::RowSearchOwner>,
        radial_current: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
        gesture: Option<Arc<super::gesture_query::GestureFileSearchReceipt>>, cx: &mut Context<Self>) -> bool {
        if !radial_current.as_ref().is_none_or(|current| current()) { return false; }
        if gesture.as_ref().is_some_and(|gesture| !gesture.current()) { return false; }
        let gesture_host = gesture.as_ref().map(|_| (self.mount_receipt.clone(), self.host, self.native));
        let Some(permit) = self.admission.admit() else {
            self.status = "Application is closing.".into();
            cx.notify();
            return false;
        };
        let submitted_filters = self.request_filters.draft.clone();
        // Capture the instant and local timezone at acceptance, before root
        // validation or first-mount preference resolution can delay the worker.
        let previous = self.request_filters.applied.as_ref()
            .map(|criteria| &criteria.metadata).zip(self.applied_metadata.as_ref());
        let (preferences_metadata, metadata) = match source.submission_metadata(
            &submitted_filters.metadata, self.settings.max_content_search_file_size_bytes.max(1), previous,
        ) {
            Ok(metadata) => metadata,
            Err(error) => {
                self.request_filters.metadata_submission_error = Some(error);
                cx.notify();
                return false;
            }
        };
        // Row validation must keep the actual issuing row and its focus node
        // mounted. Retire the previous search only after the final ownership check.
        let from_row = row_owner.is_some();
        if from_row {
            self.pending_row_search = row_owner;
        } else {
            self.invalidate("Validating search roots…", cx);
        }
        self.validating = true;
        let mut generation = self.generation;
        let kind = source.kind;
        let settings = self.settings.clone();
        let options = self.form.match_options;
        let matching_modes = self.mode_preferences.draft;
        if !from_row { self.applied_matching_modes = Some(matching_modes); }
        let unresolved_root = (!self.request_filters.loaded).then(|| self.root.clone());
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let unresolved_settings_path = unresolved_root.and_then(|root| {
                cx.update(|app| root.upgrade().map(|root| root.read(app).settings_path.clone()))
            });
            let task = cx.background_executor().spawn(async move {
                let mut preferences = settings.ui_preferences.clone();
                matching_modes.apply(&mut preferences);
                let mut filters = submitted_filters;
                if let Some(path) = unresolved_settings_path.as_deref() {
                    // The startup typed settings already supplied the submitted
                    // criteria. Resolve only the exclusion leaf's raw presence.
                    filters.resolve_directory_override(path);
                }
                filters.apply(&mut preferences);
                preferences.metadata = preferences_metadata;
                let request = source.prepare(options, &settings, &preferences,
                    filters.directories(&settings.excluded_directory_names), metadata);
                (request, permit, filters)
            });
            let (request, permit, filters) = task.await;
            let Some(view) = owner.upgrade() else { return };
            let host = cx.update(|cx| view.read(cx).host);
            let started = update_kit_window_content(host, &view, cx, |this, window, cx| {
                    if !this.open || this.generation != generation || this.admission.is_fenced() {
                        return false;
                    }
                    this.validating = false;
                    if let Some(gesture) = &gesture {
                        let modal = window.has_active_dialog(cx);
                        let owner_current = this.root.upgrade().is_some_and(|root| {
                            let root = root.read(cx);
                            gesture.root_current(root, cx)
                                && root.file_search_host_current(this, window.window_handle().window_id())
                                && !root.root_menu_or_dialog_open(&window.context_stack())
                        });
                        let host_current = gesture_host.as_ref().is_some_and(|(mount, host, native)| {
                            mount.is_current() && mount.matches(&this.mount_receipt)
                                && !this.rehosting
                                && this.host.window_id() == host.window_id() && this.native == *native
                                && window.window_handle().window_id() == host.window_id()
                                && native.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                                    && current_foreground_identity() == Some(native.identity))
                        });
                        if !owner_current || !host_current || modal || window.has_active_prompt() || !window.is_window_active() {
                            cx.notify();
                            return false;
                        }
                    }
                    if !radial_current.as_ref().is_none_or(|current| current()) {
                        this.status = "The radial File Search request expired.".into();
                        cx.notify();
                        return false;
                    }
                    if from_row && (this.pending_row_search.take().is_none_or(|issued| !issued.current(this, window, cx))
                        || this.mode_preferences.draft.differs_for(matching_modes, kind)
                        || this.request_filters.draft.differs_for(&filters, kind, &this.settings.excluded_directory_names))
                    {
                        cx.notify();
                        return false;
                    }
                    match request {
                        Ok(prepared) if !prepared.root_matches() => {
                            this.status = "The search directory changed; enter the query again.".into();
                            cx.notify();
                            false
                        }
                        Ok(prepared) => {
                            if from_row {
                                this.invalidate("Validating search roots…", cx);
                                generation = this.generation;
                                this.applied_matching_modes = Some(matching_modes);
                            }
                            let request = prepared.request;
                            this.kind = request.kind;
                            // Keep later metadata edits dirty against the accepted
                            // criteria, including a repeated single-file search.
                            let mut applied = filters;
                            applied.metadata = request.metadata_preferences.clone();
                            this.request_filters.applied = Some(applied);
                            this.applied_metadata = Some(request.metadata.clone());
                            this.reset_refinement_before_search(window, cx);
                            if let Some(explicit) = prepared.explicit {
                                this.form.scope = RootScope::Directory;
                                this.restore_directory_rows(vec![explicit], window, cx);
                            }
                            this.diagnostics.begin(request.max_results);
                            if this.coordinator.production_settings().is_some_and(|s| s != &this.settings) {
                                this.coordinator.reconfigure_from_settings(this.settings.clone());
                            }
                            let id = this
                                .coordinator
                                .start_search_with_retirement_guard(request, permit);
                            this.active = Some(id);
                            this.status.clear();
                            cx.notify();
                            true
                        }
                        Err(error) => {
                            this.status = error.message();
                            cx.notify();
                            false
                        }
                    }
                }).unwrap_or(false);
            drop(view);
            if !started {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(35))
                    .await;
                match owner.update(cx, |this, cx| this.poll(generation, cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
        cx.notify();
        true
    }

    fn poll(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if !self.open || self.generation != generation || self.active.is_none() {
            return false;
        }
        let events = self.coordinator.drain_current_events_bounded(EVENT_BATCH);
        let changed = !events.is_empty();
        if events.iter().any(|event| matches!(event, SearchEvent::Result { .. })) {
            self.invalidate_export_projection();
        }
        let previous_count = self.row_count();
        let mut finalized = false;
        for event in events {
            if Some(multi_launcher::file_search::coordinator::event_id(&event)) != self.active {
                continue;
            }
            self.diagnostics.record(&event, self.kind);
            match event {
                SearchEvent::Result {
                    result: SearchResult::Filename(row),
                    ..
                } => self.results.push(row),
                SearchEvent::Result { result: SearchResult::ContentFile(file), .. } => {
                    self.content_files = self.content_files.saturating_add(1);
                    self.content_total_matches = self.content_total_matches.saturating_add(file.total_matches);
                    self.content_groups.push(append_content_rows(&mut self.content_rows, &mut self.content_occurrences, file));
                }
                SearchEvent::Completed { .. } => {
                    self.finalize_sorted_results(cx);
                    finalized = true;
                }
                _ => {}
            }
        }
        if changed {
            if !finalized {
                self.refinement.append(previous_count, self.kind, &self.results, &self.content_rows);
            }
            cx.notify();
        }
        self.coordinator.active_status() == SearchStatus::Running
    }
}

impl Drop for FileSearchView {
    fn drop(&mut self) {
        self.retire_explorer();
        self.coordinator.cancel_and_retire();
    }
}

impl FileSearchView {
    fn search_choice(id: &'static str, selected: bool, cx: &App) -> Button {
        let palette = appearance::current(cx).palette;
        let style = gpui_kit::component::button::ButtonCustomVariant::new(cx)
            .hover(appearance::to_hsla(palette.control_hover_fill))
            .active(appearance::to_hsla(palette.selection_fill));
        Button::new(id).small().custom(style).selected(selected)
    }

    // Keep builders on separate frames to bound stack use when mounting the pane.
    #[inline(never)]
    /// Reveal a focused section when the form has its own scroll viewport.
    /// Scrolling remains free while focus stays on the same control.
    fn form_section(&self, content: impl IntoElement, cx: &App) -> AnyElement {
        if self.refinement.count(self.row_count()) == 0 {
            return content.into_any_element();
        }
        let section = cx.focus_handle();
        let focus = section.clone();
        let scroll = self.form_scroll.clone();
        let last_focus = self.form_focus.clone();
        div().flex_shrink_0().track_focus(&section).child(content)
            .on_children_prepainted(move |bounds, window, app| {
                if !focus.contains_focused(window, app) { return; }
                let Some(focused) = window.focused(app) else { return; };
                if last_focus.borrow().as_ref() == Some(&focused) { return; }
                *last_focus.borrow_mut() = Some(focused.clone());
                let Some(bounds) = bounds.first().copied() else { return; };
                let scroll = scroll.clone();
                window.defer(app, move |window, _| {
                    if !focused.is_focused(window) { return; }
                    let clip = scroll.bounds();
                    let delta = result_navigation::vertical_reveal_delta(clip, bounds.top(), bounds.bottom());
                    let offset = scroll.offset();
                    let y = (offset.y + delta).clamp(-scroll.max_offset().y, px(0.0));
                    if y != offset.y {
                        scroll.set_offset(point(offset.x, y));
                        window.refresh();
                    }
                });
            })
            .into_any_element()
    }

    fn render_search_modes(&self, cx: &mut Context<Self>) -> AnyElement {
        div().flex().gap(px(6.0))
                .child(self.jump_button(Self::search_choice("file-search-filename-mode", self.kind == SearchKind::Filename, cx).label("Filename")
                    .tab_stop(true).disabled(self.rehosting || self.form.picker_pending)
                    .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, _, window, cx| { if !this.form_gesture_current(&mount, window, cx) { return; } if this.kind != SearchKind::Filename {
                        this.invalidate("Mode changed. Search again.", cx); this.kind = SearchKind::Filename; cx.notify();
                    } }) }), "filename", "filename", true, cx))
                .child(self.jump_button(Self::search_choice("file-search-content-mode", self.kind == SearchKind::Content, cx).label("Content")
                    .tab_stop(true).disabled(self.rehosting || self.form.picker_pending)
                    .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, _, window, cx| { if !this.form_gesture_current(&mount, window, cx) { return; } if this.kind != SearchKind::Content {
                        this.invalidate("Mode changed. Search again.", cx); this.kind = SearchKind::Content; cx.notify();
                    } }) }), "content", "content", true, cx))
            .into_any_element()
    }

    #[inline(never)]
    fn render_search_fields(&self, cx: &App) -> AnyElement {
        let term_name = match self.kind {
            SearchKind::Filename => "Filename search text",
            SearchKind::Content => "Content search text",
        };
        let term = Input::new(&self.term).readonly(self.rehosting || self.form.picker_pending).aria_label(term_name)
            .small().h(px(24.0));
        div().flex().items_center().gap_2()
            .child(Label::new("Search").id("file-search-term-label"))
            .child(div().flex_1().min_w(px(0.0)).max_w(px(280.0)).child(self.jump_input(term, "query", term_name, &self.term, true, cx)))
            .into_any_element()
    }

    #[inline(never)]
    fn render_action_toolbar(
        &self,
        selected_receipt: Option<SelectionReceipt>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(self.render_match_options(cx))
            .children(self.render_search_run_actions(cx))
            .children(self.render_search_result_controls(selected_receipt.as_ref(), cx))
            .children(
                self.render_search_file_actions(selected_receipt.as_ref(), cx)
                    .into_iter()
                    .flatten(),
            )
            .children(self.render_search_open_actions(selected_receipt, cx))
            .child(self.render_export_menu(cx))
            .when(self.popout, |toolbar| toolbar.child(self.render_search_close(cx)))
            .into_any_element()
    }

    #[inline(never)]
    fn render_search_result_controls(
        &self,
        selected: Option<&SelectionReceipt>,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let generation = self.generation;
        let mount = self.mount_receipt.clone();
        let open_mount = mount.clone();
        let can_clear = self.running() || self.active.is_some() || self.preview.is_some()
            || !self.filter.read(cx).value().is_empty();
        let can_open = selected.is_some_and(|receipt| known_result_kind(receipt.kind)) && match default_result_action(self.kind) {
            DefaultResultAction::Explorer => self.pending_launch.is_none(),
            DefaultResultAction::Preview => !self.preview_host_pending,
        };
        let selected = selected.cloned();
        let blocked = self.rehosting || self.form.picker_pending;
        [
            self.jump_button(Button::new("file-search-clear-results")
                .tab_stop(true)
                .label("Clear results")
                .disabled(blocked || !can_clear)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.generation == generation && view.form_gesture_current(&mount, window, cx) {
                        view.invalidate("Ready — 0 results", cx);
                        view.reset_refinement_before_search(window, cx);
                        cx.notify();
                    }
                })), "clear-results", "Clear results", !blocked && can_clear, cx)
                .into_any_element(),
            self.jump_existing(Button::new("file-search-open-default")
                .tab_stop(true)
                .track_focus(&self.open_focus)
                .label("Open")
                .disabled(blocked || !can_open)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if open_mount.is_current() && open_mount.matches(&view.mount_receipt)
                        && let Some(receipt) = selected.clone()
                    {
                        view.open_default_result(receipt, window, cx);
                    }
                })), "open-default", "Open", &self.open_focus, !blocked && can_open, cx)
                .into_any_element(),
        ]
    }

    #[inline(never)]
    fn render_search_run_actions(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let running = self.running();
        let start_mount = self.mount_receipt.clone();
        let cancel_mount = start_mount.clone();
        [
            self.jump_button(Button::new("file-search-start")
                .tab_stop(true)
                .label("Search")
                .disabled(!self.search_enabled(cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if start_mount.is_current()
                        && this.is_mounted_in(window.window_handle().window_id(), this.popout)
                        && !this.rehosting
                    {
                        this.start(cx);
                    }
                })), "start", "Search", self.search_enabled(cx), cx)
                .into_any_element(),
            self.jump_button(Button::new("file-search-cancel")
                .tab_stop(true)
                .label("Cancel")
                .disabled(!running)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if cancel_mount.is_current()
                        && this.is_mounted_in(window.window_handle().window_id(), this.popout)
                        && !this.rehosting
                    {
                        this.cancel_search(cx);
                        cx.notify();
                    }
                })), "cancel", "Cancel", running, cx)
                .into_any_element(),
        ]
    }

    #[inline(never)]
    fn render_search_file_actions(
        &self,
        selected_receipt: Option<&SelectionReceipt>,
        cx: &mut Context<Self>,
    ) -> [Option<AnyElement>; 4] {
        let hash_receipt = selected_receipt
            .filter(|receipt| receipt.kind == FileKind::File && receipt.content_key.is_none())
            .cloned();
        let lock_receipt = hash_receipt.clone();
        #[cfg(windows)]
        let operations_receipt = hash_receipt.clone();
        #[cfg(windows)]
        let operations_enabled = operations_receipt.is_some() && !self.rehosting;
        let folder_receipt = selected_receipt
            .filter(|receipt| receipt.kind == FileKind::Directory && receipt.content_key.is_none())
            .cloned();
        let hash_mount = self.mount_receipt.clone();
        let lock_mount = hash_mount.clone();
        #[cfg(windows)]
        let operations_mount = hash_mount.clone();
        let folder_mount = hash_mount.clone();
        [
            Some(
                Button::new("file-search-calculate-hash")
                    .tab_stop(true)
                    .track_focus(&self.calculate_focus)
                    .label("Calculate hash")
                    .disabled(self.rehosting || hash_receipt.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if hash_mount.is_current()
                            && this.is_mounted_in(window.window_handle().window_id(), this.popout)
                            && !this.rehosting
                            && let Some(receipt) = hash_receipt.clone()
                        {
                            this.calculate_selected(receipt, window, cx);
                        }
                    }))
                    .into_any_element(),
            ),
            cfg!(windows).then(|| {
                Button::new("file-search-inspect-file-users")
                    .tab_stop(true)
                    .track_focus(&self.file_lock_focus)
                    .label("Inspect file users…")
                    .disabled(self.rehosting || lock_receipt.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if lock_mount.is_current()
                            && lock_mount.matches(&this.mount_receipt)
                            && !this.rehosting
                            && let Some(receipt) = lock_receipt.clone()
                        {
                            this.inspect_file_users(receipt, window, cx);
                        }
                    }))
                    .into_any_element()
            }),
            Some(
                Button::new("file-search-analyze-folder-size")
                    .tab_stop(true)
                    .track_focus(&self.folder_size_focus)
                    .label("Analyze folder size…")
                    .disabled(self.rehosting || folder_receipt.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if folder_mount.is_current()
                            && folder_mount.matches(&this.mount_receipt)
                            && !this.rehosting
                            && let Some(receipt) = folder_receipt.clone()
                        {
                            this.analyze_selected(receipt, window, cx);
                        }
                    }))
                    .into_any_element(),
            ),
            #[cfg(windows)]
            (!self.popout).then(|| {
                self.jump_existing(Button::new("file-search-file-operations")
                    .tab_stop(true)
                    .track_focus(&self.file_operations_focus)
                    .label("File Operations…")
                    .disabled(!operations_enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(receipt) = operations_receipt.clone() {
                            view.stage_file_operations(
                                row_menu::OperationsOrigin::Toolbar(operations_mount.clone(), receipt),
                                window, cx,
                            );
                        }
                    })), "file-operations", "File Operations", &self.file_operations_focus, operations_enabled, cx)
                    .into_any_element()
            }),
            #[cfg(not(windows))]
            None,
        ]
    }

    #[inline(never)]
    fn render_search_open_actions(
        &self,
        selected_receipt: Option<SelectionReceipt>,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let preview_receipt = selected_receipt
            .as_ref()
            .filter(|receipt| known_result_kind(receipt.kind))
            .cloned();
        let explorer_receipt = preview_receipt.clone();
        let preview_mount = self.mount_receipt.clone();
        let explorer_mount = preview_mount.clone();
        [
            Button::new("file-search-preview-selected")
                .tab_stop(true)
                .track_focus(&self.preview_focus)
                .label("Preview")
                .disabled(self.rehosting || preview_receipt.is_none())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if preview_mount.is_current()
                        && this.is_mounted_in(window.window_handle().window_id(), this.popout)
                        && !this.rehosting
                        && let Some(receipt) = preview_receipt.clone()
                    {
                        this.open_preview(receipt, window, cx);
                    }
                }))
                .into_any_element(),
            Button::new("file-search-open-explorer")
                .tab_stop(true)
                .track_focus(&self.explorer_focus)
                .label("Open in Explorer")
                .disabled(explorer_receipt.is_none() || self.pending_launch.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if explorer_mount.is_current()
                        && this.is_mounted_in(window.window_handle().window_id(), this.popout)
                        && !this.rehosting
                        && let Some(receipt) = explorer_receipt.clone()
                    {
                        this.open_selected_in_explorer(receipt, window, cx);
                    }
                }))
                .into_any_element(),
        ]
    }

    #[inline(never)]
    fn render_search_rehost(&self, cx: &mut Context<Self>) -> AnyElement {
        let pop_out = !self.popout;
        let rehost_mount = self.mount_receipt.clone();
        self.jump_button(Button::new("file-search-rehost")
            .label(if pop_out { "Pop Out" } else { "Dock" })
            .small()
            .disabled(self.rehosting || self.pending_launch.is_some() || self.form.picker_pending)
            .on_click(cx.listener(move |this, _, window, cx| {
                if rehost_mount.is_current()
                    && this.is_mounted_in(window.window_handle().window_id(), !pop_out)
                {
                    this.request_rehost_from(pop_out, true, cx);
                }
            })), "rehost", "Dock or Pop Out", self.pending_launch.is_none(), cx)
            .into_any_element()
    }

    #[inline(never)]
    fn render_search_close(&self, cx: &mut Context<Self>) -> AnyElement {
        let close_mount = self.mount_receipt.clone();
        Button::new("file-search-close")
            .tab_stop(true)
            .label("Close")
            .on_click(cx.listener(move |this, _, window, cx| {
                if close_mount.is_current() {
                    this.close(window, cx);
                }
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn render_search_results(&self, visible: std::ops::Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let generation = self.generation;
        let active = self.active;
        let refinement_revision = self.refinement.revision();
        let filename_mode = self.kind == SearchKind::Filename;
        let show_filename_header = filename_mode && !visible.is_empty();
        let filename_layout = filename_mode.then(|| self.filename_column_layout());
        let rows = if filename_mode {
            visible.map(|position| {
                let index = self.refinement.original_index(position);
                let row = &self.results[index];
                let row_focus = self.filename_focus.get(&index).cloned();
                let label = format!("{}  —  {}", row.file_name, row.path.display());
                let layout = filename_layout.as_ref().expect("filename layout");
                let button = Button::new(SharedString::from(format!(
                    "file-search-result-{generation}-{index}"
                )))
                .accessibility_label(format!("File search result: {label}"))
                .ghost()
                .w_full()
                .px_2()
                .child(layout.render_row(row))
                .tab_stop(true)
                .selected(self.selected == Some(index))
                .when(row.kind == FileKind::Other, |button| button.tooltip(
                    "File type unavailable. Run Search again to refresh this result before previewing."
                ))
                .when_some(row_focus, |button, focus| button.track_focus(&focus))
                .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, event: &ClickEvent, window, cx| { if !mount.is_current() || !this.is_mounted_in(window.window_handle().window_id(), this.popout) || this.rehosting { return; }
                    if this.refinement.rendered_index_matches(refinement_revision, position, index) && mounted_search_row_current(
                        &mount, this.open,
                        this.generation,
                        this.active,
                        generation,
                        active,
                        position,
                        this.visible_rows(),
                    ) {
                        this.select_row(index, cx);
                        if let Some(focus) = this.filename_focus.get(&index) {
                            focus.focus(window, cx);
                        }
                        if event.click_count() == 2 && let Some(receipt) = this.selected_receipt(cx.entity_id()) {
                            this.open_default_result(receipt, window, cx);
                        }
                    }
                }) });
                self.render_row_menu_target(button, position, index, Some(layout.width()), cx)
            })
            .collect::<Vec<_>>()
        } else {
            let mut previous_group = None;
            visible.map(|position| {
                let index = self.refinement.original_index(position);
                let row = &self.content_rows[index];
                let key = row.key.clone();
                let row_focus = self.content_focus.get(&key).cloned();
                let path = row.path.clone();
                let label = format!("{}:{}  {}", row.found.line_number,
                    row.found.column.map(|column| column.saturating_add(1)).unwrap_or(1), match_excerpt(&row.found));
                let button = Button::new(SharedString::from(format!("file-search-content-{generation}-{index}")))
                    .accessibility_label(format!("Content match: {label}"))
                    .label(label).tab_stop(true).selected(self.selected == Some(index))
                    .when_some(row_focus, |button, focus| button.track_focus(&focus))
                    .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, event: &ClickEvent, window, cx| { if !mount.is_current() || !this.is_mounted_in(window.window_handle().window_id(), this.popout) || this.rehosting { return; }
                        if this.kind == SearchKind::Content && this.refinement.rendered_index_matches(refinement_revision, position, index)
                            && mounted_search_row_current(&mount, this.open, this.generation, this.active,
                            generation, active, position, this.visible_rows())
                            && this.content_rows.get(index).is_some_and(|row| row.key == key && row.path == path) {
                            this.select_row(index, cx);
                            if let Some(focus) = this.content_focus.get(&key) {
                                focus.focus(window, cx);
                            }
                            if event.click_count() == 2 && let Some(receipt) = this.selected_receipt(cx.entity_id()) {
                                this.open_default_result(receipt, window, cx);
                            }
                        }
                    }) });
                let heading = (previous_group != Some(row.group_start)).then(|| row.heading.clone());
                previous_group = Some(row.group_start);
                div().flex_shrink_0().flex().flex_col()
                    .when_some(heading, |row, heading| {
                        row.child(self.render_file_group_menu_target(
                            Label::new(heading).id(("file-search-content-heading", index)), position, index, cx,
                        ))
                    })
                    .child(self.render_row_menu_target(button, position, index, None, cx))
                    .into_any_element()
            }).collect::<Vec<_>>()
        };
        let has_rows = !rows.is_empty();
        let viewport = self.attach_arrow_outer_reveal(div(), cx)
            .id("file-search-results")
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.0))
            .when(has_rows, |viewport| viewport.h_full().min_h(px(0.0)))
            .max_h(px(300.0))
            .track_scroll(&self.results_scroll);
        if let Some(layout) = &filename_layout {
            // ScrollHandle measures and reveals immediate children. Give
            // the header and every row the same extent without nesting them.
            let viewport = viewport.overflow_scroll()
                .when(show_filename_header, |table| {
                    let header = div()
                            .id("file-search-filename-columns")
                            .flex_shrink_0()
                            .w(px(layout.width()))
                            .min_w_full()
                            .px_2()
                            .py_1()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.render_filename_column_header(layout, cx));
                    #[cfg(debug_assertions)]
                    let header = header.debug_selector(|| "file-search-filename-header".into());
                    table.child(header)
                })
                .children(rows);
            // The scrollbar overlay stays fixed outside the translated content.
            let bars = gpui_kit::component::scroll::Scrollbar::new(&self.results_scroll)
                .viewport_from_layout();
            div().relative().w_full().min_w(px(0.0))
                .when(has_rows, |table| table.h_full().min_h(px(0.0)))
                .child(viewport)
                .child(div().absolute().inset_0().child(bars))
                .into_any_element()
        } else {
            viewport.overflow_y_scroll().children(rows)
                .vertical_scrollbar(&self.results_scroll)
                .into_any_element()
        }
    }
}

impl Render for FileSearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_filter_inputs(window, cx);
        if self.pending_row_search.is_some() && (!window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt())
        {
            self.retire_explorer();
        }
        if self.pending_launch.as_ref().is_some_and(|launch| !launch.current(self, cx.entity_id())
            || self.rehosting || self.form.picker_pending || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt())
        {
            self.retire_explorer();
        }
        let row_menu = self.render_row_menu(window, cx);
        let jump_publisher = self.begin_jump(window, cx);
        if self.file_lock_error.as_ref().is_some_and(|(receipt, _)| !self.receipt_is_current(receipt, cx.entity_id())) {
            self.file_lock_error = None;
        }
        let visible = self.visible_rows();
        let start = visible.start;
        let end = visible.end;
        let shown = self.refinement.count(self.row_count());
        if shown == 0 {
            self.form_focus.borrow_mut().take();
        }
        let page_revision = self.page_revision();
        for position in visible.clone() {
            let index = self.refinement.original_index(position);
            match self.kind {
                SearchKind::Filename => { self.filename_focus.entry(index).or_insert_with(|| cx.focus_handle()); }
                SearchKind::Content => {
                    let row = &self.content_rows[index];
                    self.content_focus.entry(row.key.clone()).or_insert_with(|| cx.focus_handle());
                    if self.file_group_heading(index) {
                        self.content_group_focus.entry(index).or_insert_with(|| cx.focus_handle());
                    }
                }
            }
        }
        let selected_receipt = self.selected_receipt(cx.entity_id());
        let selected_path = selected_receipt.as_ref().map(|receipt| receipt.path.display().to_string());
        div()
            .id("file-search-pane")
            .key_context("FileSearchPane")
            .track_focus(&self.focus)
            .capture_action(
                cx.listener(|this, _: &gpui_kit::base::input::Escape, window, cx| {
                    if this.handle_escape(window, cx, None) {
                        cx.stop_propagation();
                    }
                }),
            )
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::MoveUp, window, cx| {
                if this.handle_result_direction(result_navigation::Direction::Previous, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::MoveDown, window, cx| {
                if this.handle_result_direction(result_navigation::Direction::Next, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_result_shortcut(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.handle_result_arrow(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "enter" && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held && !this.row_menu.is_open() && !window.has_active_prompt()
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    && this.form_gesture_current(&this.mount_receipt, window, cx) {
                    let focused = this.visible_rows().map(|position| this.refinement.original_index(position))
                        .find(|&index| {
                            let focus = match this.kind {
                                SearchKind::Filename => this.filename_focus.get(&index),
                                SearchKind::Content => this.content_rows.get(index)
                                    .and_then(|row| this.content_focus.get(&row.key)),
                            };
                            focus.is_some_and(|focus| focus.is_focused(window))
                        });
                    if focused.is_some_and(|index| this.selected == Some(index)) {
                        if let Some(receipt) = this.selected_receipt(cx.entity_id()) {
                            window.prevent_default(); cx.stop_propagation();
                            this.open_default_result(receipt, window, cx); return;
                        }
                    }
                }
                if event.keystroke.key != "escape"
                    || event.keystroke.modifiers != Modifiers::default()
                    || !this.owns_focus(window, cx)
                {
                    return;
                }
                if this.handle_escape(window, cx, event.is_held.then_some(true)) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" {
                    this.escape_waiting_for_release = false;
                }
            }))
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .when(shown > 0, |pane| pane.h_full().min_h(px(0.0)))
            .p_2().gap(px(6.0))
            .child({
                let controls = div().flex().flex_col().gap(px(6.0)).flex_shrink_0()
                    .child(self.form_section({
                        let metrics = appearance::current(cx).metrics;
                        div().flex().flex_wrap().items_center().gap_2()
                            .child(Label::new("Search").text_size(px(metrics.heading_text_size)))
                            .child(Label::new("Choose what to search and where to look.")
                                .text_size(px(metrics.small_text_size)))
                            .child(self.render_search_rehost(cx))
                    }, cx))
                    .child(self.form_section(div().flex().items_center().flex_wrap().gap(px(8.0))
                        .child(self.render_search_modes(cx))
                        .child(div().w(px(1.0)).h(px(28.0))
                            .bg(appearance::to_hsla(appearance::current(cx).palette.control_border)))
                        .child(self.render_scope_controls(cx)), cx))
                    .child(self.form_section(self.render_search_fields(cx), cx))
                    .child(self.form_section(self.render_scope_roots(cx), cx))
                    .child(self.form_section(self.render_action_toolbar(selected_receipt, cx), cx))
                    .child(self.form_section(self.render_result_refinement(cx), cx))
                    .child(self.form_section(self.render_matching_filters(cx), cx))
                    .when_some(self.presentation_error.clone(), |pane, error| pane.child(Label::new(error)))
                    .when_some(self.host_rehost_error.clone(), |pane, error| {
                        pane.child(Label::new(error).id("file-search-host-rehost-error"))
                    })
                    .when_some(self.geometry_error.clone(), |pane, error| pane.child(Label::new(error)))
                    .child(self.form_section(self.render_search_diagnostics(cx), cx))
                    .when(self.pending_launch.is_some() || !self.status.is_empty(), |pane| {
                        let message = self.pending_launch.as_ref()
                            .filter(|_| self.launch_authority.load(Ordering::Acquire))
                            .map(|launch| launch.pending_message().to_owned())
                            .unwrap_or_else(|| self.status.clone());
                        pane.child(Label::new(message).id("file-search-feedback"))
                    })
                    .when(self.refinement.active(), |pane| pane.child(Label::new(
                        format!("Filter shows {shown} of {} returned {}", self.row_count(),
                            if self.kind == SearchKind::Filename { "results" } else { "matches" }),
                    ).id("file-search-refinement-count")))
                    .when(shown > MOUNTED_ROWS, |pane| {
                        pane.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    self.jump_button(Button::new("file-search-previous-page")
                                        .tab_stop(true)
                                        .label("Previous page")
                                        .disabled(self.page == 0)
                                        .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, _, window, cx| { if !mount.is_current() || !this.is_mounted_in(window.window_handle().window_id(), this.popout) || this.rehosting || this.page_revision() != page_revision || this.page == 0 { return; }
                                            this.set_page(this.page.saturating_sub(1), cx);
                                            cx.notify();
                                        }) }), "previous-page", "Previous page", self.page != 0, cx),
                                )
                                .child(Label::new(format!(
                                    "Results {}–{} of {}",
                                    start + 1,
                                    end,
                                    shown
                                )))
                                .child(
                                    self.jump_button(Button::new("file-search-next-page")
                                        .tab_stop(true)
                                        .label("Next page")
                                        .disabled(end >= shown)
                                        .on_click({ let mount = self.mount_receipt.clone(); cx.listener(move |this, _, window, cx| { if !mount.is_current() || !this.is_mounted_in(window.window_handle().window_id(), this.popout) || this.rehosting || this.page_revision() != page_revision { return; }
                                            if (this.page + 1) * MOUNTED_ROWS < this.refinement.count(this.row_count()) {
                                                this.set_page(this.page + 1, cx);
                                                cx.notify();
                                            }
                                        }) }), "next-page", "Next page", end < shown, cx),
                                ),
                        )
                    })
                    .when(self.kind == SearchKind::Filename, |pane| pane.child(
                        self.form_section(self.render_filename_columns_menu(cx), cx)
                    ));
                if shown > 0 {
                    let group = cx.focus_handle();
                    let focus = group.clone();
                    let last_focus = self.form_focus.clone();
                    let controls = controls.track_focus(&group)
                        .on_children_prepainted(move |_, window, app| {
                            if !focus.contains_focused(window, app) {
                                last_focus.borrow_mut().take();
                            }
                        });
                    div().id("file-search-controls").flex().flex_col().min_h(px(0.0))
                        .flex_shrink_1().overflow_y_scroll().track_scroll(&self.form_scroll)
                        .vertical_scrollbar(&self.form_scroll).child(controls).into_any_element()
                } else {
                    controls.into_any_element()
                }
            })
            .child({
                let results = self.render_search_results(visible, cx);
                if shown > 0 {
                    // Keep a usable result area visible even when the form is tall.
                    let region = div().flex_1().min_h(px(112.0)).max_h(px(300.0));
                    #[cfg(debug_assertions)]
                    let region = region.debug_selector(|| "file-search-results-viewport".into());
                    region.child(results)
                } else {
                    div().child(results)
                }
            })
            .children(self.file_lock_error.as_ref().map(|(_, message)| Label::new(message.clone())))
            .when_some(selected_path, |pane, path| {
                pane.child(div().flex().items_center().gap_2().min_w(px(0.0))
                    .child(Label::new("Selected result").flex_shrink_0())
                    .child(div().flex_1().min_w(px(0.0)).h(px(28.0)).overflow_x_scrollbar()
                        .child(Label::new(path).id("file-search-selected-path")
                            .whitespace_nowrap().flex_shrink_0())))
            })
            .children(self.row_menu_feedback(cx))
            .when_some(self.export_state.feedback.clone(), |pane, message| {
                pane.child(Label::new(message).id("file-search-export-feedback"))
            })
            .children(row_menu)
            .children(jump_publisher)
    }
}

#[derive(Clone)]
pub(super) struct ScopedReceipt {
    query: String,
    action: Action,
    generation: u64,
    intent: TypedIntent,
    radial_current: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    gesture: Option<Arc<super::gesture_query::GestureFileSearchReceipt>>,
}

#[derive(Clone, PartialEq)]
enum TypedIntent {
    Open,
    Mode(SearchKind),
    Start { draft: multi_launcher::file_search::query::SearchRequestDraft, canonical_root: Option<PathBuf> },
}

struct ProbeRequest {
    query: String,
    generation: u64,
    revision: u64,
    other: Vec<(String, Action)>,
    enabled: Option<HashSet<String>>,
    caps: Option<HashMap<String, Vec<String>>>,
}

#[derive(Clone, Debug)]
pub(super) struct ProbeIdentity {
    query: String,
    provisional: u64,
    revision: u64,
    owner: Arc<()>,
}

impl PartialEq for ProbeIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query && self.provisional == other.provisional && self.revision == other.revision
            && Arc::ptr_eq(&self.owner, &other.owner)
    }
}
impl Eq for ProbeIdentity {}

impl ProbeIdentity {
    pub(super) fn matches_publication(&self, query: &str, provisional: u64, terminal: u64) -> bool {
        self.query == query && self.provisional == provisional && terminal == provisional.wrapping_add(1).max(1)
    }
}

#[derive(Default)]
pub(super) struct ProbeOwner {
    active: Option<ProbeIdentity>,
    pending: Option<ProbeRequest>,
    receipt: Option<ScopedReceipt>,
    revision: u64,
    identity: Arc<()>,
    published: Option<ProbeIdentity>,
    #[cfg(windows)]
    gesture: Option<(ProbeIdentity, super::gesture_query::PendingExecution)>,
}

impl ScopedReceipt {
    pub(super) fn action(&self) -> &Action { &self.action }

    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        self.query == query && self.action == *action && typed_action_matches(query, action)
    }

    fn typed_intent_matches(&self) -> bool {
        use multi_launcher::commands::FileSearchCommand;
        match (&self.intent, parse_action(&self.action)) {
            (TypedIntent::Open, Ok(Command::FileSearch(FileSearchCommand::Open))) => true,
            (TypedIntent::Mode(kind), Ok(Command::FileSearch(FileSearchCommand::SetMode(payload)))) => *kind == payload.search_kind(),
            (TypedIntent::Start { draft, canonical_root }, Ok(Command::FileSearch(FileSearchCommand::Start(payload)))) =>
                draft.kind == payload.search_kind() && draft.root == payload.root_path()
                    && draft.search_text == payload.text && draft.root.is_some() == canonical_root.is_some(),
            _ => false,
        }
    }

    pub(super) fn with_radial_authority(mut self, current: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.radial_current = Some(current);
        self
    }

    fn current(&self) -> bool {
        self.radial_current.as_ref().is_none_or(|current| current())
            && self.gesture.as_ref().is_none_or(|gesture| gesture.current())
    }

    pub(super) fn with_gesture(mut self, gesture: Arc<super::gesture_query::GestureFileSearchReceipt>) -> Self {
        self.gesture = Some(gesture);
        self
    }

    pub(super) fn gesture_scoped(&self) -> bool {
        matches!(&self.intent, TypedIntent::Start { draft, canonical_root: Some(_) } if draft.root.is_some())
            && self.typed_intent_matches() && self.matches(&self.query, &self.action)
    }

    pub(super) fn same_scope(&self, other: &Self) -> bool {
        self.query == other.query && self.generation == other.generation && self.action == other.action
            && matches!((&self.intent, &other.intent),
                (TypedIntent::Start { draft: a, canonical_root: x }, TypedIntent::Start { draft: b, canonical_root: y }) if a == b && x == y)
            && self.gesture_scoped() && other.gesture_scoped()
    }
}

pub(super) fn checked_file_search_receipt(
    binding: &multi_launcher::radial::dynamic::FrozenBinding,
    receipt: ScopedReceipt,
    current: Arc<dyn Fn() -> bool + Send + Sync>,
) -> anyhow::Result<ScopedReceipt> {
    use multi_launcher::radial::dynamic::FrozenBinding;
    use multi_launcher::universal_actions::action_ids::RESULT_EXECUTE;
    let FrozenBinding::Runtime { selected_action, action_id, .. } = binding else {
        anyhow::bail!("The File Search target changed.");
    };
    anyhow::ensure!(current() && selected_action == receipt.action() && *action_id == RESULT_EXECUTE,
        "The File Search target changed.");
    let command = multi_launcher::commands::parse_action(receipt.action())
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    anyhow::ensure!(matches!(command, Command::FileSearch(multi_launcher::commands::FileSearchCommand::Open | multi_launcher::commands::FileSearchCommand::Start(_) | multi_launcher::commands::FileSearchCommand::SetMode(_))),
        "The File Search command changed.");
    Ok(receipt.with_radial_authority(current))
}

fn typed_file_entry_available(picker_pending: bool, rehosting: bool, current: bool) -> bool {
    current && !picker_pending && !rehosting
}

pub(super) fn project_radial_typed_search(query: &str) -> Option<ScopedReceipt> {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    let (action, intent) = classify_typed_search(&filtered)?;
    Some(ScopedReceipt { query: query.to_owned(), action, generation: 0, intent, radial_current: None, gesture: None })
}

impl ProbeOwner {
    fn retains_typed_intent(&self, issued: &ScopedReceipt) -> bool {
        self.receipt.as_ref().is_some_and(|current| current.generation == issued.generation
            && current.query == issued.query && current.action == issued.action
            && current.intent == issued.intent)
    }

    #[cfg(windows)]
    pub(super) fn defer_gesture(&mut self, execution: super::gesture_query::PendingExecution, query: &str, generation: u64) {
        if let Some(request) = self.quick_tool_request(query, generation) {
            self.gesture = Some((request, execution));
        }
    }

    #[cfg(windows)]
    fn take_gesture(&mut self, request: &ProbeIdentity) -> Option<super::gesture_query::PendingExecution> {
        if !self.gesture.as_ref().is_some_and(|(owned, _)| owned == request) { return None; }
        self.gesture.take().map(|(_, execution)| execution)
    }

    pub(super) fn gesture_receipt(&self, generation: u64, query: &str, row: &LauncherSearchResult,
        plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>, fenced: bool) -> Option<ScopedReceipt> {
        let published = self.published.as_ref()?;
        if !self.identity_current(published) || !published.matches_publication(query, published.provisional, generation)
            || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search") { return None; }
        self.receipt(generation, query, &row.action, plugins, caps, fenced).filter(ScopedReceipt::gesture_scoped)
    }

    fn identity_for(&self, request: &ProbeRequest) -> ProbeIdentity {
        ProbeIdentity { query: request.query.clone(), provisional: request.generation,
            revision: request.revision, owner: self.identity.clone() }
    }

    fn identity_current(&self, identity: &ProbeIdentity) -> bool {
        identity.revision == self.revision && Arc::ptr_eq(&identity.owner, &self.identity)
    }

    fn finish_active(&mut self, identity: &ProbeIdentity) -> bool {
        if self.active.as_ref() != Some(identity) { return false; }
        self.active = None;
        true
    }

    pub(super) fn quick_tool_request(&self, query: &str, generation: u64) -> Option<ProbeIdentity> {
        self.pending.as_ref().map(|request| self.identity_for(request)).into_iter()
            .chain(self.active.iter().cloned()).find(|request| self.identity_current(request)
                && request.query == query && request.provisional == generation)
    }

    pub(super) fn quick_tool_receipt(&self, request: &ProbeIdentity, generation: u64, query: &str,
        first: &LauncherSearchResult, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>, fenced: bool) -> Option<ScopedReceipt> {
        if !self.identity_current(request) || self.published.as_ref() != Some(request)
            || !request.matches_publication(query, request.provisional, generation)
            || !matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "file_search")
            || !matches!(parse_action(&first.action), Ok(Command::FileSearch(multi_launcher::commands::FileSearchCommand::Open | multi_launcher::commands::FileSearchCommand::Start(_) | multi_launcher::commands::FileSearchCommand::SetMode(_))))
        { return None; }
        self.receipt(generation, query, &first.action, plugins, caps, fenced)
            .filter(|receipt| receipt.typed_intent_matches() && receipt.matches(query, &first.action))
    }

    pub(super) fn retire(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pending = None;
        self.receipt = None;
        self.published = None;
        #[cfg(windows)]
        { self.gesture = None; }
    }

    pub(super) fn receipt(&self, generation: u64, query: &str, action: &Action,
        plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
        fenced: bool) -> Option<ScopedReceipt> {
        self.receipt.as_ref().filter(|receipt| !fenced && enabled(plugins, caps)
            && receipt.generation == generation && receipt.query == query && receipt.action == *action
            && match &receipt.intent {
                TypedIntent::Start { draft, canonical_root: Some(_) } =>
                    multi_launcher::plugins::file_search::scoped_search_start(query, action).as_ref() == Some(draft),
                TypedIntent::Start { draft, canonical_root: None } =>
                    draft.root.is_none() && multi_launcher::plugins::file_search::start_action(draft.clone()) == *action,
                TypedIntent::Open | TypedIntent::Mode(_) => typed_action_matches(query, action),
            }
        ).cloned()
    }
}

pub(super) fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|plugins| plugins.contains("file_search"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "file_search")
}

pub(super) fn typed_query(query: &str) -> bool {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    let mut words = filtered.split_whitespace();
    words.next().is_some_and(|prefix| prefix.eq_ignore_ascii_case("fs")) && words.next().is_some()
}

fn local_absolute(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    { multi_launcher::actions::exec::ordinary_local_path_is_admissible(path) }
    #[cfg(not(windows))]
    { path.is_absolute() && !path.to_string_lossy().starts_with(r"\\") }
}

fn checked_root(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    { multi_launcher::actions::exec::checked_local_directory(path).is_ok() }
    #[cfg(not(windows))]
    { local_absolute(path) && path.is_dir() }
}

fn checked_directory_identity(path: &std::path::Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    if !local_absolute(&absolute) || !checked_root(&absolute) { return None; }
    multi_launcher::file_search::request::resolve_valid_roots([absolute]).into_iter().next()
}

// Project stock non-search rows without probing a path again. The caller's
// directory policy has already classified the query.
fn stock_non_start(command: multi_launcher::file_search::query::FileSearchCommand) -> Option<(Action, TypedIntent)> {
    use multi_launcher::file_search::query::FileSearchCommand;
    let intent = match &command {
        FileSearchCommand::OpenWindow | FileSearchCommand::Error(_) => TypedIntent::Open,
        // Stock encodes the term in the row but dispatches only the mode.
        FileSearchCommand::OpenWindowWithMode { kind }
        | FileSearchCommand::RequestDirectory { kind, .. } => TypedIntent::Mode(*kind),
        FileSearchCommand::StartSearch(_) => return None,
    };
    Some((multi_launcher::plugins::file_search::command_result(command), intent))
}

pub(super) fn typed_action_matches(query: &str, action: &Action) -> bool {
    use multi_launcher::file_search::query::{FileSearchCommand, parse_file_search_query_with};
    use multi_launcher::plugins::file_search::{scoped_search_start, start_action};
    if scoped_search_start(query, action).is_some() { return true; }
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    if !typed_query(&filtered) { return false; }
    match parse_file_search_query_with(&filtered, |_| false) {
        Some(FileSearchCommand::StartSearch(draft)) if draft.root.is_none() && !draft.search_text.trim().is_empty() =>
            start_action(draft) == *action,
        Some(command) => stock_non_start(command).is_some_and(|(row, _)| row == *action),
        _ => false,
    }
}

fn classify_typed_search(filtered: &str) -> Option<(Action, TypedIntent)> {
    use multi_launcher::file_search::query::{FileSearchCommand, parse_file_search_query_with};
    use multi_launcher::plugins::file_search::start_action;
    if !typed_query(filtered) { return None; }
    let checked = std::cell::RefCell::new(None);
    let command = parse_file_search_query_with(filtered, |path| {
        let identity = checked_directory_identity(path).map(|root| (path.to_owned(), root));
        let accepted = identity.is_some();
        *checked.borrow_mut() = identity;
        accepted
    })?;
    match command {
        FileSearchCommand::StartSearch(draft) if !draft.search_text.trim().is_empty() => {
            let canonical_root = match draft.root.as_ref() {
                Some(root) => Some(checked.into_inner().filter(|(original, _)| original == root)?.1),
                None => None,
            };
            Some((start_action(draft.clone()), TypedIntent::Start { draft, canonical_root }))
        }
        command => stock_non_start(command),
    }
}

fn validated_root_matches(expected: Option<&std::path::Path>, scope: &multi_launcher::file_search::model::SearchScope) -> bool {
    expected.is_none_or(|expected| matches!(scope, multi_launcher::file_search::model::SearchScope::Roots { roots } if roots.len() == 1 && roots[0] == expected))
}

struct ScopedStockRow(Action);
impl multi_launcher::plugin::Plugin for ScopedStockRow {
    fn name(&self) -> &str { "file_search" }
    fn description(&self) -> &str { "Open local filename/content search" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["fs"] }
    fn search(&self, _: &str) -> Vec<Action> { vec![self.0.clone()] }
}

impl RootWindow {
    pub(super) fn record_file_preview_geometry(&mut self, (sample, factory, native): PreviewGeometrySample, cx: &mut Context<Self>) {
        let Ok(key) = UtilityToolKey::parse("file-preview") else { return; };
        let result = {
            let mut store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let factory = if store.native_reset_size_is_current(key) {
                utility_host::reset_factory_outer_size(native, PREVIEW_CLIENT_SIZE)
            } else {
                store.effective_native_geometry(key).is_none().then_some(factory).flatten()
            };
            store.observe_native_geometry(key, sample, factory)
        };
        match result {
            Ok(Some(_)) => self.start_utility_size_ack_poll(cx),
            Err(error) => {
                if let Some(view) = self.file_search.clone() { view.update(cx, |view, cx| view.set_preview_geometry_error(Some(error.to_string()), cx)); }
            },
            _ => {}
        }
    }
    pub(super) fn drain_file_preview_geometry(&mut self, cx: &mut Context<Self>, detach: bool) {
        let (sample, pending_reset) = self.file_search.clone().map(|view| view.update(cx, |view, _| {
            let sample = view.take_preview_geometry(detach);
            let pending = if detach { None } else { view.take_ready_preview_reset() };
            (sample, pending)
        })).unwrap_or((None, None));
        if let Some(sample) = sample { self.record_file_preview_geometry(sample, cx); }
        if let Some(revision) = pending_reset {
            self.schedule_dedicated_native_reset(utility_host::DedicatedResetHost::FilePreview, revision, cx);
        }
    }

    pub(super) fn gesture_file_search_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> Option<ScopedReceipt> {
        if self.plugin_membership_uncertain || !self.file_search_membership_enabled()
            || self.plugin_editor.as_ref().is_some_and(|editor| editor.read(cx).pending)
            || self.launcher_results.resolve_result(generation, 0, query).as_ref() != Some(row)
        { return None; }
        self.file_search_probe.gesture_receipt(generation, query, row, self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(), self.restart_admission.is_fenced())
    }

    pub(super) fn file_search_typed_receipt_current(&self, typed: &ScopedReceipt, cx: &App) -> bool {
        if !self.file_search_membership_enabled() { return false; }
        if typed.gesture.is_some() {
            let Some(row) = self.launcher_results.resolve_result(typed.generation, 0, &typed.query) else { return false; };
            return typed.current() && self.query.read(cx).value().as_str() == typed.query
                && self.gesture_file_search_current(&typed.query, &row, typed.generation, cx)
                    .is_some_and(|current| typed.same_scope(&current));
        }
        if typed.radial_current.is_some() {
            return typed.current() && typed.matches(&typed.query, &typed.action)
                && !self.restart_admission.is_fenced()
                && self.file_search_membership_enabled();
        }
        self.query.read(cx).value().as_str() == typed.query && self.launcher_results.query == typed.query
            && self.launcher_results.generation == typed.generation
            && !self.restart_admission.is_fenced()
            && enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            && self.file_search_probe.retains_typed_intent(typed)
    }

    pub(super) fn file_search_prefers_popout(&self) -> bool {
        multi_launcher::settings::UtilityToolKey::parse("file-search").ok().is_some_and(|key|
            self.utility_presentations.preference(key).unwrap_or(multi_launcher::settings::RememberedPresentation::Docked)
                == multi_launcher::settings::RememberedPresentation::Popout)
    }

    pub(super) fn reveal_file_search_popup(&mut self, typed: Option<ScopedReceipt>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.file_search_membership_enabled() || self.root_window != Some(window.window_handle())
            || typed.as_ref().is_some_and(|typed| !self.file_search_typed_receipt_current(typed, cx)) {
            return false;
        }
        let Some(view) = &self.file_search else { return false; };
        if view.read(cx).form.picker_pending || view.read(cx).rehosting { return false; }
        let revision = view.read(cx).activation_revision.clone();
        let issued = revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.file_search_popup_intent.store(false, Ordering::Release);
        let intent = Arc::new(AtomicBool::new(true));
        self.file_search_popup_intent = intent.clone();
        let worker = typed.clone();
        let guard = Arc::new(move || popup_intent_current(&intent, &revision, issued, worker.as_ref()));
        let source = typed.clone();
        // The shared reveal owns activation, cancellation and one-shot delivery.
        // Keep the original canonical root and search draft across that boundary.
        let started = self.reveal_hosted_popup_if_with_guard::<FileSearchView>(window, cx, true, Some(guard),
            move |root, cx| root.file_search_membership_enabled()
                && root.file_search.as_ref().is_some_and(|view| !view.read(cx).form.picker_pending)
                && source.as_ref().is_none_or(|typed| root.file_search_typed_receipt_current(typed, cx)),
            move |view, window, cx| {
                if let Some(typed) = typed {
                    view.start_checked_typed(typed, window, cx);
                } else {
                    view.focus_host(window, cx);
                }
            });
        if !started { self.file_search_popup_intent.store(false, Ordering::Release); }
        started
    }

    pub(super) fn file_search_host_current(&self, source: &FileSearchView, host: WindowId) -> bool {
        if !self.file_search.as_ref().is_some_and(|mounted| mounted.entity_id() == source.owner) {
            return false;
        }
        if source.popout {
            self.file_search_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == host && popup.native == source.native
            })
        } else {
            !source.collapsed && self.root_window.is_some_and(|window| window.window_id() == host)
                && self.native_window == source.native
                && self.floating_workspace.mounted_identity(FLOATING_KEY)
                    .is_some_and(|mount| source.floating_mount_is_current(mount))
        }
    }

    fn open_file_search_result(&mut self, source: WeakEntity<FileSearchView>, launch: ResultLaunch,
        focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = source.upgrade() else { return; };
        if !self.file_search_membership_enabled() || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
        let source = view.read(cx);
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.file_search_host_current(source, window.window_handle().window_id())
            || view.entity_id() != launch.row().owner
            || !source.is_mounted_in(window.window_handle().window_id(), source.popout) || source.rehosting
            || (!source.popout && !self.root_visibility.is_current(revision, true)) || !window.is_window_active()
            || source.form.picker_pending || source.pending_launch.is_some()
            || !launch.current(source, view.entity_id())
            || matches!(&launch, ResultLaunch::Configured(request) if !request.settings_match(&self.file_search_settings))
        { return; }
        if !source.native.is_some_and(|native| native_window_is_valid(native)
            && current_foreground_identity() == Some(native.identity)) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let visibility = self.root_visibility.clone();
        view.update(cx, |view, cx| view.begin_result_launch(launch, focus, visibility, revision, permit, window, cx));
    }

    pub(super) fn start_file_search_probe(&mut self, query: String, other: Vec<(String, Action)>, scroll: bool, cx: &mut Context<Self>) {
        if !self.file_search_membership_enabled() { return; }
        #[cfg(windows)]
        { self.file_search_probe.gesture = None; }
        self.publish_launcher_provider_results(query.clone(), other.clone(), scroll, cx);
        self.file_search_probe.pending = Some(ProbeRequest {
            query, generation: self.launcher_results.generation, revision: self.file_search_probe.revision, other,
            enabled: self.enabled_plugins.clone(), caps: self.enabled_capabilities.clone(),
        });
        self.launch_file_search_probe(cx);
    }

    fn launch_file_search_probe(&mut self, cx: &mut Context<Self>) {
        if self.file_search_probe.active.is_some() { return; }
        if self.restart_admission.is_fenced() || !self.file_search_membership_enabled() { self.retire_file_search_probe(); return; }
        let Some(request) = self.file_search_probe.pending.take() else { return; };
        let identity = self.file_search_probe.identity_for(&request);
        self.file_search_probe.active = Some(identity.clone());
        let query = request.query.clone();
        let plugins = request.enabled.clone();
        let caps = request.caps.clone();
        let task = cx.background_executor().spawn(async move {
            let (filtered, _) = multi_launcher::common::query::split_action_filters(&query);
            let (action, intent) = classify_typed_search(&filtered)?;
            let plugin = ScopedStockRow(action.clone());
            let rows = search_providers::search_routed(
                [&plugin as &dyn multi_launcher::plugin::Plugin], &query,
                plugins.as_ref(), caps.as_ref(),
            );
            rows.into_iter().any(|(name, row)| name == "file_search" && row == action)
                .then_some((action, intent))
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let accepted = root.update(cx, |root, cx| {
                if !root.file_search_probe.finish_active(&identity) { return None; }
                #[cfg(windows)]
                let gesture = root.file_search_probe.take_gesture(&identity);
                let current = root.file_search_probe.identity_current(&identity)
                    && root.launcher_results.generation == request.generation
                    && root.launcher_results.query == request.query
                    && root.query.read(cx).value().as_str() == request.query
                    && root.root_visibility.active.load(Ordering::Acquire)
                    && root.root_visibility.visible.load(Ordering::Acquire)
                    && !root.restart_admission.is_fenced()
                    && root.file_search_membership_enabled();
                let mut claimed = None;
                if current {
                    if let Some((action, intent)) = result {
                        let provisional_unselected = root.launcher_results.selected.is_none();
                        let mut rows = request.other;
                        let names: Vec<_> = root.search_catalog.providers.plugins().map(|p| p.name().to_owned()).collect();
                        let position = names.iter().position(|name| name == "file_search").unwrap_or(names.len());
                        let index = rows.iter().position(|(name, _)| names.iter().position(|n| n == name).is_some_and(|i| i > position)).unwrap_or(rows.len());
                        rows.insert(index, ("file_search".into(), action.clone()));
                        root.publish_launcher_provider_results(request.query.clone(), rows, false, cx);
                        root.file_search_probe.receipt = Some(ScopedReceipt {
                            query: request.query.clone(), action, generation: root.launcher_results.generation, intent, radial_current: None, gesture: None,
                        });
                        root.file_search_probe.published = Some(identity.clone());
                        #[cfg(windows)]
                        if let Some(execution) = gesture {
                            root.schedule_gesture_query_execution(execution, true, cx);
                        }
                        claimed = root.claim_quick_tool_file_publication(identity.clone(), &request.query, request.generation, provisional_unselected, cx);
                        cx.notify();
                    } else { root.retire_dashboard_file_quick_tool(); }
                }
                root.launch_file_search_probe(cx);
                claimed
            });
            if let Ok(Some(request)) = accepted {
                if let Some(root) = root.upgrade() {
                    let host = cx.update(|app| root.read(app).root_window);
                    if let Some(host) = host {
                        let _ = super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.deliver_quick_tool_file_publication(request, window, cx);
                        });
                    }
                }
            }
        }).detach();
    }

    pub(super) fn file_search_membership_enabled(&self) -> bool {
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn retire_file_search_membership(&mut self) {
        self.file_search_popup_intent.store(false, Ordering::Release);
        self.retire_file_search_probe();
    }

    pub(super) fn retire_file_search_probe(&mut self) {
        self.file_search_probe.retire();
        self.retire_dashboard_file_quick_tool();
    }

    pub(super) fn open_typed_file_search(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) {
        self.open_typed_file_search_checked(receipt, window, cx);
    }

    pub(super) fn open_gesture_file_search(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) {
        let modal = window.has_active_dialog(cx);
        let Some(native) = self.native_window else { return; };
        if receipt.gesture.is_none() || !self.file_search_typed_receipt_current(&receipt, cx)
            || self.root_window != Some(window.window_handle()) || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
            || modal || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        if self.file_search_popup.is_some() {
            self.reveal_file_search_popup(Some(receipt), window, cx);
            return;
        }
        if self.file_search.as_ref().is_some_and(|view| view.read(cx).rehosting || view.read(cx).form.picker_pending) { return; }
        let was_open = self.file_search.as_ref().is_some_and(|view| view.read(cx).open);
        if !was_open && self.file_search_prefers_popout() {
            let Some(focus) = window.focused(cx) else { return; };
            let previous = self.file_search.take();
            let origin = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus,
                revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
            let root = cx.entity().downgrade();
            let admission = self.restart_admission.clone();
            let settings = self.file_search_settings.clone();
            let activity = self.activity_center.clone();
            let view = cx.new(|cx| FileSearchView::new(window, cx, root, admission, activity, settings, Some(native)));
            view.update(cx, |view, cx| {
                view.gesture_cold = Some(GestureColdFileSearch { owner: cx.entity().entity_id(), previous, receipt,
                    origin: origin.clone(), source: view.mount_receipt.clone() });
                view.set_host_rehosting(true, cx);
            });
            self.file_search = Some(view.clone());
            let source = view.read(cx).mount_receipt.clone();
            cx.spawn(async move |root, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.start_hosted_rehost::<FileSearchView>(true, None, source, None, Some(origin), cx);
                    view.update(cx, |view, cx| {
                        if !view.rehosting && !view.popout { view.rollback_gesture_cold(cx); }
                    });
                });
            }).detach();
            cx.notify();
            return;
        }
        let view = if let Some(view) = &self.file_search { view.clone() } else {
            let root = cx.entity().downgrade(); let admission = self.restart_admission.clone();
            let settings = self.file_search_settings.clone();
            let activity = self.activity_center.clone();
            let view = cx.new(|cx| FileSearchView::new(window, cx, root, admission, activity, settings, Some(native)));
            self.file_search = Some(view.clone()); view
        };
        let started = view.update(cx, |view, cx| {
            if !view.open { view.popout = false; view.replace_mount(window.window_handle(), Some(native), window, cx); view.open = true; }
            view.start_checked_typed(receipt, window, cx)
        });
        if started { self.raise_file_search_workspace(window, cx); cx.notify(); }
    }

    pub(super) fn open_radial_file_search(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let native = self.native_window.ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        anyhow::ensure!(receipt.radial_current.is_some() && receipt.current()
            && self.file_search_membership_enabled() && !self.restart_admission.is_fenced()
            && self.root_window == Some(window.window_handle()) && checked_native_window(window) == Ok(Some(native))
            && json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity) && window.is_window_active()
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx), "The launcher cannot accept the radial File Search request.");
        anyhow::ensure!(self.open_typed_file_search_checked(receipt, window, cx), "The File Search workspace declined the radial request.");
        Ok(())
    }

    fn open_typed_file_search_checked(&mut self, receipt: ScopedReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !receipt.current() || !self.file_search_membership_enabled() { return false; }
        let radial = receipt.radial_current.is_some();
        let Some(_permit) = self.restart_admission.admit() else { return false; };
        if self.file_search_popup.is_some() { return self.reveal_file_search_popup(Some(receipt), window, cx); }
        if self.file_search.as_ref().is_some_and(|view| view.read(cx).rehosting || (radial && view.read(cx).form.picker_pending)) { return false; }
        let was_open = self.file_search.as_ref().is_some_and(|view| view.read(cx).open);
        let view = if let Some(view) = &self.file_search { view.clone() } else {
            let root = cx.entity().downgrade();
            let admission = Arc::clone(&self.restart_admission);
            let settings = self.file_search_settings.clone();
            let native = self.native_window;
            let activity = self.activity_center.clone();
            let view = cx.new(|cx| FileSearchView::new(window, cx, root, admission, activity, settings, native));
            self.file_search = Some(view.clone());
            view
        };
        let started = view.update(cx, |view, cx| {
            if !view.open { view.popout = false; view.replace_mount(window.window_handle(), self.native_window, window, cx); }
            view.start_typed(receipt, window, cx)
        });
        if radial && !started { return false; }
        if !was_open && self.file_search_prefers_popout() {
            let weak = view.downgrade(); cx.spawn(async move |_, cx| { let _ = weak.update(cx, |view, cx| view.request_rehost(true, cx)); }).detach();
        }
        self.raise_file_search_workspace(window, cx);
        if !radial { self.query_history.reset(); }
        cx.notify();
        started
    }
}

#[cfg(all(test, debug_assertions))]
mod layout_tests {
    use super::*;
    use multi_launcher::file_search::model::FilenameRank;

    struct AttachedHost(Entity<FileSearchView>);

    impl Render for AttachedHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let scroll = self.0.read(cx).outer_scroll.clone();
            div().size_full().relative().child(
                div().absolute().left(px(120.0)).top(px(100.0)).w(px(760.0)).h(px(560.0))
                    .flex().flex_col()
                    .child(div().h(px(43.0)).flex_shrink_0())
                    .child(div().id("test-file-search-attached-scroll").flex_1().min_h(px(0.0))
                        .overflow_y_scroll().track_scroll(&scroll).child(self.0.clone())),
            )
        }
    }

    #[::core::prelude::v1::test]
    fn attached_filename_results_are_visible_at_saved_size_with_long_path() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
        ));
        let handle = app.open_window(size(px(1518.0), px(970.0)), |window, cx| {
            AttachedHost(cx.new(|cx| FileSearchView::new(
                window, cx, WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()),
                multi_launcher::activity::ActivityCenter::new(), FileSearchSettings::default(), None,
            )))
        });
        let view = handle.update(&mut app, |host, _, _| host.0.clone()).unwrap();
        handle.update(&mut app, |host, window, cx| {
            let term = host.0.read(cx).term.clone();
            term.update(cx, |input, cx| input.set_value("marker", window, cx));
        }).unwrap();
        handle.update(&mut app, |host, window, cx| {
            host.0.update(cx, |view, cx| {
                let directory = PathBuf::from(format!("C:\\{}", "long directory name\\".repeat(12)));
                view.form.scope = RootScope::Directory;
                view.restore_directory_rows(vec![directory.clone()], window, cx);
                let path = directory.join("marker.txt");
                view.active = Some(SearchId(1));
                view.results.push(FilenameResult {
                    path, file_name: "marker.txt".into(), parent_directory: Some(directory),
                    kind: FileKind::File, size: None, modified: None,
                    rank: FilenameRank::ExactFilename, match_quality: FilenameRank::ExactFilename,
                    filename_match_ranges: Vec::new(), path_match_ranges: Vec::new(), arrival_index: 0,
                });
                view.selected = Some(0);
                view.status = "Search completed".into();
                cx.notify();
            });
        }).unwrap();
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let viewport = visual.debug_bounds("file-search-results-viewport").unwrap();
        let header = visual.debug_bounds("file-search-filename-header").unwrap();
        let row = visual.debug_bounds("file-search-first-filename-row").unwrap();
        assert!(viewport.size.height >= px(112.0));
        assert!(header.top() >= viewport.top() && row.top() >= header.bottom());
        assert!(row.bottom() <= viewport.bottom());
        assert!(row.top() >= px(143.0) && row.bottom() <= px(660.0));
        assert!(row.left() >= px(120.0) && row.right() <= px(880.0));

        // Focusing a form control remains possible after independently scrolling it.
        visual.update(|window, cx| {
            let search = view.read(cx);
            search.form_scroll.set_offset(point(px(0.0), -search.form_scroll.max_offset().y));
            search.term.focus_handle(cx).focus(window, cx);
            window.refresh();
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let row = visual.debug_bounds("file-search-first-filename-row").unwrap();
        let viewport = visual.debug_bounds("file-search-results-viewport").unwrap();
        assert!(row.bottom() <= viewport.bottom());
    }
}

#[cfg(test)]
mod typed_tests {
    use super::{ProbeOwner, ProbeRequest, ScopedReceipt, TypedIntent, validated_root_matches};
    use multi_launcher::file_search::request::RootScope;
    use std::{collections::HashSet, path::PathBuf};

    #[::core::prelude::v1::test]
    fn search_coordinators_share_activity_after_replacement() {
        use multi_launcher::activity::{ActivityCenter, ActivityOperation, ActivityOwner};
        use multi_launcher::file_search::{model::{SearchKind, SearchRequest, SearchScope}, settings::FileSearchSettings};
        let center = ActivityCenter::new();
        let mut coordinator = super::activity_coordinator(FileSearchSettings::default(), &center);
        let request = || SearchRequest {
            kind: SearchKind::Filename, scope: SearchScope::Roots { roots: Vec::new() },
            text: "needle".into(), case_sensitive: false, include_hidden_files: false,
            max_results: 10, max_file_size_bytes: 1024, included_extensions: Vec::new(),
            excluded_extensions: Vec::new(), excluded_directory_names: Vec::new(),
            filename_match_mode: multi_launcher::file_search::model::FilenameMatchMode::RankedSubstring,
            content_match_mode: multi_launcher::file_search::model::ContentMatchMode::ExactPhrase,
            whole_word: false, file_type_filter: multi_launcher::file_search::model::FileTypeFilter::FilesAndDirectories,
            metadata_preferences: Default::default(), metadata: Default::default(),
        };
        let first = coordinator.start_search(request());
        coordinator.cancel_and_retire();
        drop(coordinator);
        let mut replacement = super::activity_coordinator(FileSearchSettings::default(), &center);
        let second = replacement.start_search(request());
        let snapshot = center.snapshot();
        assert_eq!(snapshot.rows.iter().filter(|row| row.key.owner() == ActivityOwner::FileSearch
            && row.operation == ActivityOperation::SearchFiles).count(), 2);
        assert_eq!(first, second); // The center also assigns a distinct operation ID.
        replacement.cancel_and_retire();
    }

    #[test]
    fn gesture_cold_commit_and_rollback_require_exact_live_hosts() {
        use super::{gesture_cold_commit_allowed as commit, gesture_cold_rollback_allowed as rollback};
        assert!(commit(true, true, true, true));
        assert!(!commit(false, true, true, true)); // Source focus, native identity or prompt changed.
        assert!(!commit(true, false, true, true)); // Destination inactive or modal.
        assert!(!commit(true, true, false, true)); // Mount or transfer ticket changed.
        assert!(!commit(true, true, true, false)); // Original gesture or row expired.
        assert!(rollback(1, Some(1), true, true, false));
        assert!(!rollback(1, Some(2), true, true, false));
        assert!(!rollback(1, Some(1), false, true, false));
        assert!(!rollback(1, Some(1), true, false, false));
        assert!(!rollback(1, Some(1), true, true, true));
    }

    #[test]
    fn gesture_file_search_requires_exact_published_scoped_start() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult};
        use multi_launcher::file_search::{model::SearchKind, query::SearchRequestDraft};
        let query = r#"fs content "café needle" "C:\Owned Corpus""#;
        let draft = SearchRequestDraft { kind: SearchKind::Content, root: Some(PathBuf::from(r"C:\Owned Corpus")), search_text: "café needle".into() };
        let action = multi_launcher::plugins::file_search::start_action(draft.clone());
        let row = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Provider("file_search".into()),
            display_label: None, hide_description: false };
        let mut owner = ProbeOwner::default();
        owner.receipt = Some(ScopedReceipt { query: query.into(), action, generation: 7,
            intent: TypedIntent::Start { draft: draft.clone(), canonical_root: Some(PathBuf::from("canonical")) },
            radial_current: None, gesture: None });
        assert!(owner.gesture_receipt(7, query, &row, None, None, false).is_none());
        owner.published = Some(super::ProbeIdentity { query: query.into(), provisional: 6, revision: 0, owner: owner.identity.clone() });
        let scoped = owner.gesture_receipt(7, query, &row, None, None, false).unwrap();
        assert!(scoped.same_scope(&scoped.clone()));
        assert!(owner.gesture_receipt(8, query, &row, None, None, false).is_none());
        assert!(owner.gesture_receipt(7, "fs content other", &row, None, None, false).is_none());
        assert!(owner.gesture_receipt(7, query, &row, Some(&HashSet::new()), None, false).is_none());
        assert!(owner.gesture_receipt(7, query, &row, None, None, true).is_none());
        let mut forged = row.clone(); forged.origin = LauncherResultOrigin::Saved;
        assert!(owner.gesture_receipt(7, query, &forged, None, None, false).is_none());
        forged = row.clone(); forged.action.desc.push('!');
        assert!(owner.gesture_receipt(7, query, &forged, None, None, false).is_none());
        let mut changed = scoped.clone();
        changed.intent = TypedIntent::Start { draft, canonical_root: Some(PathBuf::from("other")) };
        assert!(!scoped.same_scope(&changed));
        for query in ["fs content", "fs content owned-unscoped-term"] {
            let receipt = super::project_radial_typed_search(query).unwrap();
            assert!(!receipt.gesture_scoped());
        }
        owner.retire();
        assert!(owner.gesture_receipt(7, query, &row, None, None, false).is_none());
    }

    #[::core::prelude::v1::test]
    fn checked_designer_and_radial_file_bindings_require_exact_action_and_live_authority() {
        use multi_launcher::radial::dynamic::FrozenBinding;
        use multi_launcher::universal_actions::{action_ids::RESULT_EXECUTE, ActionTarget};
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        for query in ["fs content", "fs file owned-fixture-unscoped-term", "fs content owned-fixture-unscoped-term"] {
            let scoped = super::project_radial_typed_search(query).expect("stock File Search operation");
            let action = scoped.action().clone();
            let binding = |selected_action: super::Action| FrozenBinding::Runtime {
                target: ActionTarget::Generic { action: selected_action.clone() },
                selected_action, action_id: RESULT_EXECUTE, identity: None,
            };
            let live = Arc::new(AtomicBool::new(true));
            let witness = live.clone();
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || witness.load(Ordering::Acquire));
            let authorized = super::checked_file_search_receipt(&binding(action.clone()), scoped.clone(), current.clone()).unwrap();
            assert!(authorized.current());
            let mut forged = action;
            forged.desc.push('!');
            assert!(super::checked_file_search_receipt(&binding(forged), scoped.clone(), current.clone()).is_err());
            live.store(false, Ordering::Release);
            assert!(!authorized.current());
            assert!(super::checked_file_search_receipt(&binding(scoped.action().clone()), scoped, current).is_err());
        }
    }
    use multi_launcher::file_search::{model::{SearchKind, SearchScope}, query::SearchRequestDraft};

    #[::core::prelude::v1::test]
    fn radial_file_search_projection_is_exact_and_retires_before_effect() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let query = "fs content owned-fixture-unscoped-term";
        let receipt = super::project_radial_typed_search(query).expect("typed File Search receipt");
        assert!(receipt.matches(query, receipt.action()));
        assert!(!receipt.matches("fs content different", receipt.action()));
        let mut changed = receipt.action().clone();
        changed.desc.push('!');
        assert!(!receipt.matches(query, &changed));
        let here = super::project_radial_typed_search("fs here content owned-fixture-unscoped-term").unwrap();
        assert!(here.typed_intent_matches() && !here.gesture_scoped());
        let live = Arc::new(AtomicBool::new(true));
        let witness = live.clone();
        let receipt = receipt.with_radial_authority(Arc::new(move || witness.load(Ordering::Acquire)));
        assert!(receipt.current());
        live.store(false, Ordering::Release);
        assert!(!receipt.current());
        assert!(!receipt.clone().current());
        assert!(super::typed_file_entry_available(false, false, true));
        assert!(!super::typed_file_entry_available(true, false, true));
        assert!(!super::typed_file_entry_available(false, true, true));
        assert!(!super::typed_file_entry_available(false, false, false));
    }

    #[test]
    fn file_operations_toolbar_and_file_lock_handoffs_reject_stale_directory_content_and_wrong_file() {
        use super::eligible_single_file_candidate;
        use multi_launcher::file_search::model::{FileKind, FilenameRank, FilenameResult};
        let path = PathBuf::from("owned-file");
        let mut row = FilenameResult { path: path.clone(), file_name: "owned-file".into(), parent_directory: None,
            kind: FileKind::File, size: None, modified: None, rank: FilenameRank::ExactFilename,
            match_quality: FilenameRank::ExactFilename, filename_match_ranges: Vec::new(), path_match_ranges: Vec::new(), arrival_index: 0 };
        assert!(eligible_single_file_candidate(FileKind::File, false, true, Some(&row), &path));
        assert!(!eligible_single_file_candidate(FileKind::File, true, true, Some(&row), &path));
        assert!(!eligible_single_file_candidate(FileKind::File, false, false, Some(&row), &path));
        assert!(!eligible_single_file_candidate(FileKind::Directory, false, true, Some(&row), &path));
        assert!(!eligible_single_file_candidate(FileKind::File, false, true, Some(&row), &PathBuf::from("other")));
        row.kind = FileKind::Directory;
        assert!(!eligible_single_file_candidate(FileKind::File, false, true, Some(&row), &path));
    }

    #[test]
    fn remount_and_rollback_preserve_search_identity_but_retire_old_rows() {
        use super::{mounted_search_row_current, utility_mount::MountOwner};
        use multi_launcher::file_search::model::SearchId;
        let owner = MountOwner::default();
        let dock = owner.attach();
        let search = Some(SearchId(41));
        assert!(mounted_search_row_current(&dock, true, 7, search, 7, search, 2, 0..10));
        let candidate = owner.attach();
        assert!(!mounted_search_row_current(&dock, true, 7, search, 7, search, 2, 0..10));
        assert!(mounted_search_row_current(&candidate, true, 7, search, 7, search, 2, 0..10));
        let rollback = owner.attach();
        assert!(!mounted_search_row_current(&candidate, true, 7, search, 7, search, 2, 0..10));
        assert!(mounted_search_row_current(&rollback, true, 7, search, 7, search, 2, 0..10));
        assert!(!mounted_search_row_current(&rollback, true, 7, search, 7, Some(SearchId(42)), 2, 0..10));
    }

    #[test]
    fn fresh_preview_honors_only_explicit_saved_popout() {
        use multi_launcher::settings::RememberedPresentation;
        assert!(super::preview_prefers_popup(Some(RememberedPresentation::Popout)));
        assert!(!super::preview_prefers_popup(Some(RememberedPresentation::Docked)));
        assert!(!super::preview_prefers_popup(None));
    }

    #[test]
    fn preview_promotion_requires_exact_live_reservation_and_receipts() {
        use super::preview_host_transition_current as current;
        assert!(current(true, 4, 4, true, true));
        assert!(!current(false, 4, 4, true, true));
        assert!(!current(true, 5, 4, true, true));
        assert!(!current(true, 4, 4, false, true));
        assert!(!current(true, 4, 4, true, false));
    }

    #[test]
    fn preview_reveal_rejects_supersession_retired_mounts_and_fences() {
        use super::{preview_reveal_live, utility_mount::MountOwner, AtomicU64, Ordering};
        let parent_owner = MountOwner::default();
        let action_owner = MountOwner::default();
        let parent = parent_owner.attach();
        let action = action_owner.attach();
        let revision = AtomicU64::new(7);
        assert!(preview_reveal_live(&parent, &action, &revision, 7, false));
        assert!(!preview_reveal_live(&parent, &action, &revision, 7, true));
        revision.fetch_add(1, Ordering::AcqRel);
        assert!(!preview_reveal_live(&parent, &action, &revision, 7, false));
        let next_action = action_owner.attach();
        assert!(!preview_reveal_live(&parent, &action, &revision, 8, false));
        assert!(preview_reveal_live(&parent, &next_action, &revision, 8, false));
        parent_owner.retire();
        assert!(!preview_reveal_live(&parent, &next_action, &revision, 8, false));
    }

    #[test]
    fn preview_reset_requires_independent_live_parent_load_and_host_mounts() {
        use super::{preview_reset_mount_current as current, utility_mount::MountOwner};
        let parent_owner = MountOwner::default();
        let load_owner = MountOwner::default();
        let host_owner = MountOwner::default();
        let parent = parent_owner.attach();
        let load = load_owner.attach();
        let host = host_owner.attach();
        assert!(current(&parent, &parent) && current(&load, &load) && current(&host, &host));
        assert!(!current(&parent, &load) && !current(&load, &host));
        let next_load = load_owner.attach();
        assert!(!current(&load, &next_load));
        assert!(current(&parent, &parent) && current(&host, &host));
        let next_host = host_owner.attach();
        assert!(!current(&host, &next_host));
        assert!(current(&next_load, &next_load));
        parent_owner.retire();
        assert!(!current(&parent, &parent));
    }

    #[test]
    fn ordinary_file_search_open_uses_the_stock_action_for_each_mode() {
        use super::{DefaultResultAction, default_result_action};
        use multi_launcher::file_search::model::SearchKind;
        assert_eq!(default_result_action(SearchKind::Filename), DefaultResultAction::Explorer);
        assert_eq!(default_result_action(SearchKind::Content), DefaultResultAction::Preview);
    }

    #[test]
    fn content_inspection_requires_exact_live_occurrence_and_literal_path() {
        use super::{SelectionReceipt, exact_inspection_file};
        use gpui_kit::EntityId;
        use multi_launcher::file_search::model::{FileKind, FileSearchResultKey, PathIdentity, SearchId};
        let path = PathBuf::from("owned/Café Selected.txt");
        let key = FileSearchResultKey::Content { path: PathIdentity::from_path(&path),
            line_number: 2, byte_start: 0, byte_end: 6, occurrence: 0 };
        let row = SelectionReceipt { file_group: false, owner: EntityId::from(3), search: SearchId(11), generation: 6,
            selection_revision: 7, index: 1, path, kind: FileKind::File, content_key: Some(key) };
        assert!(exact_inspection_file(&row, Some(&row)));
        assert!(!exact_inspection_file(&row, None));
        let mut duplicate = row.clone();
        if let Some(FileSearchResultKey::Content { occurrence, .. }) = &mut duplicate.content_key {
            *occurrence += 1;
        }
        for stale in [
            duplicate,
            SelectionReceipt { path: PathBuf::from("owned/./Café Selected.txt"), ..row.clone() },
            SelectionReceipt { selection_revision: 8, ..row.clone() },
            SelectionReceipt { generation: 7, ..row.clone() },
            SelectionReceipt { index: 0, ..row.clone() },
            SelectionReceipt { content_key: None, ..row.clone() },
        ] {
            assert!(!exact_inspection_file(&row, Some(&stale)));
        }
        let directory = SelectionReceipt { kind: FileKind::Directory, ..row };
        assert!(!exact_inspection_file(&directory, Some(&directory)));
    }

    #[test]
    fn file_group_preview_is_file_level_and_sorted_remaps_keep_exact_identity() {
        use super::{ContentRow, SelectionReceipt, preview_match, sorted_preview_source_matches};
        use gpui_kit::EntityId;
        use multi_launcher::file_search::model::{ContentMatch, FileKind, FileSearchResultKey, PathIdentity, SearchId};

        let path = PathBuf::from("owned/Café.txt");
        let found = ContentMatch::new(23, "  hit".into(), 2, 5);
        let key = FileSearchResultKey::Content { path: PathIdentity::from_path(&path), line_number: 23,
            byte_start: 2, byte_end: 5, occurrence: 0 };
        let rows = [ContentRow { path: path.clone(), key: key.clone(), found: found.clone(),
            heading: String::new(), group_start: 0 }];
        let matched = SelectionReceipt { owner: EntityId::from(3), search: SearchId(11), generation: 6,
            selection_revision: 7, index: 0, path, kind: FileKind::File, content_key: Some(key), file_group: false };
        let group = SelectionReceipt { file_group: true, ..matched.clone() };
        assert_eq!(preview_match(&matched, &rows).flatten(), Some(found.clone()));
        assert!(matches!(preview_match(&group, &rows), Some(None)));
        assert!(!group.addresses_content_match());
        assert!(matched.addresses_content_match());
        assert!(!group.same_result(&matched));

        let moved = SelectionReceipt { index: 4, selection_revision: 8, ..group.clone() };
        assert!(sorted_preview_source_matches(&group, &moved, None, &found));
        assert!(sorted_preview_source_matches(&matched, &matched, Some(&found), &found));
        assert!(!sorted_preview_source_matches(&group, &moved, Some(&found), &found));
        assert!(!sorted_preview_source_matches(&group, &matched, None, &found));
        for stale in [
            SelectionReceipt { path: PathBuf::from("owned/./Café.txt"), ..moved.clone() },
            SelectionReceipt { owner: EntityId::from(4), ..moved.clone() },
            SelectionReceipt { search: SearchId(12), ..moved.clone() },
            SelectionReceipt { generation: 7, ..moved.clone() },
            SelectionReceipt { content_key: None, ..moved.clone() },
            SelectionReceipt { kind: FileKind::Directory, ..moved.clone() },
        ] {
            assert!(!sorted_preview_source_matches(&group, &stale, None, &found));
        }
        let mut wrong_key = moved.clone();
        if let Some(FileSearchResultKey::Content { line_number, .. }) = &mut wrong_key.content_key {
            *line_number += 1;
        }
        assert!(!sorted_preview_source_matches(&group, &wrong_key, None, &found));
        assert!(!sorted_preview_source_matches(&matched, &wrong_key, Some(&found), &found));
        let wrong_path = SelectionReceipt { path: PathBuf::from("owned/./Café.txt"), ..group };
        assert!(preview_match(&wrong_path, &rows).is_none());
    }

    #[test]
    fn installed_preview_keeps_its_result_but_never_reads_a_different_raw_row() {
        use super::{SelectionReceipt, installed_preview_source_current};
        use gpui_kit::EntityId;
        use multi_launcher::file_search::model::{FileKind, FileSearchResultKey, PathIdentity, SearchId};
        let path = PathBuf::from("owned/exact.txt");
        let key = FileSearchResultKey::Content { path: PathIdentity::from_path(&path),
            line_number: 2, byte_start: 1, byte_end: 2, occurrence: 0 };
        let original = SelectionReceipt { file_group: false, owner: EntityId::from(3), search: SearchId(11), generation: 6,
            selection_revision: 7, index: 1, path, kind: FileKind::File, content_key: Some(key) };
        let refined = SelectionReceipt { selection_revision: 8, ..original.clone() };
        assert_ne!(original, refined);
        assert!(installed_preview_source_current(Some(&original), true, Some(&refined), &original));
        assert!(!installed_preview_source_current(None, true, Some(&refined), &original));
        assert!(!installed_preview_source_current(Some(&original), false, Some(&refined), &original));
        assert!(!installed_preview_source_current(Some(&original), true, None, &original));
        for different in [
            SelectionReceipt { owner: EntityId::from(4), ..refined.clone() },
            SelectionReceipt { search: SearchId(12), ..refined.clone() },
            SelectionReceipt { generation: 7, ..refined.clone() },
            SelectionReceipt { index: 2, ..refined.clone() },
            SelectionReceipt { path: PathBuf::from("owned/different.txt"), ..refined.clone() },
            SelectionReceipt { kind: FileKind::Directory, ..refined.clone() },
            SelectionReceipt { content_key: None, ..refined.clone() },
        ] {
            assert!(!installed_preview_source_current(Some(&original), true, Some(&different), &original));
            assert!(!installed_preview_source_current(Some(&original), true, Some(&different), &different));
        }
    }

    #[test]
    fn popup_return_requires_exact_current_child_parent_selection_and_focus() {
        use super::popup_return_allowed as allowed;
        assert!(allowed(8, true, true, Some(8)));
        assert!(!allowed(8, false, true, Some(8)));
        assert!(!allowed(8, true, false, Some(8)));
        assert!(!allowed(8, true, true, Some(9)));
        assert!(!allowed(8, true, true, None));
    }

    #[test]
    fn popup_delivery_rejects_superseded_activation_and_retired_radial_authority() {
        use super::{popup_intent_current, AtomicBool, AtomicU64, Arc, Ordering};
        assert!(!super::super::secondary_activation_request_allowed(true, false, true));
        assert!(super::super::secondary_activation_request_allowed(false, true, true));
        assert!(!super::super::secondary_activation_request_allowed(false, true, false));
        let intent = AtomicBool::new(true);
        let revision = AtomicU64::new(7);
        let authority = Arc::new(AtomicBool::new(true));
        let live = authority.clone();
        let receipt = super::project_radial_typed_search("fs content").unwrap()
            .with_radial_authority(Arc::new(move || live.load(Ordering::Acquire)));
        assert!(popup_intent_current(&intent, &revision, 7, Some(&receipt)));
        assert!(!popup_intent_current(&intent, &revision, 6, Some(&receipt)));
        authority.store(false, Ordering::Release);
        assert!(!popup_intent_current(&intent, &revision, 7, Some(&receipt)));
        assert!(popup_intent_current(&intent, &revision, 7, None));
        intent.store(false, Ordering::Release);
        assert!(!popup_intent_current(&intent, &revision, 7, None));
    }

    #[test]
    fn content_excerpt_is_bounded_utf8_and_keeps_match_near_center() {
        let line = format!("{}éneedle{}", "λ".repeat(1000), "界".repeat(1000));
        let found = multi_launcher::file_search::model::ContentMatch::new(1, line, 2001, 2008);
        let excerpt = super::match_excerpt(&found);
        assert!(excerpt.chars().count() <= 182);
        assert!(excerpt.contains("éneedle"));
        assert!(excerpt.starts_with('…') && excerpt.ends_with('…'));
    }

    #[test]
    fn file_search_manual_rehost_defers_only_interim_focus_for_current_destination() {
        use super::{manual_arrival_defers_entry_focus, utility_mount};
        let owner = utility_mount::MountOwner::default();
        let source = owner.attach();
        let destination = owner.attach();
        assert!(manual_arrival_defers_entry_focus(true, true, Some(&destination), &destination));
        assert!(!manual_arrival_defers_entry_focus(true, false, Some(&destination), &destination));
        assert!(!manual_arrival_defers_entry_focus(false, true, Some(&destination), &destination));
        assert!(!manual_arrival_defers_entry_focus(true, true, Some(&source), &destination));
        assert!(!manual_arrival_defers_entry_focus(true, true, None, &destination));
    }

    #[test]
    fn content_rows_keep_exact_file_match_and_duplicate_occurrence() {
        use super::{append_content_rows, ContentRow};
        use multi_launcher::file_search::model::{ContentFileResult, ContentMatch, FileSearchResultKey};
        let found = ContentMatch::new(7, "café needle".into(), 6, 12);
        let file = ContentFileResult { path: PathBuf::from("folder/é.txt"), file_name: "é.txt".into(),
            modified: None, filename_relevance: None, arrival_index: 0, total_matches: 2,
            matches: vec![found.clone(), found.clone()], truncated: false };
        let mut rows: Vec<ContentRow> = Vec::new();
        let mut occurrences = std::collections::HashMap::new();
        append_content_rows(&mut rows, &mut occurrences, file.clone());
        append_content_rows(&mut rows, &mut occurrences, file);
        assert_eq!(rows.len(), 4);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row.path, PathBuf::from("folder/é.txt"));
            assert_eq!(row.found, found);
            assert!(matches!(&row.key, FileSearchResultKey::Content { occurrence, .. } if *occurrence == index));
        }
        assert_eq!(rows.iter().map(|row| row.group_start).collect::<Vec<_>>(), [0, 0, 2, 2]);
        assert!(rows[0].heading.ends_with(" · 2 matches"));
        let single = ContentFileResult { path: PathBuf::from("folder/one.txt"), file_name: "one.txt".into(),
            modified: None, filename_relevance: None, arrival_index: 1, total_matches: 1,
            matches: vec![found], truncated: false };
        append_content_rows(&mut rows, &mut occurrences, single);
        assert!(rows[4].heading.ends_with(" · 1 match"));
    }

    #[test]
    fn typed_receipt_allows_repeat_and_rejects_stale_authority() {
        let query = r#"fs file "Café Marker" "C:\Owned Corpus""#;
        let draft = SearchRequestDraft { kind: SearchKind::Filename, root: Some(PathBuf::from(r"C:\Owned Corpus")), search_text: "Café Marker".into() };
        let action = multi_launcher::plugins::file_search::start_action(draft.clone());
        let mut owner = ProbeOwner::default();
        owner.receipt = Some(ScopedReceipt { query: query.into(), action: action.clone(), generation: 7,
            intent: TypedIntent::Start { draft, canonical_root: Some(PathBuf::from("canonical")) }, radial_current: None, gesture: None });
        let issued = owner.receipt.clone().unwrap();
        assert!(owner.retains_typed_intent(&issued));
        let mut changed = issued.clone();
        if let TypedIntent::Start { canonical_root, .. } = &mut changed.intent {
            *canonical_root = Some(PathBuf::from("different-root"));
        }
        assert!(!owner.retains_typed_intent(&changed));
        changed = issued.clone();
        changed.generation += 1;
        assert!(!owner.retains_typed_intent(&changed));
        assert!(owner.receipt(6, query, &action, None, None, false).is_none());
        let mut forged = action.clone();
        forged.desc.push('!');
        assert!(owner.receipt(7, query, &forged, None, None, false).is_none());
        assert!(owner.receipt(7, query, &action, Some(&HashSet::new()), None, false).is_none());
        assert!(owner.receipt(7, query, &action, None, None, true).is_none());
        assert!(owner.receipt(7, query, &action, None, None, false).is_some());
        assert!(owner.receipt(7, query, &action, None, None, false).is_some());
        owner.retire();
        assert!(!owner.retains_typed_intent(&issued));
        assert!(owner.receipt(7, query, &action, None, None, false).is_none());
    }

    #[test]
    fn typed_content_receipts_require_exact_alias_action_and_live_scope() {
        use std::collections::HashMap;
        let draft = SearchRequestDraft { kind: SearchKind::Content,
            root: Some(PathBuf::from(r"C:\Owned Corpus")), search_text: "café needle".into() };
        let action = multi_launcher::plugins::file_search::start_action(draft.clone());
        for alias in ["content", "contents", "text"] {
            let query = format!(r#"fs {alias} "café needle" "C:\Owned Corpus""#);
            let mut owner = ProbeOwner::default();
            owner.receipt = Some(ScopedReceipt { query: query.clone(), action: action.clone(), generation: 7,
                intent: TypedIntent::Start { draft: draft.clone(), canonical_root: Some(PathBuf::from("canonical")) }, radial_current: None, gesture: None });
            assert!(owner.receipt(7, &query, &action, None, None, false).is_some());
            assert!(owner.receipt(7, &query, &action, None, None, false).is_some());
            assert!(owner.receipt(8, &query, &action, None, None, false).is_none());
            assert!(owner.receipt(7, &query, &action, None, None, true).is_none());
            assert!(owner.receipt(7, &query, &action, Some(&HashSet::new()), None, false).is_none());
            let caps = HashMap::from([("file_search".to_owned(), Vec::new())]);
            assert!(owner.receipt(7, &query, &action, None, Some(&caps), false).is_none());
            let mut forged = action.clone(); forged.desc.push('!');
            assert!(owner.receipt(7, &query, &forged, None, None, false).is_none());
            let wrong_query = query.replace("café needle", "other");
            assert!(owner.receipt(7, &wrong_query, &action, None, None, false).is_none());
            let wrong_root = query.replace("Owned Corpus", "Other Corpus");
            assert!(owner.receipt(7, &wrong_root, &action, None, None, false).is_none());
            let filename = multi_launcher::plugins::file_search::start_action(SearchRequestDraft { kind: SearchKind::Filename, ..draft.clone() });
            assert!(owner.receipt(7, &query, &filename, None, None, false).is_none());
            owner.retire();
            assert!(owner.receipt(7, &query, &action, None, None, false).is_none());
        }
    }

    #[test]
    fn typed_file_search_source_preserves_scope_without_root_and_replaces_on_explicit_path() {
        let root = PathBuf::from("owned/é directory");
        let draft = SearchRequestDraft { kind: SearchKind::Content, root: Some(root.clone()), search_text: "café needle".into() };
        let source = super::typed_source(draft.clone(), Some(PathBuf::from("canonical")), RootScope::Global, vec![]).unwrap();
        assert_eq!(source.kind, SearchKind::Content);
        assert_eq!(source.term, "café needle");
        assert_eq!(source.scope, RootScope::Directory);
        assert_eq!(source.roots, vec![root]);
        assert_eq!(source.scope_check, super::search_source::ScopeCheck::Typed(PathBuf::from("canonical")));
        let unscoped = SearchRequestDraft { root: None, ..draft };
        let roots = vec![PathBuf::from("one"), PathBuf::from("two")];
        for scope in [RootScope::Global, RootScope::Directory] {
            let source = super::typed_source(unscoped.clone(), None, scope, roots.clone()).unwrap();
            assert_eq!(source.scope, scope);
            assert_eq!(source.roots, roots);
            assert_eq!(source.scope_check, super::search_source::ScopeCheck::Form);
        }
        assert!(super::typed_source(unscoped, Some(PathBuf::from("canonical")), RootScope::Global, vec![]).is_none());
    }

    #[test]
    fn typed_file_search_probe_projects_stock_mode_and_no_root_actions() {
        let (action, intent) = super::classify_typed_search("fs content").unwrap();
        assert_eq!(action.label, "Open file search (content)");
        assert!(matches!(intent, TypedIntent::Mode(SearchKind::Content)));
        let (action, intent) = super::classify_typed_search("fs contents owned-fixture-unscoped-term").unwrap();
        assert_eq!(action.label, "Start content search");
        assert!(matches!(intent, TypedIntent::Start { draft, canonical_root: None }
            if draft.root.is_none() && draft.search_text == "owned-fixture-unscoped-term"));
        let (action, intent) = super::classify_typed_search("fs here content owned-fixture-unscoped-term").unwrap();
        assert_eq!(action.label, "Choose folder for content search");
        assert!(matches!(intent, TypedIntent::Mode(SearchKind::Content)));
    }

    #[::core::prelude::v1::test]
    fn non_search_rows_match_stock_without_granting_a_search_root() {
        use multi_launcher::plugin::Plugin;
        let stock = multi_launcher::plugins::file_search::FileSearchPlugin::default();
        for query in [
            "fs here",
            "fs here file owned-fixture-unscoped-term",
            "fs here content owned-fixture-unscoped-term",
            "fs file",
            "fs content",
            "fs unknown-mode",
            "fs file \"unterminated",
        ] {
            let expected = stock.search(query).into_iter().next().unwrap();
            let (actual, intent) = super::classify_typed_search(query).unwrap();
            assert_eq!(actual, expected, "{query}");
            assert!(super::typed_action_matches(query, &actual));
            let mut forged = actual.clone();
            forged.desc.push('!');
            assert!(!super::typed_action_matches(query, &forged));
            let receipt = ScopedReceipt { query: query.into(), action: actual, generation: 1,
                intent, radial_current: None, gesture: None };
            assert!(receipt.typed_intent_matches());
            assert!(!receipt.gesture_scoped());
        }
        assert!(super::classify_typed_search("other \"unterminated").is_none());
        assert!(super::classify_typed_search("fs").is_none());
    }

    #[test]
    fn typed_content_explicit_roots_share_filename_admission_and_recheck() {
        let root = std::env::current_dir().unwrap();
        for mode in ["content", "contents", "text"] {
            let query = format!("fs {mode} \"café needle\" \"{}\"", root.display());
            assert!(super::typed_query(&query));
        }
        assert!(super::typed_query("fs content needle"));
        assert!(!super::typed_query("fs"));
        assert!(validated_root_matches(Some(&root), &SearchScope::Roots { roots: vec![root.clone()] }));
        assert!(!validated_root_matches(Some(&root), &SearchScope::Roots { roots: vec![root.join("replacement")] }));
    }

    #[test]
    fn typed_root_must_match_validated_canonical_identity() {
        let expected = std::path::Path::new("one");
        assert!(validated_root_matches(Some(expected), &SearchScope::Roots { roots: vec![expected.into()] }));
        assert!(!validated_root_matches(Some(expected), &SearchScope::Roots { roots: vec![PathBuf::from("replacement")] }));
        assert!(!validated_root_matches(Some(expected), &SearchScope::Roots { roots: vec![] }));
    }

    #[test]
    fn file_search_membership_transition_retires_active_and_queued_probe_authority() {
        use multi_launcher::settings::PluginMembershipTarget;
        let canonical = HashSet::from(["file_search".to_owned(), "tempfile".to_owned()]);
        let pending = super::super::plugin_editor::effective_membership(
            Some(&canonical), Some(PluginMembershipTarget::FileSearch),
        ).unwrap();
        assert!(!super::enabled(Some(pending.as_ref()), None));
        assert!(pending.contains("tempfile"));

        let mut owner = ProbeOwner::default();
        let request = ProbeRequest {
            query: "fs file fixture".into(), generation: 4, revision: owner.revision,
            other: Vec::new(), enabled: Some(canonical.clone()), caps: None,
        };
        let active = owner.identity_for(&request);
        owner.active = Some(active.clone());
        owner.pending = Some(request);
        owner.retire();
        assert!(owner.pending.is_none());
        assert!(!owner.identity_current(&active));
        assert!(owner.active.is_some());
        assert!(super::enabled(Some(&canonical), None));
        assert!(!owner.identity_current(&active));
        assert!(owner.finish_active(&active));
    }

    #[test]
    fn typed_probe_retirement_invalidates_receipt_and_pending_generation() {
        let mut owner = ProbeOwner::default();
        owner.pending = Some(ProbeRequest {
            query: "fs file needle /root".into(), generation: 1, revision: owner.revision,
            other: Vec::new(), enabled: None, caps: None,
        });
        let previous = owner.revision;
        owner.retire();
        assert_ne!(owner.revision, previous);
        assert!(owner.receipt.is_none());
        assert!(owner.pending.is_none());
    }

    #[test]
    fn dashboard_quick_tool_file_probe_owns_active_and_queued_identity_once() {
        let mut owner = ProbeOwner::default();
        let make = |query: &str, generation, revision| ProbeRequest { query: query.into(), generation, revision,
            other: Vec::new(), enabled: None, caps: None };
        owner.pending = Some(make("fs file first", 5, owner.revision));
        let first = owner.quick_tool_request("fs file first", 5).unwrap();
        owner.active = Some(first.clone());
        owner.pending = None;
        assert_eq!(owner.quick_tool_request("fs file first", 5), Some(first.clone()));
        owner.retire();
        assert!(owner.quick_tool_request("fs file first", 5).is_none());
        owner.pending = Some(make("fs content second", 6, owner.revision));
        let second = owner.quick_tool_request("fs content second", 6).unwrap();
        assert_ne!(first, second);
        assert!(!owner.finish_active(&second));
        assert!(owner.finish_active(&first));
        assert!(!owner.finish_active(&first));
        assert_eq!(owner.quick_tool_request("fs content second", 6), Some(second.clone()));
        owner.active = Some(second.clone());
        owner.pending = None;
        assert!(owner.finish_active(&second));
        assert!(owner.quick_tool_request("fs content second", 6).is_none());
        assert!(second.matches_publication("fs content second", 6, 7));
        assert!(!second.matches_publication("fs content second", 6, 8));
        let another = ProbeOwner::default();
        let forged = another.identity_for(&make("fs content second", 6, owner.revision));
        assert_ne!(forged, second);
    }

    #[test]
    fn dashboard_quick_tool_file_requires_exact_typed_first_and_canonical_receipt() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let directory = tempfile::tempdir().unwrap();
        let scoped_query = format!("fs file \"owned fixture\" \"{}\"", directory.path().display());
        for query in ["fs content", "fs content owned-fixture-term", scoped_query.as_str()] {
            let mut owner = ProbeOwner::default();
            let provisional = ProbeRequest { query: query.into(), generation: 9, revision: owner.revision,
                other: Vec::new(), enabled: None, caps: None };
            let identity = owner.identity_for(&provisional);
            let mut receipt = super::project_radial_typed_search(query).unwrap();
            if query == scoped_query.as_str() {
                assert!(matches!(&receipt.intent, TypedIntent::Start { canonical_root: Some(root), .. }
                    if Some(root.clone()) == super::checked_directory_identity(directory.path())));
            }
            receipt.generation = 10;
            let mut first = LauncherSearchResult { action: receipt.action().clone(), origin: LauncherResultOrigin::Provider("file_search".into()), display_label: None, hide_description: false };
            owner.receipt = Some(receipt);
            owner.published = Some(identity.clone());
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, None, None, false).is_some());
            assert!(owner.quick_tool_receipt(&identity, 11, query, &first, None, None, false).is_none());
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, Some(&HashSet::new()), None, false).is_none());
            let original_intent = owner.receipt.as_ref().unwrap().intent.clone();
            owner.receipt.as_mut().unwrap().intent = match &original_intent {
                TypedIntent::Open | TypedIntent::Mode(_) => TypedIntent::Mode(SearchKind::Filename),
                TypedIntent::Start { .. } => TypedIntent::Mode(SearchKind::Content),
            };
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, None, None, false).is_none());
            owner.receipt.as_mut().unwrap().intent = original_intent;
            let supported = first.clone();
            first.origin = LauncherResultOrigin::Saved;
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, None, None, false).is_none());
            let mut results = LauncherSearchResults::default();
            results.replace(query.into(), vec![first.clone(), supported], Default::default(), 10);
            let ranked = results.resolve_result(results.generation, 0, query).unwrap();
            assert!(matches!(ranked.origin, LauncherResultOrigin::Saved));
            assert!(owner.quick_tool_receipt(&identity, 10, query, &ranked, None, None, false).is_none());
            results.replace(query.into(), Vec::new(), Default::default(), 10);
            assert!(results.resolve_result(results.generation, 0, query).is_none());
            first.origin = LauncherResultOrigin::Provider("file_search".into());
            first.action.label.push('!');
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, None, None, false).is_none());
            owner.retire();
            assert!(owner.quick_tool_receipt(&identity, 10, query, &first, None, None, false).is_none());
        }
    }
}
