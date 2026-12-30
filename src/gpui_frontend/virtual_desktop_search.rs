//! Snapshot-backed Virtual Desktop search and checked desktop switching.
use super::*;
use multi_launcher::commands::{VirtualDesktopCommand, parse_action};
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::virtual_desktop::VirtualDesktopPlugin;
use multi_launcher::virtual_desktop::{
    AdjacentDirection, VirtualDesktopId, VirtualDesktopService, VirtualDesktopSnapshot,
    VirtualDesktopMutation, VirtualDesktopSelector, adjacent_index,
};
use std::sync::atomic::AtomicBool;
use multi_launcher::window_catalog::{WindowSwitchIdentity, WindowCatalogSnapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WindowReceipt {
    identity: WindowSwitchIdentity,
    birth: u64,
}

fn window_receipt(hwnd: usize) -> Option<WindowReceipt> {
    let identity = multi_launcher::window_catalog::current_switch_identity(hwnd)?;
    let birth = multi_launcher::window_catalog::process_creation_filetime(identity.native.pid)?;
    Some(WindowReceipt { identity, birth })
}

pub(super) fn capture_active_origin(origin: &multi_launcher::active_window::ExternalForegroundWindow) -> Option<WindowReceipt> {
    let (hwnd, pid, tid) = origin.identity();
    let foreground = || super::current_foreground_identity().is_some_and(|live|
        live.hwnd == hwnd && live.process_id == pid && live.thread_id == tid);
    if !foreground() || pid == std::process::id() { return None; }
    let receipt = window_receipt(hwnd)?;
    (receipt.identity.native.pid == pid && receipt.identity.native.tid == tid && foreground()
        && window_receipt(hwnd).as_ref() == Some(&receipt))
        .then_some(receipt)
}

fn active_origin_current(issued: Option<&(u64, WindowReceipt)>, revision: u64, window: &WindowReceipt) -> bool {
    issued.is_some_and(|(saved_revision, saved)| *saved_revision == revision && saved == window)
}

pub(super) fn active_origin_for_reveal(
    captured: Option<WindowReceipt>,
    revision: u64,
    was_visible: bool,
    activation_accepted: bool,
    source_matches: bool,
) -> Option<(u64, WindowReceipt)> {
    if was_visible || !activation_accepted || !source_matches { return None; }
    captured.map(|origin| (revision, origin))
}

fn active_query(query: &str) -> bool {
    let query = split_action_filters(query).0;
    let mut terms = query.split_whitespace();
    if !terms.next().is_some_and(|word| word.eq_ignore_ascii_case("vd")) { return false; }
    match terms.next() {
        None => true,
        Some(word) if word.eq_ignore_ascii_case("list") => terms.next().is_none(),
        Some(word) if word.eq_ignore_ascii_case("move") => terms.next().is_some_and(|word| word.eq_ignore_ascii_case("active")),
        _ => false,
    }
}

fn follow_after_move(
    moved: Result<(), String>, follow: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    moved?;
    follow().map_err(|error| format!("Window moved, but follow failed: {error}"))
}

fn window_foreground_matches(
    foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
    window: &WindowReceipt, backend: &dyn DesktopBackend,
) -> bool {
    foreground == Some(window.identity.native) && backend.window_current(window)
}

fn projected_window_receipt(
    hwnd: usize, pid: u32, moving: bool, navigation: Option<&WindowReceipt>,
    live: impl FnOnce(usize) -> Option<WindowReceipt>,
) -> Option<WindowReceipt> {
    let current = live(hwnd).filter(|r| r.identity.native.hwnd == hwnd && r.identity.native.pid == pid)?;
    if moving && navigation != Some(&current) { return None; }
    Some(current)
}

trait DesktopBackend: Send + Sync {
    fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String>;
    fn switch(
        &self,
        id: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot,
        current: &dyn Fn() -> bool,
    ) -> Result<(), String>;
    fn window_current(&self, window: &WindowReceipt) -> bool {
        window_receipt(window.identity.native.hwnd).as_ref() == Some(window)
    }
    fn desktop_for_window(&self, hwnd: usize) -> Result<Option<VirtualDesktopId>, String> {
        VirtualDesktopService.desktops_for_windows(&[hwnd]).map_err(|e| e.to_string())?
            .into_iter().find(|(window, _)| *window == hwnd)
            .map(|(_, id)| id).ok_or_else(|| "Window desktop unavailable".into())
    }
    fn move_window(&self, window: &WindowReceipt, id: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot, current: &dyn Fn() -> bool) -> Result<(), String> {
        let _ = (window, id, expected, current);
        Err("Window movement is unavailable".into())
    }
    fn mutate(&self, mutation: &VirtualDesktopMutation, expected: &VirtualDesktopSnapshot,
        current: &dyn Fn() -> bool) -> Result<(), String> {
        let _ = (mutation, expected, current);
        Err("Virtual Desktop modification is unavailable".into())
    }
}

struct NativeDesktop;
impl DesktopBackend for NativeDesktop {
    fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String> {
        VirtualDesktopService.snapshot().map_err(|e| e.to_string())
    }
    fn switch(
        &self,
        id: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot,
        current: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        VirtualDesktopService
            .switch_to_snapshot_guarded(id, expected, current)
            .map_err(|e| e.to_string())
    }
    fn move_window(&self, window: &WindowReceipt, id: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot, current: &dyn Fn() -> bool) -> Result<(), String> {
        VirtualDesktopService.move_window_snapshot_guarded(window.identity.native.hwnd, id, expected,
            &|| current() && self.window_current(window)).map_err(|e| e.to_string())
    }
    fn mutate(&self, mutation: &VirtualDesktopMutation, expected: &VirtualDesktopSnapshot,
        current: &dyn Fn() -> bool) -> Result<(), String> {
        VirtualDesktopService.mutate_snapshot_guarded(mutation, expected, current).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Information(VirtualDesktopId),
    Settings,
    Switch(Option<VirtualDesktopId>),
    Activate(WindowReceipt),
    Move { window: WindowReceipt, desktop: VirtualDesktopId, follow: bool },
    Query { text: String, window: Option<WindowReceipt> },
    Mutation(VirtualDesktopMutation),
    InvalidMutation(String),
    Launch(multi_launcher::commands::VirtualDesktopLaunchPayload),
    WorkspaceBinding { basis: multi_manager::WorkspaceBindingBasis, id: String, binding: Option<multi_launcher::virtual_desktop::VirtualDesktopBinding> },
    WorkspaceQuery { basis: multi_manager::WorkspaceBindingBasis, id: String, text: String },
}

#[derive(Clone)]
struct WorkspaceNavigation {
    basis: multi_manager::WorkspaceBindingBasis,
    id: String,
    text: String,
}

impl WorkspaceNavigation {
    fn applies_to(&self, query: &str) -> bool {
        let prefix = self.text.trim_end();
        query.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            && query.get(prefix.len()..).is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
    }
    fn current(&self, basis: &multi_manager::WorkspaceBindingBasis) -> bool { &self.basis == basis }
}

pub(super) fn workspace_query(query: &str) -> bool {
    let effective = split_action_filters(query).0;
    let mut parts = effective.split_whitespace();
    parts.next().is_some_and(|s| s.eq_ignore_ascii_case("vd"))
        && parts.next().is_some_and(|s| s.eq_ignore_ascii_case("bind") || s.eq_ignore_ascii_case("unbind"))
        && parts.next().is_some_and(|s| s.eq_ignore_ascii_case("workspace"))
}

pub(super) fn workspace_refresh_ready(query: &str, eligible: bool, basis_ready: bool, external_pending: bool) -> bool {
    workspace_query(query) && eligible && basis_ready && !external_pending
}

fn project_workspace(query: &str, snapshot: VirtualDesktopSnapshot, basis: multi_manager::WorkspaceBindingBasis, navigation: Option<WorkspaceNavigation>) -> Projection {
    let descriptors = basis.rows.iter().map(|row| multi_launcher::multi_manager::workspace_catalog::WorkspaceDescriptor { id: row.id.clone(), name: row.name.clone() }).collect::<Vec<_>>();
    let actions = VirtualDesktopPlugin::search_workspace_snapshot(query, &snapshot, &descriptors).unwrap_or_default();
    let mut rows = Vec::new();
    let mut diagnostics = Vec::new();
    for action in actions {
        let target = match parse_action(&action).ok() {
            Some(Command::VirtualDesktop(VirtualDesktopCommand::BindWorkspace { workspace_id, target, cached_name })) => {
                let Ok(id) = VirtualDesktopId::parse(&target) else { continue; };
                Target::WorkspaceBinding { basis: basis.clone(), id: workspace_id, binding: Some(multi_launcher::virtual_desktop::VirtualDesktopBinding { id, cached_name }) }
            }
            Some(Command::VirtualDesktop(VirtualDesktopCommand::UnbindWorkspace { workspace_id })) =>
                Target::WorkspaceBinding { basis: basis.clone(), id: workspace_id, binding: None },
            _ => {
                if let Some(text) = action.action.strip_prefix("query:") {
                    if workspace_query(text) {
                        let mut matches = descriptors.iter().filter(|row| {
                            let label = if row.name.trim().is_empty() { row.id.as_str() } else { row.name.trim() };
                            text == format!("vd bind workspace {label} ")
                        });
                        let Some(row) = matches.next() else { continue; };
                        if matches.next().is_some() { continue; }
                        Target::WorkspaceQuery { basis: basis.clone(), id: row.id.clone(), text: text.into() }
                    }
                    else { diagnostics.push(action); continue; }
                } else { continue; }
            }
        };
        if let Target::WorkspaceBinding { id, .. } = &target
            && basis.rows.iter().filter(|row| &row.id == id).count() != 1 { continue; }
        if let Some(navigation) = &navigation {
            if !navigation.current(&basis) { continue; }
            if let Target::WorkspaceBinding { id, .. } | Target::WorkspaceQuery { id, .. } = &target
                && id != &navigation.id { continue; }
        }
        rows.push((action, target));
    }
    Projection { query: query.into(), snapshot: Some(snapshot), rows, diagnostics, catalog_generation: None, launch_source: None, workspace_source: Some(basis), active_origin: None }
}

fn validate_mutation(mutation: &VirtualDesktopMutation, snapshot: &VirtualDesktopSnapshot) -> Result<(), String> {
    match mutation {
        VirtualDesktopMutation::Create if snapshot.capabilities.creation => Ok(()),
        VirtualDesktopMutation::Close { .. } if snapshot.desktops.len() <= 1 =>
            Err("Cannot close the only virtual desktop".into()),
        VirtualDesktopMutation::Close { current } if snapshot.capabilities.closing
            && snapshot.desktops.len() > 1 && snapshot.current().is_ok_and(|d| &d.id == current) => Ok(()),
        VirtualDesktopMutation::Rename { target, name } if snapshot.capabilities.renaming => {
            let name = name.trim();
            if name.is_empty() { return Err("Virtual Desktop name cannot be empty".into()); }
            if !snapshot.desktops.iter().any(|d| &d.id == target) {
                return Err("Virtual Desktop no longer exists".into());
            }
            if snapshot.desktops.iter().any(|d| &d.id != target
                && d.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))) {
                return Err(format!("Another virtual desktop is already named {name:?}"));
            }
            Ok(())
        }
        _ => Err("Virtual Desktop modification is unavailable or superseded".into()),
    }
}

struct Projection {
    query: String,
    snapshot: Option<VirtualDesktopSnapshot>,
    rows: Vec<(Action, Target)>,
    diagnostics: Vec<Action>,
    catalog_generation: Option<u64>,
    launch_source: Option<(Arc<AtomicU64>, u64)>,
    workspace_source: Option<multi_manager::WorkspaceBindingBasis>,
    active_origin: Option<(u64, WindowReceipt)>,
}

/// Window identities are sampled independently of the desktop snapshot. A desktop
/// switch may change the catalog generation, so the captured identities survive
/// the handoff while the foreground window is checked again at settlement.
#[derive(Clone)]
pub(super) struct GestureCatalog {
    windows: Arc<HashMap<usize, WindowReceipt>>,
}

fn capture_gesture_catalog(catalog: &multi_launcher::window_catalog::WindowCatalog) -> Option<GestureCatalog> {
    let mut generation = catalog.generation();
    if generation == 0 {
        let snapshot = catalog.refresh_and_wait(std::time::Duration::from_secs(3)).ok()?;
        generation = snapshot.generation;
    }
    if generation == 0 { return None; }
    let windows = catalog.snapshot();
    let mut captured = HashMap::new();
    for window in windows.iter() {
        let Some(receipt) = window_receipt(window.hwnd) else { continue; };
        if receipt.identity.native.pid == window.pid
            && receipt.identity.descriptor.matches(window)
            && captured.insert(window.hwnd, receipt).is_some()
        { return None; }
    }
    (catalog.generation() == generation).then_some(GestureCatalog { windows: Arc::new(captured) })
}

/// Only an explicit GUID in the user's command can authorize a gesture switch.
pub(super) fn gesture_switch_id(query: &str) -> Option<VirtualDesktopId> {
    let (effective, _) = split_action_filters(query);
    let mut words = effective.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("vd") || !words.next()?.eq_ignore_ascii_case("switch") { return None; }
    let token = words.next()?;
    if words.next().is_some() { return None; }
    let id = VirtualDesktopId::parse(token).ok()?;
    (token.eq_ignore_ascii_case(id.as_str()) || token.eq_ignore_ascii_case(&format!("{{{id}}}"))).then_some(id)
}

fn gesture_switch_target(query: &str, row: &Action, target: &Target, snapshot: &VirtualDesktopSnapshot) -> Option<VirtualDesktopId> {
    let id = gesture_switch_id(query)?;
    if !matches!(parse_action(row).ok()?, Command::VirtualDesktop(VirtualDesktopCommand::Switch { target })
        if VirtualDesktopId::parse(&target).ok().as_ref() == Some(&id))
        || !matches!(target, Target::Switch(Some(actual)) if actual == &id)
        || !snapshot.capabilities.enumeration || !snapshot.capabilities.direct_switching
        || snapshot.desktops.iter().filter(|d| d.id == id).count() != 1
        || snapshot.current().ok()?.id == id
    { return None; }
    Some(id)
}

fn gesture_foreground_with(
    initiating: ForegroundIdentity, foreground: Option<ForegroundIdentity>, catalog: &GestureCatalog,
    target: &VirtualDesktopId, backend: &dyn DesktopBackend, foreground_after: impl FnOnce() -> Option<ForegroundIdentity>,
) -> Option<ForegroundIdentity> {
    let foreground = foreground?;
    if foreground == initiating { return None; }
    let window = catalog.windows.get(&foreground.hwnd)?;
    let native = window.identity.native;
    if native.pid != foreground.process_id || native.tid != foreground.thread_id
        || !backend.window_current(window)
        || !backend.snapshot().is_ok_and(|snapshot| snapshot.current().is_ok_and(|d| &d.id == target))
        || !backend.desktop_for_window(native.hwnd).is_ok_and(|id| id.as_ref() == Some(target))
        || foreground_after() != Some(foreground)
    { return None; }
    Some(foreground)
}

#[cfg(test)]
fn project(query: &str, snapshot: VirtualDesktopSnapshot) -> Projection {
    project_with_active(query, snapshot, None)
}

fn project_with_active(query: &str, snapshot: VirtualDesktopSnapshot, active_origin: Option<(u64, WindowReceipt)>) -> Projection {
    let actions = VirtualDesktopPlugin::search_bounded_snapshot(query, &snapshot);
    let diagnostics = actions
        .iter()
        .filter(|action| action.action == "query:vd ")
        .cloned()
        .collect();
    let mut listed = snapshot.desktops.iter();
    let rows = actions
        .into_iter()
        .filter_map(|action| {
            let target = match parse_action(&action).ok()? {
                Command::VirtualDesktop(VirtualDesktopCommand::Settings) => Target::Settings,
                Command::Query(multi_launcher::commands::QueryCommand::Set { query: text, argument: None })
                    if action.action == "query:vd rules " && text == "vd rules " =>
                        Target::Query { text, window: None },
                Command::VirtualDesktop(VirtualDesktopCommand::List) => {
                    Target::Information(listed.next()?.id.clone())
                }
                Command::VirtualDesktop(VirtualDesktopCommand::Current) => {
                    Target::Information(snapshot.current().ok()?.id.clone())
                }
                Command::VirtualDesktop(VirtualDesktopCommand::Switch { target }) => {
                    let id = VirtualDesktopId::parse(&target).ok()?;
                    if !snapshot.capabilities.direct_switching
                        || !snapshot.desktops.iter().any(|d| d.id == id)
                    {
                        return None;
                    }
                    Target::Switch(Some(id))
                }
                Command::VirtualDesktop(VirtualDesktopCommand::MoveActiveWindow { target, follow }) => {
                    let desktop = VirtualDesktopId::parse(&target).ok()?;
                    let window = active_origin.as_ref()?.1.clone();
                    if !snapshot.capabilities.window_movement || !snapshot.desktops.iter().any(|d| d.id == desktop) { return None; }
                    Target::Move { window, desktop, follow }
                }
                Command::VirtualDesktop(VirtualDesktopCommand::SwitchNext)
                | Command::VirtualDesktop(VirtualDesktopCommand::SwitchPrevious) => {
                    if !snapshot.capabilities.direct_switching {
                        return None;
                    }
                    let direction = if action.action == "vd:next" {
                        AdjacentDirection::Next
                    } else {
                        AdjacentDirection::Previous
                    };
                    let index = adjacent_index(&snapshot, direction).ok()?;
                    Target::Switch(index.map(|i| snapshot.desktops[i].id.clone()))
                }
                Command::VirtualDesktop(VirtualDesktopCommand::Create) =>
                    Target::Mutation(VirtualDesktopMutation::Create),
                Command::VirtualDesktop(VirtualDesktopCommand::CloseCurrent) =>
                    Target::Mutation(VirtualDesktopMutation::Close { current: snapshot.current().ok()?.id.clone() }),
                Command::VirtualDesktop(VirtualDesktopCommand::Rename { target, name }) => {
                    match VirtualDesktopSelector::parse(&target).and_then(|selector|
                        snapshot.resolve(&selector).map(|desktop| desktop.id.clone())) {
                        Ok(target) => Target::Mutation(VirtualDesktopMutation::Rename { target, name: name.trim().into() }),
                        Err(error) => Target::InvalidMutation(error.to_string()),
                    }
                }
                _ => return None,
            };
            Some((action, target))
        })
        .collect();
    Projection {
        query: query.to_owned(),
        snapshot: Some(snapshot),
        rows,
        diagnostics,
        catalog_generation: None,
        launch_source: None,
        workspace_source: None,
        active_origin,
    }
}

fn project_windows(
    query: &str, snapshot: VirtualDesktopSnapshot, catalog: &WindowCatalogSnapshot,
    receipt: &dyn Fn(usize, u32) -> Option<WindowReceipt>,
    describe: &dyn Fn(usize) -> Option<multi_launcher::window_catalog::WindowDescriptor>,
) -> Projection {
    let actions = VirtualDesktopPlugin::search_window_snapshot(query, &snapshot, catalog, describe)
        .unwrap_or_default();
    let mut rows = Vec::new();
    let mut diagnostics = Vec::new();
    let capture = |hwnd| {
        let window = catalog.windows.iter().find(|window| window.hwnd == hwnd)?;
        receipt(hwnd, window.pid)
    };
    for action in actions {
        let target = match parse_action(&action) {
            Ok(Command::VirtualDesktop(VirtualDesktopCommand::ActivateWindow { hwnd })) =>
                capture(hwnd).map(Target::Activate),
            Ok(Command::VirtualDesktop(VirtualDesktopCommand::MoveWindow { hwnd, target, follow })) =>
                VirtualDesktopId::parse(&target).ok().filter(|id|
                    snapshot.capabilities.window_movement && snapshot.desktops.iter().any(|d| &d.id == id))
                    .and_then(|desktop| capture(hwnd).map(|window| Target::Move { window, desktop, follow })),
            _ => action.action.strip_prefix("query:").and_then(|text| {
                if let Some(hwnd) = text.strip_prefix("vd windows move ") {
                    let hwnd = hwnd.trim().parse::<usize>().ok()?;
                    Some(Target::Query { text: text.to_owned(), window: Some(capture(hwnd)?) })
                } else if text.starts_with("vd windows details ") {
                    Some(Target::Query { text: text.to_owned(), window: None })
                } else { None }
            }),
        };
        if let Some(target) = target { rows.push((action, target)); }
        else { diagnostics.push(action); }
    }
    Projection { query: query.to_owned(), snapshot: Some(snapshot), rows, diagnostics,
        catalog_generation: Some(catalog.generation), launch_source: None, workspace_source: None, active_origin: None }
}

fn project_launch(query: &str, snapshot: VirtualDesktopSnapshot, actions: &[Action], timeout: u64,
    source: (Arc<AtomicU64>, u64)) -> Projection {
    let actions = VirtualDesktopPlugin::search_launch_snapshot(query, &snapshot, actions, timeout).unwrap_or_default();
    let mut rows = Vec::new();
    let mut diagnostics = Vec::new();
    for action in actions {
        match parse_action(&action) {
            Ok(Command::VirtualDesktop(VirtualDesktopCommand::Launch(payload)))
                if snapshot.desktops.iter().any(|d| d.id.as_str() == payload.target) =>
                rows.push((action, Target::Launch(payload))),
            _ if action.action.starts_with("query:vd launch ") =>
                rows.push((action.clone(), Target::Query { text: action.action[6..].to_owned(), window: None })),
            _ => diagnostics.push(action),
        }
    }
    Projection { query: query.into(), snapshot: Some(snapshot), rows, diagnostics,
        catalog_generation: None, launch_source: Some(source), workspace_source: None, active_origin: None }
}

#[derive(Clone)]
pub(super) struct Authority {
    action: Action,
    target: Target,
    snapshot: VirtualDesktopSnapshot,
    backend: Arc<dyn DesktopBackend>,
    epoch: Arc<AtomicU64>,
    revision: u64,
    claimed: Arc<AtomicBool>,
    active_origin_revision: Option<u64>,
    launch_source: Option<(Arc<AtomicU64>, u64)>,
    launch_catalog: Option<Arc<multi_launcher::window_catalog::WindowCatalog>>,
    launched: Arc<Mutex<Option<multi_launcher::virtual_desktop::launch::LaunchWindowIdentity>>>,
    gesture: Option<(super::gesture_query::GestureDesktopReceipt, GestureCatalog)>,
}

impl Authority {
    pub(super) fn same_gesture_switch(&self, other: &Self) -> bool {
        self.action == other.action && self.target == other.target && self.snapshot == other.snapshot
            && Arc::ptr_eq(&self.epoch, &other.epoch) && self.revision == other.revision && self.live() && other.live()
    }
    pub(super) fn with_gesture(mut self, receipt: super::gesture_query::GestureDesktopReceipt, catalog: GestureCatalog) -> Self {
        self.gesture = Some((receipt, catalog));
        self
    }
    pub(super) fn gesture_receipt(&self) -> Option<&super::gesture_query::GestureDesktopReceipt> {
        self.gesture.as_ref().map(|(receipt, _)| receipt)
    }
    pub(super) fn gesture_target(&self) -> Option<&VirtualDesktopId> {
        match &self.target { Target::Switch(Some(id)) if self.gesture.is_some() => Some(id), _ => None }
    }
    pub(super) fn gesture_foreground(&self, initiating: ForegroundIdentity) -> Option<ForegroundIdentity> {
        let (_, catalog) = self.gesture.as_ref()?;
        let target = self.gesture_target()?;
        gesture_foreground_with(initiating, super::current_foreground_identity(), catalog, target,
            self.backend.as_ref(), super::current_foreground_identity)
    }
    pub(super) fn active_origin_is_current(&self, visibility: &RootVisibility, revision: u64) -> bool {
        if self.action.action != "vd:move-active" { return true; }
        let Target::Move { window, .. } = &self.target else { return false; };
        #[cfg(windows)]
        if visibility.has_current_visibility_request() { return false; }
        self.active_origin_revision == Some(revision)
            && visibility.request_revision.load(Ordering::Acquire) == revision
            && visibility.virtual_desktop_origin.lock().is_ok_and(|issued| active_origin_current(issued.as_ref(), revision, window))
            && self.backend.window_current(window)
    }
    pub(super) fn is_launch(&self) -> bool { matches!(self.target, Target::Launch(_)) }
    pub(super) fn attach_launch_catalog(&mut self, catalog: Arc<multi_launcher::window_catalog::WindowCatalog>) {
        self.launch_catalog = Some(catalog);
    }
    pub(super) fn execute_launch(&self, initiating: multi_launcher::window_catalog::WindowNativeIdentity,
        before: &dyn Fn() -> bool, after: Arc<dyn Fn() -> bool + Send + Sync>, claim: &dyn Fn() -> bool) -> Result<(), String> {
        let Target::Launch(payload) = &self.target else { return Err("Invalid launch".into()); };
        let catalog = self.launch_catalog.clone().ok_or("Window catalog unavailable")?;
        if !self.live() || !before() || self.claimed.swap(true, Ordering::AcqRel)
            || self.backend.snapshot()? != self.snapshot { return Err("Launch was superseded".into()); }
        let authority = self.clone();
        let before_authority = self.clone();
        let window = multi_launcher::virtual_desktop::launch::launch_on_desktop_guarded(payload, catalog, &self.snapshot, initiating,
            &|| before_authority.live() && before(), claim, Arc::new(move || authority.live() && after()))
            .map_err(|e| e.to_string())?;
        *self.launched.lock().map_err(|_| "Launch receipt unavailable")? = Some(window);
        Ok(())
    }
    pub(super) fn is_mutation(&self) -> bool {
        matches!(self.target, Target::Mutation(_) | Target::WorkspaceBinding { .. })
    }
    pub(super) fn query_target(&self) -> Option<&str> {
        match &self.target { Target::Query { text, .. } | Target::WorkspaceQuery { text, .. } => Some(text), _ => None }
    }

    pub(super) fn workspace_basis(&self) -> Option<&multi_manager::WorkspaceBindingBasis> {
        match &self.target { Target::WorkspaceBinding { basis, .. } | Target::WorkspaceQuery { basis, .. } => Some(basis), _ => None }
    }
    pub(super) fn is_workspace_binding(&self) -> bool { matches!(self.target, Target::WorkspaceBinding { .. }) }
    pub(super) fn verify_workspace_binding(&self, current: &dyn Fn() -> bool) -> Result<(), String> {
        let Target::WorkspaceBinding { basis, .. } = &self.target else { return Err("Invalid workspace binding".into()); };
        if !self.live() || !current() || self.claimed.swap(true, Ordering::AcqRel)
            || self.backend.snapshot()? != self.snapshot
            || !multi_launcher::multi_manager::store::checked_workspace_source_is_current(&basis.snapshot) || !current()
        { return Err("Workspace or desktop source changed; search again.".into()); }
        Ok(())
    }
    pub(super) fn apply_workspace_binding(&self, root: &mut RootWindow, cx: &mut Context<RootWindow>) -> Result<(), String> {
        let Target::WorkspaceBinding { basis, id, binding } = &self.target else { return Err("Invalid workspace binding".into()); };
        if !self.live() || !self.claimed.load(Ordering::Acquire) { return Err("Workspace binding was superseded".into()); }
        root.apply_workspace_binding(basis, id, binding.clone(), cx)
    }

    pub(super) fn foreground_target_current(&self) -> bool {
        if let Target::Launch(payload) = &self.target {
            if !payload.follow { return false; }
            return self.launched.lock().ok().and_then(|w| w.clone()).is_some_and(|w|
                super::current_foreground_identity().is_some_and(|f| f.hwnd == w.window.native.hwnd
                    && f.process_id == w.window.native.pid && f.thread_id == w.window.native.tid)
                    && multi_launcher::virtual_desktop::launch::launch_window_current(&w));
        }
        let window = match &self.target {
            Target::Activate(window) | Target::Move { window, follow: true, .. } => window,
            _ => return false,
        };
        let foreground = super::current_foreground_identity().map(|f|
            multi_launcher::window_catalog::WindowNativeIdentity {
                hwnd: f.hwnd, pid: f.process_id, tid: f.thread_id,
            });
        window_foreground_matches(foreground, window, self.backend.as_ref())
    }

    pub(super) fn window_hosted(&self) -> bool {
        matches!(self.target, Target::Activate(_) | Target::Move { follow: true, .. })
    }

    pub(super) fn requires_foreground_handoff(&self) -> bool {
        self.window_hosted() || matches!(self.target, Target::Switch(Some(_)) | Target::Mutation(VirtualDesktopMutation::Close { .. }) | Target::Launch(multi_launcher::commands::VirtualDesktopLaunchPayload { follow: true, .. }))
    }

    pub(super) fn exact_foreground_handoff(&self) -> bool {
        self.window_hosted() || matches!(self.target, Target::Launch(multi_launcher::commands::VirtualDesktopLaunchPayload { follow: true, .. }))
    }

    pub(super) fn execute_window_hosted(
        &self, initiating: multi_launcher::window_catalog::WindowNativeIdentity,
        current: &dyn Fn() -> bool, receipt_current: Arc<dyn Fn() -> bool + Send + Sync>,
        claim: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        if matches!(self.target, Target::Activate(_)) {
            if !current() { return Err("Window activation was superseded".into()); }
            return self.activate_window(initiating, receipt_current, claim);
        }
        let Target::Move { window, desktop, follow: true } = &self.target else {
            return Err("Invalid window follow target".into());
        };
        let mut move_only = self.clone();
        move_only.target = Target::Move { window: window.clone(), desktop: desktop.clone(), follow: false };
        let moved = move_only.execute_claimed(current, claim);
        let authority = self.clone();
        let window = window.clone();
        let desktop = desktop.clone();
        let checked = multi_launcher::window_activation::CheckedWindowSwitch {
            initiating, selected: window.identity.clone(),
            is_current: Arc::new(move || authority.live() && receipt_current()
                && authority.backend.window_current(&window)
                && VirtualDesktopService.desktops_for_windows(&[window.identity.native.hwnd])
                    .is_ok_and(|ids| ids.iter().any(|(hwnd, id)| *hwnd == window.identity.native.hwnd && id.as_ref() == Some(&desktop)))),
        };
        follow_after_move(moved, || multi_launcher::window_activation::activate_checked_window_switch(checked)
            .map_err(|e| e.to_string()))
    }

    pub(super) fn activate_window(
        &self, initiating: multi_launcher::window_catalog::WindowNativeIdentity,
        current: Arc<dyn Fn() -> bool + Send + Sync>, claim: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let Target::Activate(window) = &self.target else { return Err("Invalid window target".into()); };
        if !self.live() || !current() || self.claimed.swap(true, Ordering::AcqRel)
            || self.backend.snapshot()? != self.snapshot || !self.backend.window_current(window)
            || !claim() { return Err("Window activation was superseded".into()); }
        let authority = self.clone();
        let window = window.clone();
        let checked = multi_launcher::window_activation::CheckedWindowSwitch {
            initiating, selected: window.identity.clone(),
            is_current: Arc::new(move || authority.live() && current() && authority.backend.window_current(&window)),
        };
        multi_launcher::window_activation::activate_checked_window_switch(checked).map_err(|e| e.to_string())
    }
    pub(super) fn matches_action(&self, action: &Action) -> bool {
        self.action == *action
    }
    pub(super) fn live(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision
            && self.launch_source.as_ref().is_none_or(|(epoch, revision)| epoch.load(Ordering::Acquire) == *revision)
            && self.gesture.as_ref().is_none_or(|(receipt, _)| receipt.current())
    }

    pub(super) fn destination_current(&self) -> bool {
        let id = match &self.target {
            Target::Switch(Some(id)) => id.clone(),
            Target::Mutation(VirtualDesktopMutation::Close { current }) => {
                let Some(index) = self.snapshot.desktops.iter().position(|d| &d.id == current) else { return false; };
                let fallback = self.snapshot.desktops.get(index + 1)
                    .or_else(|| index.checked_sub(1).and_then(|i| self.snapshot.desktops.get(i)));
                let Some(fallback) = fallback else { return false; };
                fallback.id.clone()
            }
            _ => return false,
        };
        self.backend
            .snapshot()
            .is_ok_and(|snapshot| snapshot.current().is_ok_and(|desktop| desktop.id == id))
    }

    /// Run off the UI thread. The native switch checks the lease again at the effect boundary.
    pub(super) fn execute(&self, current: &dyn Fn() -> bool) -> Result<(), String> {
        self.execute_claimed(current, &|| true)
    }

    pub(super) fn execute_claimed(
        &self,
        current: &dyn Fn() -> bool,
        claim: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let valid = || self.live() && current();
        if !valid() || self.claimed.swap(true, Ordering::AcqRel) {
            return Err("Virtual Desktop request was superseded".into());
        }
        let snapshot = self.backend.snapshot()?;
        if !snapshot.capabilities.enumeration || snapshot != self.snapshot || !valid() {
            return Err("Virtual Desktop snapshot changed".into());
        }
        if !valid() {
            return Err("Virtual Desktop request was superseded".into());
        }
        match &self.target {
            Target::Information(id) => {
                if !snapshot.desktops.iter().any(|d| &d.id == id) {
                    return Err("Virtual Desktop no longer exists".into());
                }
                Ok(())
            }
            Target::Switch(Some(id)) => {
                if !snapshot.capabilities.direct_switching
                    || !snapshot.desktops.iter().any(|d| &d.id == id)
                {
                    return Err("Virtual Desktop switching is unavailable".into());
                }
                if snapshot.current().is_ok_and(|d| &d.id == id) {
                    return Ok(());
                }
                if !claim() || !valid() {
                    return Err("Virtual Desktop request was superseded".into());
                }
                self.backend.switch(id, &snapshot, &valid)
            }
            Target::Switch(None) => Ok(()),
            Target::Mutation(mutation) => {
                validate_mutation(mutation, &snapshot)?;
                if !claim() || !valid() { return Err("Virtual Desktop request was superseded".into()); }
                self.backend.mutate(mutation, &snapshot, &valid)
            }
            Target::InvalidMutation(error) => Err(error.clone()),
            Target::Launch(_) => Err("Virtual Desktop launch requires its checked host".into()),
            Target::Settings | Target::Query { .. } | Target::Activate(_) | Target::WorkspaceBinding { .. } | Target::WorkspaceQuery { .. } =>
                Err("Virtual Desktop action requires its dedicated host".into()),
            Target::Move { window, desktop, follow } => {
                if *follow { return Err("Window follow requires the checked activation host".into()); }
                if !snapshot.capabilities.window_movement || !snapshot.desktops.iter().any(|d| &d.id == desktop)
                    || !self.backend.window_current(window) || !claim() || !valid() {
                    return Err("Window movement was superseded or is unavailable".into());
                }
                self.backend.move_window(window, desktop, &snapshot, &valid)?;
                Ok(())
            }
        }
    }
}

pub(super) struct Owner {
    backend: Arc<dyn DesktopBackend>,
    epoch: Arc<AtomicU64>,
    projected: Mutex<Option<Projection>>,
    pending: Mutex<Option<(String, u64)>>,
    gesture_catalog: Mutex<Option<GestureCatalog>>,
    #[cfg(windows)]
    next_gesture: Mutex<Option<String>>,
    #[cfg(windows)]
    gesture: Mutex<Option<(String, u64, u64, super::gesture_query::PendingExecution)>>,
    #[cfg(windows)]
    ready_gesture: Mutex<Option<(String, u64, super::gesture_query::PendingExecution)>>,
    navigation: Mutex<Option<WindowReceipt>>,
    workspace_navigation: Mutex<Option<WorkspaceNavigation>>,
    launch_timeout: AtomicU64,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            backend: Arc::new(NativeDesktop),
            epoch: Arc::new(AtomicU64::new(0)),
            projected: Mutex::new(None),
            pending: Mutex::new(None),
            gesture_catalog: Mutex::new(None),
            #[cfg(windows)]
            next_gesture: Mutex::new(None),
            #[cfg(windows)]
            gesture: Mutex::new(None),
            #[cfg(windows)]
            ready_gesture: Mutex::new(None),
            navigation: Mutex::new(None),
            workspace_navigation: Mutex::new(None),
            launch_timeout: AtomicU64::new(10_000),
        }
    }
}

fn eligible(
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("virtual_desktop"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "virtual_desktop")
        && VirtualDesktopPlugin::is_bounded_search(&split_action_filters(query).0)
}

impl Owner {
    #[cfg(windows)]
    pub(super) fn expect_gesture(&self, query: Option<&str>) {
        *self.next_gesture.lock().unwrap_or_else(|e| e.into_inner()) =
            query.filter(|q| gesture_switch_id(q).is_some()).map(str::to_owned);
    }
    #[cfg(windows)]
    pub(super) fn defer_gesture(&self, execution: super::gesture_query::PendingExecution, query: &str, generation: u64)
        -> Result<(), super::gesture_query::PendingExecution> {
        let effective = split_action_filters(query).0;
        let revision = self.epoch.load(Ordering::Acquire);
        if gesture_switch_id(query).is_none() || !self.pending.lock().is_ok_and(|pending|
            pending.as_ref().is_some_and(|(q, g)| q == &effective && *g == generation)) {
            return Err(execution);
        }
        *self.gesture.lock().unwrap_or_else(|e| e.into_inner()) = Some((query.into(), generation, revision, execution));
        Ok(())
    }
    #[cfg(windows)]
    fn take_gesture(&self, query: &str, generation: u64, revision: u64) -> Option<super::gesture_query::PendingExecution> {
        let mut gesture = self.gesture.lock().ok()?;
        if !gesture.as_ref().is_some_and(|(q, g, r, _)| q == query && *g == generation && *r == revision) { return None; }
        gesture.take().map(|(_, _, _, execution)| execution)
    }
    #[cfg(windows)]
    pub(super) fn take_queued_gesture(&self, query: &str, generation: u64) -> Option<super::gesture_query::PendingExecution> {
        let effective = split_action_filters(query).0;
        if !self.pending.lock().ok()?.as_ref().is_some_and(|(q, g)| q == &effective && *g == generation) { return None; }
        self.take_gesture(query, generation, self.epoch.load(Ordering::Acquire))
    }
    #[cfg(windows)]
    pub(super) fn reject_gesture(&self, query: &str, generation: u64) {
        let revision = self.epoch.load(Ordering::Acquire);
        let _ = self.take_gesture(query, generation, revision);
        let mut ready = self.ready_gesture.lock().unwrap_or_else(|e| e.into_inner());
        if ready.as_ref().is_some_and(|(q, g, _)| q == query && *g == generation) { ready.take(); }
    }
    #[cfg(windows)]
    pub(super) fn take_ready_gesture(&self, query: &str, generation: u64) -> Option<super::gesture_query::PendingExecution> {
        let mut ready = self.ready_gesture.lock().ok()?;
        if !ready.as_ref().is_some_and(|(q, g, _)| q == query && *g == generation) { return None; }
        ready.take().map(|(_, _, execution)| execution)
    }
    pub(super) fn fence_launch(&self) {
        self.launch_timeout.store(0, Ordering::Release);
        self.retire();
    }
    pub(super) fn configure_launch(&self, settings: Option<&serde_json::Value>) {
        let settings = settings.and_then(|v| serde_json::from_value::<multi_launcher::plugins::virtual_desktop::VirtualDesktopPluginSettings>(v.clone()).ok()).unwrap_or_default();
        self.launch_timeout.store(settings.launch_timeout_ms.max(1), Ordering::Release);
    }
    pub(super) fn bind_navigation(&self, authority: &Authority) {
        if let Target::Query { window: Some(window), .. } = &authority.target {
            *self.navigation.lock().unwrap_or_else(|e| e.into_inner()) = Some(window.clone());
        }
        if let Target::WorkspaceQuery { basis, id, text } = &authority.target {
            *self.workspace_navigation.lock().unwrap_or_else(|e| e.into_inner()) = Some(WorkspaceNavigation { basis: basis.clone(), id: id.clone(), text: text.clone() });
        }
    }

    fn workspace_navigation_for(&self, query: &str) -> Option<WorkspaceNavigation> {
        let mut navigation = self.workspace_navigation.lock().unwrap_or_else(|e| e.into_inner());
        if !navigation.as_ref().is_some_and(|item| item.applies_to(query)) { *navigation = None; }
        navigation.clone()
    }

    fn navigation_for(&self, query: &str) -> Option<WindowReceipt> {
        let mut navigation = self.navigation.lock().unwrap_or_else(|e| e.into_inner());
        let mut words = query.split_whitespace();
        let hwnd = match (words.next(), words.next(), words.next(), words.next()) {
            (Some(vd), Some(windows), Some(movement), Some(hwnd))
                if vd.eq_ignore_ascii_case("vd") && windows.eq_ignore_ascii_case("windows")
                    && movement.eq_ignore_ascii_case("move") => hwnd.parse::<usize>().ok(),
            _ => None,
        };
        if !navigation.as_ref().is_some_and(|window| Some(window.identity.native.hwnd) == hwnd) {
            *navigation = None;
        }
        navigation.clone()
    }
    pub(super) fn window_catalog_changed(&self, generation: u64) -> bool {
        self.projected.lock().is_ok_and(|p| p.as_ref()
            .and_then(|p| p.catalog_generation).is_some_and(|old| old != generation))
    }
    pub(super) fn workspace_projection_current(&self, query: &str, basis: &multi_manager::WorkspaceBindingBasis) -> bool {
        let query = split_action_filters(query).0;
        self.projected.lock().is_ok_and(|p| p.as_ref().is_some_and(|p|
            p.query == query && p.workspace_source.as_ref() == Some(basis)))
    }
    pub(super) fn retire(&self) {
        *self.navigation.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.retire_projection();
    }

    fn retire_projection(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        *self.projected.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.gesture_catalog.lock().unwrap_or_else(|e| e.into_inner()) = None;
        #[cfg(windows)]
        {
            *self.gesture.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *self.ready_gesture.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    pub(super) fn retire_after_mutation(&self, query: &str) {
        let _ = self.navigation_for(&split_action_filters(query).0);
        self.retire_projection();
    }

    fn has_projection(&self, query: &str) -> bool {
        self.projected
            .lock()
            .is_ok_and(|p| p.as_ref().is_some_and(|p| p.query == query
                && p.launch_source.as_ref().is_none_or(|(epoch, revision)| epoch.load(Ordering::Acquire) == *revision)))
    }

    pub(super) fn identity(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Authority> {
        let effective = split_action_filters(query).0;
        if !eligible(query, enabled, caps) {
            return None;
        }
        let projection = self.projected.lock().ok()?;
        let projection = projection.as_ref()?;
        if projection.query != effective || projection.launch_source.as_ref()
            .is_some_and(|(epoch, revision)| epoch.load(Ordering::Acquire) != *revision) {
            return None;
        }
        let mut matches = projection.rows.iter().filter(|(action, _)| action == row);
        let target = matches.next()?.1.clone();
        if matches.next().is_some() {
            return None;
        }
        Some(Authority {
            action: row.clone(),
            target,
            snapshot: projection.snapshot.clone()?,
            backend: self.backend.clone(),
            epoch: self.epoch.clone(),
            revision: self.epoch.load(Ordering::Acquire),
            claimed: Arc::new(AtomicBool::new(false)),
            active_origin_revision: projection.active_origin.as_ref().map(|(revision, _)| *revision),
            launch_source: projection.launch_source.clone(),
            launch_catalog: None,
            launched: Arc::new(Mutex::new(None)),
            gesture: None,
        })
    }

    pub(super) fn gesture_switch_authority(&self, query: &str, result: &LauncherSearchResult,
        enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<(Authority, GestureCatalog)> {
        if !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "virtual_desktop") { return None; }
        let authority = self.identity(query, &result.action, enabled, caps)?;
        gesture_switch_target(query, &result.action, &authority.target, &authority.snapshot)?;
        let catalog = self.gesture_catalog.lock().ok()?.clone()?;
        Some((authority, catalog))
    }

    pub(super) fn current(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !eligible(query, enabled, caps) {
            return false;
        }
        let effective = split_action_filters(query).0;
        self.projected.lock().is_ok_and(|p| {
            p.as_ref().is_some_and(|projection| {
                projection.query == effective
                    && (projection.diagnostics.contains(row)
                        || projection.rows.iter().any(|(action, _)| action == row))
            })
        })
    }

    /// Settings navigation requires the exact row from the current desktop snapshot.
    pub(super) fn settings_current(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !eligible(query, enabled, caps) {
            return false;
        }
        let Ok(projection) = self.projected.lock() else { return false };
        let Some(projection) = projection.as_ref() else { return false };
        if projection.query != split_action_filters(query).0 || projection.snapshot.is_none() {
            return false;
        }
        let mut matches = projection.rows.iter().filter(|(action, _)| action == row);
        matches.next().is_some_and(|(_, target)| matches!(target, Target::Settings)) && matches.next().is_none()
    }
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        "virtual_desktop"
    }
    fn description(&self) -> &str {
        "Manage Windows virtual desktops (prefix: `vd`)"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["vd"]
    }
    fn commands(&self) -> Vec<Action> {
        [
            "vd",
            "vd list",
            "vd current",
            "vd switch ",
            "vd move active ",
            "vd next",
            "vd previous",
            "vd create ",
            "vd close current ",
            "vd rename ",
            "vd windows ",
            "vd bind workspace ",
            "vd unbind workspace ",
            "vd rules ",
            "vd settings ",
        ]
        .into_iter()
        .map(|query| Action {
            label: query.trim_end().into(),
            desc: "Virtual Desktop".into(),
            action: format!("query:{query}"),
            args: None,
        })
        .collect()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        self.projected
            .lock()
            .ok()
            .and_then(|p| {
                p.as_ref().filter(|p| p.query == query).map(|p| {
                    p.diagnostics
                        .iter()
                        .cloned()
                        .chain(p.rows.iter().map(|(a, _)| a.clone()))
                        .collect()
                })
            })
            .unwrap_or_default()
    }
}

impl RootWindow {
    pub(super) fn gesture_virtual_desktop_current(&self, query: &str, result: &LauncherSearchResult,
        generation: u64, cx: &Context<Self>) -> Option<(Authority, GestureCatalog)> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query
            || self.launcher_results.resolve_result(generation, 0, query).as_ref() != Some(result) { return None; }
        let enabled = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        self.search_catalog.providers.virtual_desktop.gesture_switch_authority(query, result, enabled.as_deref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn deliver_virtual_desktop_gesture(&mut self, query: &str, provisional: u64, cx: &mut Context<Self>) {
        let Some(execution) = self.search_catalog.providers.virtual_desktop.take_ready_gesture(query, provisional) else { return; };
        if self.launcher_results.generation != provisional.wrapping_add(1).max(1)
            || self.query.read(cx).value().as_str() != query { return; }
        self.schedule_gesture_query_execution(execution, true, cx);
    }

    /// A newly acknowledged visibility revision can replace the active-window
    /// source even when the launcher query itself did not change.
    pub(super) fn invalidate_active_desktop_projection(&mut self, query: &str) -> bool {
        if !active_query(query) || !self.virtual_desktop_query_eligible(query) { return false; }
        self.search_catalog.providers.virtual_desktop.retire_projection();
        true
    }

    pub(super) fn virtual_desktop_windows_query(&self, query: &str) -> bool {
        query.split_whitespace().nth(0).is_some_and(|s| s.eq_ignore_ascii_case("vd"))
            && query.split_whitespace().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("windows"))
            && self.project_virtual_desktop(query)
    }
    pub(super) fn virtual_desktop_windows_changed(&mut self, query: &str) -> bool {
        if !self.virtual_desktop_windows_query(query) { return false; }
        let generation = self.shared_window_catalog().window_catalog().generation();
        let owner = &self.search_catalog.providers.virtual_desktop;
        if owner.window_catalog_changed(generation) {
            owner.retire_projection();
            true
        } else { false }
    }

    pub(super) fn virtual_desktop_visible(&self) -> bool {
        !self.restart_admission.is_fenced()
            && json_utility::native_host_current(
                &self.root_visibility,
                self.root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
                self.native_window,
                false,
            )
    }

    pub(super) fn project_virtual_desktop(&self, query: &str) -> bool {
        self.virtual_desktop_query_eligible(query) && self.virtual_desktop_visible()
    }

    pub(super) fn virtual_desktop_query_eligible(&self, query: &str) -> bool {
        if split_action_filters(query).0.split_whitespace().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("launch"))
            && self.search_catalog.providers.virtual_desktop.launch_timeout.load(Ordering::Acquire) == 0 { return false; }
        let enabled = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        eligible(
            query,
            enabled.as_deref(),
            self.enabled_capabilities.as_ref(),
        )
    }

    /// Returns true while a background snapshot is being prepared.
    pub(super) fn start_virtual_desktop_search(
        &mut self,
        query: &str,
        scroll: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let effective = split_action_filters(query).0;
        let workspace_navigation = self.search_catalog.providers.virtual_desktop.workspace_navigation_for(&effective);
        if !self.project_virtual_desktop(query) {
            self.search_catalog.providers.virtual_desktop.retire();
            return false;
        }
        let binding_basis = if workspace_query(&effective) {
            if self.workspace_binding_basis(cx).is_none() {
                let _ = self.prepare_hidden_multi_manager_draft(cx);
            }
            let Some(basis) = self.workspace_binding_basis(cx) else {
                self.search_catalog.providers.virtual_desktop.retire_projection();
                return false;
            };
            Some(basis)
        } else { None };
        let owner = &self.search_catalog.providers.virtual_desktop;
        #[cfg(windows)]
        let capture_gesture = owner.next_gesture.lock().unwrap_or_else(|e| e.into_inner()).take().as_deref() == Some(query);
        #[cfg(not(windows))]
        let capture_gesture = false;
        if let Some(basis) = &binding_basis {
            let stale = owner.projected.lock().is_ok_and(|projection| projection.as_ref().is_some_and(|p| p.workspace_source.as_ref() != Some(basis)));
            if stale { owner.retire_projection(); }
        }
        let active_origin = if active_query(&effective) {
            let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
            self.root_visibility.virtual_desktop_origin.lock().ok().and_then(|origin| origin.clone())
                .filter(|(issued, _)| *issued == revision)
        } else { None };
        if active_query(&effective) && owner.projected.lock().is_ok_and(|projection|
            projection.as_ref().is_some_and(|p| p.active_origin != active_origin)) {
            owner.retire_projection();
        }
        if owner.has_projection(&effective) && !capture_gesture {
            return false;
        }
        if !capture_gesture && !matches!(
            self.relationship_search,
            search_providers::RelationshipFlight::Idle
        ) && owner.pending.lock().is_ok_and(|p| {
            p.as_ref().is_some_and(|(q, generation)| {
                q == &effective && *generation == self.launcher_results.generation
            })
        }) {
            return true;
        }
        let navigation = owner.navigation_for(&effective);
        owner.retire_projection();
        let epoch = owner.epoch.clone();
        let revision = epoch.load(Ordering::Acquire);
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native_window;
        let admission = self.restart_admission.clone();
        let backend = owner.backend.clone();
        let query_for_worker = effective.clone();
        let launch = effective.split_whitespace().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("launch"));
        let launch_data = if launch {
            Some((self.search_catalog.canonical_saved.clone(), owner.launch_timeout.load(Ordering::Acquire),
                self.search_catalog.canonical_epoch.clone(), self.search_catalog.canonical_revision))
        } else { None };
        let window_catalog = if effective.split_whitespace().nth(1)
            .is_some_and(|word| word.eq_ignore_ascii_case("windows")) {
            Some(self.shared_window_catalog())
        } else { None };
        let gesture_window_catalog = capture_gesture.then(|| self.shared_window_catalog().shared_window_catalog());
        self.start_relationship_search(
            move || {
                let current = || {
                    epoch.load(Ordering::Acquire) == revision
                        && !admission.is_fenced()
                        && json_utility::native_host_current(
                            &visibility,
                            visibility_revision,
                            native,
                            false,
                        )
                };
                if !current() {
                    return None;
                }
                let gesture_catalog = gesture_window_catalog.as_ref().and_then(|catalog| capture_gesture_catalog(catalog));
                let snapshot = backend.snapshot();
                if !current() {
                    return None;
                }
                Some((
                    revision,
                    match snapshot {
                        Ok(snapshot) => {
                            if let Some(catalog) = window_catalog {
                                let initial = catalog.window_catalog().snapshot_with_desktops_and_refresh();
                                let ready = if initial.generation == 0 {
                                    catalog.window_catalog().refresh_and_wait(std::time::Duration::from_secs(3)).map(|_| ())
                                } else { Ok(()) };
                                match ready {
                                    Ok(_) => {
                                        let catalog = catalog.window_catalog().snapshot_with_desktops_and_refresh();
                                        project_windows(&query_for_worker, snapshot, &catalog,
                                            &|hwnd, pid| {
                                                let moving = query_for_worker.split_whitespace().nth(2)
                                                    .is_some_and(|s| s.eq_ignore_ascii_case("move"));
                                                projected_window_receipt(hwnd, pid, moving, navigation.as_ref(), window_receipt)
                                            },
                                            &multi_launcher::window_catalog::describe_window_for_search)
                                    }
                                    Err(error) => Projection {
                                        query: query_for_worker, snapshot: None, rows: Vec::new(),
                                        catalog_generation: None,
                                        launch_source: None,
                                        workspace_source: None,
                                        active_origin: None,
                                        diagnostics: vec![Action { label: "Windows are unavailable".into(),
                                            desc: error.into(), action: "query:vd ".into(), args: None }],
                                    },
                                }
                            } else if let Some(basis) = binding_basis {
                                project_workspace(&query_for_worker, snapshot, basis, workspace_navigation)
                            } else if let Some((actions, timeout, source, revision)) = launch_data {
                                project_launch(&query_for_worker, snapshot, &actions, timeout, (source, revision))
                            } else { project_with_active(&query_for_worker, snapshot, active_origin.clone()) }
                        }
                        Err(error) => Projection {
                            query: query_for_worker,
                            snapshot: None,
                            rows: Vec::new(),
                            catalog_generation: None,
                            launch_source: None,
                            workspace_source: None,
                            active_origin: active_origin.clone(),
                            diagnostics: vec![Action {
                                label: "Virtual desktops are unavailable".into(),
                                desc: format!(
                                    "Could not enumerate Windows virtual desktops: {error}"
                                ),
                                action: "query:vd ".into(),
                                args: None,
                            }],
                        },
                    },
                    gesture_catalog,
                ))
            },
            |root, (revision, projection, gesture_catalog), cx| {
                if !root.project_virtual_desktop(&projection.query) {
                    return false;
                }
                if active_query(&projection.query) && !root.root_visibility.virtual_desktop_origin.lock()
                    .is_ok_and(|origin| origin.as_ref().filter(|(issued, _)| *issued == root.root_visibility.request_revision.load(Ordering::Acquire)) == projection.active_origin.as_ref()) {
                    return false;
                }
                if projection.workspace_source.as_ref().is_some_and(|basis| root.workspace_binding_basis(cx).as_ref() != Some(basis)) { return false; }
                let owner = &root.search_catalog.providers.virtual_desktop;
                if owner.epoch.load(Ordering::Acquire) != revision {
                    return false;
                }
                #[cfg(windows)]
                let gesture = owner.take_gesture(&root.launcher_results.query, root.launcher_results.generation, revision);
                owner.retire_projection();
                *owner.gesture_catalog.lock().unwrap_or_else(|e| e.into_inner()) = gesture_catalog.clone();
                #[cfg(windows)]
                if let (Some(execution), Some(_)) = (gesture, gesture_catalog.as_ref()) {
                    *owner.ready_gesture.lock().unwrap_or_else(|e| e.into_inner()) = Some((
                        root.launcher_results.query.clone(), root.launcher_results.generation, execution));
                }
                let generation = projection.catalog_generation;
                *owner.projected.lock().unwrap_or_else(|e| e.into_inner()) = Some(projection);
                if let Some(generation) = generation
                    && root.shared_window_catalog().window_catalog().generation() != generation {
                    root.root_visibility.notify_window_search();
                }
                true
            },
            query.to_owned(),
            scroll,
            cx,
        );
        if !self.restart_admission.is_fenced() {
            *self
                .search_catalog
                .providers
                .virtual_desktop
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                Some((effective, self.launcher_results.generation));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::virtual_desktop::{VirtualDesktopCapabilities, VirtualDesktopInfo};
    use std::sync::atomic::AtomicUsize;

    #[::core::prelude::v1::test]
    fn virtual_desktop_settings_aliases_require_current_snapshot_and_membership() {
        let (owner, backend) = owner("vd list");
        let enabled = HashSet::from(["virtual_desktop".to_owned()]);
        let disabled = HashSet::new();
        let no_search = HashMap::from([("virtual_desktop".to_owned(), Vec::new())]);
        for (query, label) in [
            ("vd settings", "Virtual Desktop Settings"),
            ("VD rules", "Virtual Desktop Auto-Switch Rules"),
        ] {
            *owner.projected.lock().unwrap() = Some(project(query, snapshot()));
            let rows = owner.search(query);
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            assert_eq!(row.label, label);
            assert_eq!(row.action, "vd:settings");
            assert!(owner.settings_current(query, row, Some(&enabled), None));
            assert!(owner.current(query, row, Some(&enabled), None));
            assert!(!owner.settings_current(query, row, Some(&disabled), None));
            assert!(!owner.settings_current(query, row, Some(&enabled), Some(&no_search)));
            assert!(!owner.settings_current("vd list", row, Some(&enabled), None));
            assert!(!owner.settings_current("vd settings extra", row, Some(&enabled), None));
            let mut stale = row.clone();
            stale.label.push_str(" changed");
            assert!(!owner.settings_current(query, &stale, Some(&enabled), None));
        }
        let rules = owner.search("VD rules").remove(0);
        assert!(!owner.settings_current("vd settings", &rules, Some(&enabled), None));
        let diagnostic = Action { label: "Virtual desktops are unavailable".into(),
            desc: "Could not enumerate Windows virtual desktops: unavailable".into(),
            action: "query:vd ".into(), args: None };
        *owner.projected.lock().unwrap() = Some(Projection {
            query: "VD rules".into(), snapshot: None, rows: Vec::new(), diagnostics: vec![diagnostic.clone()],
            catalog_generation: None, launch_source: None, workspace_source: None, active_origin: None,
        });
        assert_eq!(owner.search("VD rules"), vec![diagnostic.clone()]);
        assert!(owner.current("VD rules", &diagnostic, Some(&enabled), None));
        assert!(!owner.settings_current("VD rules", &rules, Some(&enabled), None));
        assert!(!owner.settings_current("VD rules", &diagnostic, Some(&enabled), None));
        owner.retire_projection();
        assert!(!owner.settings_current("VD rules", &rules, Some(&enabled), None));
        assert_eq!(backend.switches.load(Ordering::Acquire), 0);
        assert_eq!(backend.mutations.load(Ordering::Acquire), 0);
    }

    #[::core::prelude::v1::test]
    fn virtual_desktop_overview_routes_settings_and_rules_from_the_current_snapshot() {
        let (owner, backend) = owner("vd");
        let enabled = HashSet::from(["virtual_desktop".to_owned()]);
        let disabled = HashSet::new();
        for query in ["vd", "vd list"] {
            *owner.projected.lock().unwrap() = Some(project(query, snapshot()));
            let rows = owner.search(query);
            let settings = rows.iter().find(|row| row.action == "vd:settings").unwrap();
            let rules = rows.iter().find(|row| row.action == "query:vd rules ").unwrap();
            assert_eq!(settings, &VirtualDesktopPlugin::search_bounded_snapshot("vd settings", &snapshot()).remove(0));
            assert_eq!(rules.label, "Configure Auto-Switch Rules");
            assert!(owner.settings_current(query, settings, Some(&enabled), None));
            assert!(!owner.settings_current(query, settings, Some(&disabled), None));
            assert!(!owner.settings_current(query, rules, Some(&enabled), None));
            let authority = owner.identity(query, rules, Some(&enabled), None).unwrap();
            assert_eq!(authority.query_target(), Some("vd rules "));
            assert!(owner.identity(query, rules, Some(&disabled), None).is_none());
            assert!(!owner.settings_current("vd rules", settings, Some(&enabled), None));
        }
        assert_eq!(backend.switches.load(Ordering::Acquire), 0);
        assert_eq!(backend.mutations.load(Ordering::Acquire), 0);
    }

    fn id(n: u32) -> VirtualDesktopId {
        VirtualDesktopId::parse(&format!("{n:08x}-0000-0000-0000-000000000000")).unwrap()
    }

    fn snapshot() -> VirtualDesktopSnapshot {
        VirtualDesktopSnapshot {
            desktops: (1..=3)
                .map(|n| VirtualDesktopInfo {
                    id: id(n),
                    index: n,
                    name: Some(format!("Work {n}")),
                    is_current: n == 2,
                })
                .collect(),
            capabilities: VirtualDesktopCapabilities {
                enumeration: true,
                direct_switching: true,
                window_membership: true,
                window_movement: true,
                creation: true,
                closing: true,
                renaming: true,
            },
        }
    }

    #[::core::prelude::v1::test]
    fn workspace_projection_uses_stock_multiword_labels_and_stable_ids() {
        use multi_launcher::multi_manager::{model::MmWorkspace, store};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        let rows = vec![MmWorkspace { id: "stable".into(), name: "Writing Room".into(), ..Default::default() }];
        std::fs::write(&path, serde_json::to_vec(&rows).unwrap()).unwrap();
        let source = store::load_checked_workspaces(&path, || true).unwrap();
        let basis = multi_manager::WorkspaceBindingBasis { owner: EntityId::from(1), revision: 2, rows: Arc::new(rows), snapshot: Arc::new(source) };
        let chooser = project_workspace("vd bind workspace Writing", snapshot(), basis.clone(), None);
        assert_eq!(chooser.rows.len(), 1);
        assert!(matches!(&chooser.rows[0].1, Target::WorkspaceQuery { text, .. } if text == "vd bind workspace Writing Room "));
        let navigation = WorkspaceNavigation { basis: basis.clone(), id: "stable".into(), text: "vd bind workspace Writing Room ".into() };
        assert!(navigation.applies_to("VD BIND WORKSPACE Writing Room 2"));
        assert!(!navigation.applies_to("vd bind workspace Writing Roommate 2"));
        let owner = Owner::default();
        *owner.workspace_navigation.lock().unwrap() = Some(navigation.clone());
        owner.retire();
        assert!(owner.workspace_navigation_for("vd bind workspace Writing Room 2").is_some());
        assert!(owner.workspace_navigation_for("vd list").is_none());
        assert!(owner.workspace_navigation_for("vd bind workspace Writing Room 2").is_none());
        let chosen = project_workspace("vd bind workspace Writing Room 2", snapshot(), basis.clone(), Some(navigation.clone()));
        assert_eq!(chosen.rows.len(), 1);
        assert!(matches!(&chosen.rows[0].1, Target::WorkspaceBinding { id: workspace, binding: Some(binding), .. } if workspace == "stable" && binding.id == id(2)));
        let mut replacement = basis.clone();
        replacement.revision += 1;
        Arc::make_mut(&mut replacement.rows)[0].id = "replacement".into();
        assert!(project_workspace("vd bind workspace Writing Room 2", snapshot(), replacement.clone(), Some(navigation)).rows.is_empty());
        assert_eq!(project_workspace("vd bind workspace Writing Room 2", snapshot(), replacement, None).rows.len(), 1);
        let unbind = project_workspace("vd unbind workspace Writing", snapshot(), basis, None);
        assert!(matches!(&unbind.rows[0].1, Target::WorkspaceBinding { id, binding: None, .. } if id == "stable"));
        assert!(!workspace_refresh_ready("vd bind workspace", true, false, false));
        assert!(workspace_refresh_ready("vd bind workspace", true, true, false));
        assert!(!workspace_refresh_ready("vd bind workspace", true, true, true));
        assert!(!workspace_refresh_ready("vd list", true, true, false));
    }

    struct FakeDesktop {
        state: Mutex<Result<VirtualDesktopSnapshot, String>>,
        switches: AtomicUsize,
        fail: AtomicBool,
        mutations: AtomicUsize,
        window: Mutex<Option<WindowReceipt>>,
        membership: Mutex<Option<VirtualDesktopId>>,
    }

    impl DesktopBackend for FakeDesktop {
        fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String> {
            self.state.lock().unwrap().clone()
        }
        fn window_current(&self, window: &WindowReceipt) -> bool {
            self.window.lock().unwrap().as_ref() == Some(window)
        }
        fn desktop_for_window(&self, _: usize) -> Result<Option<VirtualDesktopId>, String> {
            Ok(self.membership.lock().unwrap().clone())
        }
        fn switch(
            &self,
            id: &VirtualDesktopId,
            expected: &VirtualDesktopSnapshot,
            current: &dyn Fn() -> bool,
        ) -> Result<(), String> {
            if !current() {
                return Err("superseded".into());
            }
            if self.snapshot()? != *expected {
                return Err("snapshot changed at effect boundary".into());
            }
            if self.fail.load(Ordering::Acquire) {
                return Err("native failure".into());
            }
            self.switches.fetch_add(1, Ordering::AcqRel);
            for desktop in &mut self.state.lock().unwrap().as_mut().unwrap().desktops {
                desktop.is_current = desktop.id == *id;
            }
            Ok(())
        }
        fn mutate(&self, mutation: &VirtualDesktopMutation, expected: &VirtualDesktopSnapshot,
            current: &dyn Fn() -> bool) -> Result<(), String> {
            if !current() || self.snapshot()? != *expected { return Err("changed at native effect".into()); }
            validate_mutation(mutation, expected)?;
            if self.fail.load(Ordering::Acquire) { return Err("native failure".into()); }
            self.mutations.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }

    fn owner(query: &str) -> (Owner, Arc<FakeDesktop>) {
        let backend = Arc::new(FakeDesktop {
            state: Mutex::new(Ok(snapshot())),
            switches: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
            mutations: AtomicUsize::new(0),
            window: Mutex::new(None),
            membership: Mutex::new(None),
        });
        let owner = Owner {
            backend: backend.clone(),
            epoch: Arc::new(AtomicU64::new(0)),
            projected: Mutex::new(Some(project(query, snapshot()))),
            pending: Mutex::new(None),
            gesture_catalog: Mutex::new(None),
            #[cfg(windows)]
            next_gesture: Mutex::new(None),
            #[cfg(windows)]
            gesture: Mutex::new(None),
            #[cfg(windows)]
            ready_gesture: Mutex::new(None),
            navigation: Mutex::new(None),
            workspace_navigation: Mutex::new(None),
            launch_timeout: AtomicU64::new(10_000),
        };
        (owner, backend)
    }

    fn row(owner: &Owner, query: &str, action: &str) -> Action {
        owner
            .search(query)
            .into_iter()
            .find(|row| row.action == action)
            .unwrap()
    }

    #[::core::prelude::v1::test]
    fn gesture_switch_accepts_only_explicit_unique_noncurrent_guid() {
        let query = format!("vd switch {}", id(3));
        let (owner, _) = owner(&query);
        let action = row(&owner, &query, "vd:switch");
        let authority = owner.identity(&query, &action, None, None).unwrap();
        assert_eq!(gesture_switch_target(&query, &action, &authority.target, &authority.snapshot), Some(id(3)));
        assert_eq!(gesture_switch_id(&format!("VD SWITCH {{{}}}", id(3))), Some(id(3)));
        for query in ["vd next", "vd previous", "vd switch 3", "vd switch Work 3", "vd switch", "vd move active 3", "vd close current"] {
            assert!(gesture_switch_id(query).is_none(), "{query}");
        }
        assert!(gesture_switch_target(&format!("vd switch {}", id(1)), &action, &authority.target, &authority.snapshot).is_none());
        let mut unavailable = authority.snapshot.clone();
        unavailable.capabilities.direct_switching = false;
        assert!(gesture_switch_target(&query, &action, &authority.target, &unavailable).is_none());
        let mut duplicate = authority.snapshot.clone();
        duplicate.desktops.push(duplicate.desktops[2].clone());
        assert!(gesture_switch_target(&query, &action, &authority.target, &duplicate).is_none());
        let mut current = authority.snapshot.clone();
        for desktop in &mut current.desktops { desktop.is_current = desktop.id == id(3); }
        assert!(gesture_switch_target(&query, &action, &authority.target, &current).is_none());
        let next = project("vd next", snapshot());
        let (next_action, next_target) = &next.rows[0];
        assert!(gesture_switch_target(&query, next_action, next_target, &snapshot()).is_none());
    }

    #[::core::prelude::v1::test]
    fn gesture_switch_uses_one_snapshot_checked_effect_and_exact_foreground() {
        let query = format!("vd switch {}", id(3));
        let (owner, backend) = owner(&query);
        let action = row(&owner, &query, "vd:switch");
        let authority = owner.identity(&query, &action, None, None).unwrap();
        let window = test_receipt();
        *backend.window.lock().unwrap() = Some(window.clone());
        *backend.membership.lock().unwrap() = Some(id(3));
        let catalog = GestureCatalog { windows: Arc::new(HashMap::from([(42, window.clone())])) };
        let root = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let foreground = ForegroundIdentity { hwnd: 42, process_id: 7, thread_id: 8 };
        let settle = |fg, after| gesture_foreground_with(root, fg, &catalog, &id(3), backend.as_ref(), || after);
        assert!(settle(Some(foreground), Some(foreground)).is_none()); // Desktop is still 2.
        assert!(authority.execute_claimed(&|| true, &|| true).is_ok());
        assert!(authority.execute_claimed(&|| true, &|| true).is_err());
        assert_eq!(backend.switches.load(Ordering::Acquire), 1);
        assert_eq!(settle(Some(foreground), Some(foreground)), Some(foreground));
        assert!(settle(Some(root), Some(root)).is_none());
        let unrelated = ForegroundIdentity { hwnd: 99, ..foreground };
        assert!(settle(Some(unrelated), Some(unrelated)).is_none());
        assert!(settle(Some(foreground), Some(unrelated)).is_none());
        *backend.membership.lock().unwrap() = Some(id(2));
        assert!(settle(Some(foreground), Some(foreground)).is_none());
        *backend.membership.lock().unwrap() = Some(id(3));
        let mut reused = window;
        reused.birth += 1;
        *backend.window.lock().unwrap() = Some(reused);
        assert!(settle(Some(foreground), Some(foreground)).is_none());
    }

    #[::core::prelude::v1::test]
    fn gesture_switch_refuses_revocation_or_snapshot_drift_before_native_effect() {
        for drift in [false, true] {
            let query = format!("vd switch {}", id(3));
            let (owner, backend) = owner(&query);
            let action = row(&owner, &query, "vd:switch");
            let authority = owner.identity(&query, &action, None, None).unwrap();
            if drift { backend.state.lock().unwrap().as_mut().unwrap().desktops.swap(0, 2); }
            else { owner.retire(); }
            assert!(authority.execute_claimed(&|| true, &|| true).is_err());
            assert_eq!(backend.switches.load(Ordering::Acquire), 0);
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_switch_to_empty_desktop_settles_only_the_exact_desktop() {
        let query = format!("vd switch {}", id(3));
        let (owner, backend) = owner(&query);
        let action = row(&owner, &query, "vd:switch");
        let authority = owner.identity(&query, &action, None, None).unwrap();
        let empty = GestureCatalog { windows: Arc::new(HashMap::new()) };
        let root = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let unrelated = ForegroundIdentity { hwnd: 42, process_id: 7, thread_id: 8 };
        assert!(!authority.destination_current());
        authority.execute_claimed(&|| true, &|| true).unwrap();
        assert!(authority.destination_current());
        assert!(gesture_foreground_with(root, None, &empty, &id(3), backend.as_ref(), || None).is_none());
        assert!(gesture_foreground_with(root, Some(unrelated), &empty, &id(3), backend.as_ref(), || Some(unrelated)).is_none());
        for desktop in &mut backend.state.lock().unwrap().as_mut().unwrap().desktops {
            desktop.is_current = desktop.id == id(1);
        }
        assert!(!authority.destination_current());
        assert_eq!(backend.switches.load(Ordering::Acquire), 1);
    }

    #[::core::prelude::v1::test]
    fn list_current_and_switch_use_the_stock_rows_and_stable_identities() {
        let (owner, backend) = owner("vd list");
        let list = row(&owner, "vd list", "vd:list");
        let info = owner.identity("vd list", &list, None, None).unwrap();
        assert!(matches!(info.target, Target::Information(ref target) if *target == id(1)));
        assert!(info.execute(&|| true).is_ok());
        assert!(info.execute(&|| true).is_err());
        let current = row(&owner, "vd list", "vd:current");
        assert!(
            matches!(owner.identity("vd list", &current, None, None).unwrap().target,
             Target::Information(ref target) if *target == id(2))
        );
        let next = row(&owner, "vd list", "vd:next");
        let authority = owner.identity("vd list", &next, None, None).unwrap();
        assert!(authority.execute(&|| true).is_ok());
        assert!(authority.execute(&|| true).is_err());
        assert_eq!(backend.switches.load(Ordering::Acquire), 1);
        assert!(authority.destination_current());
    }

    #[::core::prelude::v1::test]
    fn stale_order_current_missing_and_disabled_never_switch() {
        for change in 0..4 {
            let (owner, backend) = owner("vd next");
            let next = row(&owner, "vd next", "vd:next");
            let authority = owner.identity("vd next", &next, None, None).unwrap();
            match change {
                0 => backend
                    .state
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .desktops
                    .swap(0, 2),
                1 => {
                    let mut state = backend.state.lock().unwrap();
                    let d = &mut state.as_mut().unwrap().desktops;
                    d[1].is_current = false;
                    d[0].is_current = true;
                }
                2 => {
                    backend
                        .state
                        .lock()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .desktops
                        .pop();
                }
                _ => {
                    backend
                        .state
                        .lock()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .capabilities
                        .direct_switching = false
                }
            }
            assert!(authority.execute(&|| true).is_err());
            assert_eq!(backend.switches.load(Ordering::Acquire), 0);
        }
        let (owner, _) = owner("vd previous");
        let previous = row(&owner, "vd previous", "vd:previous");
        assert!(
            owner
                .identity("vd previous", &previous, Some(&HashSet::new()), None)
                .is_none()
        );
        let denied = HashMap::from([("virtual_desktop".to_owned(), Vec::new())]);
        assert!(
            owner
                .identity("vd previous", &previous, None, Some(&denied))
                .is_none()
        );
        let authority = owner
            .identity("vd previous", &previous, None, None)
            .unwrap();
        owner.retire();
        assert!(authority.execute(&|| true).is_err());
    }

    #[::core::prelude::v1::test]
    fn failed_or_revoked_effect_never_retries_and_boundaries_do_nothing() {
        let (owner, backend) = owner("vd switch Work 3");
        let switch = row(&owner, "vd switch Work 3", "vd:switch");
        let authority = owner
            .identity("vd switch Work 3", &switch, None, None)
            .unwrap();
        backend.fail.store(true, Ordering::Release);
        assert!(authority.execute(&|| true).is_err());
        backend.fail.store(false, Ordering::Release);
        assert!(authority.execute(&|| true).is_err());
        let authority = owner
            .identity("vd switch Work 3", &switch, None, None)
            .unwrap();
        assert!(authority.execute_claimed(&|| true, &|| false).is_err());
        assert_eq!(backend.switches.load(Ordering::Acquire), 0);

        let mut first = snapshot();
        first.desktops[1].is_current = false;
        first.desktops[0].is_current = true;
        let projected = project("vd previous", first);
        assert!(matches!(projected.rows[0].1, Target::Switch(None)));
    }

    #[::core::prelude::v1::test]
    fn diagnostics_are_publishable_without_execution_authority() {
        let (owner, _) = owner("vd next");
        let mut unavailable = snapshot();
        unavailable.capabilities.direct_switching = false;
        let projection = project("vd next", unavailable);
        let diagnostic = projection.diagnostics[0].clone();
        *owner.projected.lock().unwrap() = Some(projection);
        assert!(owner.current("vd next", &diagnostic, None, None));
        assert!(owner.identity("vd next", &diagnostic, None, None).is_none());
        let mut forged = diagnostic.clone();
        forged.label.push('!');
        assert!(!owner.current("vd next", &forged, None, None));
        assert!(!owner.current("vd next", &diagnostic, Some(&HashSet::new()), None));
    }

    #[::core::prelude::v1::test]
    fn drift_at_effect_boundary_cannot_switch_a_stale_target() {
        let (owner, backend) = owner("vd next");
        let next = row(&owner, "vd next", "vd:next");
        let authority = owner.identity("vd next", &next, None, None).unwrap();
        let claim = || {
            backend.state.lock().unwrap().as_mut().unwrap().desktops.swap(0, 2);
            true
        };
        assert!(authority.execute_claimed(&|| true, &claim).is_err());
        assert_eq!(backend.switches.load(Ordering::Acquire), 0);
    }

    fn test_window() -> multi_launcher::window_catalog::WindowDescriptor {
        multi_launcher::window_catalog::WindowDescriptor {
            hwnd: 42, pid: 7, title: "Editor".into(), executable: Some("editor.exe".into()),
            process_path: None, class_name: None,
        }
    }

    fn test_receipt() -> WindowReceipt {
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};
        WindowReceipt { birth: 123, identity: WindowSwitchIdentity {
            native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&test_window()),
        } }
    }

    fn window_catalog() -> WindowCatalogSnapshot {
        WindowCatalogSnapshot {
            windows: Arc::new(vec![test_window()]),
            desktop_ids: Arc::new(HashMap::from([(42, Some(id(2)))])),
            desktop_ids_ready: true, generation: 4,
        }
    }

    struct FakeWindows {
        snapshot: Mutex<VirtualDesktopSnapshot>,
        window: Mutex<Option<WindowReceipt>>,
        moves: AtomicUsize,
        fail: AtomicBool,
    }
    impl DesktopBackend for FakeWindows {
        fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String> { Ok(self.snapshot.lock().unwrap().clone()) }
        fn switch(&self, _: &VirtualDesktopId, _: &VirtualDesktopSnapshot, _: &dyn Fn() -> bool) -> Result<(), String> {
            Err("unexpected switch".into())
        }
        fn window_current(&self, window: &WindowReceipt) -> bool {
            self.window.lock().unwrap().as_ref() == Some(window)
        }
        fn move_window(&self, window: &WindowReceipt, _: &VirtualDesktopId,
            expected: &VirtualDesktopSnapshot, current: &dyn Fn() -> bool) -> Result<(), String> {
            if !current() || self.snapshot()? != *expected || !self.window_current(window) {
                return Err("changed at native effect".into());
            }
            if self.fail.load(Ordering::Acquire) { return Err("native failure".into()); }
            self.moves.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }
    }

    fn window_authority() -> (Authority, Arc<FakeWindows>) {
        let backend = Arc::new(FakeWindows { snapshot: Mutex::new(snapshot()),
            window: Mutex::new(Some(test_receipt())), moves: AtomicUsize::new(0), fail: AtomicBool::new(false) });
        let projection = project_windows("vd windows move 42", snapshot(), &window_catalog(),
            &|_, _| Some(test_receipt()), &|_| None);
        let (action, target) = projection.rows.into_iter().next().unwrap();
        (Authority { action, target, snapshot: snapshot(), backend: backend.clone(),
            epoch: Arc::new(AtomicU64::new(0)), revision: 0, claimed: Arc::new(AtomicBool::new(false)),
            active_origin_revision: None, launch_source: None, launch_catalog: None, launched: Arc::new(Mutex::new(None)), gesture: None }, backend)
    }

    #[::core::prelude::v1::test]
    fn move_active_rows_need_a_captured_origin_and_preserve_stock_order() {
        let origin = test_receipt();
        let no_origin = project("vd move active Work 3", snapshot());
        assert!(no_origin.rows.is_empty());
        let projection = project_with_active("vd move active Work 3", snapshot(), Some((9, origin.clone())));
        assert_eq!(projection.rows.len(), 2);
        assert_eq!(projection.rows[0].0.label, "Move Active Window to Work 3");
        assert_eq!(projection.rows[1].0.label, "Move Active Window to Work 3 and Follow");
        assert!(matches!(&projection.rows[0].1, Target::Move { window, desktop, follow: false } if window == &origin && desktop == &id(3)));
        assert!(matches!(&projection.rows[1].1, Target::Move { window, desktop, follow: true } if window == &origin && desktop == &id(3)));
        let overview = project_with_active("vd", snapshot(), Some((9, origin.clone())));
        assert_eq!(overview.rows.iter().filter(|(action, _)| action.action == "vd:move-active").count(), 6);
        let mut unavailable = snapshot();
        unavailable.capabilities.window_movement = false;
        assert!(project_with_active("vd move active", unavailable, Some((9, origin))).rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn active_move_rejects_changed_reveal_or_window_and_is_one_shot() {
        let (mut authority, backend) = window_authority();
        let origin = test_receipt();
        let projection = project_with_active("vd move active Work 3", snapshot(), Some((9, origin.clone())));
        let (action, target) = projection.rows.into_iter().next().unwrap();
        authority.action = action;
        authority.target = target;
        authority.active_origin_revision = Some(9);
        let visibility = RootVisibility::new();
        visibility.request_revision.store(9, Ordering::Release);
        *visibility.virtual_desktop_origin.lock().unwrap() = Some((9, origin.clone()));
        assert!(authority.active_origin_is_current(&visibility, 9));
        assert!(!authority.active_origin_is_current(&visibility, 8));
        let mut reused = origin.clone();
        reused.birth += 1;
        *visibility.virtual_desktop_origin.lock().unwrap() = Some((9, reused));
        assert!(!authority.active_origin_is_current(&visibility, 9));
        assert!(!active_origin_current(None, 9, &origin));
        *visibility.virtual_desktop_origin.lock().unwrap() = Some((9, origin));
        assert!(authority.execute_claimed(&|| authority.active_origin_is_current(&visibility, 9), &|| true).is_ok());
        assert!(authority.execute(&|| true).is_err());
        assert_eq!(backend.moves.load(Ordering::Acquire), 1);
    }

    #[::core::prelude::v1::test]
    fn active_origin_publication_is_new_reveal_only_and_refreshes_retained_query_shapes() {
        let origin = test_receipt();
        let accepted = active_origin_for_reveal(Some(origin.clone()), 10, false, true, true);
        assert_eq!(accepted, Some((10, origin.clone())));
        assert!(active_origin_for_reveal(Some(origin.clone()), 11, true, true, true).is_none());
        assert!(active_origin_for_reveal(Some(origin.clone()), 11, false, false, true).is_none());
        assert!(active_origin_for_reveal(Some(origin), 11, false, true, false).is_none());
        for query in ["vd", "vd list", "vd move active Work"] {
            assert!(active_query(query));
            let projection = project_with_active(query, snapshot(), accepted.clone());
            assert!(projection.active_origin.is_some());
            assert!(projection.rows.iter().any(|(row, _)| row.action == "vd:move-active"));
        }
        assert!(!active_query("vd windows"));
        assert!(!active_query("vd switch 2"));
    }

    #[::core::prelude::v1::test]
    fn window_rows_preserve_stock_order_filters_and_passive_diagnostics() {
        let project = |query| project_windows(query, snapshot(), &window_catalog(),
            &|_, _| Some(test_receipt()), &|_| Some(test_window()));
        let windows = project("vd windows editor");
        assert_eq!(windows.rows.len(), 2);
        assert_eq!(windows.rows[0].0.action, "vd:activate-window");
        assert_eq!(windows.rows[0].0.desc, "Work 2 • Desktop 2 • Current");
        assert_eq!(windows.rows[1].0.action, "query:vd windows move 42 ");
        let details = project("vd windows details editor");
        assert_eq!(details.rows[0].0.desc, "Work 2 • Desktop 2");
        let moves = project("vd windows move 42 work 3");
        assert_eq!(moves.rows.len(), 2);
        assert!(matches!(moves.rows[0].1, Target::Move { follow: false, .. }));
        assert!(matches!(moves.rows[1].1, Target::Move { follow: true, .. }));
        let unavailable = project_windows("vd windows", snapshot(), &window_catalog(), &|_, _| None, &|_| None);
        assert!(unavailable.rows.is_empty());
        assert_eq!(unavailable.diagnostics.len(), 2);
    }

    #[::core::prelude::v1::test]
    fn window_moves_reject_reuse_drift_revocation_and_failure_without_retry() {
        for case in 0..6 {
            let (authority, backend) = window_authority();
            match case {
                0 => { backend.window.lock().unwrap().as_mut().unwrap().birth += 1; }
                1 => { *backend.window.lock().unwrap() = None; }
                2 => { backend.snapshot.lock().unwrap().desktops.swap(0, 2); }
                3 => { authority.epoch.fetch_add(1, Ordering::AcqRel); }
                4 => { backend.fail.store(true, Ordering::Release); }
                _ => {}
            }
            let claim = || {
                if case == 5 { backend.window.lock().unwrap().as_mut().unwrap().identity.native.tid += 1; }
                true
            };
            assert!(authority.execute_claimed(&|| true, &claim).is_err());
            assert!(authority.execute(&|| true).is_err());
            assert_eq!(backend.moves.load(Ordering::Acquire), 0);
        }
        let (authority, backend) = window_authority();
        assert!(authority.execute(&|| true).is_ok());
        assert!(authority.execute(&|| true).is_err());
        assert_eq!(backend.moves.load(Ordering::Acquire), 1);
    }

    #[::core::prelude::v1::test]
    fn window_navigation_and_foreground_handoff_require_the_original_identity() {
        let original = test_receipt();
        assert!(projected_window_receipt(42, 7, true, Some(&original), |_| Some(original.clone())).is_some());
        assert!(projected_window_receipt(42, 7, true, None, |_| Some(original.clone())).is_none());
        let mut reused = original.clone();
        reused.birth += 1;
        assert!(projected_window_receipt(42, 7, true, Some(&original), |_| Some(reused.clone())).is_none());
        let (_, backend) = window_authority();
        assert!(window_foreground_matches(Some(original.identity.native), &original, backend.as_ref()));
        let mut other = original.identity.native;
        other.tid += 1;
        assert!(!window_foreground_matches(Some(other), &original, backend.as_ref()));
        *backend.window.lock().unwrap() = Some(reused);
        assert!(!window_foreground_matches(Some(original.identity.native), &original, backend.as_ref()));
    }

    #[::core::prelude::v1::test]
    fn mutation_retirement_keeps_only_current_move_navigation() {
        let (owner, _) = owner("vd create");
        *owner.navigation.lock().unwrap() = Some(test_receipt());
        let revision = owner.epoch.load(Ordering::Acquire);
        owner.retire_after_mutation("vd windows move 42 work");
        assert_ne!(owner.epoch.load(Ordering::Acquire), revision);
        assert_eq!(owner.navigation_for("vd windows move 42 other"), Some(test_receipt()));
        owner.retire_after_mutation("vd current");
        assert!(owner.navigation_for("vd windows move 42").is_none());
    }

    #[::core::prelude::v1::test]
    fn move_only_needs_no_foreground_handoff_and_follow_reports_partial_failure() {
        let (authority, backend) = window_authority();
        assert!(!authority.requires_foreground_handoff());
        assert!(authority.execute(&|| true).is_ok());
        assert_eq!(backend.moves.load(Ordering::Acquire), 1);
        let calls = AtomicUsize::new(0);
        let error = follow_after_move(Ok(()), || {
            calls.fetch_add(1, Ordering::AcqRel);
            Err("activation failed".into())
        }).unwrap_err();
        assert!(error.contains("Window moved, but follow failed"));
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert!(follow_after_move(Err("move failed".into()), || panic!("must not follow")).is_err());
    }

    fn mutation_authority(owner: &Owner, query: &str, action: &str) -> Authority {
        let row = row(owner, query, action);
        owner.identity(query, &row, None, None).unwrap()
    }

    #[::core::prelude::v1::test]
    fn mutations_bind_resolved_targets_and_claim_once() {
        for (query, action) in [("vd create", "vd:create"), ("vd close current", "vd:close-current"),
            ("vd rename 2 New | Name", "vd:rename")] {
            let (owner, backend) = owner(query);
            let authority = mutation_authority(&owner, query, action);
            match &authority.target {
                Target::Mutation(VirtualDesktopMutation::Close { current }) => assert_eq!(*current, id(2)),
                Target::Mutation(VirtualDesktopMutation::Rename { target, name }) => {
                    assert_eq!(*target, id(2)); assert_eq!(name, "New | Name");
                }
                Target::Mutation(VirtualDesktopMutation::Create) => {}
                other => panic!("unexpected target {other:?}"),
            }
            assert!(authority.execute(&|| true).is_ok());
            assert!(authority.execute(&|| true).is_err());
            assert_eq!(backend.mutations.load(Ordering::Acquire), 1);
        }
    }

    #[::core::prelude::v1::test]
    fn mutations_reject_disabled_final_duplicate_stale_and_failure() {
        let mut last = snapshot();
        last.desktops.retain(|d| d.is_current);
        assert!(validate_mutation(&VirtualDesktopMutation::Close { current: id(2) }, &last).is_err());
        let rename = VirtualDesktopMutation::Rename { target: id(2), name: " work 1 ".into() };
        assert!(validate_mutation(&rename, &snapshot()).is_err());
        let blank = VirtualDesktopMutation::Rename { target: id(2), name: "  ".into() };
        assert!(validate_mutation(&blank, &snapshot()).is_err());
        let mut disabled = snapshot();
        disabled.capabilities.creation = false;
        assert!(validate_mutation(&VirtualDesktopMutation::Create, &disabled).is_err());
        let projection = project("vd create", disabled);
        assert!(projection.rows.is_empty());
        assert_eq!(projection.diagnostics.len(), 1);
        for case in 0..4 {
            let (owner, backend) = owner("vd create");
            let authority = mutation_authority(&owner, "vd create", "vd:create");
            match case {
                0 => { backend.state.lock().unwrap().as_mut().unwrap().desktops.swap(0, 2); }
                1 => { authority.epoch.fetch_add(1, Ordering::AcqRel); }
                2 => { backend.fail.store(true, Ordering::Release); }
                _ => {}
            }
            let claim = || {
                if case == 3 { backend.state.lock().unwrap().as_mut().unwrap().desktops[1].is_current = false; }
                true
            };
            assert!(authority.execute_claimed(&|| true, &claim).is_err());
            assert!(authority.execute(&|| true).is_err());
            assert_eq!(backend.mutations.load(Ordering::Acquire), 0);
        }
        let (owner, backend) = owner("vd rename 2 work 1");
        let authority = mutation_authority(&owner, "vd rename 2 work 1", "vd:rename");
        assert!(authority.execute(&|| true).is_err());
        assert_eq!(backend.mutations.load(Ordering::Acquire), 0);
    }
}
