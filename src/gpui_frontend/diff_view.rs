//! Attached Diff workspace backed by the shared text comparison model.
use super::diff_binary::{BinaryPresentation, LoadedBinary};
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use multi_launcher::{
    activity::ActivityCenter,
    diff::{
        folder_runtime::FolderScanProgress,
        model::{
            DiffSide, DiffView as DomainView, DiffWorkspace, FolderChildSource, PreparedPaths,
            TextCompareOrigin, TextViewModel,
        },
        query::DiffOpenPayload,
        settings::DiffConfigV1,
        text_compare::{DiffRowKind, NavigationDirection},
        watch::FilePairWatch,
        worker::CancellationToken,
    },
    plugin::Plugin,
};
use std::ops::Range;
use std::sync::Mutex;
use super::utility_host::HostedUtility;
use super::utility_mount::{MountOwner, MountReceipt};

#[derive(Default)]
pub(super) struct Host {
    owner: MountOwner,
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}

impl Host {
    pub(super) fn blocks_close(&self) -> bool {
        self.retiring.iter().any(|w| w.native_window.is_none_or(native_window_is_valid))
    }
}

#[path = "diff_text_rows.rs"]
mod text_rows;
#[path = "diff_folder.rs"]
mod folder;
#[path = "diff_folder_rules.rs"]
mod folder_rules;
mod export;
mod save;
mod discard;
mod text_watch;
mod comparison_actions;
mod text_rules;
mod edit;
mod text_controls;
mod text_surface;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::Diff;

pub(super) fn mutation_active() -> bool {
    folder::mutation_active()
}

fn remounted_diff(old: MountIdentity, generation: u64) -> MountIdentity {
    MountIdentity { generation, session_epoch: old.session_epoch }
}

fn retained_diff_receipt(mount: MountIdentity, workspace: &DiffWorkspace) -> (u64, u64) {
    (mount.session_epoch, workspace.current_view.id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivityDiffReceipt {
    Cold,
    Retained(u64, u64),
}

fn show_text_draft(view: &DomainView, view_id: u64, folder_draft: Option<u64>) -> bool {
    !matches!(view, DomainView::FolderCompare(_)) || folder_draft == Some(view_id)
}

fn diff_transfer_allowed(open: bool, rehosting: bool, current: bool, running: bool, picker: bool, composing: bool, mutation: bool) -> bool {
    open && !rehosting && current && !running && !picker && !composing && !mutation
}

fn diff_callback_current(actual: MountIdentity, expected: MountIdentity, host_current: bool) -> bool {
    actual == expected && host_current
}

#[derive(Debug, PartialEq, Eq)]
enum DiffEscape {
    Consume,
    CancelRules,
    ClosePopup,
    CloseAttached,
}

fn diff_escape_action(held: bool, editing_rules: bool, blocked: bool, popout: bool) -> DiffEscape {
    if held { DiffEscape::Consume }
    else if editing_rules { DiffEscape::CancelRules }
    else if blocked { DiffEscape::Consume }
    else if popout { DiffEscape::ClosePopup }
    else { DiffEscape::CloseAttached }
}
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 440.0,
    height: 350.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.0,
    height: 1600.0,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 880.0,
    height: 610.0,
};

#[derive(Default)]
pub(super) struct DiffOpener(multi_launcher::plugins::diff::DiffPlugin);

impl Plugin for DiffOpener {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn description(&self) -> &str {
        "Compare text inputs or files"
    }
    fn capabilities(&self) -> &[&str] {
        self.0.capabilities()
    }
    fn query_prefixes(&self) -> &[&str] {
        self.0.query_prefixes()
    }
    fn commands(&self) -> Vec<Action> {
        self.0.commands()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        self.0
            .search(query)
            .into_iter()
            .map(|mut action| {
                if action.action != "error" {
                    action.desc = self.description().into();
                }
                action
            })
            .collect()
    }
}

/// Accept only the stock empty Diff workspace opener from the command catalog.
/// Search rows with paths retain their separate live-query authority.
pub(super) fn is_cached_open_action(action: &Action) -> bool {
    action.args.is_none()
        && matches!(parse_action(action), Ok(Command::Diff(multi_launcher::commands::DiffCommand::Open(payload)))
            if payload.left.is_none() && payload.right.is_none())
        && multi_launcher::plugins::diff::DiffPlugin::default().commands().iter().any(|candidate| candidate == action)
}

pub(super) fn cached_open_current(
    action: &Action,
    commands: &[Action],
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>,
) -> bool {
    pending.is_none_or(|target| target.id() != "diff")
        && enabled.is_none_or(|plugins| plugins.contains("diff"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "diff")
        && is_cached_open_action(action)
        && commands.contains(action)
}

#[cfg(test)]
mod cached_open_tests {
    use super::{cached_open_current, DiffOpener, Plugin};
    use multi_launcher::settings::PluginMembershipTarget;
    use std::collections::{HashMap, HashSet};

    #[::core::prelude::v1::test]
    fn cached_diff_requires_exact_empty_stock_opener_and_enabled_owner() {
        let provider = DiffOpener::default();
        let commands = provider.commands();
        let open = &commands[0];
        assert!(cached_open_current(open, &commands, None, None, None));
        assert!(!cached_open_current(open, &[], None, None, None));
        assert!(!cached_open_current(open, &commands, Some(&HashSet::new()), None, None));
        let caps = HashMap::from([("diff".into(), Vec::new())]);
        assert!(!cached_open_current(open, &commands, None, Some(&caps), None));
        assert!(!cached_open_current(open, &commands, None, None, Some(PluginMembershipTarget::Diff)));
        assert!(cached_open_current(open, &commands, None, None, Some(PluginMembershipTarget::Calculator)));
        let mut forged = open.clone();
        forged.desc.push('!');
        assert!(!cached_open_current(&forged, &[forged.clone()], None, None, None));
        let with_path = provider.search("diff left.txt").remove(0);
        assert!(!cached_open_current(&with_path, &[with_path.clone()], None, None, None));
    }
}

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let provider = DiffOpener::default();
    search_providers::search_routed([&provider as &dyn Plugin], query, enabled, capabilities)
        .into_iter()
        .any(|(_, current)| current == *action)
}

fn gesture_diff_payload(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<DiffOpenPayload> {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    let row = results.resolve_result(generation, 0, query)?;
    if row != *expected || !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "diff")
        || row.action.args.is_some() || !provider_is_current(&effective, &row.action, enabled, caps)
        || !multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters) { return None; }
    let expected = multi_launcher::diff::query::parse_visible_diff_query(&effective)?.ok()?;
    let super::Command::Diff(multi_launcher::commands::DiffCommand::Open(payload)) =
        multi_launcher::commands::parse_action(&row.action).ok()? else { return None; };
    (payload == expected).then_some(payload)
}

impl RootWindow {
    pub(super) fn gesture_diff_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> Option<DiffOpenPayload> {
        if self.plugin_membership_uncertain || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "diff")
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        gesture_diff_payload(&self.launcher_results, query, row, generation, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

struct LoadedPaths {
    prepared: PreparedPaths,
    comparison: LoadedComparison,
    watch: Option<Result<Box<multi_launcher::diff::watch::FolderWatch>, String>>,
    file_watch: Option<Result<FilePairWatch, String>>,
}

enum LoadedComparison {
    Text {
        model: Box<TextViewModel>,
        watch: text_watch::TextWatch,
        settings: DiffConfigV1,
        lines: [Vec<Range<usize>>; 2],
    },
    Binary(Box<LoadedBinary>),
    Folder(folder::LoadedFolder),
}

#[cfg(test)]
fn load_paths(
    paths: [String; 2],
    settings: DiffConfigV1,
    cancellation: &CancellationToken,
) -> Result<LoadedPaths, String> {
    if cancellation.is_cancelled() {
        return Err("Comparison canceled.".into());
    }
    let prepared = PreparedPaths::resolve(paths, &settings, cancellation)?;
    load_prepared(prepared, settings, cancellation)
}

#[cfg(test)]
fn load_prepared(
    prepared: PreparedPaths,
    settings: DiffConfigV1,
    cancellation: &CancellationToken,
) -> Result<LoadedPaths, String> {
    load_with_progress(prepared, settings, cancellation, false, false, None, |_| {})
}

fn load_with_progress(
    mut prepared: PreparedPaths,
    settings: DiffConfigV1,
    cancellation: &CancellationToken,
    start_watch: bool,
    start_file_watch: bool,
    activity_center: Option<&ActivityCenter>,
    report: impl FnMut(FolderScanProgress),
) -> Result<LoadedPaths, String> {
    let mut watch = None;
    let file_watch = (start_file_watch
        && matches!(
            prepared.view(),
            DomainView::TextCompare(_) | DomainView::BinaryCompare(_)
        ))
    .then(|| prepared.watch_files());
    let comparison = match prepared.view() {
        DomainView::TextCompare(state) => {
            // Capture disk identity before the checked read. A later stat could
            // bless an intervening external edit as the source we displayed.
            let watch = text_watch::TextWatch::new(
                multi_launcher::diff::watch::WatchTag { workspace: 0, view: 0, generation: 0 },
                state.left.clone(), state.right.clone(),
            );
            let model = prepared.load_text(&settings, cancellation)?;
            let lines = Comparison::index_sources(&model);
            LoadedComparison::Text {
                model: Box::new(model),
                watch,
                settings,
                lines,
            }
        }
        DomainView::BinaryCompare(_) => {
            let model = prepared.load_binary(settings.pane_split, cancellation)?;
            LoadedComparison::Binary(Box::new(LoadedBinary::from_model(model, cancellation)?))
        }
        DomainView::FolderCompare(_) => {
            if start_watch {
                watch = Some(prepared.watch_folder().map(Box::new));
            }
            if let Some(center) = activity_center {
                prepared.load_folder_with_activity(cancellation, center, report)?;
            } else {
                prepared.load_folder(cancellation, report)?;
            }
            let DomainView::FolderCompare(state) = prepared.view() else {
                return Err("Expected a Folder comparison.".into());
            };
            LoadedComparison::Folder(folder::LoadedFolder::new(state))
        }
        DomainView::Start => return Err("Choose two text files to compare.".into()),
    };
    Ok(LoadedPaths {
        prepared,
        comparison,
        watch,
        file_watch,
    })
}

#[derive(Clone)]
enum PathTarget {
    Draft([String; 2]),
    FileRefresh {
        id: u64,
        revision: Option<u64>,
        view: DomainView,
    },
    FolderRow(FolderChildSource),
    FolderRescan(
        u64,
        Box<multi_launcher::diff::model::FolderCompareState>,
        Option<multi_launcher::diff::folder_runtime::FolderRoots>,
        bool,
    ),
}

struct WatchedComparison {
    watch: FilePairWatch,
    refresh: folder::WatchRefresh,
}

type FolderProgressSlot = Arc<Mutex<Option<FolderScanProgress>>>;

struct PathRequest {
    target: PathTarget,
    cancellation: CancellationToken,
    progress: FolderProgressSlot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathPickerKind {
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PathPickerRequest {
    attempt: u64,
    mount: MountIdentity,
    side: DiffSide,
    draft_revision: u64,
    draft: [String; 2],
}

fn path_picker_request_is_current(
    issued: &PathPickerRequest,
    current: Option<&PathPickerRequest>,
    mount: MountIdentity,
    draft_revision: u64,
    draft: &[String; 2],
    admission_is_open: bool,
) -> bool {
    admission_is_open
        && current == Some(issued)
        && issued.mount == mount
        && issued.draft_revision == draft_revision
        && &issued.draft == draft
}

fn path_draft_with_picked_path(
    mut draft: [String; 2],
    side: DiffSide,
    path: &std::path::Path,
) -> [String; 2] {
    let index = diff_side_index(side);
    draft[index] = path.to_string_lossy().into_owned();
    draft
}

fn diff_side_index(side: DiffSide) -> usize {
    match side {
        DiffSide::Left => 0,
        DiffSide::Right => 1,
    }
}

// Watcher refreshes replace both documents while retaining the workspace id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextNavigationTarget {
    id: u64,
    sources: [u64; 2],
    revisions: [u64; 2],
}

fn back_key(key: &str, modifiers: Modifiers, held: bool) -> bool {
    !held && key == "left" && modifiers == (Modifiers { alt: true, ..Default::default() })
}

fn compare_paths_key(key: &str, modifiers: Modifiers, held: bool) -> bool {
    !held && key == "o" && modifiers == (Modifiers { control: true, ..Default::default() })
}

fn text_navigation_key(key: &str, modifiers: Modifiers) -> Option<NavigationDirection> {
    if modifiers != Modifiers::default() {
        return None;
    }
    match key {
        "f7" => Some(NavigationDirection::Previous),
        "f8" => Some(NavigationDirection::Next),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum TextOption {
    Wrap,
    Syntax,
}

struct Comparison {
    model: TextViewModel,
    watch: Option<text_watch::TextWatch>,
    lines: [Vec<Range<usize>>; 2],
    settings: DiffConfigV1,
    viewport: text_rows::Viewport,
    projection: std::cell::RefCell<Option<(ProjectionKey, Rc<Vec<usize>>)>>,
    drag_selection: Option<(TextNavigationTarget, DiffSide)>,
    split_drag: Option<TextNavigationTarget>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProjectionKey {
    sources: [u64; 2],
    revisions: [u64; 2],
    rules: u64,
    annotations: u64,
    mode: multi_launcher::diff::text_compare::RowProjectionMode,
    context: usize,
}

impl Comparison {
    fn projected_rows(&self) -> Rc<Vec<usize>> {
        let model = &self.model;
        let Some(result) = &model.comparison else { return Rc::default() };
        let key = ProjectionKey {
            sources: [result.left_source_id, result.right_source_id],
            revisions: [result.left_revision, result.right_revision],
            rules: result.rules_revision,
            annotations: result.annotation_revision,
            mode: model.projection_mode,
            context: model.projection_context,
        };
        let mut cached = self.projection.borrow_mut();
        if let Some((previous, rows)) = cached.as_ref() && *previous == key {
            return rows.clone();
        }
        let rows = Rc::new(model.projected_rows());
        *cached = Some((key, rows.clone()));
        rows
    }

    fn reveal_requested_row(&mut self) {
        let Some(row) = self.model.pending_scroll_row.or(self.model.current_row) else { return };
        let projection = self.projected_rows();
        if let Ok(index) = projection.binary_search(&row) {
            self.viewport.reveal(index, projection.len(), self.model.wrap);
            self.model.pending_scroll_row = None;
        }
    }

    fn retain_view_options(&self, refreshed: &mut TextViewModel) {
        refreshed.splitter = self.model.splitter;
        refreshed.wrap = self.model.wrap;
        refreshed.scroll.wrapped = refreshed.wrap;
        refreshed.scroll.set_sync(self.model.scroll.sync_vertical, self.model.scroll.sync_horizontal);
        refreshed.visible_whitespace = self.model.visible_whitespace;
        refreshed.visible_line_endings = self.model.visible_line_endings;
        refreshed.text_details_open = self.model.text_details_open;
        refreshed.text_details_height = self.model.text_details_height;
        refreshed.find_open = self.model.find_open;
        refreshed.find_query.clone_from(&self.model.find_query);
        refreshed.find_scope = self.model.find_scope;
        refreshed.find_case_sensitive = self.model.find_case_sensitive;
        refreshed.find_projection_only = self.model.find_projection_only;
        refreshed.set_row_projection(self.model.projection_mode, self.model.projection_context);
        refreshed.refresh_find();
        // On return from a restricted tier use the freshly loaded syntax preference.
        if !refreshed.large_file_tier.syntax_enabled() {
            refreshed.syntax = false;
        } else if self.model.large_file_tier.syntax_enabled() {
            refreshed.syntax = self.model.syntax;
        }
    }

    fn toggle_option(&mut self, option: TextOption) {
        match option {
            TextOption::Wrap => {
                self.model.wrap = !self.model.wrap;
                self.model.scroll.wrapped = self.model.wrap;
                self.reveal_requested_row();
            }
            TextOption::Syntax if self.model.large_file_tier.syntax_enabled() => {
                self.model.syntax = !self.model.syntax;
            }
            TextOption::Syntax => {}
        }
    }

    fn navigation_target(&self, id: u64) -> Option<TextNavigationTarget> {
        let target = self.control_target(id)?;
        let result = self.model.comparison.as_ref()?;
        if result.navigation.all_difference_rows.is_empty() { return None; }
        Some(target)
    }

    fn control_target(&self, id: u64) -> Option<TextNavigationTarget> {
        let result = self.model.comparison.as_ref()?;
        if !self.model.comparison_is_fresh() || self.model.comparison_error.is_some() { return None; }
        Some(TextNavigationTarget {
            id,
            sources: [result.left_source_id, result.right_source_id],
            revisions: [result.left_revision, result.right_revision],
        })
    }

    fn navigate(&mut self, direction: NavigationDirection) {
        self.model.navigate(direction);
        self.reveal_requested_row();
    }

    fn new(model: TextViewModel, settings: DiffConfigV1) -> Self {
        let lines = Self::index_sources(&model);
        Self::with_lines(model, lines, settings)
    }

    fn index_sources(model: &TextViewModel) -> [Vec<Range<usize>>; 2] {
        [
            line_ranges(model.left.source()),
            line_ranges(model.right.source()),
        ]
    }

    fn with_lines(model: TextViewModel, lines: [Vec<Range<usize>>; 2], settings: DiffConfigV1) -> Self {
        Self {
            lines,
            model,
            settings,
            viewport: text_rows::Viewport::default(),
            watch: None,
            projection: Default::default(),
            drag_selection: None,
            split_drag: None,
        }
    }
}

fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut offset = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            let visible = line.strip_suffix('\n').unwrap_or(line);
            let visible = visible.strip_suffix('\r').unwrap_or(visible);
            start..start + visible.len()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn folder_text_draft_is_explicit_and_scoped_to_its_view() {
        use super::{show_text_draft, DiffWorkspace, PreparedPaths};
        let mut workspace = DiffWorkspace::default();
        let start_id = workspace.current_view.id;
        assert!(show_text_draft(&workspace.current_view.view, start_id, None));

        let folder_id = workspace.adopt_prepared_paths(PreparedPaths::from_folder_rescan(Default::default()));
        assert!(!show_text_draft(&workspace.current_view.view, folder_id, None));
        assert!(!show_text_draft(&workspace.current_view.view, folder_id, Some(start_id)));
        assert!(show_text_draft(&workspace.current_view.view, folder_id, Some(folder_id)));

        let text_id = workspace.push_memory_text_compare();
        assert!(show_text_draft(&workspace.current_view.view, text_id, None));
        assert!(workspace.back());
        assert!(!show_text_draft(&workspace.current_view.view, folder_id, None));
        assert!(show_text_draft(&workspace.current_view.view, folder_id, Some(folder_id)));
    }

    #[::core::prelude::v1::test]
    fn diff_escape_consumes_blocked_and_held_without_closing_popup() {
        use super::{diff_escape_action, DiffEscape};
        assert_eq!(diff_escape_action(true, false, false, true), DiffEscape::Consume);
        assert_eq!(diff_escape_action(false, false, true, true), DiffEscape::Consume);
        assert_eq!(diff_escape_action(false, true, true, true), DiffEscape::CancelRules);
        assert_eq!(diff_escape_action(false, false, false, true), DiffEscape::ClosePopup);
    }
    #[::core::prelude::v1::test]
    fn diff_callbacks_reject_retired_mount_and_wrong_native_host() {
        let old = MountIdentity { generation: 2, session_epoch: 7 };
        let current = super::remounted_diff(old, 3);
        assert!(super::diff_callback_current(current, current, true));
        assert!(!super::diff_callback_current(current, old, true));
        assert!(!super::diff_callback_current(current, current, false));
    }
    #[::core::prelude::v1::test]
    fn diff_transfer_rejects_unsettled_or_retired_presentations() {
        assert!(super::diff_transfer_allowed(true, false, true, false, false, false, false));
        assert!(!super::diff_transfer_allowed(false, false, true, false, false, false, false));
        assert!(!super::diff_transfer_allowed(true, true, true, false, false, false, false));
        assert!(!super::diff_transfer_allowed(true, false, false, false, false, false, false));
        assert!(!super::diff_transfer_allowed(true, false, true, true, false, false, false));
        assert!(!super::diff_transfer_allowed(true, false, true, false, true, false, false));
        assert!(!super::diff_transfer_allowed(true, false, true, false, false, true, false));
        assert!(!super::diff_transfer_allowed(true, false, true, false, false, false, true));
    }
    #[::core::prelude::v1::test]
    fn retained_diff_receipt_survives_remount_and_rejects_replacement() {
        let mount = MountIdentity { generation: 2, session_epoch: 2 };
        let mut workspace = super::DiffWorkspace::default();
        let prepared = super::PreparedPaths::from_folder_rescan(Default::default());
        let id = workspace.adopt_prepared_paths(prepared);
        let before = workspace.current_view.view.clone();
        let receipt = super::retained_diff_receipt(mount, &workspace);
        let remounted = super::remounted_diff(mount, 3);
        assert_eq!(super::retained_diff_receipt(remounted, &workspace), (2, id));
        assert_eq!(workspace.current_view.view, before);
        let replacement = workspace.adopt_prepared_paths(super::PreparedPaths::from_folder_rescan(Default::default()));
        assert_ne!(replacement, id);
        assert_ne!(super::retained_diff_receipt(remounted, &workspace), receipt);
    }

    #[::core::prelude::v1::test]
    fn activity_diff_receipt_preserves_a_text_child_and_back_stack() {
        let mount = MountIdentity { generation: 2, session_epoch: 2 };
        let mut workspace = super::DiffWorkspace::default();
        let parent = workspace.adopt_prepared_paths(super::PreparedPaths::from_folder_rescan(Default::default()));
        let child = workspace.push_memory_text_compare();
        let child_view = workspace.current_view.view.clone();
        assert_ne!(child, parent);
        assert_eq!(super::retained_diff_receipt(mount, &workspace), (2, child));
        assert_eq!(workspace.current_view.view, child_view);
        assert!(workspace.back());
        assert_eq!(super::retained_diff_receipt(mount, &workspace), (2, parent));
    }

    #[::core::prelude::v1::test]
    fn retained_diff_remount_preserves_session_and_rejects_old_mount() {
        let old = super::MountIdentity { generation: 4, session_epoch: 2 };
        let new = super::remounted_diff(old, 5);
        assert_eq!(new.session_epoch, old.session_epoch);
        assert_ne!(new, old);
        let replacement = super::MountIdentity { generation: 6, session_epoch: 6 };
        assert_ne!(replacement.session_epoch, new.session_epoch);
    }

    use super::{
        DiffOpener, MountIdentity, PathPickerRequest, line_ranges, load_paths,
        path_draft_with_picked_path, path_picker_request_is_current, provider_is_current,
    };
    use multi_launcher::diff::worker::CancellationToken;
    use multi_launcher::diff::{model::{DiffSide, DiffWorkspace}, settings::DiffConfigV1};
    use multi_launcher::plugin::Plugin;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn diff_picker_stages_only_the_selected_side() {
        let draft = ["left draft".into(), "right draft".into()];
        let left = path_draft_with_picked_path(
            draft.clone(),
            DiffSide::Left,
            std::path::Path::new("C:/chosen/left.txt"),
        );
        assert_eq!(left, ["C:/chosen/left.txt", "right draft"]);
        let right = path_draft_with_picked_path(
            draft,
            DiffSide::Right,
            std::path::Path::new("C:/chosen/right"),
        );
        assert_eq!(right, ["left draft", "C:/chosen/right"]);
    }

    #[test]
    fn diff_picker_discards_cancelled_and_stale_requests() {
        let mount = MountIdentity { generation: 7, session_epoch: 4 };
        let issued = PathPickerRequest {
            attempt: 12,
            mount,
            side: DiffSide::Right,
            draft_revision: 3,
            draft: ["left.txt".into(), "right.txt".into()],
        };
        assert!(path_picker_request_is_current(
            &issued,
            Some(&issued),
            mount,
            3,
            &["left.txt".into(), "right.txt".into()],
            true,
        ));
        assert!(!path_picker_request_is_current(&issued, None, mount, 3, &issued.draft, true));
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&issued),
            mount,
            4,
            &issued.draft,
            true,
        ));
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&issued),
            MountIdentity { generation: 8, session_epoch: 5 },
            3,
            &issued.draft,
            true,
        ));
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&issued),
            mount,
            3,
            &["left.txt".into(), "replacement.txt".into()],
            true,
        ));
        let another_side = PathPickerRequest { side: DiffSide::Left, ..issued.clone() };
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&another_side),
            mount,
            3,
            &issued.draft,
            true,
        ));
        let another_attempt = PathPickerRequest { attempt: 13, ..issued.clone() };
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&another_attempt),
            mount,
            3,
            &issued.draft,
            true,
        ));
        assert!(!path_picker_request_is_current(
            &issued,
            Some(&issued),
            mount,
            3,
            &issued.draft,
            false,
        ));
    }

    #[test]
    fn diff_membership_excludes_opener_without_changing_retained_workspace() {
        use multi_launcher::settings::PluginMembershipTarget;
        let provider = DiffOpener::default();
        let action = provider.search("diff").pop().unwrap();
        let enabled = HashSet::from(["diff".to_owned(), "tempfile".to_owned()]);
        let mut workspace = DiffWorkspace::default();
        let child = workspace.adopt_prepared_paths(super::PreparedPaths::from_folder_rescan(Default::default()));
        let before = workspace.current_view.view.clone();
        let pending = super::super::plugin_editor::effective_membership(
            Some(&enabled), Some(PluginMembershipTarget::Diff),
        ).unwrap();
        assert!(!provider_is_current("diff", &action, Some(pending.as_ref()), None));
        assert!(pending.contains("tempfile"));
        assert!(provider_is_current("diff", &action, Some(&enabled), None));
        assert_eq!(workspace.current_view.id, child);
        assert_eq!(workspace.current_view.view, before);
    }

    #[test]
    fn diff_memory_search_revalidates_the_published_action() {
        let provider = DiffOpener::default();
        let action = provider.search("DIFF").pop().unwrap();
        let enabled = HashSet::from(["diff".to_owned()]);
        assert!(provider_is_current(
            "kind:diff diff",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "diff first.txt",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            "diff",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let disabled_search = HashMap::from([("diff".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            "diff",
            &action,
            Some(&enabled),
            Some(&disabled_search)
        ));
        let mut stale = action;
        stale.args = Some("other input".to_owned());
        assert!(!provider_is_current("diff", &stale, Some(&enabled), None));
    }

    #[test]
    fn gesture_diff_requires_exact_ranked_payload_and_routed_query() {
        use super::{gesture_diff_payload, DiffOpener};
        use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::diff::query::{DiffOpenPayload, parse_visible_diff_query};
        use multi_launcher::plugin::Plugin;
        use std::collections::{HashMap, HashSet};
        for query in ["diff", r#"diff "left file.txt""#, r#"diff "left file.txt" "right file.txt""#,
            r#"kind:diff diff "left file.txt" "right file.txt""#] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let expected = parse_visible_diff_query(&effective).unwrap().unwrap();
            let row = LauncherSearchResult { action: DiffOpener::default().search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("diff".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions = vec![row.clone(), row.clone()];
            assert_eq!(gesture_diff_payload(&results, query, &row, 7, None, None), Some(expected));
            assert_eq!(gesture_diff_payload(&results, query, &row, 6, None, None), None);
            assert_eq!(gesture_diff_payload(&results, "diff other", &row, 7, None, None), None);
            assert_eq!(gesture_diff_payload(&results, query, &row, 7, Some(&HashSet::new()), None), None);
            let caps = HashMap::from([("diff".into(), Vec::new())]);
            assert_eq!(gesture_diff_payload(&results, query, &row, 7, None, Some(&caps)), None);
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert_eq!(gesture_diff_payload(&results, query, &forged, 7, None, None), None);
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert_eq!(gesture_diff_payload(&results, query, &forged, 7, None, None), None);
            forged = row.clone();
            let other = DiffOpenPayload { left: Some("different".into()), right: None };
            forged.action.action = format!("{}{}", multi_launcher::diff::query::OPEN_PREFIX,
                multi_launcher::diff::query::encode_payload(&other).unwrap());
            results.actions[0] = forged.clone();
            assert_eq!(gesture_diff_payload(&results, query, &forged, 7, None, None), None);
        }
    }

    #[test]
    fn gesture_diff_target_and_rollback_reject_newer_mounts() {
        use super::{diff_gesture_popup_allowed, diff_gesture_restore_current};
        assert!(diff_gesture_popup_allowed(true, true, false, false, false));
        for flags in [(false, true, false, false, false), (true, false, false, false, false),
            (true, true, true, false, false), (true, true, false, true, false), (true, true, false, false, true)] {
            assert!(!diff_gesture_popup_allowed(flags.0, flags.1, flags.2, flags.3, flags.4));
        }
        assert!(diff_gesture_restore_current(1, Some(1), true));
        assert!(!diff_gesture_restore_current(1, Some(2), true));
        assert!(!diff_gesture_restore_current(1, Some(1), false));
    }

    #[test]
    fn retained_diff_popup_rejects_replaced_mount() {
        use super::{diff_gesture_popup_allowed, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let mount = owner.attach();
        let current = mount.clone();
        assert!(diff_gesture_popup_allowed(mount.is_current() && mount.matches(&current), true, false, false, false));
        let replacement = owner.attach();
        assert!(!mount.matches(&replacement));
        assert!(!diff_gesture_popup_allowed(mount.is_current() && mount.matches(&replacement), true, false, false, false));
    }

    #[test]
    fn diff_memory_rows_keep_utf8_and_blank_line_offsets() {
        let text = "α\r\n\nβ\n";
        let ranges = line_ranges(text);
        assert_eq!(
            ranges
                .iter()
                .map(|range| &text[range.clone()])
                .collect::<Vec<_>>(),
            ["α", "", "β"]
        );
        assert!(line_ranges("").is_empty());
    }

    #[test]
    fn file_pair_watcher_reports_replacement_and_subsequent_edit() {
        use multi_launcher::diff::watch::FilePairWatch;
        use std::time::{Duration, Instant};

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let left = root.join("left.txt");
        let right = root.join("right.txt");
        let staged = root.join("staged.txt");
        std::fs::write(&left, "left original").unwrap();
        std::fs::write(&right, "right original").unwrap();
        let watch = FilePairWatch::start([left.as_path(), right.as_path()]).unwrap();
        let wait_for_change = |prior| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while watch.revision() == prior && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_ne!(watch.revision(), prior);
            assert!(!watch.failed());
        };

        std::fs::write(&staged, "replacement").unwrap();
        std::fs::rename(&staged, &left).unwrap();
        wait_for_change(0);
        let prior = watch.revision();
        std::fs::write(&right, "edited right").unwrap();
        wait_for_change(prior);
        assert!(watch.close_and_wait(Duration::from_secs(3)));
    }

    #[test]
    fn checked_folder_watcher_observes_changes_and_refuses_replaced_root() {
        use super::PreparedPaths;
        use std::time::{Duration, Instant};
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let token = CancellationToken::default();
        let paths = [&left, &right].map(|p| p.to_string_lossy().into_owned());
        let mut prepared = PreparedPaths::resolve(paths, &DiffConfigV1::default(), &token).unwrap();
        let watcher = prepared.watch_folder().unwrap();
        prepared.load_folder(&token, |_| {}).unwrap();
        let stamp = prepared.folder_roots().unwrap().clone();
        let prior = watcher.revision();
        std::fs::write(left.join("external.txt"), "external").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while watcher.revision() == prior && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(watcher.revision(), prior);
        let super::DomainView::FolderCompare(state) = prepared.view() else {
            panic!("expected Folder preparation")
        };
        let mut refresh = PreparedPaths::from_folder_rescan(
            state.prepare_rescan(state.draft_rules.clone()).unwrap(),
        );
        refresh.require_folder_roots(stamp);
        let replacement_watch = refresh.watch_folder().unwrap();
        std::fs::rename(&left, fixture.path().join("retired")).unwrap();
        std::fs::create_dir(&left).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while replacement_watch.revision() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(replacement_watch.revision(), 0);
        assert!(refresh.load_folder(&token, |_| {}).is_err());
        assert!(watcher.close_and_wait(Duration::from_secs(3)));
        assert!(replacement_watch.close_and_wait(Duration::from_secs(3)));
    }

    #[::core::prelude::v1::test]
    fn checked_folder_load_publishes_both_scan_activities() {
        use multi_launcher::activity::{ActivityCenter, ActivityLifecycle, ActivityOperation, ActivityOutcome, ActivityOwner};
        use std::time::{Duration, Instant};

        let fixture = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|side| {
            let path = fixture.path().join(side);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join(format!("{side}.txt")), side).unwrap();
            path.to_string_lossy().into_owned()
        });
        let token = CancellationToken::default();
        let prepared = super::PreparedPaths::resolve(paths, &DiffConfigV1::default(), &token).unwrap();
        let center = ActivityCenter::new();
        let loaded = super::load_with_progress(prepared, DiffConfigV1::default(), &token, false, false,
            Some(&center), |_| {}).unwrap();
        assert!(matches!(loaded.prepared.view(), super::DomainView::FolderCompare(_)));
        let deadline = Instant::now() + Duration::from_secs(3);
        let rows = loop {
            let rows = center.snapshot().rows;
            if rows.len() == 2 && rows.iter().all(|row| row.lifecycle.is_terminal()) { break rows; }
            assert!(Instant::now() < deadline, "folder scans did not settle: {rows:?}");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(rows.iter().all(|row| row.key.owner() == ActivityOwner::FolderCompare
            && row.operation == ActivityOperation::CompareFolders
            && row.lifecycle == ActivityLifecycle::Terminal(ActivityOutcome::Completed)));
        assert_ne!(rows[0].key, rows[1].key);
    }

    #[test]
    fn checked_folder_progress_can_cancel_before_publication() {
        use super::{FolderScanProgress, PreparedPaths};
        use std::time::{Duration, SystemTime};
        let fixture = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|side| {
            let path = fixture.path().join(side);
            std::fs::create_dir(&path).unwrap();
            let file = path.join("paired.txt");
            std::fs::write(&file, "paired").unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
                .unwrap();
            path.to_string_lossy().into_owned()
        });
        let token = CancellationToken::default();
        let mut prepared =
            PreparedPaths::resolve(paths.clone(), &DiffConfigV1::default(), &token).unwrap();
        let mut snapshots = Vec::new();
        prepared
            .load_folder(&token, |snapshot| {
                snapshots.push(snapshot);
                if matches!(
                    snapshot,
                    FolderScanProgress::ComparingContents { remaining: 1, .. }
                ) {
                    token.cancel();
                }
            })
            .expect_err("cancel must prevent publication");
        assert!(snapshots.contains(&FolderScanProgress::Scanning {
            visited: [1, 1],
            complete: [true, true],
        }));
        assert!(snapshots.contains(&FolderScanProgress::ComparingContents {
            checked: 0,
            remaining: 1
        }));
        let super::DomainView::FolderCompare(state) = prepared.view() else {
            panic!("expected unchanged Folder preparation")
        };
        assert!(state.model.entries.is_empty());
        assert!(!state.left_scan_complete && !state.right_scan_complete);

        let token = CancellationToken::default();
        let mut retry = PreparedPaths::resolve(paths, &DiffConfigV1::default(), &token).unwrap();
        let mut latest = None;
        retry
            .load_folder(&token, |snapshot| latest = Some(snapshot))
            .unwrap();
        assert_eq!(
            latest,
            Some(FolderScanProgress::ComparingContents {
                checked: 1,
                remaining: 0
            })
        );
    }

    #[test]
    fn checked_folder_paths_admit_only_complete_ordered_results() {
        use multi_launcher::diff::folder_compare::FolderStatus;
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left source");
        let right = fixture.path().join("right source");
        for root in [&left, &right] {
            std::fs::create_dir_all(root.join("nested")).unwrap();
        }
        std::fs::write(left.join("nested/left.txt"), "left").unwrap();
        std::fs::write(right.join("right.txt"), "right").unwrap();
        let paths = [&left, &right].map(|p| p.to_string_lossy().into_owned());
        let token = CancellationToken::default();
        let loaded = load_paths(paths.clone(), DiffConfigV1::default(), &token).unwrap();
        let super::DomainView::FolderCompare(state) = loaded.prepared.view() else {
            panic!("expected an admitted folder comparison")
        };
        assert!(state.left_scan_complete && state.right_scan_complete);
        assert!(state.model.entries.values().any(|entry| {
            entry.relative_path.ends_with("left.txt")
                && entry.effective_status == FolderStatus::LeftOnly
        }));
        assert!(state.model.entries.values().any(|entry| {
            entry.relative_path.ends_with("right.txt")
                && entry.effective_status == FolderStatus::RightOnly
        }));
        assert!(matches!(
            loaded.comparison,
            super::LoadedComparison::Folder(_)
        ));
        token.cancel();
        assert!(load_paths(paths, DiffConfigV1::default(), &token).is_err());
    }

    #[test]
    fn folder_rescan_applies_rules_only_to_same_retained_view() {
        use multi_launcher::diff::{
            folder_compare::FolderStatus,
            model::{ContentComparisonMode, FolderRulesDraft},
        };
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        for root in [&left, &right] {
            std::fs::create_dir(root).unwrap();
            std::fs::write(root.join("drop.log"), "drop").unwrap();
        }
        std::fs::write(left.join("keep.txt"), "ABC").unwrap();
        std::fs::write(right.join("keep.txt"), "abc").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(right.join("keep.txt"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120))
            .unwrap();
        let settings = DiffConfigV1::default();
        let token = CancellationToken::default();
        let paths = [&left, &right].map(|p| p.to_string_lossy().into_owned());
        let loaded = load_paths(paths, settings.clone(), &token).unwrap();
        let mut workspace = DiffWorkspace::default();
        let id = workspace.adopt_prepared_paths(loaded.prepared);
        let super::DomainView::FolderCompare(state) = &workspace.current_view.view else {
            panic!("expected a Folder comparison")
        };
        assert!(
            state
                .prepare_rescan(FolderRulesDraft {
                    timestamp_tolerance_seconds: "-1".into(),
                    ..FolderRulesDraft::default()
                })
                .is_err()
        );
        assert_eq!(state.model.entries.len(), 2);
        let mut draft = FolderRulesDraft {
            exclude_rules: "*.log".into(),
            content_comparison: ContentComparisonMode::Always,
            ..FolderRulesDraft::default()
        };
        draft.text_rules.case_sensitive = false;
        let state = state.prepare_rescan(draft).unwrap();
        let rescan = super::load_prepared(
            super::PreparedPaths::from_folder_rescan(state),
            settings,
            &token,
        )
        .unwrap();
        assert!(
            workspace
                .adopt_folder_rescan(
                    id + 1,
                    super::PreparedPaths::from_folder_rescan(Default::default())
                )
                .is_err()
        );
        workspace.adopt_folder_rescan(id, rescan.prepared).unwrap();
        assert_eq!(workspace.current_view.id, id);
        let super::DomainView::FolderCompare(state) = &workspace.current_view.view else {
            panic!("expected retained Folder comparison")
        };
        assert_eq!(state.model.entries.len(), 1);
        assert_eq!(
            state.model.entries.values().next().unwrap().metadata_status,
            FolderStatus::LeftNewer
        );
        assert_eq!(
            state
                .model
                .entries
                .values()
                .next()
                .unwrap()
                .effective_status,
            FolderStatus::Identical
        );
    }

    #[test]
    fn diff_compare_paths_requires_fresh_ctrl_o() {
        let ctrl = super::Modifiers { control: true, ..Default::default() };
        assert!(super::compare_paths_key("o", ctrl, false));
        assert!(!super::compare_paths_key("o", ctrl, true));
        assert!(!super::compare_paths_key("o", Default::default(), false));
        assert!(!super::compare_paths_key("o", super::Modifiers { shift: true, ..ctrl }, false));
        assert!(!super::compare_paths_key("f", ctrl, false));
    }

    #[test]
    fn diff_back_accepts_only_a_fresh_alt_left() {
        let alt = super::Modifiers { alt: true, ..Default::default() };
        assert!(super::back_key("left", alt, false));
        assert!(!super::back_key("left", alt, true));
        assert!(!super::back_key("right", alt, false));
        assert!(!super::back_key("left", Default::default(), false));
        assert!(!super::back_key("left", super::Modifiers { shift: true, ..alt }, false));
    }

    #[test]
    fn diff_text_navigation_uses_only_plain_function_keys() {
        use super::{Modifiers, NavigationDirection, text_navigation_key};
        let plain = Modifiers::default();
        assert!(matches!(text_navigation_key("f7", plain), Some(NavigationDirection::Previous)));
        assert!(matches!(text_navigation_key("f8", plain), Some(NavigationDirection::Next)));
        for key in ["f7", "f8"] {
            assert!(text_navigation_key(key, Modifiers { shift: true, ..plain }).is_none());
            assert!(text_navigation_key(key, Modifiers { control: true, ..plain }).is_none());
        }
        for key in ["tab", "enter", "escape", "up", "down", "f6", "f9"] {
            assert!(text_navigation_key(key, plain).is_none());
        }
    }

    #[test]
    fn diff_text_refresh_retains_view_options_and_enforces_syntax_tier() {
        use multi_launcher::diff::worker::LargeFileTier;
        let settings = DiffConfigV1::default();
        let load = || super::TextViewModel::new_memory("a".into(), "b".into(), &settings).unwrap();
        let mut current = super::Comparison::new(load(), settings.clone());
        current.model.wrap = true;
        current.model.syntax = false;
        let mut refreshed = load();
        refreshed.wrap = false;
        refreshed.scroll.wrapped = false;
        refreshed.syntax = true;
        current.retain_view_options(&mut refreshed);
        assert!(refreshed.wrap && refreshed.scroll.wrapped);
        assert!(!refreshed.syntax);
        current.model.syntax = true;
        for tier in [LargeFileTier::Large, LargeFileTier::Extreme] {
            refreshed.large_file_tier = tier;
            refreshed.syntax = true;
            current.retain_view_options(&mut refreshed);
            assert!(!refreshed.syntax);
        }
        current.model = refreshed;
        let mut small = load();
        small.syntax = true;
        current.retain_view_options(&mut small);
        assert!(small.syntax);
    }

    #[test]
    fn diff_text_navigation_wraps_and_rejects_retired_documents() {
        use super::NavigationDirection::{Next, Previous};
        let fixture = tempfile::tempdir().unwrap();
        let paths = ["left.txt", "right.txt"].map(|name| fixture.path().join(name));
        let left = "first\nold\nmiddle\nremoved\nlast";
        let right = "first\nnew\nmiddle\nadded\nlast";
        std::fs::write(&paths[0], left).unwrap();
        std::fs::write(&paths[1], right).unwrap();
        let load = || {
            let names = paths.each_ref().map(|path| path.to_string_lossy().into_owned());
            let loaded = load_paths(names, DiffConfigV1::default(), &CancellationToken::default()).unwrap();
            let super::LoadedComparison::Text { mut model, settings, .. } = loaded.comparison else {
                panic!("expected text comparison");
            };
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while model.recalculating {
                assert!(std::time::Instant::now() < deadline, "comparison did not settle");
                std::thread::sleep(std::time::Duration::from_millis(1));
                model.poll();
            }
            assert!(model.comparison.is_some(), "{:?}", model.comparison_error);
            super::Comparison::new(*model, settings)
        };
        let mut comparison = load();
        let original = comparison.navigation_target(7).unwrap();
        let wrap = comparison.model.wrap;
        let syntax = comparison.model.syntax;
        comparison.toggle_option(super::TextOption::Wrap);
        assert_eq!(comparison.model.wrap, !wrap);
        assert_eq!(comparison.model.scroll.wrapped, !wrap);
        comparison.toggle_option(super::TextOption::Wrap);
        comparison.toggle_option(super::TextOption::Syntax);
        assert_eq!(comparison.model.syntax, !syntax);
        comparison.model.large_file_tier = multi_launcher::diff::worker::LargeFileTier::Extreme;
        comparison.toggle_option(super::TextOption::Syntax);
        assert_eq!(comparison.model.syntax, !syntax);
        assert_eq!(comparison.navigation_target(7), Some(original));
        assert_ne!(comparison.navigation_target(8), Some(original));
        for (direction, expected) in [(Next, 1), (Next, 3), (Next, 1), (Previous, 3), (Previous, 1)] {
            comparison.navigate(direction);
            assert_eq!(comparison.model.current_row, Some(expected));
            assert_eq!(comparison.navigation_target(7), Some(original));
        }
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), left);
        assert_eq!(std::fs::read_to_string(&paths[1]).unwrap(), right);
        assert_ne!(load().navigation_target(7).unwrap(), original);
        comparison.model.recalculating = true;
        assert!(comparison.navigation_target(7).is_none());
        std::fs::write(&paths[1], left).unwrap();
        assert!(load().navigation_target(7).is_none());
    }

    #[test]
    fn diff_text_load_captures_original_plugin_split_and_model_display_policy() {
        let fixture = tempfile::tempdir().unwrap();
        let mut settings = DiffConfigV1 {
            wrap_text: true,
            syntax_highlighting: false,
            pane_split: 0.1,
            ..Default::default()
        };
        for (extension, expected_wrap) in [("txt", true), ("rs", false)] {
            let paths = ["left", "right"].map(|name| {
                let path = fixture.path().join(format!("{name}.{extension}"));
                std::fs::write(&path, "fn main() {}").unwrap();
                path.to_string_lossy().into_owned()
            });
            let split = settings.pane_split;
            let loaded = load_paths(paths, settings.clone(), &CancellationToken::default()).unwrap();
            settings.pane_split = 0.9;
            let super::LoadedComparison::Text { model, settings: snapshot, .. } = loaded.comparison else {
                panic!("expected a text comparison");
            };
            assert_eq!(snapshot.pane_split, split);
            assert_eq!(model.wrap, expected_wrap);
            assert!(!model.syntax);
        }
    }

    #[test]
    fn binary_child_swap_invalidates_parent_rows_until_checked_reverse_scan() {
        let fixture = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|side| fixture.path().join(side));
        for path in &paths {
            std::fs::create_dir(path).unwrap();
        }
        std::fs::write(paths[0].join("only.bin"), [0xff, 0, 42]).unwrap();
        let token = CancellationToken::default();
        let loaded = load_paths(paths.map(|p| p.display().to_string()), Default::default(), &token).unwrap();
        let mut roots = loaded.prepared.folder_roots().unwrap().clone();
        let mut workspace = DiffWorkspace::default();
        let parent = workspace.adopt_prepared_paths(loaded.prepared);
        let row = std::path::Path::new("only.bin");
        let source = workspace.folder_child_source(row).unwrap();
        let prepared = super::PreparedPaths::resolve_folder_child(source, &token).unwrap();
        workspace.adopt_folder_child(prepared).unwrap();
        workspace.swap_sides().unwrap();
        roots.swap_sides();
        roots.recheck().unwrap();
        assert!(workspace.back());
        assert!(workspace.folder_child_source(row).is_none());
        let super::DomainView::FolderCompare(state) = &workspace.current_view.view else {
            panic!("expected swapped parent");
        };
        let candidate = state.prepare_rescan(state.draft_rules.clone()).unwrap();
        let mut prepared = super::PreparedPaths::from_folder_rescan(candidate);
        prepared.require_folder_roots(roots);
        prepared.load_folder(&token, |_| {}).unwrap();
        workspace.adopt_folder_rescan(parent, prepared).unwrap();
        let source = workspace.folder_child_source(row).unwrap();
        let child = super::PreparedPaths::resolve_folder_child(source, &token).unwrap();
        assert!(matches!(child.view(), super::DomainView::BinaryCompare(state)
            if state.left.is_none() && state.right.is_some()));
    }

    #[test]
    fn checked_folder_child_retains_parent_and_refuses_stale_rows() {
        use std::path::Path;
        let fixture = tempfile::tempdir().unwrap();
        let left = fixture.path().join("left");
        let right = fixture.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        std::fs::write(left.join("left.txt"), "left only").unwrap();
        std::fs::write(right.join("right.bin"), [0xff, 0, 42]).unwrap();
        let paths = [&left, &right].map(|p| p.to_string_lossy().into_owned());
        let cancellation = CancellationToken::default();
        let settings = DiffConfigV1::default();
        let loaded = load_paths(paths.clone(), settings.clone(), &cancellation).unwrap();
        let mut workspace = DiffWorkspace::default();
        let parent = workspace.adopt_prepared_paths(loaded.prepared);
        let super::DomainView::FolderCompare(state) = &mut workspace.current_view.view else {
            panic!("expected Folder parent")
        };
        let row = Path::new("left.txt");
        state.primary_selection = Some(row.into());
        state.scroll_anchor = Some(row.into());
        let source = workspace.folder_child_source(row).unwrap();
        let prepared =
            super::PreparedPaths::resolve_folder_child(source.clone(), &cancellation).unwrap();
        let text = super::load_prepared(prepared, settings.clone(), &cancellation).unwrap();
        let super::LoadedComparison::Text { model, .. } = text.comparison else {
            panic!("expected Text child")
        };
        assert_eq!(model.left.source(), "left only");
        assert_eq!(model.right.source(), "");
        let child = workspace.adopt_folder_child(text.prepared).unwrap();
        assert_ne!(child, parent);
        std::fs::write(left.join("left.txt"), "updated child").unwrap();
        std::fs::write(right.join("left.txt"), "a newly present side").unwrap();
        let retained = workspace.current_view.view.clone();
        let prepared = super::PreparedPaths::reopen_files(retained.clone(), &cancellation).unwrap();
        assert_eq!(prepared.view(), &retained);
        let refreshed = super::load_prepared(prepared, settings.clone(), &cancellation).unwrap();
        let super::LoadedComparison::Text { model, .. } = refreshed.comparison else {
            panic!("expected refreshed Text child");
        };
        assert_eq!(model.left.source(), "updated child");
        assert_eq!(model.right.source(), "");
        assert_eq!(workspace.current_view.id, child);
        std::fs::remove_file(right.join("left.txt")).unwrap();
        assert!(workspace.back());
        assert_eq!(workspace.current_view.id, parent);
        let super::DomainView::FolderCompare(restored) = &workspace.current_view.view else {
            panic!("expected restored Folder parent")
        };
        assert_eq!(restored.primary_selection.as_deref(), Some(row));
        assert_eq!(restored.scroll_anchor.as_deref(), Some(row));

        let binary = workspace
            .folder_child_source(Path::new("right.bin"))
            .unwrap();
        let prepared = super::PreparedPaths::resolve_folder_child(binary, &cancellation).unwrap();
        let binary = super::load_prepared(prepared, settings.clone(), &cancellation).unwrap();
        assert!(matches!(
            binary.comparison,
            super::LoadedComparison::Binary(_)
        ));
        let replacement = load_paths(paths, settings, &cancellation).unwrap();
        workspace.adopt_prepared_paths(replacement.prepared);
        assert!(workspace.adopt_folder_child(binary.prepared).is_err());

        let original = left.join("left.txt");
        let modified = std::fs::metadata(&original).unwrap().modified().unwrap();
        std::fs::rename(&original, left.join("retired.txt")).unwrap();
        std::fs::write(&original, "different").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&original)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert!(super::PreparedPaths::resolve_folder_child(source, &cancellation).is_err());
    }

    #[test]
    fn diff_file_paths_load_exact_text_and_commit_only_on_success() {
        let directory = tempfile::tempdir().unwrap();
        let left = directory.path().join("left file.txt");
        let right = directory.path().join("right file.txt");
        std::fs::write(&left, "same\nleft").unwrap();
        std::fs::write(&right, "same\nright").unwrap();
        let paths = [left, right].map(|path| path.to_string_lossy().into_owned());
        let query = format!(r#"diff "{}" "{}""#, paths[0], paths[1]);
        let action = DiffOpener::default().search(&query).pop().unwrap();
        assert!(provider_is_current(&query, &action, None, None));
        assert!(matches!(super::parse_action(&action),
            Ok(super::Command::Diff(multi_launcher::commands::DiffCommand::Open(payload)))
                if [payload.left.as_deref(), payload.right.as_deref()] == paths.each_ref().map(|path| Some(path.as_str()))));
        let cancellation = CancellationToken::default();
        let super::LoadedPaths {
            prepared,
            comparison,
            ..
        } = load_paths(paths.clone(), DiffConfigV1::default(), &cancellation).unwrap();
        let super::LoadedComparison::Text { model, .. } = comparison else {
            panic!("expected Text comparison");
        };
        let mut workspace = DiffWorkspace::default();
        let previous = workspace.current_view.id;
        let identity = workspace.workspace_id;
        let adopted = workspace.adopt_prepared_paths(prepared);
        assert_ne!(adopted, previous);
        assert_eq!(workspace.workspace_id, identity);
        assert_eq!(model.left.source(), "same\nleft");
        assert_eq!(model.right.source(), "same\nright");
        let missing = directory.path().join("missing.txt");
        assert!(
            load_paths(
                [paths[0].clone(), missing.to_string_lossy().into_owned()],
                DiffConfigV1::default(),
                &cancellation
            )
            .is_err()
        );
        assert_eq!(workspace.current_view.id, adopted);
        cancellation.cancel();
        assert!(load_paths(paths, DiffConfigV1::default(), &cancellation).is_err());
    }
}

pub(super) struct DiffView {
    open: bool,
    owner: MountOwner,
    receipt: MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    gesture_open: Option<GestureDiffOpen>,
    provisional_open: Option<ProvisionalDiffOpen>,
    pub(super) mount: MountIdentity,
    root: WeakEntity<RootWindow>,
    running: Rc<std::cell::Cell<bool>>,
    activity_center: ActivityCenter,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    popout_focus: FocusHandle,
    inputs: [Entity<TextareaState>; 2],
    folder_text_draft: Option<u64>,
    paths: [Entity<InputState>; 2],
    find: text_controls::FindInput,
    path_request: Option<PathRequest>,
    path_picker: Option<PathPickerRequest>,
    export: export::State,
    save: save::State,
    input_read: comparison_actions::InputRead,
    discard: Option<discard::Decision>,
    path_picker_attempt: u64,
    path_draft_revision: u64,
    _path_subscriptions: [Subscription; 2],
    workspace: DiffWorkspace,
    pending: Option<u64>,
    comparisons: HashMap<u64, Comparison>,
    pub(super) binary: HashMap<u64, BinaryPresentation>,
    folders: HashMap<u64, folder::FolderPresentation>,
    folder_table_preferences: folder::table::Preferences,
    file_watches: HashMap<u64, WatchedComparison>,
    watching_files: bool,
    folder_rules: Option<folder_rules::Editor>,
    text_rules: Option<text_rules::Editor>,
    edit_inputs: Option<comparison_actions::InputEditor>,
    drag_activation: Option<Subscription>,
    folder_operations: folder::Operations,
    watching_folders: bool,
    error: Option<String>,
}

struct GestureDiffOpen {
    receipt: gesture_query::GestureDiffOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
    payload: DiffOpenPayload,
}

struct ProvisionalDiffOpen {
    owner: EntityId,
    retained: bool,
    mount: MountReceipt,
}

fn diff_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, retired: bool) -> bool {
    current == Some(owner) && retired
}

fn diff_gesture_popup_allowed(mounted: bool, native: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && !modal && !prompt && !menu
}

fn diff_gesture_popup_current(view: &DiffView, mount: &MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<DiffView>) -> bool {
    let contexts = window.context_stack();
    diff_gesture_popup_allowed(mount.is_current() && mount.matches(&view.receipt) && !view.rehosting
        && view.is_mounted_in(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native),
        window.has_active_dialog(cx) || context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog"),
        window.has_active_prompt(), context_stack_has_primary(&contexts, "PopupMenu"))
}

impl DiffView {
    pub(super) fn apply_preferences(&mut self, config: DiffConfigV1) {
        // The Settings editor owns comparison defaults. Table preferences are
        // updated by the folder table's checked save path.
        let mut config = config;
        config.folder_sort = self.workspace.settings.folder_sort;
        config.folder_column_widths = self.workspace.settings.folder_column_widths;
        self.workspace.settings = config;
    }

    pub(super) fn receipt(&self) -> MountReceipt { self.receipt.clone() }
    pub(super) fn is_mounted_in(&self, host: WindowId, popout: bool) -> bool {
        self.open && self.receipt.is_current() && self.host == host && self.popout == popout
    }
    pub(super) fn close_blocked(&self, cx: &App) -> bool {
        self.dirty() || self.action_blocked(cx)
    }
    pub(super) fn action_blocked(&self, cx: &App) -> bool {
        self.rehosting || self.running.get() || self.folder_table_preferences.pending() || self.picker_pending() || self.composing(cx) || folder::mutation_active()
            || self.binary.values().any(BinaryPresentation::navigation_pending)
            || self.folder_transfer_blocked()
    }
    fn path_subscriptions(paths: &[Entity<InputState>; 2], cx: &mut Context<Self>) -> [Subscription; 2] {
        paths.each_ref().map(|path| {
            cx.subscribe(path, |view: &mut Self, input, event: &InputEvent, cx| {
                if !view.open || !view.receipt.is_current() || !view.paths.iter().any(|p| p.entity_id() == input.entity_id()) { return; }
                if matches!(event, InputEvent::Change) {
                    view.path_draft_revision = view.path_draft_revision.wrapping_add(1);
                    if view.path_request.as_ref().is_some_and(|request| match &request.target {
                        PathTarget::Draft(expected) => *expected != view.path_draft(cx),
                        PathTarget::FileRefresh { .. } => false,
                        PathTarget::FolderRow(_) | PathTarget::FolderRescan(..) => true,
                    }) { view.cancel_paths(); }
                    cx.notify();
                }
            })
        })
    }

    fn replace_host(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.drag_activation = None;
        for comparison in self.comparisons.values_mut() {
            comparison.drag_selection = None;
            comparison.split_drag = None;
        }
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.receipt));
        let texts = self.inputs.each_ref().map(|input| input.read(cx).value().to_string());
        let paths = self.path_draft(cx);
        let find_value = self.find.input.read(cx).value().to_string();
        let find_target = self.find.target;
        self.receipt = self.owner.attach();
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.receipt.clone(); }
        self.mount = remounted_diff(self.mount, self.receipt.generation());
        self.host = host.window_id();
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.popout_focus = cx.focus_handle();
        self.inputs = texts.map(|text| {
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 5));
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            input
        });
        self.paths = paths.map(|text| {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            input
        });
        self._path_subscriptions = Self::path_subscriptions(&self.paths, cx);
        self.find = text_controls::FindInput::new(window, cx);
        self.find.target = find_target;
        self.find.input.update(cx, |input, cx| input.set_value(find_value, window, cx));
        self.rebind_folder_filters(window, cx);
        cx.notify();
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.receipt.is_current().then_some(self.mount)
    }

    fn composing(&self, cx: &App) -> bool {
        self.inputs.iter().any(|v| v.read(cx).has_active_composition())
            || self.paths.iter().any(|v| v.read(cx).has_active_composition())
            || self.find.input.read(cx).has_active_composition()
            || self.folder_filters_composing(cx)
            || self.folder_rules.is_some()
            || self.text_rules.is_some()
            || self.edit_inputs.is_some()
    }

    fn transfer_ready(&self, cx: &App) -> bool {
        diff_transfer_allowed(self.open, self.rehosting, self.receipt.is_current(), self.running.get() || self.binary.values().any(BinaryPresentation::navigation_pending),
            self.picker_pending(), self.composing(cx) || self.folder_transfer_blocked(), folder::mutation_active())
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transfer_ready(cx) || !self.current(window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native.filter(|n| native_window_is_valid(*n) && current_foreground_identity() == Some(n.identity)) else { return; };
        let gesture = hash_dock::Gesture { source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) };
        let target = !self.popout;
        // replace_host rebuilds the controls, so only the source can prove ownership.
        let outgoing_focus = window.focused(cx).filter(|_| target && self.owns_focus(window, cx));
        let receipt = self.receipt.clone();
        self.rehosting = true;
        self.transfer_source = Some((self.host, gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost_with_focus::<DiffView>(
                    target, Some(gesture), receipt, None, None, outgoing_focus, cx,
                );
            });
        }).detach();
        cx.notify();
    }

    fn current(&self, window: &mut Window, cx: &mut App) -> bool {
        let modal = window.has_active_dialog(cx);
        self.root.upgrade().is_some_and(|root| self.current_in_root(root.read(cx), window, cx, modal))
    }

    fn current_in_root(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        !self.rehosting && !root.restart_admission.is_fenced() && self.host_current_in_root(root, window, cx, modal)
    }

    fn host_current_in_root(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.open && self.receipt.is_current()
            && self.host == window.window_handle().window_id() && window.is_window_active()
            && self.native.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                && current_foreground_identity() == Some(native.identity))
            && !window.has_active_prompt() && !modal
            && if self.popout {
                    root.diff_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host && p.native == self.native)
                        && json_utility::native_host_current(&root.root_visibility, root.root_visibility.request_revision.load(Ordering::Acquire), self.native, true)
                } else {
                    root.floating_workspace.is_mounted(KEY, self.mount) && root.floating_workspace_host_is_current()
                        && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }
    }

    pub(super) fn callback_current(&self, mount: MountIdentity, window: &mut Window, cx: &mut App) -> bool {
        diff_callback_current(self.mount, mount, self.current(window, cx))
    }

    pub(super) fn picker_pending(&self) -> bool {
        self.path_picker.is_some() || self.export.pending() || self.save.pending() || self.input_read.pending()
    }

    fn new(
        mount: MountIdentity,
        owner: MountOwner,
        receipt: MountReceipt,
        root: WeakEntity<RootWindow>,
        running: Rc<std::cell::Cell<bool>>,
        activity_center: ActivityCenter,
        settings: DiffConfigV1,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let paths = std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
        let subscriptions = Self::path_subscriptions(&paths, cx);
        Self {
            open: true,
            owner,
            receipt,
            host: window.window_handle().window_id(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transfer_source: None,
            gesture_open: None,
            provisional_open: None,
            mount,
            root,
            running,
            activity_center,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            popout_focus: cx.focus_handle(),
            inputs: std::array::from_fn(|_| {
                cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 5))
            }),
            folder_text_draft: None,
            paths,
            find: text_controls::FindInput::new(window, cx),
            path_request: None,
            path_picker: None,
            export: export::State::default(),
            save: save::State::default(),
            input_read: Default::default(),
            discard: None,
            path_picker_attempt: 0,
            path_draft_revision: 0,
            _path_subscriptions: subscriptions,
            workspace: DiffWorkspace::new(settings),
            pending: None,
            comparisons: HashMap::new(),
            binary: HashMap::new(),
            folders: HashMap::new(),
            folder_table_preferences: Default::default(),
            file_watches: HashMap::new(),
            watching_files: false,
            folder_rules: None,
            text_rules: None,
            edit_inputs: None,
            drag_activation: None,
            folder_operations: Default::default(),
            watching_folders: false,
            error: None,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_open.is_some() {
            if self.rehosting { return; }
            let contexts = window.context_stack();
            let valid = self.popout && self.is_mounted_in(window.window_handle().window_id(), true)
                && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                && !context_stack_has_primary(&contexts, "AlertDialog")
                && self.native.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity))
                && self.root.upgrade().is_some_and(|root| root.update(cx, |root, cx| {
                    self.gesture_open_current(root, cx) && root.diff_source_retained(&self.gesture_open.as_ref().unwrap().source, cx)
                }));
            if !valid { self.rollback_gesture_open(cx); return; }
            let open = self.gesture_open.take().unwrap();
            self.provisional_open = None;
            let bare = open.payload.left.is_none();
            self.open_payload(open.payload, window, cx);
            if !bare { return; }
        }
        if !self.owns_focus(window, cx) {
            if show_text_draft(&self.workspace.current_view.view, self.current_view_id(), self.folder_text_draft) {
                self.inputs[0].focus_handle(cx).focus(window, cx);
            } else {
                self.paths[0].focus_handle(cx).focus(window, cx);
            }
        }
    }

    fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.receipt)
                && root.diff_view.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.receipt) { return; }
        let host = self.host;
        let native = self.native;
        self.open = false;
        self.rehosting = false;
        self.transfer_source = None;
        self.gesture_open = None;
        self.owner.retire();
        let retired = self.receipt.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.diff_view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.receipt)
                });
                if !diff_gesture_restore_current(open.owner, root.diff_view.as_ref().map(|view| view.entity_id()), owns) { return; }
                if !open.retained { root.diff_view = None; }
                if root.diff_host.popup.as_ref().is_some_and(|popup| popup.window.window_id() == host && popup.native == native)
                    && let Some(popup) = root.diff_host.popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.diff_host.retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.diff_host.retiring.retain(|item| item.window.window_id() != retiring.window.window_id()));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
            || (!self.popout && self.popout_focus.is_focused(window))
    }

    pub(super) fn current_view_id(&self) -> u64 {
        self.workspace.current_view.id
    }

    fn binary_busy(&self) -> bool {
        self.binary.values().any(BinaryPresentation::navigation_pending)
    }

    pub(super) fn binary_command(
        &mut self,
        mount: MountIdentity,
        id: u64,
        receipt: diff_binary::CommandReceipt,
        command: diff_binary::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx) || self.action_blocked(cx)
            || self.workspace.current_view.id != id
            || !matches!(self.workspace.current_view.view, DomainView::BinaryCompare(_))
        {
            return;
        }
        let Some(item) = self.binary.get_mut(&id).filter(|item| item.accepts(&receipt)) else {
            return;
        };
        if command == diff_binary::Command::ReloadFiles {
            self.start_paths(PathTarget::FileRefresh {
                id,
                revision: None,
                view: self.workspace.current_view.view.clone(),
            }, cx);
        } else {
            item.start_rebuild(command, id, cx);
        }
    }

    pub(super) fn commit_binary_swap(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.workspace.current_view.id == id && self.binary.contains_key(&id) {
            if let Err(error) = self.swap_path_pair() {
                self.error = Some(error);
            }
            cx.notify();
        }
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        if self.binary_busy() { return; }
        if self.dirty() { return; }
        if self.running.get() || self.picker_pending() || self.text_rules.is_some()
            || self.edit_inputs.is_some() || folder::mutation_active() {
            return;
        }
        let [left, right] = self
            .inputs
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        self.compare_memory_pair(left, right, cx);
    }

    fn compare_memory_pair(&mut self, left: String, right: String, cx: &mut Context<Self>) {
        let settings = self.workspace.settings.clone();
        let (id, model) = match self.workspace.open_memory_text(left, right) {
            Ok(comparison) => comparison,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.folder_text_draft = None;
        self.running.set(true);
        self.pending = Some(id);
        self.error = None;
        let owner = cx.weak_entity();
        let root = self.root.clone();
        let running = self.running.clone();
        cx.spawn(async move |_, cx| {
            let mut model = model;
            while model.recalculating {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                model.poll();
            }
            running.set(false);
            let _ = owner.update(cx, |view, cx| {
                if view.pending == Some(id) && view.workspace.current_view.id == id {
                    view.pending = None;
                    view.comparisons.insert(id, Comparison::new(model, settings));
                    cx.notify();
                }
            });
            let _ = root.update(cx, |root, cx| {
                if let Some(view) = &root.diff_view {
                    view.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn path_draft(&self, cx: &App) -> [String; 2] {
        self.paths
            .each_ref()
            .map(|input| input.read(cx).value().to_string())
    }

    fn cancel_paths(&mut self) {
        if let Some(request) = self.path_request.take() {
            request.cancellation.cancel();
        }
    }

    fn open_payload(
        &mut self,
        payload: DiffOpenPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(left) = payload.left else {
            return;
        };
        if self.binary_busy() || self.dirty() || self.text_rules.is_some() || self.edit_inputs.is_some() || self.input_read.pending() || self.save.pending() || (self.running.get() && self.path_request.is_none()) {
            return;
        }
        self.retire_folder_confirmation();
        self.cancel_paths();
        self.path_picker = None;
        self.export.retire();
        self.save.retire();
        self.input_read.retire();
        self.path_draft_revision = self.path_draft_revision.wrapping_add(1);
        self.folder_rules = None;
        let compare = payload.right.is_some();
        for (input, path) in self
            .paths
            .iter()
            .zip([left, payload.right.unwrap_or_default()])
        {
            input.update(cx, |input, cx| input.set_value(path, window, cx));
        }
        self.paths[1].focus_handle(cx).focus(window, cx);
        if compare {
            self.compare_files(cx);
        }
        cx.notify();
    }

    fn compare_files(&mut self, cx: &mut Context<Self>) {
        if self.dirty() || self.binary_busy() || self.text_rules.is_some() || self.edit_inputs.is_some() { return; }
        if self.running.get() || self.picker_pending() {
            self.error = Some(
                "Wait for the previous comparison to finish, then compare these paths.".into(),
            );
            cx.notify();
            return;
        }
        let paths = self.path_draft(cx);
        if paths.iter().any(|path| path.trim().is_empty()) {
            self.error = Some("Enter both file paths.".into());
            cx.notify();
            return;
        }
        self.start_paths(PathTarget::Draft(paths), cx);
    }

    fn open_folder_row(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if self.running.get() {
            return;
        }
        let Some(source) = self.workspace.folder_child_source(path) else {
            return;
        };
        self.start_paths(PathTarget::FolderRow(source), cx);
    }

    fn start_paths(&mut self, target: PathTarget, cx: &mut Context<Self>) {
        if self.picker_pending() || self.binary_busy() || self.text_rules.is_some() || self.edit_inputs.is_some() { return; }
        if folder::mutation_active() {
            self.error = Some("Wait for the folder operation to finish.".into());
            cx.notify();
            return;
        }
        self.retire_folder_confirmation();
        let cancellation = CancellationToken::default();
        let progress = FolderProgressSlot::default();
        self.path_request = Some(PathRequest {
            target: target.clone(),
            cancellation: cancellation.clone(),
            progress: progress.clone(),
        });
        self.error = None;
        self.running.set(true);
        // A watcher refresh belongs to the original comparison, even after
        // the user has changed the defaults for future comparisons.
        let settings = match &target {
            PathTarget::FileRefresh { id, .. } => self.comparisons.get(id).map(|c| &c.settings),
            _ => None,
        }.unwrap_or(&self.workspace.settings).clone();
        let worker_cancellation = cancellation.clone();
        let worker_progress = progress.clone();
        let activity_center = self.activity_center.clone();
        let task = cx.background_executor().spawn(async move {
            let start_watch = matches!(
                &target,
                PathTarget::Draft(_) | PathTarget::FolderRescan(_, _, _, true)
            );
            let start_file_watch =
                matches!(&target, PathTarget::Draft(_) | PathTarget::FolderRow(_)
                    | PathTarget::FileRefresh { revision: None, .. });
            let prepared = match target {
                PathTarget::Draft(paths) => {
                    PreparedPaths::resolve(paths, &settings, &worker_cancellation)?
                }
                PathTarget::FolderRow(source) => {
                    PreparedPaths::resolve_folder_child(source, &worker_cancellation)?
                }
                PathTarget::FileRefresh { view, .. } => {
                    PreparedPaths::reopen_files(view, &worker_cancellation)?
                }
                PathTarget::FolderRescan(_, state, roots, _) => {
                    let mut prepared = PreparedPaths::from_folder_rescan(*state);
                    if let Some(roots) = roots {
                        prepared.require_folder_roots(roots);
                    }
                    prepared
                }
            };
            load_with_progress(
                prepared,
                settings,
                &worker_cancellation,
                start_watch,
                start_file_watch,
                Some(&activity_center),
                |snapshot| {
                    if let Ok(mut latest) = worker_progress.lock() {
                        *latest = Some(snapshot);
                    }
                },
            )
        });
        self.observe_path_progress(progress, cx);
        let owner = cx.weak_entity();
        let root = self.root.clone();
        let running = self.running.clone();
        cx.spawn(async move |_, cx| {
            let mut result = task.await;
            if let Ok(LoadedPaths {
                comparison: LoadedComparison::Text { model, .. },
                ..
            }) = &mut result
            {
                while model.recalculating {
                    cx.background_executor()
                        .timer(Duration::from_millis(32))
                        .await;
                    model.poll();
                }
            }
            running.set(false);
            let _ = owner.update(cx, |view, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let Some(request) = view.path_request.take() else {
                    return;
                };
                let expected = request.target;
                if matches!(&expected, PathTarget::Draft(paths) if *paths != view.path_draft(cx)) {
                    cx.notify();
                    return;
                }
                if let PathTarget::FileRefresh {
                    id,
                    revision,
                    view: source,
                } = &expected
                    && (view.workspace.current_view.id != *id
                        || &view.workspace.current_view.view != source
                        || revision.is_some_and(|expected| !view.file_watches.get(id).is_some_and(|watch| {
                            !watch.watch.failed() && watch.watch.revision() == expected
                        })))
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(loaded) => view.accept_paths(loaded, expected, cx),
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
            let _ = root.update(cx, |root, cx| {
                if let Some(view) = &root.diff_view {
                    view.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_path(
        &mut self,
        side: DiffSide,
        kind: PathPickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(window, cx) || self.running.get() || self.picker_pending() || self.binary_busy() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let owner_id = cx.entity_id();
        let (admission, owner_is_current) = {
            let root = root.read(cx);
            (
                root.restart_admission.clone(),
                root.diff_view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == owner_id)
                    && self.receipt.is_current(),
            )
        };
        if !owner_is_current {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else {
            self.error = Some("Activate Diff before choosing a file or folder.".into());
            cx.notify();
            return;
        };
        if current_foreground_identity() != Some(native.identity) {
            return;
        }
        let Some(permit) = admission.admit() else {
            return;
        };

        self.path_picker_attempt = self.path_picker_attempt.wrapping_add(1).max(1);
        let request = PathPickerRequest {
            attempt: self.path_picker_attempt,
            mount: self.mount,
            side,
            draft_revision: self.path_draft_revision,
            draft: self.path_draft(cx),
        };
        let attempt = request.attempt;
        self.path_picker = Some(request.clone());
        self.error = None;

        let host = window.window_handle();
        let host_id = host.window_id();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let mount = self.mount;
        let worker_admission = admission.clone();
        let completion_admission = admission.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if worker_admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
            {
                return None;
            }
            match kind {
                PathPickerKind::File => picker.pick_file(),
                PathPickerKind::Folder => picker.pick_folder(),
            }
        });
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await;
            let owner_is_current = root.upgrade().is_some_and(|root| {
                root.read_with(cx, |root, app| {
                    std::sync::Arc::ptr_eq(&root.restart_admission, &completion_admission)
                        && !completion_admission.is_fenced()
                        && root.diff_view
                            .as_ref()
                            .is_some_and(|view| view.entity_id() == owner_id)
                        && root.diff_view.as_ref().is_some_and(|view| view.read(app).mount == mount && view.read(app).receipt.is_current())
                })
            });
            if !owner_is_current {
                let _ = weak.update(cx, |view, cx| {
                    if view.path_picker.as_ref().is_some_and(|request| request.attempt == attempt) {
                        view.path_picker = None;
                        cx.notify();
                    }
                });
                return;
            }
            let Some(view) = weak.upgrade() else {
                return;
            };
            let updated = update_kit_window_content(host, &view, cx, |view, window, cx| {
                let current_draft = view.path_draft(cx);
                let request_is_current = path_picker_request_is_current(
                    &request,
                    view.path_picker.as_ref(),
                    view.mount,
                    view.path_draft_revision,
                    &current_draft,
                    !completion_admission.is_fenced(),
                ) && !view.running.get() && view.current(window, cx)
                    && window.window_handle().window_id() == host_id
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity);
                if view.path_picker.as_ref().is_some_and(|request| request.attempt == attempt) {
                    view.path_picker = None;
                }
                if request_is_current && let Some(path) = selected {
                    let next_draft = path_draft_with_picked_path(current_draft, request.side, &path);
                    let index = diff_side_index(request.side);
                    view.paths[index].update(cx, |input, cx| {
                        input.set_value(next_draft[index].clone(), window, cx);
                    });
                    view.paths[index].focus_handle(cx).focus(window, cx);
                    view.error = None;
                }
                cx.notify();
            });
            if updated.is_err() {
                let _ = view.update(cx, |view, cx| {
                    if view.path_picker.as_ref().is_some_and(|request| request.attempt == attempt) {
                        view.path_picker = None;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn observe_path_progress(&self, progress: FolderProgressSlot, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let mut last = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let latest = progress.try_lock().ok().and_then(|snapshot| *snapshot);
                let live = owner.update(cx, |view, cx| {
                    let live = view
                        .path_request
                        .as_ref()
                        .is_some_and(|request| Arc::ptr_eq(&request.progress, &progress));
                    if live && latest.is_some() && latest != last {
                        cx.notify();
                    }
                    live
                });
                if !matches!(live, Ok(true)) {
                    break;
                }
                last = latest;
            }
        })
        .detach();
    }

    fn path_progress_label(&self) -> Option<String> {
        let request = self.path_request.as_ref()?;
        let snapshot = request.progress.try_lock().ok().and_then(|value| *value);
        Some(match snapshot {
            Some(FolderScanProgress::Scanning { visited, complete }) => {
                let side = |index: usize| {
                    let status = if complete[index] {
                        "complete"
                    } else {
                        "scanning"
                    };
                    format!("{} entries ({status})", visited[index])
                };
                format!("Left: {}  ·  Right: {}", side(0), side(1))
            }
            Some(FolderScanProgress::ComparingContents { checked, remaining }) => {
                format!("Comparing contents: {checked} checked · {remaining} remaining")
            }
            None => "Preparing comparison…".into(),
        })
    }

    fn observe_file_changes(&mut self, cx: &mut Context<Self>) {
        if self.watching_files {
            return;
        }
        self.watching_files = true;
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if !matches!(
                    owner.update(cx, |view, cx| {
                        view.poll_file_changes(cx);
                        view.watching_files = !view.file_watches.is_empty();
                        view.watching_files
                    }),
                    Ok(true)
                ) {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_file_changes(&mut self, cx: &mut Context<Self>) {
        if self.binary_busy() { return; }
        if !self.open || self.rehosting || self.text_rules.is_some() || self.edit_inputs.is_some() || self.picker_pending() || folder::mutation_active() { return; }
        let id = self.workspace.current_view.id;
        let Some(watched) = self.file_watches.get_mut(&id) else {
            return;
        };
        if watched.watch.failed() {
            self.file_watches.remove(&id);
            self.error =
                Some("File watcher stopped. Compare the files again to resume watching.".into());
            cx.notify();
            return;
        }
        let revision = watched.watch.revision();
        if watched.refresh.ready(std::time::Instant::now(), revision) && !self.running.get() {
            watched.refresh.mark_attempted(revision);
            if self.comparisons.contains_key(&id) {
                self.start_text_watch(id, text_watch::WatchAction::Poll, cx);
                return;
            }
            self.start_paths(
                PathTarget::FileRefresh {
                    id,
                    revision: Some(revision),
                    view: self.workspace.current_view.view.clone(),
                },
                cx,
            );
        }
    }

    fn accept_paths(&mut self, loaded: LoadedPaths, target: PathTarget, cx: &mut Context<Self>) {
        let LoadedPaths {
            prepared,
            comparison,
            watch,
            file_watch,
        } = loaded;
        if let LoadedComparison::Text { model, .. } = &comparison
            && let Some(error) = &model.comparison_error
        {
            self.error = Some(error.clone());
            return;
        }
        let roots = prepared.folder_roots().cloned();
        let (id, sources) = match target {
            PathTarget::FileRefresh { id, .. } => {
                match comparison {
                    LoadedComparison::Text { mut model, lines, settings, .. } => {
                        if let Some(current) = self.comparisons.get_mut(&id) {
                            let keep_find = self.find.target.is_some_and(|target|
                                current.control_target(id) == Some(target));
                            current.retain_view_options(&mut model);
                            current.model = *model;
                            current.lines = lines;
                            current.settings = settings;
                            current.viewport.invalidate();
                            if keep_find {
                                self.find.target = current.control_target(id);
                            }
                        }
                    }
                    LoadedComparison::Binary(loaded) => {
                        if let Some(current) = self.binary.get_mut(&id) {
                            current.replace(*loaded);
                            self.install_file_watch(id, file_watch, cx);
                        }
                    }
                    LoadedComparison::Folder(_) => {}
                }
                return;
            }
            PathTarget::FolderRescan(id, ..) => {
                match self.workspace.adopt_folder_rescan(id, prepared) {
                    Ok(()) => {
                        if let LoadedComparison::Folder(rows) = comparison
                            && let Some(presentation) = self.folders.get_mut(&id)
                        {
                            presentation.replace_rows(rows, &self.workspace.current_view.view);
                            if let Some(watch) = watch {
                                presentation.set_watch(watch);
                            }
                        }
                        self.folder_rules = None;
                    }
                    Err(error) => self.error = Some(error),
                }
                return;
            }
            PathTarget::Draft(sources) => {
                self.comparisons.clear();
                self.binary.clear();
                self.folders.clear();
                self.file_watches.clear();
                (self.workspace.adopt_prepared_paths(prepared), sources)
            }
            PathTarget::FolderRow(source) => match self.workspace.adopt_folder_child(prepared) {
                Ok(id) => (id, source.labels()),
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            },
        };
        self.install_file_watch(id, file_watch, cx);
        match comparison {
            LoadedComparison::Text { model, lines, settings, mut watch } => {
                watch.retag(multi_launcher::diff::watch::WatchTag {
                    workspace: self.workspace.workspace_id, view: id,
                    generation: self.workspace.current_job_generation,
                });
                let mut item = Comparison::with_lines(*model, lines, settings);
                item.watch = Some(watch);
                self.comparisons.insert(id, item);
            }
            LoadedComparison::Binary(loaded) => {
                self.binary
                    .insert(id, BinaryPresentation::new(*loaded, sources));
            }
            LoadedComparison::Folder(rows) => {
                self.folders.insert(
                    id,
                    folder::FolderPresentation::new(rows, roots, watch, cx.focus_handle()),
                );
                self.observe_folder_changes(cx);
            }
        }
    }

    fn install_file_watch(&mut self, id: u64, file_watch: Option<Result<FilePairWatch, String>>, cx: &mut Context<Self>) {
        match file_watch {
            Some(Ok(watch)) => {
                self.file_watches.insert(
                    id,
                    WatchedComparison {
                        watch,
                        refresh: Default::default(),
                    },
                );
                self.observe_file_changes(cx);
            }
            Some(Err(error)) => {
                self.error = Some(format!("Unable to watch comparison files: {error}"))
            }
            None => {}
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.binary_busy() { return; }
        if self.dirty() || self.text_rules.is_some() || self.edit_inputs.is_some() || self.workspace.navigation_stack.is_empty() || self.picker_pending()
            || folder::mutation_active() || (self.running.get() && self.path_request.is_none()) {
            return;
        }
        self.leave_comparison(window, cx);
    }

    fn leave_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_rules = None;
        self.edit_inputs = None;
        self.retire_folder_confirmation();
        self.cancel_paths();
        self.folder_rules = None;
        let retired = self.workspace.current_view.id;
        if !self.workspace.back() {
            self.workspace.current_view = DiffWorkspace::new(self.workspace.settings.clone()).current_view;
        }
        if self.pending == Some(retired) {
            self.pending = None;
        }
        self.comparisons.remove(&retired);
        self.binary.remove(&retired);
        self.folders.remove(&retired);
        self.file_watches.remove(&retired);
        let texts = self
            .comparisons
            .get(&self.workspace.current_view.id)
            .filter(|item| item.model.origin == TextCompareOrigin::Memory)
            .map_or(["", ""], |item| {
                [item.model.left.source(), item.model.right.source()]
            });
        for (input, text) in self.inputs.iter().zip(texts) {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.error = None;
        if matches!(&self.workspace.current_view.view, DomainView::FolderCompare(state)
            if !state.left_scan_complete && !state.right_scan_complete && state.model == Default::default())
        {
            self.rescan_folder(self.workspace.current_view.id, cx);
        }
        cx.notify();
    }

    fn text_navigation_target(&self) -> Option<TextNavigationTarget> {
        if self.rehosting || self.folder_rules.is_some() || self.text_rules.is_some() || self.edit_inputs.is_some() || self.running.get()
            || self.pending.is_some() || self.path_request.is_some() || self.picker_pending()
            || !matches!(&self.workspace.current_view.view, DomainView::TextCompare(_))
        {
            return None;
        }
        let id = self.current_view_id();
        self.comparisons.get(&id)?.navigation_target(id)
    }

    fn navigate_text(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        direction: NavigationDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.callback_current(mount, window, cx) || self.composing(cx)
            || self.text_navigation_target() != Some(target)
        {
            return false;
        }
        let Some(comparison) = self.comparisons.get_mut(&target.id) else {
            return false;
        };
        comparison.navigate(direction);
        cx.notify();
        true
    }

    fn render_result(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let id = self.workspace.current_view.id;
        if self.pending == Some(id) {
            return Some(Label::new("Comparing submitted text…").into_any_element());
        }
        if let Some(binary) = self.binary.get(&id) {
            return Some(diff_binary::render(binary, id, self.mount, cx));
        }
        if let (Some(presentation), DomainView::FolderCompare(state)) =
            (self.folders.get(&id), &self.workspace.current_view.view)
        {
            return Some(folder::render(self, presentation, state, id, cx));
        }
        self.render_text_result(id, cx)
    }

    #[inline(never)]
    fn render_text_result(&self, id: u64, cx: &Context<Self>) -> Option<AnyElement> {
        let comparison = self.comparisons.get(&id)?;
        let model = &comparison.model;
        if model.recalculating {
            return Some(Label::new("Updating comparison…").into_any_element());
        }
        if let Some(error) = &model.comparison_error {
            return Some(Label::new(error.clone()).into_any_element());
        }
        let result = model.comparison.as_ref()?;
        let summary = if let Some((number, count)) = model.current_row
            .and_then(|row| result.difference_number(row, false))
        {
            format!("Difference {number} of {count}")
        } else if result.raw_equal {
            "Submitted text is identical.".to_owned()
        } else if result.equal_under_rules {
            "The original text differs but matches under the comparison rules.".to_owned()
        } else {
            let count = result.navigation.all_difference_rows.len();
            let unit = if count == 1 { "row" } else { "rows" };
            format!("{count} changed {unit} in submitted text")
        };
        let rows = comparison.viewport.rows(
            id, comparison.projected_rows(), model.wrap, model.scroll.sync_vertical,
            model.splitter, comparison.control_target(id), self.mount, cx,
        );
        let sources = match &self.workspace.current_view.view {
            DomainView::TextCompare(state) if state.origin == TextCompareOrigin::FileBacked => {
                Some(
                    Label::new(format!(
                        "Left: {}   |   Right: {}",
                        state
                            .left
                            .as_ref()
                            .map_or_else(|| "Absent".into(), |path| path.display().to_string()),
                        state
                            .right
                            .as_ref()
                            .map_or_else(|| "Absent".into(), |path| path.display().to_string()),
                    ))
                    .id("diff-compared-paths")
                    .truncate(),
                )
            }
            _ => None,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .children(sources)
                .children(self.render_text_find(cx))
                .child(Label::new(summary))
                .children(self.render_text_surface_status(id, cx))
                .children(model.annotation_notice.clone().map(|notice| {
                    Label::new(notice).id("diff-text-annotation-notice")
                }))
                .children(model.projection_notice.clone().map(|notice| {
                    Label::new(notice).id("diff-text-projection-notice")
                }))
                .children(self.render_text_overview(id, cx))
                .child(rows)
                .children(self.render_text_details(id, cx))
                .into_any_element(),
        )
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mount = self.mount;
        let target = self.text_navigation_target();
        let control_target = self.text_control_target();
        let content = if self.folder_transfer_blocked() {
            folder::render_operation_review(self, cx)
        } else if self.edit_inputs.is_some() {
            self.render_edit_inputs(cx)
        } else if self.text_rules.is_some() {
            text_rules::render(self, cx)
        } else if self.folder_rules.is_some() {
            folder_rules::render(self, cx)
        } else {
            self.render_main(cx)
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .p_2()
            .track_focus(&self.focus)
            .key_context("DiffPane")
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if view.folder_transfer_blocked() || view.text_rules.is_some() || view.edit_inputs.is_some() { return; }
                if compare_paths_key(&event.keystroke.key, event.keystroke.modifiers, event.is_held)
                    && !window.default_prevented()
                    && view.folder_rules.is_none()
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    && view.focus.contains_focused(window, cx)
                    && !view.close_blocked(cx)
                    && view.callback_current(mount, window, cx)
                {
                    view.compare_files(cx);
                    cx.stop_propagation();
                    return;
                }
                if view.handle_text_edit_key(mount, event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if view.handle_text_surface_key(mount, event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "f"
                    && event.keystroke.modifiers == (Modifiers { control: true, ..Default::default() })
                    && let Some(target) = control_target
                    && view.open_text_find(mount, target, window, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if back_key(&event.keystroke.key, event.keystroke.modifiers, event.is_held)
                    && !view.workspace.navigation_stack.is_empty()
                    && view.folder_rules.is_none() && !view.close_blocked(cx)
                    && view.callback_current(mount, window, cx)
                {
                    view.back(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if let Some(target) = target
                    && let Some(direction) = text_navigation_key(
                        event.keystroke.key.as_str(), event.keystroke.modifiers,
                    )
                    && view.navigate_text(mount, target, direction, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .when(self.popout, |body| body.child(
                Button::new("diff-popup-dock").label("Dock").disabled(self.rehosting)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.callback_current(mount, window, cx) { view.request_rehost(window, cx); }
                    }))
            ))
            .child(content)
    }
}

impl DiffView {
    #[inline(never)]
    fn render_main(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let target = self.text_navigation_target();
        let view_id = self.current_view_id();
        let folder_active = matches!(&self.workspace.current_view.view, DomainView::FolderCompare(_));
        let show_draft = show_text_draft(&self.workspace.current_view.view, view_id, self.folder_text_draft);
        let paths = self.render_path_draft(cx);
        let controls = self.render_text_controls(cx);
        let navigation = [
            ("Previous (F7)", NavigationDirection::Previous),
            ("Next (F8)", NavigationDirection::Next),
        ].into_iter().enumerate().map(|(index, (label, direction))| {
            Button::new(("diff-text-nav", index))
                .label(label)
                .small()
                .tab_stop(true)
                .disabled(target.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(target) = target {
                        view.navigate_text(mount, target, direction, window, cx);
                    }
                }))
        });
        let inputs = div().flex().gap_2().children(
            ["Left text draft", "Right text draft"]
                .into_iter()
                .zip(&self.inputs)
                .map(|(label, input)| {
                    div()
                        .id(label)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(Label::new(label).id("diff-input-label"))
                        .child(Textarea::new(input).aria_label(label).tab_index(0))
                }),
        );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap_2()
            .child(paths)
            .when(show_draft, |body| body.child(inputs))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("diff-compare-text")
                            .label(if show_draft { "Compare Text" } else { "Compare Text…" })
                            .tab_stop(true)
                            .disabled(self.running.get() || self.picker_pending() || self.dirty())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.callback_current(mount, window, cx) || view.current_view_id() != view_id { return; }
                                if !show_draft {
                                    if matches!(&view.workspace.current_view.view, DomainView::FolderCompare(_))
                                        && !view.action_blocked(cx) && !view.dirty() {
                                        view.folder_text_draft = Some(view_id);
                                        view.inputs[0].focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    }
                                } else if !folder_active || view.folder_text_draft == Some(view_id) {
                                    view.compare(cx);
                                }
                            })),
                    )
                    .children((folder_active && show_draft).then(|| {
                        Button::new("diff-cancel-text-draft")
                            .label("Cancel text input")
                            .tab_stop(true)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.callback_current(mount, window, cx)
                                    && view.current_view_id() == view_id && view.folder_text_draft == Some(view_id)
                                    && !view.composing(cx) {
                                    view.folder_text_draft = None;
                                    view.focus.focus(window, cx);
                                    cx.notify();
                                }
                            }))
                    }))
                    .child(
                        Button::new("diff-back")
                            .label("Back")
                            .tooltip("Back (Alt+Left)")
                            .tab_stop(true)
                            .disabled(self.workspace.navigation_stack.is_empty() || self.picker_pending() || self.dirty())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.callback_current(mount, window, cx) { view.back(window, cx); }
                            })),
                    )
                    .items_center().flex_wrap()
                    .when(self.comparisons.contains_key(&self.current_view_id()), |bar| {
                        bar.children(navigation).children(controls)
                            .children(self.render_text_edit(cx))
                            .children(self.render_comparison_actions(cx))
                    })
                    .children(self.render_export(cx))
                    .children(self.render_save(cx)),
            )
            .children(self.render_text_conflicts(cx))
            .children(self.render_discard(cx))
            .children(
                self.error
                    .clone()
                    .map(|error| Label::new(error).id("diff-comparison-error")),
            )
            .children(
                (self.running.get() && self.pending.is_none() && self.path_request.is_none())
                    .then(|| Label::new("Waiting for the previous comparison to stop…")),
            )
            .children(self.render_result(cx))
            .into_any_element()
    }
}

impl DiffView {
    #[inline(never)]
    fn render_path_draft(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.entity().downgrade();
        let mount = self.mount;
        let picker_pending = self.picker_pending();
        let compact = matches!(&self.workspace.current_view.view, DomainView::FolderCompare(_));
        let fields = div().flex().gap_2().children(
                    [
                        (
                            "Left file or folder path",
                            &self.paths[0],
                            DiffSide::Left,
                            "left",
                        ),
                        (
                            "Right file or folder path",
                            &self.paths[1],
                            DiffSide::Right,
                            "right",
                        ),
                    ]
                        .into_iter()
                        .map(|(label, input, side, identity)| {
                            let menu_owner = owner.clone();
                            let browse = Button::new(SharedString::from(format!(
                                "diff-browse-{identity}"
                            )))
                            .label("Browse ▾")
                            .accessibility_label(format!("Browse {identity} path"))
                            .tab_stop(true)
                            .disabled(self.running.get() || picker_pending || self.binary_busy())
                            .dropdown_menu(move |mut menu, _, _| {
                                let file_owner = menu_owner.clone();
                                let folder_owner = menu_owner.clone();
                                let file_mount = mount;
                                let folder_mount = mount;
                                menu = menu.item(PopupMenuItem::new("Select File…").on_click(
                                    move |_, window, app| {
                                        let _ = file_owner.update(app, |view, cx| {
                                            if view.callback_current(file_mount, window, cx) {
                                                view.choose_path(
                                                    side,
                                                    PathPickerKind::File,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        });
                                    },
                                ));
                                menu.item(PopupMenuItem::new("Select Folder…").on_click(
                                    move |_, window, app| {
                                        let _ = folder_owner.update(app, |view, cx| {
                                            if view.callback_current(folder_mount, window, cx) {
                                                view.choose_path(
                                                    side,
                                                    PathPickerKind::Folder,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        });
                                    },
                                ))
                            });
                            div()
                                .id(SharedString::from(format!("diff-path-{identity}")))
                                .flex()
                                .flex_col()
                                .when(compact, |field| field.flex_row().items_center())
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(Label::new(if compact { if identity == "left" { "Left" } else { "Right" } } else { label }).id(SharedString::from(format!(
                                    "diff-path-label-{identity}"
                                ))))
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .gap_2()
                                        .child(
                                            Input::new(input)
                                                .aria_label(label)
                                                .tab_index(0)
                                                .flex_1()
                                                .min_w(px(0.0)),
                                        )
                                        .child(browse),
                                )
                        }),
                ).into_any_element();
        let actions = div()
                    .flex()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        Button::new("diff-compare-files")
                            .label("Compare files")
                            .tab_stop(true)
                            .disabled(self.running.get() || self.picker_pending() || self.dirty())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.callback_current(mount, window, cx) { view.compare_files(cx); }
                            })),
                    )
                    .children(self.path_request.is_some().then(|| {
                        Button::new("diff-cancel-paths")
                            .label("Cancel file comparison")
                            .tab_stop(true)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.callback_current(mount, window, cx) { return; }
                                view.cancel_paths();
                                cx.notify();
                            }))
                    }))
                    .into_any_element();
        let layout = if compact {
            div().flex().items_center().gap_2()
                .child(div().flex_1().min_w(px(0.0)).child(fields)).child(actions)
        } else {
            div().flex().flex_col().gap_2().child(fields).child(actions)
        };
        layout
            .children(
                self.path_progress_label()
                    .map(|progress| Label::new(progress).id("diff-path-progress")),
            )
            .children(
                self.path_picker
                    .as_ref()
                    .map(|_| Label::new("Choose a file or folder…").id("diff-path-picker-progress")),
            )
            .into_any_element()
    }
}

impl Drop for DiffView {
    fn drop(&mut self) {
        self.cancel_paths();
    }
}

impl HostedUtility for DiffView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::Diff;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "diff";
    const TITLE: &'static str = "Diff";
    const INITIAL: (f32, f32) = (880., 610.);
    const MINIMUM: (f32, f32) = (440., 350.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.diff_view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.diff_host.popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.diff_host.popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.diff_host.retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.diff_view.clone() { view.update(cx, |view, cx| { view.error = message; cx.notify(); }); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(KEY); }
        else { root.sync_diff_mount(cx); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.diff_view.as_ref().is_some_and(|view| destination.matches(&view.read(cx).receipt)) && root.sync_diff_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_diff_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.diff_host.owner.retire();
        if let Some(popup) = root.diff_host.popup.take() {
            root.diff_host.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
        if let Some(view) = &root.diff_view { view.update(cx, |view, cx| view.shutdown(cx)); }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.open }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popout)| !modal && !window.has_active_prompt()
            && !self.composing(cx) && !self.running.get() && !folder::mutation_active()
            && host == window.window_handle().window_id() && checked_native_window(window).ok().flatten() == Some(gesture.source)
            && current_foreground_identity() == Some(gesture.source.identity)
            && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
            && !root.restart_admission.is_fenced()
            && self.gesture_open_current(root, cx)
            && self.gesture_open.as_ref().is_none_or(|open| open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|root_host| root_host.window_id() == host)
                && open.source.host.window_id() == host && open.source.focus.is_focused(window) && window.is_window_active()
                && !root.root_menu_or_dialog_open(&window.context_stack())
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)))
    }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.open && self.popout && self.rehosting && self.receipt.is_current()
            && self.gesture_open_current(root, cx)
            && root.diff_host.popup.as_ref().is_some_and(|p| p.window.window_id() == self.host && p.native == self.native)
            && self.native.is_some_and(|n| native_window_is_valid(n) && current_foreground_identity() == Some(n.identity))
    }
    fn close_blocked(&self, cx: &App) -> bool {
        DiffView::close_blocked(self, cx)
    }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.diff_view.as_ref().is_some_and(|v| { let v = v.read(cx); v.open && v.popout && v.host == id && v.receipt.is_current() })
            && root.diff_host.popup.as_ref().is_some_and(|p| p.window.window_id() == id && p.native == native)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.root.upgrade().is_none() }
    fn receipt(&self) -> MountReceipt { self.receipt.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.open && self.receipt.is_current() && self.host == id && self.popout == popout }
    fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_host(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.transfer_source = None; }
        if !value && !self.popout && self.provisional_open.is_some() { self.rollback_gesture_open(cx); }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { self.error = value; }
    fn set_geometry_error(&mut self, value: Option<String>) { self.error = value; }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { DiffView::focus(self, window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.owner.retire();
        self.cancel_paths();
        self.retire_folder_confirmation();
        self.path_picker = None;
        self.export.retire();
        self.save.retire();
        self.input_read.retire();
        self.edit_inputs = None;
        self.drag_activation = None;
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool { false }
}

impl RootWindow {
    #[cfg(windows)]
    pub(super) fn open_gesture_diff(&mut self, payload: DiffOpenPayload, receipt: gesture_query::GestureDiffOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.matches_payload(&payload) || !receipt.current(self, cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx) || self.diff_host.blocks_close()
            || folder::mutation_active() { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let existing = self.diff_view.clone();
        if let Some(popup) = &self.diff_host.popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if !state.transfer_ready(cx) || !state.is_mounted_in(popup.window.window_id(), true)
                || state.native != Some(target) || !checked_hash_popup_visible(target) { return; }
            let mount = state.receipt();
            let popup_window = popup.window;
            let owner = view.entity_id();
            if !receipt.current(self, cx) { return; }
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let live_mount = mount.clone();
            let origin = source.clone();
            let _ = self.reveal_hosted_popup_if_with_guard::<DiffView>(window, cx, true, None,
                move |root, app| {
                    receipt.current(root, app) && root.native_window == Some(origin.native)
                        && json_utility::native_host_current(&root.root_visibility, origin.revision, Some(origin.native), false)
                        && root.diff_view.as_ref().is_some_and(|view| {
                            let state = view.read(app);
                            view.entity_id() == owner && state.transfer_ready(app) && state.is_mounted_in(popup_window.window_id(), true)
                            && state.native == Some(target) && live_mount.matches(&state.receipt())
                        })
                        && root.diff_host.popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == popup_window.window_id() && popup.native == Some(target)
                        })
                },
                move |view, window, cx| {
                    if diff_gesture_popup_current(view, &mount, target, window, cx) && view.transfer_ready(cx) {
                        let bare = payload.left.is_none();
                        view.open_payload(payload, window, cx);
                        if bare { view.focus(window, cx); }
                    }
                });
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.gesture_open.is_some() || (view.open && (!view.transfer_ready(cx)
                || !view.is_mounted_in(window.window_handle().window_id(), false) || !self.floating_workspace.is_mounted(KEY, view.mount)))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        let fresh = existing.as_ref().is_none_or(|view| !view.read(cx).open);
        let popout = fresh && UtilityToolKey::parse("diff").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if !popout {
            let mount = if existing.is_some() { self.attach_retained_diff(window, cx) } else {
                let owner = self.diff_host.owner.clone();
                let receipt = owner.attach();
                let mount = MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() };
                let root = cx.weak_entity();
                let running = self.diff_running.clone();
                self.diff_view = Some(cx.new(|cx| DiffView::new(mount, owner, receipt, root, running,
                    self.activity_center.clone(), self.diff_preferences.clone(), window, cx)));
                self.floating_workspace.mount(KEY, mount);
                Some(mount)
            };
            let Some(mount) = mount else { return; };
            self.raise_floating_workspace_window(KEY, mount, window, cx);
            if let Some(view) = &self.diff_view { view.update(cx, |view, cx| view.open_payload(payload, window, cx)); }
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let retained = existing.is_some();
        let view = if let Some(view) = existing { view } else {
            let owner = self.diff_host.owner.clone();
            let mount_receipt = owner.attach();
            let mount = MountIdentity { generation: mount_receipt.generation(), session_epoch: mount_receipt.owner_identity() };
            let root = cx.weak_entity();
            let running = self.diff_running.clone();
            cx.new(|cx| DiffView::new(mount, owner, mount_receipt, root, running,
                self.activity_center.clone(), self.diff_preferences.clone(), window, cx))
        };
        let mount = view.update(cx, |view, cx| {
            if retained { view.replace_host(source.host, Some(native), window, cx); }
            view.open = true;
            view.popout = false;
            view.rehosting = true;
            view.transfer_source = Some((window.window_handle().window_id(), hash_dock::Gesture {
                source: native, foreground_authorized: true, visibility_revision: source.revision }, false));
            view.provisional_open = Some(ProvisionalDiffOpen { owner: cx.entity().entity_id(), retained, mount: view.receipt.clone() });
            view.gesture_open = Some(GestureDiffOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard, payload });
            view.receipt.clone()
        });
        self.diff_view = Some(view.clone());
        // The caller still leases the root Window. Recheck the cold source
        // through its handle only after that lease ends.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.diff_host.popup.is_none() && !root.diff_host.blocks_close()
                    && root.diff_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let state = view.read(app);
                        state.rehosting && state.is_mounted_in(source.host.window_id(), false) && state.native == Some(source.native)
                            && mount.matches(&state.receipt)
                            && state.provisional_open.as_ref().is_some_and(|open| open.owner == view.entity_id() && open.mount.matches(&mount))
                            && state.gesture_open.is_some() && state.transfer_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<DiffView>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.receipt) && !view.popout
                        && view.provisional_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !view.rehosting) {
                        view.rehosting = false;
                        view.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn diff_membership_enabled(&self) -> bool {
        let effective = super::plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(), self.plugin_membership_pending,
        );
        effective.as_deref().is_none_or(|plugins| plugins.contains("diff"))
    }

    pub(super) fn diff_membership_blocked(&self, cx: &App) -> bool {
        self.diff_blocks_root_close(cx)
            || self.diff_host.popup.is_some()
            || self.diff_view.as_ref().is_some_and(|view| view.read(cx).open)
    }

    pub(super) fn sync_diff_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.diff_view.as_ref()?.read(cx);
        if !view.open || view.popout { return None; }
        let mount = view.mount()?;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((16., 16.)));
        }
        Some(mount)
    }

    pub(super) fn focus_diff(&self, resize: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.diff_view {
            view.update(cx, |view, cx| {
                if resize { view.resize_focus.focus(window, cx); } else { view.focus(window, cx); }
            });
        }
    }

    pub(super) fn activity_diff_receipt(&self, cx: &App) -> Option<ActivityDiffReceipt> {
        if self.plugin_membership_uncertain
            || !self.diff_membership_enabled()
            || self.restart_admission.is_fenced()
        {
            return None;
        }
        let Some(view) = self.diff_view.as_ref().map(|view| view.read(cx)) else {
            return (self.diff_host.popup.is_none() && !self.diff_host.blocks_close()
                && !self.diff_running.get()).then_some(ActivityDiffReceipt::Cold);
        };
        if view.rehosting || view.provisional_open.is_some() || view.gesture_open.is_some()
            || if view.open {
                !view.receipt.is_current() || if view.popout {
                    !self.diff_host.popup.as_ref().is_some_and(|p| p.window.window_id() == view.host && p.native == view.native)
                } else { !self.floating_workspace.is_mounted(KEY, view.mount) }
            } else {
                self.diff_host.popup.is_some() || self.diff_host.blocks_close() || view.action_blocked(cx)
            }
        {
            return None;
        }
        let (session, id) = retained_diff_receipt(view.mount, &view.workspace);
        Some(ActivityDiffReceipt::Retained(session, id))
    }

    fn attach_retained_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.diff_view.clone()?;
        let old = view.read(cx).mount;
        if view.read(cx).open && self.floating_workspace.is_mounted(KEY, old) {
            return Some(old);
        }
        let native = checked_native_window(window).ok().flatten();
        view.update(cx, |view, cx| {
            // An explicit new mount supersedes any provisional cold opener.
            view.gesture_open = None;
            view.provisional_open = None;
            view.rehosting = false;
            view.transfer_source = None;
            view.replace_host(window.window_handle(), native, window, cx);
            view.popout = false;
            view.open = true;
            cx.notify();
        });
        let mount = view.read(cx).mount;
        self.floating_workspace.mount(KEY, mount);
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        Some(mount)
    }

    pub(super) fn reveal_activity_diff(&mut self, receipt: ActivityDiffReceipt, key: multi_launcher::activity::ActivityKey,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.activity_diff_receipt(cx) != Some(receipt)
            || !self.activity_center.snapshot().rows.iter().any(|row| row.key == key) {
            return;
        }
        if self.diff_host.popup.is_some() {
            self.reveal_hosted_popup_if::<DiffView>(window, cx,
                move |root, cx| root.activity_diff_receipt(cx) == Some(receipt)
                    && root.activity_center.snapshot().rows.iter().any(|row| row.key == key),
                |view, window, cx| view.focus(window, cx));
            return;
        }
        match receipt {
            ActivityDiffReceipt::Cold => {
                // There is no retained workspace. An empty payload opens the default
                // workspace and open_payload returns before changing any inputs.
                self.open_diff_view(DiffOpenPayload { left: None, right: None }, window, cx);
            }
            ActivityDiffReceipt::Retained(..) => {
                if let Some(mount) = self.attach_retained_diff(window, cx) {
                    self.raise_floating_workspace_window(KEY, mount, window, cx);
                    cx.notify();
                }
            }
        }
    }

    #[inline(never)]
    pub(super) fn open_diff_view(
        &mut self,
        payload: DiffOpenPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.diff_membership_enabled() || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
        {
            return;
        }
        if self.diff_host.popup.is_some() {
            self.reveal_hosted_popup_if::<DiffView>(window, cx, |_, _| true,
                move |view, window, cx| view.open_payload(payload, window, cx));
            return;
        }
        if self.diff_host.blocks_close() { return; }
        let fresh = self.diff_view.as_ref().is_none_or(|view| !view.read(cx).open);
        let mount = if self.diff_view.is_some() {
            let Some(mount) = self.attach_retained_diff(window, cx) else { return; };
            mount
        } else {
            let owner = self.diff_host.owner.clone();
            let receipt = owner.attach();
            let mount = MountIdentity { generation: receipt.generation(), session_epoch: receipt.owner_identity() };
            let root = cx.weak_entity();
            let running = self.diff_running.clone();
            self.diff_view = Some(cx.new(|cx| DiffView::new(mount, owner, receipt, root, running,
                self.activity_center.clone(), self.diff_preferences.clone(), window, cx)));
            self.floating_workspace.mount(KEY, mount);
            mount
        };
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        if let Some(view) = &self.diff_view {
            view.update(cx, |view, cx| view.open_payload(payload, window, cx));
            if fresh && UtilityToolKey::parse("diff").ok().is_some_and(|key|
                self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout))
            {
                let weak = view.downgrade();
                window.defer(cx, move |window, app| { let _ = weak.update(app, |view, cx| view.request_rehost(window, cx)); });
            }
        }
        cx.notify();
    }

    fn close_diff_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if folder::mutation_active() || self.diff_view.as_ref().is_some_and(|view| view.read(cx).picker_pending()) { return; }
        if self.diff_view.as_ref().is_some_and(|view| view.read(cx).close_blocked(cx)) { return; }
        if let Some(view) = &self.diff_view {
            view.update(cx, |view, cx| {
                view.open = false;
                view.owner.retire();
                view.cancel_paths();
                view.retire_folder_confirmation();
                view.path_picker = None;
                view.export.retire();
                view.save.retire();
                view.input_read.retire();
                view.edit_inputs = None;
                view.drag_activation = None;
                cx.notify();
            });
        }
        self.floating_workspace.retire(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_diff_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let modal = window.has_active_dialog(cx);
        let Some(view) = self.diff_view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !view.host_current_in_root(self, window, cx, modal)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let review = view.folder_review();
        let action = diff_escape_action(held, view.folder_rules.is_some() || view.text_rules.is_some() || view.edit_inputs.is_some(),
            self.restart_admission.is_fenced() || view.close_blocked(cx), view.popout);
        if !held {
            self.pane_escape_latched = true;
            match action {
                DiffEscape::Consume => {
                    if let Some(review) = review && let Some(view) = self.diff_view.as_ref() {
                        view.update(cx, |view, cx| view.cancel_folder_review(review, window, cx));
                    }
                }
                DiffEscape::CancelRules => {
                    if let Some(view) = self.diff_view.as_ref() {
                        view.update(cx, |view, cx| {
                            if view.edit_inputs.is_some() {
                                view.cancel_edit_inputs(window, cx);
                            } else if view.text_rules.is_some() {
                                view.cancel_text_rules(window, cx);
                            } else {
                                view.cancel_folder_rules(window, cx);
                            }
                        });
                    }
                }
                DiffEscape::ClosePopup => {
                    self.drain_host_geometry::<DiffView>(cx, false);
                    window.remove_window();
                }
                DiffEscape::CloseAttached => self.close_diff_view(mount, window, cx),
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
    let mount = root.sync_diff_mount(cx)?;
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
    let view = root.diff_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("diff-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Diff").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(Button::new("diff-popout").label("Pop Out").disabled(!view.read(cx).transfer_ready(cx))
            .track_focus(&view.read(cx).popout_focus)
            .on_click({
                let weak = view.downgrade();
                move |_, window, app| { let _ = weak.update(app, |view, cx| {
                    if view.callback_current(mount, window, cx) { view.request_rehost(window, cx); }
                }); }
            }))
        .child(
            Button::new("diff-close")
                .label("×")
                .accessibility_label("Close Diff")
                .tab_stop(false)
                .on_click(
                    cx.listener(move |root, _, window, cx| root.close_diff_view(mount, window, cx)),
                ),
        );
    let grip = div()
        .id("diff-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Diff")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("DiffPane")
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
            "diff-floating-frame".into(),
            "Diff",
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
