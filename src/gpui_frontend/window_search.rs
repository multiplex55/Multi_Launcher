//! Scoped stock Window Switch search and exact result receipts.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow, WindowSwitchCatalog};
use multi_launcher::universal_actions::{ActionSafety, ActionSurface, ActionTarget, UniversalAction, action_ids};

#[derive(Clone, Copy)]
pub(super) enum SheetRole {
    Execute,
    Secondary,
}

#[derive(Clone)]
pub(super) enum WindowInvocation {
    Search,
    ActionSheet(SheetRole, Arc<AtomicBool>, Arc<external_launch::EffectGate>),
}

impl WindowInvocation {
    pub(super) fn sheet(role: SheetRole) -> Self {
        Self::ActionSheet(role, Arc::new(AtomicBool::new(true)), Arc::default())
    }

    pub(super) fn focus_lease(&self) -> Option<&Arc<AtomicBool>> {
        match self {
            Self::Search => None,
            Self::ActionSheet(_, lease, _) => Some(lease),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct SheetWindow {
    generation: u64,
    index: usize,
    epoch: u64,
    owner: Arc<AtomicU64>,
    row: WindowOperationRow,
}

/// A context choice remains bound to the clicked row and its publication owner.
#[derive(Clone, Debug)]
pub(super) struct ContextTarget {
    sheet: SheetWindow,
    choice: UniversalAction,
    serial: u64,
}

impl PartialEq for ContextTarget {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial && self.sheet.generation == other.sheet.generation && self.sheet.index == other.sheet.index
            && self.sheet.epoch == other.sheet.epoch && Arc::ptr_eq(&self.sheet.owner, &other.sheet.owner)
            && self.sheet.row == other.sheet.row && self.choice == other.choice
    }
}

impl Eq for ContextTarget {}

impl ContextTarget {
    fn new(sheet: SheetWindow, choice: &UniversalAction, serial: u64) -> Option<Self> {
        if !choice.is_available() || !choice.effective_presentation(ActionSurface::ContextMenu).visible
            || (choice.id != action_ids::WINDOW_ACTIVATE && choice.id != action_ids::WINDOW_CLOSE)
            || sheet.operation(choice).is_none()
        {
            return None;
        }
        Some(Self { sheet, choice: choice.clone(), serial })
    }

    fn closes(&self) -> bool {
        self.sheet.operation(&self.choice) == Some(WindowOperation::Close)
    }
}

fn context_review_blocks_repeat(key: &str, held: bool) -> bool {
    held && matches!(key, "enter" | "space" | "escape")
}

struct RefreshSelection {
    result: LauncherSearchResult,
    window: Option<WindowOperationRow>,
}

// Window action wires contain only an HWND. Capture the complete published
// row before retirement so a reused handle cannot inherit selection.
fn capture_refresh_selection(
    index: usize,
    results: &[LauncherSearchResult],
    windows: Option<&HashMap<usize, WindowOperationRow>>,
) -> Option<RefreshSelection> {
    let result = results.get(index)?;
    if results.iter().filter(|candidate| *candidate == result).count() != 1 { return None; }
    let window = if matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows") {
        let windows = windows?;
        let row = windows.get(&index)?;
        if !row_matches_action(row, &result.action)
            || windows.values().filter(|candidate| candidate.action == row.action).count() != 1
        { return None; }
        Some(row.clone())
    } else {
        None
    };
    Some(RefreshSelection { result: result.clone(), window })
}

// Restore focus only for a unique, unchanged result and its exact native row.
fn retained_refresh_selection(
    selected: Option<&RefreshSelection>,
    results: &[LauncherSearchResult],
    windows: &HashMap<usize, WindowOperationRow>,
    automated: bool,
) -> Option<usize> {
    if automated { return None; }
    let selected = selected?;
    let mut matches = results.iter().enumerate().filter(|(_, result)| **result == selected.result);
    let (index, _) = matches.next()?;
    if matches.next().is_some() { return None; }
    if let Some(expected) = &selected.window {
        let actual = windows.get(&index)?;
        if actual != expected || windows.values().filter(|candidate| candidate.action == actual.action).count() != 1 {
            return None;
        }
    }
    Some(index)
}

impl SheetWindow {
    // Keep disabled registry choices visible when the pin store is read-only.
    // Dispatch separately checks availability and the current publication.
    pub(super) fn matches_pin_choice(&self, choice: &UniversalAction, query: &str, pinned: bool) -> bool {
        let ActionTarget::Window { hwnd } = &choice.target else { return false };
        if choice.safety != ActionSafety::Normal
            || usize::try_from(*hwnd).ok() != Some(self.row.identity.native.hwnd)
        {
            return false;
        }
        let UniversalActionOperation::UiIntent(intent) = &choice.operation else { return false };
        match intent {
            UniversalUiIntent::PinResult { action, query: issued } =>
                !pinned && choice.id == action_ids::RESULT_PIN && action == &self.row.action && issued == query,
            UniversalUiIntent::ReplacePin { action, query: issued } =>
                pinned && choice.id == action_ids::RESULT_REPLACE_PIN && action == &self.row.action && issued == query,
            UniversalUiIntent::UnpinResult { action } =>
                pinned && choice.id == action_ids::RESULT_UNPIN && action == &self.row.action,
            UniversalUiIntent::RecomputePins => choice.id == action_ids::RESULT_RECOMPUTE_PINS,
            _ => false,
        }
    }

    pub(super) fn admits(&self, choice: &UniversalAction) -> bool {
        self.operation(choice).is_some()
    }

    pub(super) fn admits_secondary_close(&self, choice: &UniversalAction) -> bool {
        choice.id == action_ids::WINDOW_CLOSE && self.operation(choice) == Some(WindowOperation::Close)
    }

    fn operation(&self, choice: &UniversalAction) -> Option<WindowOperation> {
        use multi_launcher::commands::SystemCommand;
        if let UniversalActionOperation::InvokePrimary(action) = &choice.operation {
            let ActionTarget::Window { hwnd } = &choice.target else { return None };
            return (choice.id == action_ids::RESULT_EXECUTE
                && choice.is_available()
                && choice.safety == ActionSafety::Normal
                && usize::try_from(*hwnd).ok() == Some(self.row.identity.native.hwnd)
                && row_matches_action(&self.row, action))
                .then_some(self.row.operation);
        }
        let UniversalActionOperation::Command {
            command: Command::System(command),
            original_action,
        } = &choice.operation else { return None };
        let (operation, hwnd) = match command {
            SystemCommand::WindowSwitch(hwnd) if choice.id == action_ids::WINDOW_ACTIVATE
                && choice.safety == ActionSafety::Normal => (WindowOperation::Switch, hwnd),
            SystemCommand::WindowClose(hwnd) if choice.id == action_ids::WINDOW_CLOSE
                && choice.safety == ActionSafety::Destructive => (WindowOperation::Close, hwnd),
            _ => return None,
        };
        (choice.is_available()
            && choice.target == (ActionTarget::Window { hwnd: *hwnd })
            && usize::try_from(*hwnd).ok() == Some(self.row.identity.native.hwnd)
            && original_action == &self.row.action).then_some(operation)
    }

    fn dispatch_row(&self, choice: &UniversalAction) -> Option<WindowOperationRow> {
        let mut row = self.row.clone();
        row.operation = self.operation(choice)?;
        if choice.id == action_ids::WINDOW_ACTIVATE || choice.id == action_ids::WINDOW_CLOSE {
            // The registry retains the source action, which can be either operation.
            let (label, operation) = match row.operation {
                WindowOperation::Switch => ("Switch to", "switch"),
                WindowOperation::Close => ("Close", "close"),
            };
            row.action = Action { label: format!("{label} {}", row.published_title), desc: "Windows".into(),
                action: format!("window:{operation}:{}", row.identity.native.hwnd), args: None };
        }
        Some(row)
    }
}

#[derive(Default)]
pub(super) struct Owner {
    catalog: Option<Arc<WindowSwitchCatalog>>,
    epoch: Arc<AtomicU64>,
    generation: u64,
    rows: HashMap<usize, WindowOperationRow>,
    retired_rows: Option<(u64, HashMap<usize, WindowOperationRow>)>,
    deferred_search_update: bool,
    deferred_desktop_update: bool,
    pending: Option<SearchRequest>,
    next_gesture_query: Option<String>,
    #[cfg(windows)]
    gesture: Option<(SearchRequest, super::gesture_query::PendingExecution)>,
    #[cfg(windows)]
    gesture_dispatch_pending: bool,
    switch_births: HashMap<usize, (WindowOperationRow, u64, u64)>,
}

#[derive(Clone)]
pub(super) struct SwitchAuthority {
    row: WindowOperationRow,
    birth: u64,
    catalog: Arc<WindowSwitchCatalog>,
    catalog_generation: u64,
    owner: Arc<AtomicU64>,
    epoch: u64,
}

impl SwitchAuthority {
    pub(super) fn row(&self) -> WindowOperationRow { self.row.clone() }
    pub(super) fn live(&self) -> bool {
        self.owner.load(Ordering::Acquire) == self.epoch && self.catalog_generation != 0
            && self.catalog.window_catalog().generation() == self.catalog_generation
    }
    pub(super) fn target_current(&self) -> bool {
        self.live() && self.target_exists() && self.live()
    }
    pub(super) fn target_exists(&self) -> bool {
        let native = self.row.identity.native;
        gesture_switch_target_matches(&self.row.identity, self.birth,
            multi_launcher::window_catalog::current_switch_identity(native.hwnd).as_ref(),
            multi_launcher::window_catalog::process_creation_filetime(native.pid))
    }
}

fn gesture_switch_target_matches(expected: &multi_launcher::window_catalog::WindowSwitchIdentity, birth: u64,
    observed: Option<&multi_launcher::window_catalog::WindowSwitchIdentity>, observed_birth: Option<u64>) -> bool {
    observed == Some(expected) && dashboard_birth_matches(Some(birth), observed_birth)
}

fn gesture_switch_row<'a>(rows: &'a HashMap<usize, WindowOperationRow>, result: &LauncherSearchResult) -> Option<&'a WindowOperationRow> {
    if !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows") { return None; }
    let row = rows.get(&0)?;
    (row.operation == WindowOperation::Switch && row.identity.native.pid != std::process::id()
        && row_matches_action(row, &result.action)
        && rows.values().filter(|candidate| candidate.action == row.action).count() == 1).then_some(row)
}

/// A terminal publication from the shared discovery worker, independent of Search.
pub(super) struct DashboardProjection {
    catalog: Arc<WindowSwitchCatalog>,
    generation: u64,
    pub(super) rows: Vec<WindowOperationRow>,
    births: HashMap<usize, (multi_launcher::window_catalog::WindowSwitchIdentity, u64)>,
    epoch: Arc<AtomicU64>,
    revision: u64,
}

impl DashboardProjection {
    pub(super) fn resolve(catalog: Arc<WindowSwitchCatalog>, epoch: Arc<AtomicU64>, revision: u64,
        current: impl Fn() -> bool) -> Result<Self, &'static str> {
        let (generation, rows) = catalog.resolve_operations_if_current("win", &current)?;
        let rows: Vec<WindowOperationRow> = rows.into_iter().filter(|row| row.identity.native.pid != std::process::id()).collect();
        let births = rows.iter().filter(|row| row.operation == WindowOperation::Switch).filter_map(|row| {
            let native = row.identity.native;
            let birth = multi_launcher::window_catalog::process_creation_filetime(native.pid)?;
            (multi_launcher::window_catalog::current_switch_identity(native.hwnd).as_ref() == Some(&row.identity))
                .then_some((native.hwnd, (row.identity.clone(), birth)))
        }).collect();
        let projection = Self { catalog, generation, rows, births, epoch, revision };
        if !current() || !projection.current() { return Err("Window snapshot changed"); }
        Ok(projection)
    }

    pub(super) fn current(&self) -> bool {
        dashboard_epoch_current(&self.epoch, self.revision)
            && self.generation != 0 && self.catalog.window_catalog().generation() == self.generation
    }

    pub(super) fn switch_row(&self, row: &WindowOperationRow) -> bool {
        self.current() && self.has_birth_identity(row) && dashboard_switch_row(&self.rows, row)
    }

    pub(super) fn close_row(&self, row: &WindowOperationRow) -> bool {
        self.current() && self.has_birth_identity(row) && dashboard_close_row(&self.rows, row)
    }

    fn has_birth_identity(&self, row: &WindowOperationRow) -> bool {
        self.births.get(&row.identity.native.hwnd).is_some_and(|(identity, birth)| identity == &row.identity && *birth != 0)
    }

    pub(super) fn birth_current(&self, row: &WindowOperationRow) -> bool {
        (self.switch_row(row) || self.close_row(row)) && dashboard_birth_matches(self.births.get(&row.identity.native.hwnd).map(|(_, birth)| *birth),
            multi_launcher::window_catalog::process_creation_filetime(row.identity.native.pid))
    }
}

fn dashboard_epoch_current(epoch: &AtomicU64, revision: u64) -> bool {
    epoch.load(Ordering::Acquire) == revision
}

fn dashboard_birth_matches(expected: Option<u64>, observed: Option<u64>) -> bool {
    expected.is_some_and(|birth| birth != 0 && observed == Some(birth))
}

fn dashboard_switch_row(rows: &[WindowOperationRow], row: &WindowOperationRow) -> bool {
    row.operation == WindowOperation::Switch && row_matches_action(row, &row.action)
        && rows.iter().filter(|candidate| candidate.action == row.action).count() == 1
        && rows.iter().any(|candidate| candidate == row)
}

fn dashboard_close_row(rows: &[WindowOperationRow], row: &WindowOperationRow) -> bool {
    row.operation == WindowOperation::Close && row_matches_action(row, &row.action)
        && row.action.label == format!("Close {}", row.published_title)
        && rows.iter().filter(|candidate| candidate.action == row.action).count() == 1
        && rows.iter().any(|candidate| candidate == row)
}

#[derive(Clone, Debug)]
pub(super) struct SearchRequest {
    query: String,
    provisional: u64,
    epoch: u64,
    owner: Arc<AtomicU64>,
}

impl PartialEq for SearchRequest {
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query && self.provisional == other.provisional && self.epoch == other.epoch
            && Arc::ptr_eq(&self.owner, &other.owner)
    }
}
impl Eq for SearchRequest {}

impl SearchRequest {
    pub(super) fn matches_publication(&self, query: &str, provisional: u64, epoch: u64, terminal: u64) -> bool {
        self.query == query && self.provisional == provisional && self.epoch == epoch
            && terminal == provisional.wrapping_add(1).max(1)
    }
}

#[cfg(any(test, windows))]
fn discard_owned_gesture<T>(pending: &mut Option<(SearchRequest, T)>, rejected: &SearchRequest) -> bool {
    if !pending.as_ref().is_some_and(|(request, _)| request == rejected) { return false; }
    pending.take();
    true
}

#[cfg(any(test, windows))]
fn release_gesture_wake(discarded: bool, newer_pending: bool, deferred: &mut bool) -> bool {
    discarded && !newer_pending && std::mem::take(deferred)
}

impl Owner {
    #[cfg(windows)]
    pub(super) fn expect_gesture_query(&mut self, query: Option<&str>) {
        self.next_gesture_query = query.filter(|query| query_is_windows(query)).map(str::to_owned);
    }

    #[cfg(windows)]
    pub(super) fn defer_gesture(&mut self, execution: super::gesture_query::PendingExecution, query: &str, generation: u64) {
        if let Some(request) = self.quick_tool_request(query, generation) {
            self.gesture = Some((request, execution));
        }
    }

    #[cfg(windows)]
    fn take_gesture_publication(&mut self, request: &SearchRequest, query: &str, terminal: u64) -> Option<super::gesture_query::PendingExecution> {
        if !self.gesture.as_ref().is_some_and(|(owned, _)| owned == request
            && Arc::ptr_eq(&owned.owner, &self.epoch)
            && owned.matches_publication(query, owned.provisional, self.epoch.load(Ordering::Acquire), terminal)) {
            return None;
        }
        self.gesture_dispatch_pending = true;
        self.gesture.take().map(|(_, execution)| execution)
    }

    pub(super) fn gesture_pending(&self) -> bool {
        #[cfg(windows)]
        { self.gesture.is_some() || self.gesture_dispatch_pending }
        #[cfg(not(windows))]
        { false }
    }

    #[cfg(windows)]
    pub(super) fn finish_gesture_dispatch(&mut self) -> bool {
        if !std::mem::take(&mut self.gesture_dispatch_pending) { return false; }
        self.take_deferred_search_if_idle()
    }

    fn take_deferred_search_if_idle(&mut self) -> bool {
        if self.pending.is_some() || self.gesture_pending() { return false; }
        std::mem::take(&mut self.deferred_search_update)
    }

    pub(super) fn gesture_switch_authority(&self, generation: u64, result: &LauncherSearchResult) -> Option<SwitchAuthority> {
        if self.generation != generation { return None; }
        let row = gesture_switch_row(&self.rows, result)?;
        let (born_row, birth, catalog_generation) = self.switch_births.get(&row.identity.native.hwnd)?;
        if born_row != row || *birth == 0 { return None; }
        let authority = SwitchAuthority { row: row.clone(), birth: *birth,
            catalog: self.catalog.as_ref()?.clone(), catalog_generation: *catalog_generation,
            owner: self.epoch.clone(), epoch: self.epoch.load(Ordering::Acquire) };
        authority.live().then_some(authority)
    }

    pub(super) fn gesture_switch_current(&self, authority: &SwitchAuthority, generation: u64, result: &LauncherSearchResult) -> bool {
        self.generation == generation && Arc::ptr_eq(&self.epoch, &authority.owner) && authority.live()
            && self.catalog.as_ref().is_some_and(|catalog| Arc::ptr_eq(catalog, &authority.catalog))
            && gesture_switch_row(&self.rows, result) == Some(&authority.row)
            && self.switch_births.get(&authority.row.identity.native.hwnd).is_some_and(|(row, birth, generation)|
                row == &authority.row && *birth == authority.birth && *generation == authority.catalog_generation)
    }
    pub(super) fn dashboard_epoch(&self) -> Arc<AtomicU64> { self.epoch.clone() }
    pub(super) fn quick_tool_request(&self, query: &str, generation: u64) -> Option<SearchRequest> {
        self.pending.as_ref().filter(|request| request.query == query && request.provisional == generation
            && Arc::ptr_eq(&request.owner, &self.epoch) && request.epoch == self.epoch.load(Ordering::Acquire)).cloned()
    }

    fn take_quick_tool_request(&mut self, query: &str, generation: u64) -> Option<SearchRequest> {
        self.quick_tool_request(query, generation)?;
        self.pending.take()
    }

    fn reject_publication(&mut self, rejected: &SearchRequest) -> bool {
        if self.pending.as_ref() == Some(rejected) { self.pending = None; }
        #[cfg(windows)]
        {
            let discarded = discard_owned_gesture(&mut self.gesture, rejected);
            let newer_pending = self.pending.is_some() || self.gesture_pending();
            return release_gesture_wake(discarded, newer_pending, &mut self.deferred_search_update);
        }
        #[cfg(not(windows))]
        { false }
    }

    pub(super) fn quick_tool_switch_current(&self, request: &SearchRequest, terminal: u64,
        query: &str, first: &LauncherSearchResult) -> bool {
        self.generation == terminal && Arc::ptr_eq(&request.owner, &self.epoch) && request.matches_publication(query, request.provisional,
            self.epoch.load(Ordering::Acquire), terminal)
            && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "windows")
            && self.rows.get(&0).is_some_and(|row| row.operation == WindowOperation::Switch && row_matches_action(row, &first.action))
    }
    pub(super) fn sheet_window(
        &self,
        generation: u64,
        index: usize,
        result: &LauncherSearchResult,
    ) -> Option<SheetWindow> {
        if self.generation != generation
            || !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows")
        {
            return None;
        }
        let row = self.rows.get(&index)?;
        row_matches_action(row, &result.action).then(|| SheetWindow {
            generation,
            index,
            epoch: self.epoch.load(Ordering::Acquire),
            owner: self.epoch.clone(),
            row: row.clone(),
        })
    }

    pub(super) fn sheet_pin_current(
        &self, receipt: &SheetWindow, generation: u64, index: usize,
        choice: &UniversalAction, query: &str, pinned: bool,
    ) -> bool {
        choice.is_available()
            && self.sheet_window_current(receipt, generation, index)
            && receipt.matches_pin_choice(choice, query, pinned)
    }

    fn sheet_window_current(&self, receipt: &SheetWindow, generation: u64, index: usize) -> bool {
        self.generation == generation
            && receipt.generation == generation
            && receipt.index == index
            && Arc::ptr_eq(&self.epoch, &receipt.owner)
            && self.epoch.load(Ordering::Acquire) == receipt.epoch
            && self.rows.get(&index) == Some(&receipt.row)
    }

    pub fn defer_update(&mut self, window_search: bool) {
        if window_search { self.deferred_search_update = true; }
        else { self.deferred_desktop_update = true; }
    }

    pub fn take_deferred_update(&mut self) -> bool {
        let search = std::mem::take(&mut self.deferred_search_update);
        let desktop = std::mem::take(&mut self.deferred_desktop_update);
        search || desktop
    }

    pub fn retire(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if !self.rows.is_empty() {
            self.retired_rows = Some((self.generation, std::mem::take(&mut self.rows)));
        }
        self.pending = None;
        self.switch_births.clear();
        #[cfg(windows)]
        {
            if self.gesture_pending() { self.deferred_search_update = false; }
            self.gesture = None;
            self.gesture_dispatch_pending = false;
        }
    }

    fn retire_membership(&mut self) {
        self.retire();
        self.retired_rows = None;
        self.deferred_search_update = false;
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.retire();
    }
}

pub(super) fn query_is_windows(query: &str) -> bool {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    filtered
        .split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("win"))
}
pub(super) fn enabled(
    plugins: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    cfg!(windows)
        && plugins.is_none_or(|plugins| plugins.contains("windows"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "windows")
}
pub(super) fn action_is_operation(name: &str, action: &Action) -> bool {
    name == "windows" && action.desc == "Windows" && action.args.is_none()
        && matches!(parse_action(action), Ok(Command::System(
            multi_launcher::commands::SystemCommand::WindowSwitch(_)
            | multi_launcher::commands::SystemCommand::WindowClose(_)
        )))
}
pub(super) fn row_matches_action(row: &WindowOperationRow, action: &Action) -> bool {
    if row.action != *action || !action_is_operation("windows", action) { return false; }
    match (row.operation, parse_action(action)) {
        (WindowOperation::Switch, Ok(Command::System(multi_launcher::commands::SystemCommand::WindowSwitch(hwnd))))
        | (WindowOperation::Close, Ok(Command::System(multi_launcher::commands::SystemCommand::WindowClose(hwnd)))) => {
            usize::try_from(hwnd).ok() == Some(row.identity.native.hwnd)
        }
        _ => false,
    }
}
fn publication_current(
    expected_epoch: u64,
    epoch: u64,
    expected_generation: u64,
    generation: u64,
    expected_query: &str,
    result_query: &str,
    live_query: &str,
    active: bool,
    fenced: bool,
    enabled: bool,
) -> bool {
    expected_epoch == epoch
        && expected_generation == generation
        && expected_query == result_query
        && expected_query == live_query
        && active
        && !fenced
        && enabled
}

struct SnapshotPlugin<'a>(&'a [WindowOperationRow]);
impl Plugin for SnapshotPlugin<'_> {
    fn name(&self) -> &str {
        "windows"
    }
    fn description(&self) -> &str {
        "Switch windows"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["win"]
    }
    fn search(&self, _: &str) -> Vec<Action> {
        self.0.iter().map(|row| row.action.clone()).collect()
    }
}

impl RootWindow {
    pub(super) fn context_window_choice(&self, item: &UniversalAction, receipt: &ContextFavoriteReceipt,
        cx: &App) -> Option<super::context_authoring::Choice>
    {
        if self.context_favorite_serial != receipt.serial || !self.window_search_membership_enabled()
            || !receipt.matches(&self.launcher_results, self.query.read(cx).value().as_str(),
                self.root_visibility.request_revision.load(Ordering::Acquire))
        {
            return None;
        }
        let sheet = self.window_search.sheet_window(receipt.generation, receipt.row, &receipt.result)?;
        ContextTarget::new(sheet, item, receipt.serial).map(super::context_authoring::Choice::Window)
    }

    fn context_window_target_current(&self, receipt: &ContextFavoriteReceipt, target: &ContextTarget, cx: &App) -> bool {
        self.context_favorite_serial == receipt.serial && target.serial == receipt.serial && !self.restart_admission.is_fenced()
            && self.window_search_membership_enabled() && !self.pending_search_save.blocks_result(&receipt.result)
            && receipt.matches(&self.launcher_results, self.query.read(cx).value().as_str(),
                self.root_visibility.request_revision.load(Ordering::Acquire))
            && self.window_search.sheet_window_current(&target.sheet, receipt.generation, receipt.row)
            && matches!(&receipt.result.origin, LauncherResultOrigin::Provider(name) if name == "windows")
            && target.sheet.row.action == receipt.result.action
            && ContextTarget::new(target.sheet.clone(), &target.choice, target.serial).is_some()
    }

    fn context_window_ready(&self, receipt: &ContextFavoriteReceipt, target: &ContextTarget,
        window: &mut Window, cx: &mut Context<Self>) -> bool
    {
        self.context_window_target_current(receipt, target, cx)
            && self.context_favorite_is_live(receipt, window, cx)
            && self.native_window.is_some() && self.native_window == receipt.native
            && checked_native_window(window).ok().flatten() == receipt.native
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !self.external_launch.operation_pending()
            && receipt.previous_focus.as_ref().is_some_and(|focus|
                focus.is_focused(window) && self.external_owner_is_current(Some(focus), window, cx))
            && {
                #[cfg(windows)]
                { receipt.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)) }
                #[cfg(not(windows))]
                { false }
            }
    }

    pub(super) fn start_context_window(&mut self, receipt: ContextFavoriteReceipt, target: ContextTarget,
        window: &mut Window, cx: &mut Context<Self>)
    {
        if !self.context_window_ready(&receipt, &target, window, cx) { return; }
        if target.closes() && self.require_confirm_destructive {
            let root = cx.weak_entity();
            let label = target.sheet.row.published_title.clone();
            let cancel_focus = cx.focus_handle();
            let confirm_focus = cx.focus_handle();
            let dialog_focus = cx.focus_handle();
            let first = Cell::new(true);
            let decided = Rc::new(Cell::new(false));
            window.open_dialog(cx, move |dialog, window, cx| {
                if first.replace(false) { cancel_focus.focus(window, cx); }
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.require_confirm_destructive && root.context_window_target_current(&receipt, &target, cx)
                });
                let cancel_decided = decided.clone();
                let key_decided = decided.clone();
                let confirm_decided = decided.clone();
                let key_owner = dialog_focus.clone();
                let confirm_owner = dialog_focus.clone();
                let root = root.clone();
                let receipt = receipt.clone();
                let target = target.clone();
                let body = div().track_focus(&dialog_focus).flex().flex_col().gap_2()
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if !key_owner.contains_focused(window, cx) { return; }
                        let key = event.keystroke.key.as_str();
                        if context_review_blocks_repeat(key, event.is_held) {
                            window.prevent_default();
                            cx.stop_propagation();
                        } else if key == "escape" && event.keystroke.modifiers == Modifiers::default() {
                            window.prevent_default();
                            cx.stop_propagation();
                            key_decided.set(true);
                            window.close_dialog(cx);
                        }
                    })
                    .child(Label::new(if valid { format!("Close window “{label}”? This action cannot be undone.") }
                        else { "The window result changed. Cancel and search again.".into() }))
                    .child(div().flex().gap_2()
                        .child(Button::new("context-window-cancel").label("Cancel").track_focus(&cancel_focus).tab_stop(true)
                            .on_click(move |_, window, cx| {
                                cancel_decided.set(true);
                                window.close_dialog(cx);
                            }))
                        .child(Button::new("context-window-confirm").label("Confirm").track_focus(&confirm_focus).tab_stop(true).disabled(!valid)
                            .on_click(move |_, window, cx| {
                                if !confirm_owner.contains_focused(window, cx)
                                    || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                    || confirm_decided.replace(true)
                                { return; }
                                let dialog_focus = window.focused(cx);
                                window.close_dialog(cx);
                                let root = root.clone();
                                let receipt = receipt.clone();
                                let target = target.clone();
                                // Recheck after the dialog is dismissed and restore only its own focus.
                                window.on_next_frame(move |window, app| {
                                    let _ = root.update(app, |root, cx| {
                                        if !root.require_confirm_destructive
                                            || !root.context_window_target_current(&receipt, &target, cx)
                                            || window.has_active_dialog(cx) || window.has_active_prompt()
                                            || !window.is_window_active()
                                        { return; }
                                        let current = window.focused(cx);
                                        let query_focus = root.query.focus_handle(cx);
                                        if !current.as_ref().is_none_or(|focus| Some(focus) == dialog_focus.as_ref()
                                            || Some(focus) == receipt.previous_focus.as_ref() || *focus == query_focus)
                                        { return; }
                                        let Some(focus) = receipt.previous_focus.as_ref().filter(|focus| root.focus_handle.contains(focus, window)) else { return; };
                                        focus.focus(window, cx);
                                        root.dispatch_context_window(receipt, target, window, cx);
                                    });
                                });
                            })));
                dialog.title("Confirm destructive action").keyboard(false).close_button(false).overlay_closable(false).child(body)
            });
        } else {
            self.dispatch_context_window(receipt, target, window, cx);
        }
    }

    fn dispatch_context_window(&mut self, receipt: ContextFavoriteReceipt, target: ContextTarget,
        window: &mut Window, cx: &mut Context<Self>)
    {
        if !self.context_window_ready(&receipt, &target, window, cx) { return; }
        let Some(row) = target.sheet.dispatch_row(&target.choice) else { return; };
        // The checked secondary runner owns query focus and revokes on query or host changes.
        self.query.focus_handle(cx).focus(window, cx);
        self.run_window_operation(row, WindowInvocation::sheet(SheetRole::Secondary),
            receipt.invocation.history_query, ActivationSource::Click, window, cx);
    }

    pub(super) fn window_search_membership_enabled(&self) -> bool {
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn retire_window_search_membership(&mut self) {
        self.window_search.retire_membership();
        self.retire_dashboard_windows();
        self.retire_dashboard_window_quick_tool();
    }

    pub(super) fn retire_window_search(&mut self) {
        self.window_search.retire();
        self.retire_dashboard_window_quick_tool();
    }

    pub(super) fn shared_window_catalog(&mut self) -> Arc<WindowSwitchCatalog> {
        self.window_search.catalog.get_or_insert_with(|| {
            let catalog = Arc::new(WindowSwitchCatalog::new());
            let visibility = self.root_visibility.clone();
            catalog.set_update_callback(Arc::new(move || visibility.notify_window_search()));
            catalog
        }).clone()
    }

    pub(super) fn refresh_window_catalog_after_close(
        &self,
        target: multi_launcher::window_catalog::WindowNativeIdentity,
        cx: &mut Context<Self>,
    ) {
        let Some(catalog) = self.window_search.catalog.as_ref().map(Arc::downgrade) else { return; };
        // WM_CLOSE is only queued. Watch the exact native target off the UI
        // thread, then let enumeration and live enrichment publish the result.
        cx.background_executor().spawn(async move {
            let on_destroy = catalog.clone();
            let refresh = move || {
                if let Some(catalog) = on_destroy.upgrade() {
                    catalog.window_catalog().request_refresh();
                }
            };
            if !multi_launcher::window_activation::notify_on_window_destroyed(target, refresh) {
                // The shared native journal is unavailable. Refresh once from
                // the live catalog without assuming that the close succeeded.
                if let Some(catalog) = catalog.upgrade() {
                    catalog.window_catalog().request_refresh();
                }
            }
        }).detach();
    }

    pub(super) fn start_window_search(
        &mut self,
        query: String,
        other: Vec<(String, Action)>,
        scroll: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.window_search_membership_enabled() { return; }
        let capture_gesture = self.window_search.next_gesture_query.take().as_deref() == Some(query.as_str());
        let retired = self.window_search.retired_rows.take();
        let previous_windows = retired.as_ref().filter(|(generation, _)| *generation == self.launcher_results.generation)
            .map(|(_, rows)| rows)
            .or_else(|| (self.window_search.generation == self.launcher_results.generation)
                .then_some(&self.window_search.rows));
        let previous_selection = if !scroll && !capture_gesture && self.launcher_results.query == query {
            self.launcher_results.selected.and_then(|index|
                capture_refresh_selection(index, &self.launcher_results.actions, previous_windows))
        } else { None };
        let names: Vec<_> = self
            .search_catalog
            .providers
            .plugins()
            .map(|plugin| plugin.name().to_owned())
            .collect();
        let position = names
            .iter()
            .position(|name| name == "windows")
            .unwrap_or(names.len());
        let insert_at = other
            .iter()
            .position(|(name, _)| {
                names
                    .iter()
                    .position(|candidate| candidate == name)
                    .is_some_and(|index| index > position)
            })
            .unwrap_or(other.len());
        self.publish_launcher_provider_results(query.clone(), other.clone(), scroll, cx);
        let generation = self.launcher_results.generation;
        let epoch = self.window_search.epoch.load(Ordering::Acquire);
        self.window_search.pending = Some(SearchRequest { query: query.clone(), provisional: generation, epoch, owner: self.window_search.epoch.clone() });
        let catalog = self.shared_window_catalog();
        let plugins = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            .map(|membership| membership.into_owned());
        let caps = self.enabled_capabilities.clone();
        let task_query = query.clone();
        let task_epoch = self.window_search.epoch.clone();
        let publication_epoch = task_epoch.clone();
        let task_visibility = self.root_visibility.clone();
        let task = cx.background_executor().spawn(async move {
            let (filtered, _) = multi_launcher::common::query::split_action_filters(&task_query);
            let current = || task_epoch.load(Ordering::Acquire) == epoch
                && task_visibility.active.load(Ordering::Acquire)
                && task_visibility.visible.load(Ordering::Acquire);
            // A gesture waits for a fresh terminal snapshot on the worker.
            let rows = if capture_gesture {
                catalog.resolve_operations_if_current(&filtered, &current).map(|(_, rows)| rows).unwrap_or_default()
            } else {
                catalog.search_operations_if_current(&filtered, &current)
            }.into_iter()
                .filter(|row| row.identity.native.pid != std::process::id())
                .collect::<Vec<_>>();
            let routed = super::search_providers::search_routed(
                [&SnapshotPlugin(&rows) as &dyn Plugin],
                &task_query,
                plugins.as_ref(),
                caps.as_ref(),
            );
            let rows = rows
                .into_iter()
                .filter(|row| routed.iter().any(|(_, action)| action == &row.action))
                .collect::<Vec<_>>();
            // Search scoring can reorder the stock rows. Capture each Switch
            // before publication, then bind only the actual displayed rank zero.
            let generation = catalog.window_catalog().generation();
            let mut births = HashMap::new();
            let switch_births: HashMap<_, _> = rows.iter().filter_map(|row| {
                if !capture_gesture { return None; }
                if row.operation != WindowOperation::Switch || generation == 0 { return None; }
                let native = row.identity.native;
                let birth = (*births.entry(native.pid).or_insert_with(||
                    multi_launcher::window_catalog::process_creation_filetime(native.pid)))?;
                (birth != 0
                    && multi_launcher::window_catalog::current_switch_identity(native.hwnd).as_ref() == Some(&row.identity))
                    .then(|| (native.hwnd, (row.clone(), birth, generation)))
            }).collect();
            let switch_births = if catalog.window_catalog().generation() == generation { switch_births } else { HashMap::new() };
            (rows, routed, switch_births)
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (rows, routed, switch_births) = task.await;
            let accepted = owner.update(cx, |root, cx| {
                if !Arc::ptr_eq(&publication_epoch, &root.window_search.epoch) || !publication_current(
                    epoch,
                    root.window_search.epoch.load(Ordering::Acquire),
                    generation,
                    root.launcher_results.generation,
                    &query,
                    &root.launcher_results.query,
                    root.query.read(cx).value().as_str(),
                    root.root_visibility.active.load(Ordering::Acquire)
                        && root.root_visibility.visible.load(Ordering::Acquire),
                    root.restart_admission.is_fenced(),
                    root.window_search_membership_enabled(),
                ) {
                    let rejected = SearchRequest { query: query.clone(), provisional: generation, epoch, owner: publication_epoch.clone() };
                    if root.window_search.reject_publication(&rejected) {
                        root.root_visibility.notify_window_search();
                    }
                    return None;
                }
                let request = root.window_search.take_quick_tool_request(&query, generation);
                let provisional_unselected = root.launcher_results.selected.is_none();
                // A pending Quick Tool or gesture owns publication without a
                // restored selection. An explicit provisional selection wins.
                let selected = if request.is_none() && !capture_gesture {
                    match root.launcher_results.selected {
                        Some(index) => capture_refresh_selection(index, &root.launcher_results.actions, None),
                        None => previous_selection,
                    }
                } else { None };
                let mut all = other;
                all.splice(insert_at..insert_at, routed);
                root.publish_launcher_provider_results(query.clone(), all, false, cx);
                root.window_search.generation = root.launcher_results.generation;
                root.window_search.switch_births = switch_births;
                root.window_search.rows = root.launcher_results.actions.iter().enumerate()
                    .filter_map(|(index, result)| {
                        if !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows") { return None; }
                        let mut matches = rows.iter().filter(|row| row.action == result.action);
                        let row = matches.next()?;
                        matches.next().is_none().then(|| (index, row.clone()))
                    }).collect();
                if let Some(index) = retained_refresh_selection(selected.as_ref(), &root.launcher_results.actions,
                    &root.window_search.rows, request.is_some() || capture_gesture) {
                    root.launcher_results.selected = Some(index);
                }
                cx.notify();
                #[cfg(windows)]
                if let Some(execution) = request.as_ref().and_then(|request|
                    root.window_search.take_gesture_publication(request, &query, root.launcher_results.generation))
                {
                    root.schedule_gesture_query_execution(execution, true, cx);
                }
                let quick_tool = request.and_then(|request| root.claim_quick_tool_window_publication(request, &query, generation, epoch, provisional_unselected, cx));
                #[cfg(windows)]
                if !root.external_launch.window_catalog_pending() && root.window_search.take_deferred_search_if_idle() {
                    root.root_visibility.notify_window_search();
                }
                quick_tool
            });
            if let Ok(Some(request)) = accepted {
                if let Some(root) = owner.upgrade() {
                    let host = cx.update(|app| root.read(app).root_window);
                    if let Some(host) = host {
                        let _ = super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.deliver_quick_tool_window_publication(request, window, cx);
                        });
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn activate_window_search_result(
        &mut self,
        result: &LauncherSearchResult,
        index: usize,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.window_search_membership_enabled() || self.window_search.generation != self.launcher_results.generation
        {
            return;
        }
        let Some(row) = self
            .window_search
            .rows
            .get(&index)
            .filter(|row| row_matches_action(row, &result.action))
            .cloned()
        else {
            return;
        };
        self.run_window_operation(row, WindowInvocation::Search, query, source, window, cx);
    }

    pub(super) fn activate_sheet_window(
        &mut self,
        receipt: &SheetWindow,
        choice: &UniversalAction,
        index: usize,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.window_search.sheet_window_current(receipt, self.launcher_results.generation, index)
            || !self.window_search_membership_enabled()
            || self.restart_admission.is_fenced()
            || self.external_launch.operation_pending()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.external_owner_is_current(Some(&self.query.focus_handle(cx)), window, cx)
        {
            return;
        }
        let Some(row) = receipt.dispatch_row(choice) else { return; };
        let invocation = WindowInvocation::sheet(if choice.id == action_ids::RESULT_EXECUTE {
            SheetRole::Execute
        } else {
            SheetRole::Secondary
        });
        self.run_window_operation(row, invocation, query, source, window, cx);
    }

    fn run_window_operation(
        &mut self,
        row: WindowOperationRow,
        invocation: WindowInvocation,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.window_search_membership_enabled() { return; }
        #[cfg(windows)]
        let Some(native) = self.native_window else {
            return;
        };
        #[cfg(not(windows))]
        {
            let _ = (row, invocation, query, source, window, cx);
            return;
        }
        #[cfg(windows)]
        {
            let initiating = multi_launcher::window_catalog::WindowNativeIdentity {
                hwnd: native.identity.hwnd,
                pid: native.identity.process_id,
                tid: native.identity.thread_id,
            };
            if current_foreground_identity() != Some(native.identity) {
                return;
            }
            let epoch = self.window_search.epoch.load(Ordering::Acquire);
            let epoch_ref = self.window_search.epoch.clone();
            let visibility = self.root_visibility.clone();
            let revision = visibility.request_revision.load(Ordering::Acquire);
            let admission = self.restart_admission.clone();
            let generation = self.launcher_results.generation;
            let publication = self.launcher_results.generation_signal.clone();
            let focus_lease = invocation.focus_lease().cloned();
            let is_current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                    epoch_ref.load(Ordering::Acquire) == epoch
                        && focus_lease.as_ref().is_none_or(|lease| {
                            lease.load(Ordering::Acquire) && !admission.is_fenced()
                                && publication.load(Ordering::Acquire) == generation
                        })
                        && visibility.active.load(Ordering::Acquire)
                        && visibility.visible.load(Ordering::Acquire)
                        && visibility.request_revision.load(Ordering::Acquire) == revision
                });
            match row.operation {
                WindowOperation::Switch => {
                    let checked = multi_launcher::window_activation::CheckedWindowSwitch { initiating, selected: row.identity, is_current };
                    self.start_window_switch(row.action, checked, invocation, query, source, window, cx);
                }
                WindowOperation::Close => {
                    let checked = multi_launcher::window_close::CheckedWindowClose {
                        initiating, selected: row.identity, published_title: row.published_title, is_current,
                    };
                    self.start_window_close(row.action, checked, invocation, query, source, window, cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SnapshotPlugin, action_is_operation, enabled, publication_current, query_is_windows, row_matches_action};
    use multi_launcher::actions::Action;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn refresh_restores_only_the_unique_unchanged_selection() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7,
            executable: None, process_path: None, class_name: None };
        let row = WindowOperationRow {
            operation: WindowOperation::Switch,
            action: Action { label: "Switch to Editor".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None },
            identity: WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
                descriptor: WindowTargetIdentity::from_descriptor(&descriptor) },
            published_title: descriptor.title,
        };
        let selected = LauncherSearchResult { action: row.action.clone(), origin: LauncherResultOrigin::Provider("windows".into()),
            display_label: None, hide_description: false };
        let old_rows = HashMap::from([(0, row.clone())]);
        let receipt = super::capture_refresh_selection(0, std::slice::from_ref(&selected), Some(&old_rows)).unwrap();
        assert!(super::capture_refresh_selection(0, std::slice::from_ref(&selected), None).is_none());
        let other = LauncherSearchResult { origin: LauncherResultOrigin::Saved, ..selected.clone() };
        let results = [other.clone(), selected.clone()];
        let new_rows = HashMap::from([(1, row.clone())]);
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &results, &new_rows, false), Some(1));
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &results, &new_rows, true), None);
        let mut reused = row.clone();
        reused.identity.native.tid += 1;
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &results, &HashMap::from([(1, reused)]), false), None);
        let mut changed = row.clone();
        changed.identity.descriptor.class_name = Some("Other".into());
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &results, &HashMap::from([(1, changed)]), false), None);
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &results, &HashMap::from([(0, row.clone()), (1, row.clone())]), false), None);
        assert_eq!(super::retained_refresh_selection(Some(&receipt), &[selected.clone(), selected.clone()], &new_rows, false), None);
        assert!(super::capture_refresh_selection(0, &[selected.clone(), selected], Some(&old_rows)).is_none());

        let saved = super::capture_refresh_selection(0, std::slice::from_ref(&other), None).unwrap();
        assert_eq!(super::retained_refresh_selection(Some(&saved), &results, &new_rows, false), Some(0));
        assert_eq!(super::retained_refresh_selection(Some(&saved), &results, &new_rows, true), None);
    }

    #[test]
    fn retirement_keeps_only_the_matching_publication_rows() {
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7,
            executable: None, process_path: None, class_name: None };
        let row = WindowOperationRow { operation: WindowOperation::Close,
            action: Action { label: "Close Editor".into(), desc: "Windows".into(), action: "window:close:42".into(), args: None },
            identity: WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
                descriptor: WindowTargetIdentity::from_descriptor(&descriptor) }, published_title: descriptor.title };
        let mut owner = super::Owner::default();
        owner.generation = 9;
        owner.rows.insert(0, row.clone());
        owner.retire();
        owner.retire();
        assert!(owner.rows.is_empty());
        let (generation, rows) = owner.retired_rows.as_ref().unwrap();
        assert_eq!(*generation, 9);
        assert_eq!(rows.get(&0), Some(&row));
        owner.retire_membership();
        assert!(owner.retired_rows.is_none());
    }

    #[::core::prelude::v1::test]
    fn context_window_review_blocks_held_activation_and_escape() {
        for key in ["enter", "space", "escape"] {
            assert!(super::context_review_blocks_repeat(key, true));
            assert!(!super::context_review_blocks_repeat(key, false));
        }
        assert!(!super::context_review_blocks_repeat("tab", true));
    }

    #[::core::prelude::v1::test]
    fn rejected_publication_discards_only_its_own_gesture_and_wake() {
        let mut owner = super::Owner::default();
        let request = super::SearchRequest { query: "win editor".into(), provisional: 5, epoch: 0, owner: owner.epoch.clone() };
        let newer = super::SearchRequest { provisional: 7, epoch: 1, ..request.clone() };
        let foreign = super::SearchRequest { owner: Default::default(), ..request.clone() };
        let other_query = super::SearchRequest { query: "win other".into(), ..request.clone() };
        let other_generation = super::SearchRequest { provisional: 6, ..request.clone() };
        let other_epoch = super::SearchRequest { epoch: 1, ..request.clone() };
        let mut gesture = Some((newer.clone(), ()));
        assert!(!super::discard_owned_gesture(&mut gesture, &request));
        assert!(!super::discard_owned_gesture(&mut gesture, &foreign));
        let mut exact = Some((request.clone(), ()));
        for mismatch in [&foreign, &other_query, &other_generation, &other_epoch] {
            assert!(!super::discard_owned_gesture(&mut exact, mismatch));
        }
        assert!(super::discard_owned_gesture(&mut exact, &request));
        assert_eq!(gesture.as_ref().map(|(request, _)| request), Some(&newer));
        owner.pending = Some(newer.clone());
        owner.defer_update(true);
        assert!(!owner.reject_publication(&request));
        assert_eq!(owner.pending.as_ref(), Some(&newer));
        assert!(!owner.take_deferred_search_if_idle());
        assert!(!owner.reject_publication(&newer));
        assert!(owner.pending.is_none());
        assert!(owner.take_deferred_search_if_idle());
        assert!(!owner.take_deferred_search_if_idle());
        assert!(super::discard_owned_gesture(&mut gesture, &newer));
        assert!(!super::discard_owned_gesture(&mut gesture, &newer));
        let mut deferred = true;
        assert!(!super::release_gesture_wake(false, false, &mut deferred));
        assert!(!super::release_gesture_wake(true, true, &mut deferred));
        assert!(deferred);
        assert!(super::release_gesture_wake(true, false, &mut deferred));
        assert!(!deferred);
        assert!(!super::release_gesture_wake(true, false, &mut deferred));
    }

    #[::core::prelude::v1::test]
    fn gesture_switch_requires_rank_zero_unique_window_switch_and_exact_target() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7, executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let action = Action { label: "Switch to Editor".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let row = WindowOperationRow { operation: WindowOperation::Switch, action: action.clone(),
            identity: identity.clone(), published_title: descriptor.title };
        let mut result = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("windows".into()),
            display_label: None, hide_description: false };
        let mut rows = HashMap::from([(1, row.clone())]);
        assert!(super::gesture_switch_row(&rows, &result).is_none());
        rows.insert(0, row.clone());
        assert!(super::gesture_switch_row(&rows, &result).is_none()); // Ambiguous action.
        rows.remove(&1);
        assert_eq!(super::gesture_switch_row(&rows, &result), Some(&row));
        result.origin = LauncherResultOrigin::Provider("other".into());
        assert!(super::gesture_switch_row(&rows, &result).is_none());
        result.origin = LauncherResultOrigin::Provider("windows".into());
        result.action.label.push('!');
        assert!(super::gesture_switch_row(&rows, &result).is_none());
        let mut close = row.clone();
        close.operation = WindowOperation::Close;
        close.action.label = "Close Editor".into();
        close.action.action = "window:close:42".into();
        result.action = close.action.clone();
        rows.insert(0, close);
        assert!(super::gesture_switch_row(&rows, &result).is_none());
        assert!(super::gesture_switch_target_matches(&identity, 123, Some(&identity), Some(123)));
        let mut reused = identity.clone();
        reused.native.tid += 1;
        assert!(!super::gesture_switch_target_matches(&identity, 123, Some(&reused), Some(123)));
        assert!(!super::gesture_switch_target_matches(&identity, 123, Some(&identity), Some(124)));
        assert!(!super::gesture_switch_target_matches(&identity, 123, None, Some(123)));
    }

    #[::core::prelude::v1::test]
    fn dashboard_switch_requires_exact_unique_native_row() {
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7, executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let row = WindowOperationRow { operation: WindowOperation::Switch,
            action: Action { label: "Switch to Editor".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None },
            identity, published_title: "Editor".into() };
        assert!(super::dashboard_switch_row(std::slice::from_ref(&row), &row));
        assert!(!super::dashboard_switch_row(&[row.clone(), row.clone()], &row));
        let mut reused = row.clone();
        reused.identity.native.tid = 9;
        assert!(!super::dashboard_switch_row(std::slice::from_ref(&row), &reused));
        let mut close = row.clone();
        close.operation = WindowOperation::Close;
        assert!(!super::dashboard_switch_row(std::slice::from_ref(&close), &close));
        close.action.label = "Close Editor".into();
        close.action.action = "window:close:42".into();
        assert!(super::dashboard_close_row(std::slice::from_ref(&close), &close));
        assert!(!super::dashboard_close_row(&[close.clone(), close.clone()], &close));
        let mut stale_title = close.clone();
        stale_title.published_title = "Other".into();
        assert!(!super::dashboard_close_row(std::slice::from_ref(&stale_title), &stale_title));
        assert!(!super::dashboard_close_row(std::slice::from_ref(&close), &stale_title));
        let mut reused = close.clone();
        reused.identity.native.pid += 1;
        assert!(!super::dashboard_close_row(std::slice::from_ref(&close), &reused));
        assert!(!super::dashboard_close_row(std::slice::from_ref(&row), &row));
        assert!(super::dashboard_birth_matches(Some(123), Some(123)));
        assert!(!super::dashboard_birth_matches(Some(123), Some(124)));
        assert!(!super::dashboard_birth_matches(None, None));
        assert!(!super::dashboard_birth_matches(Some(123), None));
        let epoch = std::sync::atomic::AtomicU64::new(4);
        assert!(super::dashboard_epoch_current(&epoch, 4));
        epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        assert!(!super::dashboard_epoch_current(&epoch, 4));
    }

    #[test]
    fn dashboard_quick_tool_window_publication_consumes_exact_request_and_only_switch_zero() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, Ordering};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let mut owner = super::Owner::default();
        let query = "win editor";
        let request = super::SearchRequest { query: query.into(), provisional: 5, epoch: 0, owner: owner.epoch.clone() };
        let other = super::Owner::default();
        let forged = super::SearchRequest { owner: other.epoch.clone(), ..request.clone() };
        assert_ne!(forged, request);
        owner.pending = Some(request.clone());
        assert!(owner.take_quick_tool_request("win other", 5).is_none());
        assert!(owner.take_quick_tool_request(query, 4).is_none());
        assert_eq!(owner.take_quick_tool_request(query, 5), Some(request.clone()));
        assert!(owner.take_quick_tool_request(query, 5).is_none());
        assert!(request.matches_publication(query, 5, 0, 6));
        assert!(!request.matches_publication(query, 5, 0, 7));
        assert!(!request.matches_publication(query, 5, 1, 6));
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7, executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 }, descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let switch_action = Action { label: "Switch to Editor".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let switch = WindowOperationRow { operation: WindowOperation::Switch, identity: identity.clone(), published_title: descriptor.title.clone(), action: switch_action.clone() };
        let mut first = LauncherSearchResult { action: switch_action, origin: LauncherResultOrigin::Provider("windows".into()), display_label: None, hide_description: false };
        owner.generation = 6;
        owner.rows.insert(1, switch.clone());
        assert!(!owner.quick_tool_switch_current(&request, 6, query, &first));
        owner.rows.insert(0, switch);
        assert!(owner.quick_tool_switch_current(&request, 6, query, &first));
        assert!(!owner.quick_tool_switch_current(&forged, 6, query, &first));
        assert!(!owner.quick_tool_switch_current(&request, 7, query, &first));
        assert!(!owner.quick_tool_switch_current(&request, 6, "win other", &first));
        first.origin = LauncherResultOrigin::Saved;
        assert!(!owner.quick_tool_switch_current(&request, 6, query, &first));
        first.origin = LauncherResultOrigin::Provider("windows".into());
        first.action.action = "window:close:42".into();
        owner.rows.insert(0, WindowOperationRow { operation: WindowOperation::Close, identity, published_title: descriptor.title, action: first.action.clone() });
        assert!(!owner.quick_tool_switch_current(&request, 6, query, &first));
        owner.epoch.store(1, Ordering::Release);
        assert!(!owner.quick_tool_switch_current(&request, 6, query, &first));
        owner.retire();
        assert!(owner.quick_tool_request(query, 5).is_none());
    }

    #[test]
    fn deferred_catalog_wakes_coalesce_until_receipt() {
        let mut owner = super::Owner::default();
        assert!(!owner.take_deferred_update());
        owner.defer_update(true);
        owner.defer_update(true);
        assert!(owner.take_deferred_update());
        assert!(!owner.take_deferred_update());
    }

    #[test]
    fn windows_membership_fences_queued_publication_sheet_and_quick_tool_without_retiring_catalog() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, Ordering};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow, WindowSwitchCatalog};
        use multi_launcher::settings::PluginMembershipTarget;
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        use std::sync::Arc;
        let mut owner = super::Owner::default();
        let catalog = Arc::new(WindowSwitchCatalog::new()); // The idle shared catalog is never asked to enumerate in this test.
        owner.catalog = Some(catalog.clone());
        let canonical = HashSet::from(["windows".to_owned(), "virtual_desktop".to_owned(), "recording".to_owned(), "custom".to_owned()]);
        let pending = super::super::plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::Windows)).unwrap();
        assert!(!enabled(Some(pending.as_ref()), None));
        assert!(pending.contains("virtual_desktop") && pending.contains("recording") && pending.contains("custom"));
        let query = "win witness";
        let request = super::SearchRequest { query: query.into(), provisional: 5, epoch: 0, owner: owner.epoch.clone() };
        owner.pending = Some(request.clone());
        let descriptor = WindowDescriptor { title: "Witness".into(), hwnd: 42, pid: 7, executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 }, descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let action = Action { label: "Switch to Witness".into(), desc: "Windows".into(), action: "window:switch:42".into(), args: None };
        let row = WindowOperationRow { operation: WindowOperation::Switch, action: action.clone(), identity, published_title: descriptor.title };
        let first = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("windows".into()), display_label: None, hide_description: false };
        owner.generation = 6;
        owner.rows.insert(0, row.clone());
        let sheet = owner.sheet_window(6, 0, &first).unwrap();
        let mut replacement = super::Owner::default();
        replacement.generation = 6;
        replacement.rows.insert(0, row.clone());
        assert!(!replacement.sheet_window_current(&sheet, 6, 0));
        assert!(owner.quick_tool_switch_current(&request, 6, query, &first));
        assert!(owner.quick_tool_request(query, 5).is_some());
        owner.defer_update(true);
        owner.defer_update(false);
        owner.retire_membership();
        assert!(owner.take_deferred_update()); // Desktop catalog refresh still awaits its effect receipt.
        assert!(!owner.take_deferred_update());
        assert!(Arc::ptr_eq(owner.catalog.as_ref().unwrap(), &catalog));
        assert!(owner.quick_tool_request(query, 5).is_none());
        assert!(!owner.sheet_window_current(&sheet, 6, 0));
        assert!(!owner.quick_tool_switch_current(&request, 6, query, &first));
        assert!(!publication_current(0, owner.epoch.load(Ordering::Acquire), 5, 5, query, query, query, true, false, true));
        assert!(!publication_current(1, 1, 5, 5, query, query, query, true, false, enabled(Some(pending.as_ref()), None)));
        owner.defer_update(true);
        owner.retire_membership(); // Known cancellation or acknowledgement clears only Search wake intent.
        assert!(!owner.take_deferred_update());
        let current = super::SearchRequest { query: query.into(), provisional: 7, epoch: owner.epoch.load(Ordering::Acquire), owner: owner.epoch.clone() };
        owner.pending = Some(current.clone());
        owner.generation = 8;
        owner.rows.insert(0, row);
        assert_eq!(enabled(Some(&canonical), None), cfg!(windows));
        assert!(owner.quick_tool_switch_current(&current, 8, query, &first));
        assert!(!owner.quick_tool_switch_current(&request, 8, query, &first));
        assert!(!owner.sheet_window_current(&sheet, 8, 0));
        assert!(Arc::ptr_eq(owner.catalog.as_ref().unwrap(), &catalog));
    }

    #[test]
    fn window_sheet_close_requires_the_exact_live_operation_and_registry_target() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult};
        use multi_launcher::commands::{Command, SystemCommand};
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSafety, ActionSurface, ActionTarget, ActionTargetResolver,
            ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry, action_ids,
        };
        use multi_launcher::window_catalog::{
            WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity,
        };
        let descriptor = WindowDescriptor {
            title: "Editor".into(), hwnd: 42, pid: 7,
            executable: None, process_path: None, class_name: None,
        };
        let identity = WindowSwitchIdentity {
            native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor),
        };
        for (operation, label, command) in [
            (WindowOperation::Switch, "Switch to Editor", "window:switch:42"),
            (WindowOperation::Close, "Close Editor", "window:close:42"),
        ] {
            let action = Action {
                label: label.into(), desc: "Windows".into(), action: command.into(), args: None,
            };
            let mut result = LauncherSearchResult {
                action: action.clone(), origin: LauncherResultOrigin::Provider("windows".into()),
                display_label: None, hide_description: false,
            };
            let mut owner = super::Owner::default();
            owner.generation = 11;
            owner.rows.insert(1, WindowOperationRow {
                operation, action: action.clone(), identity: identity.clone(),
                published_title: descriptor.title.clone(),
            });
            let receipt = owner.sheet_window(11, 1, &result).unwrap();
            assert!(owner.sheet_window(10, 1, &result).is_none());
            assert!(owner.sheet_window(11, 0, &result).is_none());
            result.origin = LauncherResultOrigin::Saved;
            assert!(owner.sheet_window(11, 1, &result).is_none());
            let empty = HashMap::new();
            let target = ActionTargetResolver.resolve(
                &action, &ActionTargetResolverContext::new(&empty, &empty, &[]),
            );
            let query = "win Editor";
            let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, query);
            use multi_launcher::universal_actions::{PinCapability, UniversalUiIntent};
            context.pin = PinCapability::Writable { is_pinned: false };
            let unpinned = UniversalActionRegistry.resolve(&target, &context);
            let pin = unpinned.iter().find(|choice| choice.id == action_ids::RESULT_PIN).unwrap();
            assert!(owner.sheet_pin_current(&receipt, 11, 1, pin, query, false));
            assert!(!owner.sheet_pin_current(&receipt, 11, 1, pin, "changed", false));
            assert!(!owner.sheet_pin_current(&receipt, 11, 1, pin, query, true));
            assert!(!owner.sheet_pin_current(&receipt, 10, 1, pin, query, false));
            assert!(!owner.sheet_pin_current(&receipt, 11, 0, pin, query, false));
            assert!(!receipt.admits(pin));
            assert!(!unpinned.iter().any(|choice| choice.id == action_ids::RESULT_FAVORITE));
            let mut wrong_pin = pin.clone();
            wrong_pin.target = ActionTarget::Window { hwnd: 43 };
            assert!(!receipt.matches_pin_choice(&wrong_pin, query, false));
            wrong_pin = pin.clone();
            wrong_pin.id = action_ids::RESULT_UNPIN;
            assert!(!receipt.matches_pin_choice(&wrong_pin, query, false));
            wrong_pin = pin.clone();
            if let UniversalActionOperation::UiIntent(UniversalUiIntent::PinResult { action, .. }) = &mut wrong_pin.operation {
                action.label.push('!');
            }
            assert!(!receipt.matches_pin_choice(&wrong_pin, query, false));
            context.pin = PinCapability::Writable { is_pinned: true };
            let pinned = UniversalActionRegistry.resolve(&target, &context);
            for id in [action_ids::RESULT_UNPIN, action_ids::RESULT_REPLACE_PIN, action_ids::RESULT_RECOMPUTE_PINS] {
                let choice = pinned.iter().find(|choice| choice.id == id).unwrap();
                assert!(owner.sheet_pin_current(&receipt, 11, 1, choice, query, true));
                assert!(!receipt.admits(choice));
            }
            context.pin = PinCapability::ReadOnly { is_pinned: false, reason: "fixture".into() };
            let disabled = UniversalActionRegistry.resolve(&target, &context);
            let unavailable = disabled.iter().find(|choice| choice.id == action_ids::RESULT_PIN).unwrap();
            assert!(receipt.matches_pin_choice(unavailable, query, false));
            assert!(!owner.sheet_pin_current(&receipt, 11, 1, unavailable, query, false));
            let context_choices = UniversalActionRegistry.resolve(
                &target, &ActionResolutionContext::new(ActionSurface::ContextMenu, query),
            );
            for (id, expected, command) in [
                (action_ids::WINDOW_ACTIVATE, WindowOperation::Switch, "window:switch:42"),
                (action_ids::WINDOW_CLOSE, WindowOperation::Close, "window:close:42"),
            ] {
                let choice = context_choices.iter().find(|choice| choice.id == id).unwrap();
                let context = super::ContextTarget::new(receipt.clone(), choice, 17).unwrap();
                assert_eq!(context.closes(), expected == WindowOperation::Close);
                assert_eq!(context, super::ContextTarget::new(receipt.clone(), choice, 17).unwrap());
                assert_ne!(context, super::ContextTarget::new(receipt.clone(), choice, 18).unwrap());
                let row = context.sheet.dispatch_row(&context.choice).unwrap();
                assert_eq!(row.operation, expected);
                assert_eq!(row.action.action, command);
                assert!(super::row_matches_action(&row, &row.action));
                let mut wrong = choice.clone();
                wrong.target = ActionTarget::Window { hwnd: 43 };
                assert!(super::ContextTarget::new(receipt.clone(), &wrong, 17).is_none());
                wrong = choice.clone();
                wrong.availability = multi_launcher::universal_actions::ActionAvailability::Disabled { reason: "fixture".into() };
                assert!(super::ContextTarget::new(receipt.clone(), &wrong, 17).is_none());
            }
            let choices = UniversalActionRegistry.resolve(
                &target, &ActionResolutionContext::new(ActionSurface::ActionSheet, "win Editor"),
            );
            let close = choices.iter().find(|choice| choice.id == action_ids::WINDOW_CLOSE).unwrap();
            assert!(receipt.admits(close));
            assert!(receipt.admits_secondary_close(close));
            let execute = choices.iter().find(|choice| choice.id == action_ids::RESULT_EXECUTE).unwrap();
            assert!(receipt.admits(execute));
            assert_eq!(receipt.dispatch_row(execute).as_ref(), Some(&receipt.row));
            let closes = operation == WindowOperation::Close;
            assert!(!receipt.admits_secondary_close(execute));
            assert_eq!(choices.iter().filter(|choice| receipt.admits_secondary_close(choice)).count(), 1);
            let mut altered = execute.clone();
            altered.target = ActionTarget::Window { hwnd: 43 };
            assert!(receipt.dispatch_row(&altered).is_none());
            altered = execute.clone();
            altered.id = action_ids::WINDOW_ACTIVATE;
            assert!(!receipt.admits(&altered));
            altered = execute.clone();
            altered.safety = ActionSafety::Destructive;
            assert!(!receipt.admits(&altered));
            altered = execute.clone();
            altered.availability = multi_launcher::universal_actions::ActionAvailability::Disabled {
                reason: "disabled".into(),
            };
            assert!(!receipt.admits(&altered));
            altered = execute.clone();
            if let UniversalActionOperation::InvokePrimary(candidate) = &mut altered.operation {
                candidate.action = if closes { "window:switch:42" } else { "window:close:42" }.into();
            }
            assert!(receipt.dispatch_row(&altered).is_none());
            assert_eq!(receipt.dispatch_row(close).unwrap().operation, WindowOperation::Close);
            let activate = choices.iter().find(|choice| choice.id == action_ids::WINDOW_ACTIVATE).unwrap();
            assert!(receipt.admits(activate));
            assert!(!receipt.admits_secondary_close(activate));
            assert_eq!(choices.iter().filter(|choice| receipt.admits(choice)).count(), 3);
            let switch = receipt.dispatch_row(activate).unwrap();
            assert_eq!(switch.identity, identity);
            assert_eq!(switch.operation, WindowOperation::Switch);
            assert_eq!(switch.action.action, "window:switch:42");
            assert_eq!(switch.action.label, "Switch to Editor");
            assert!(row_matches_action(&switch, &switch.action));
            let mut wrong = activate.clone();
            wrong.id = action_ids::WINDOW_CLOSE;
            assert!(receipt.dispatch_row(&wrong).is_none());
            wrong = activate.clone();
            wrong.safety = ActionSafety::Destructive;
            assert!(!receipt.admits(&wrong));
            wrong = activate.clone();
            wrong.operation = close.operation.clone();
            assert!(!receipt.admits(&wrong));
            wrong = activate.clone();
            wrong.target = ActionTarget::Window { hwnd: 43 };
            assert!(!receipt.admits(&wrong));
            wrong.operation = UniversalActionOperation::Command {
                command: Command::System(SystemCommand::WindowSwitch(43)), original_action: action.clone(),
            };
            assert!(!receipt.admits(&wrong));
            wrong = activate.clone();
            if let UniversalActionOperation::Command { original_action, .. } = &mut wrong.operation {
                original_action.label.push('!');
            }
            assert!(!receipt.admits(&wrong));
            let mut forged = close.clone();
            forged.target = ActionTarget::Window { hwnd: 43 };
            assert!(!receipt.admits(&forged));
            forged.operation = UniversalActionOperation::Command {
                command: Command::System(SystemCommand::WindowClose(43)), original_action: action,
            };
            assert!(!receipt.admits(&forged));
            let mut unsafe_choice = close.clone();
            unsafe_choice.safety = ActionSafety::Normal;
            assert!(!receipt.admits(&unsafe_choice));
            assert!(owner.sheet_window_current(&receipt, 11, 1));
            assert!(!owner.sheet_window_current(&receipt, 12, 1));
            owner.generation = 12;
            assert!(!owner.sheet_window_current(&receipt, 12, 1));
            owner.generation = 11;
            owner.rows.insert(2, receipt.row.clone());
            assert!(!owner.sheet_window_current(&receipt, 11, 2));
            owner.rows.get_mut(&1).unwrap().published_title = "Changed".into();
            assert!(!owner.sheet_window_current(&receipt, 11, 1));
            owner.rows.get_mut(&1).unwrap().published_title = descriptor.title.clone();
            owner.rows.get_mut(&1).unwrap().identity.native.tid += 1;
            assert!(!owner.sheet_window_current(&receipt, 11, 1));
            owner.rows.insert(1, receipt.row.clone());
            assert!(owner.sheet_window_current(&receipt, 11, 1));
            owner.epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            assert!(!owner.sheet_pin_current(&receipt, 11, 1, pin, query, false));
            assert!(!owner.sheet_window_current(&receipt, 11, 1));
            owner.retire();
            assert!(!owner.sheet_pin_current(&receipt, 11, 1, pin, query, false));
            assert!(!owner.sheet_window_current(&receipt, 11, 1));
        }
    }

    #[test]
    fn windows_query_gate_and_publication_require_current_identity() {
        assert!(query_is_windows("kind:windows WIN Editor"));
        assert!(!query_is_windows("window Editor"));
        assert!(!query_is_windows("= 3+4"));
        let plugins = HashSet::from(["windows".to_owned()]);
        let disabled = HashMap::from([("windows".to_owned(), Vec::new())]);
        assert_eq!(enabled(Some(&plugins), None), cfg!(windows));
        assert!(!enabled(Some(&plugins), Some(&disabled)));
        assert!(!enabled(Some(&HashSet::new()), None));
        assert!(publication_current(
            1, 1, 3, 3, "win x", "win x", "win x", true, false, true
        ));
        assert!(!publication_current(
            1, 2, 3, 3, "win x", "win x", "win x", true, false, true
        ));
        assert!(!publication_current(
            1, 1, 3, 4, "win x", "win x", "win x", true, false, true
        ));
        assert!(!publication_current(
            1, 1, 3, 3, "win x", "win x", "win y", true, false, true
        ));
        assert!(!publication_current(
            1, 1, 3, 3, "win x", "win x", "win x", true, false, false
        ));
        let action = Action {
            label: "Switch to Editor".into(),
            desc: "Windows".into(),
            action: "window:switch:42".into(),
            args: None,
        };
        assert!(action_is_operation("windows", &action));
        assert!(!action_is_operation("other", &action));
        let mut close = action;
        close.action = "window:close:42".into();
        assert!(action_is_operation("windows", &close));
        assert!(!action_is_operation("other", &close));
        close.args = Some("payload".into());
        assert!(!action_is_operation("windows", &close));
    }

    #[test]
    fn paired_snapshot_respects_provider_gates_and_exact_operation() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
        use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        let descriptor = WindowDescriptor { title: "Editor".into(), hwnd: 42, pid: 7,
            executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let rows = [WindowOperation::Switch, WindowOperation::Close].map(|operation| WindowOperationRow {
            operation, identity: identity.clone(), published_title: descriptor.title.clone(), action: Action {
                label: if operation == WindowOperation::Switch { "Switch to Editor" } else { "Close Editor" }.into(),
                desc: "Windows".into(), action: if operation == WindowOperation::Switch { "window:switch:42" } else { "window:close:42" }.into(), args: None,
            },
        });
        let plugin = SnapshotPlugin(&rows);
        let enabled = HashSet::from(["windows".to_owned()]);
        let routed = super::super::search_providers::search_routed([&plugin as &dyn Plugin], "win Editor", Some(&enabled), None);
        assert_eq!(routed.len(), 2);
        assert_eq!(routed.iter().filter(|(name, action)| action_is_operation(name, action)).count(), 2);
        assert!(row_matches_action(&rows[0], &rows[0].action));
        assert!(row_matches_action(&rows[1], &rows[1].action));
        let mut forged = rows[1].clone(); forged.operation = WindowOperation::Switch;
        assert!(!row_matches_action(&forged, &forged.action));
        let mut forged = rows[1].clone(); forged.identity.native.hwnd = 99;
        assert!(!row_matches_action(&forged, &forged.action));
        let disabled = HashMap::from([("windows".to_owned(), Vec::new())]);
        assert!(super::super::search_providers::search_routed([&plugin as &dyn Plugin], "win Editor", Some(&enabled), Some(&disabled)).is_empty());
        assert!(super::super::search_providers::search_routed([&plugin as &dyn Plugin], "win Editor", Some(&HashSet::new()), None).is_empty());
    }
}
