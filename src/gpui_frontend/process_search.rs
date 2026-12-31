//! Process search shares the bounded system-data refresh worker. Only a
//! snapshot-backed row with a known creation time can be dispatched.
use super::*;
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::processes::{ProcessIdentity, ProcessProjectionStamp, ProcessesPlugin};
use std::sync::atomic::AtomicBool;

#[derive(Clone)]
pub(super) struct KillAuthority {
    identity: ProcessIdentity,
    epoch: Arc<AtomicU64>,
    revision: u64,
    claimed: Arc<AtomicBool>,
    snapshot: Option<SnapshotWitness>,
}

impl KillAuthority {
    pub(super) fn pid(&self) -> u32 { self.identity.pid() }
    pub(super) fn live(&self) -> bool { self.epoch.load(Ordering::Acquire) == self.revision
        && self.snapshot.as_ref().is_none_or(SnapshotWitness::current) }
    pub(super) fn execute(&self, current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool) -> Result<(), String> {
        self.execute_with(current, |current| self.identity.terminate_checked(current, claim))
    }
    fn execute_with(&self, current: &dyn Fn() -> bool, effect: impl FnOnce(&dyn Fn() -> bool) -> Result<(), String>) -> Result<(), String> {
        if !self.live() || !current() || self.claimed.swap(true, Ordering::AcqRel) {
            return Err("Process request was superseded".into());
        }
        effect(&|| self.live() && current())
    }
}

#[derive(Clone)]
pub(super) struct Authority {
    identity: ProcessIdentity,
    epoch: Arc<AtomicU64>,
    revision: u64,
    quick_snapshot: Option<SnapshotWitness>,
}

pub(super) struct DashboardProjection {
    pub(super) rows: Vec<(Action, Option<ProcessIdentity>)>,
    stamp: SnapshotWitness,
    epoch: Arc<AtomicU64>,
    revision: u64,
}

impl DashboardProjection {
    pub(super) fn current(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision && self.stamp.current()
    }

    pub(super) fn switch_authority(&self, action: &Action, identity: ProcessIdentity) -> Option<Authority> {
        if !self.current() || self.rows.iter().filter(|(row, id)| row == action && *id == Some(identity)).count() != 1
            || !matches!(parse_action(action), Ok(Command::System(multi_launcher::commands::SystemCommand::ProcessSwitch(pid))) if pid == identity.pid())
        { return None; }
        Some(Authority { identity, epoch: self.epoch.clone(), revision: self.revision,
            quick_snapshot: Some(self.stamp.clone()) })
    }

    pub(super) fn kill_authority(&self, action: &Action, identity: ProcessIdentity) -> Option<KillAuthority> {
        if !self.current() || self.rows.iter().filter(|(row, id)| row == action && *id == Some(identity)).count() != 1
            || !matches!(parse_action(action), Ok(Command::System(multi_launcher::commands::SystemCommand::ProcessKill(pid))) if pid == identity.pid())
        { return None; }
        Some(KillAuthority { identity, epoch: self.epoch.clone(), revision: self.revision,
            claimed: Arc::new(AtomicBool::new(false)), snapshot: Some(self.stamp.clone()) })
    }
}

impl Authority {
    pub(super) fn identity(&self) -> ProcessIdentity { self.identity }
    pub(super) fn live(&self) -> bool { self.epoch.load(Ordering::Acquire) == self.revision
        && self.quick_snapshot.as_ref().is_none_or(SnapshotWitness::current) }
    pub(super) fn process_current(&self) -> bool { self.live() && self.identity.is_current() && self.live() }
}

#[derive(Clone)]
pub(super) struct Shutdown {
    provider: Arc<Mutex<Option<ProcessesPlugin>>>,
    signal: Arc<HashWakeSignal>,
    epoch: Arc<AtomicU64>,
}

impl Shutdown {
    pub(super) fn take(&self) -> Option<ProcessesPlugin> {
        self.signal.close();
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.provider.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

pub(super) struct Owner {
    shutdown: Shutdown,
    projected: Mutex<Option<Projection>>,
}

struct Projection {
    query: String,
    rows: Vec<(Action, Option<ProcessIdentity>)>,
    snapshot: Option<SnapshotWitness>,
}

impl Projection {
    /// Auto-submit requires identities for every routed candidate, including
    /// rows that can be displayed without authorizing an action.
    fn complete_for_query(&self, raw_query: &str) -> bool {
        use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters};
        let (_, filters) = split_action_filters(raw_query);
        let mut distinct = HashSet::new();
        self.rows.iter().filter(|(action, _)| action_matches_filters(&ActionFilterMetadata::from_action(action), &filters))
            .all(|(action, identity)| identity.is_some_and(|identity| {
                distinct.insert((&action.label, &action.desc, &action.action, &action.args))
                    && matches!(parse_action(action), Ok(Command::System(
                        multi_launcher::commands::SystemCommand::ProcessSwitch(pid) | multi_launcher::commands::SystemCommand::ProcessKill(pid)
                    )) if pid == identity.pid())
            }))
    }
}

#[derive(Clone)]
enum SnapshotWitness {
    Live(ProcessProjectionStamp),
    #[cfg(test)]
    Fixture(Arc<AtomicBool>),
}

impl SnapshotWitness {
    fn current(&self) -> bool {
        match self {
            Self::Live(snapshot) => snapshot.current(),
            #[cfg(test)]
            Self::Fixture(current) => current.load(Ordering::Acquire),
        }
    }
    fn same_snapshot(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Live(left), Self::Live(right)) => left.same_snapshot(right),
            #[cfg(test)]
            (Self::Fixture(left), Self::Fixture(right)) => Arc::ptr_eq(left, right),
            #[cfg(test)]
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct QuickSwitch {
    query: String,
    action: Action,
    authority: Authority,
}

impl QuickSwitch {
    pub(super) fn into_authority(self) -> Authority { self.authority }
}

impl Default for Owner {
    fn default() -> Self {
        let signal = Arc::new(HashWakeSignal::default());
        let wake = signal.clone();
        let provider = ProcessesPlugin::with_identity_wake(Arc::new(move || wake.notify()));
        Self {
            shutdown: Shutdown { provider: Arc::new(Mutex::new(Some(provider))), signal, epoch: Arc::new(AtomicU64::new(0)) },
            projected: Mutex::new(None),
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shutdown.signal.close();
        self.shutdown.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

fn eligible(query: &str, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled.is_none_or(|set| set.contains("processes"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "processes")
        && ProcessesPlugin::is_process_query(&split_action_filters(query).0)
}

pub(super) fn query_is_process(query: &str) -> bool {
    ProcessesPlugin::is_process_query(&split_action_filters(query).0)
}

impl Owner {
    pub(super) fn dashboard_projection(&self, refresh: bool) -> Option<DashboardProjection> {
        let provider = self.shutdown.provider.lock().ok()?;
        let (rows, stamp) = provider.as_ref()?.dashboard_projection(refresh);
        let projection = DashboardProjection { rows, stamp: SnapshotWitness::Live(stamp?), epoch: self.shutdown.epoch.clone(),
            revision: self.shutdown.epoch.load(Ordering::Acquire) };
        projection.current().then_some(projection)
    }
    pub(super) fn shutdown_handle(&self) -> Shutdown { self.shutdown.clone() }

    /// Retire outstanding receipts when plugin membership or capabilities change.
    pub(super) fn retire(&self) {
        self.shutdown.epoch.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut projected) = self.projected.lock() { *projected = None; }
    }

    pub(super) fn identity(&self, query: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<Authority> {
        let (effective, _) = split_action_filters(query);
        if !eligible(query, enabled, caps) || !self.shutdown.provider.lock().ok()?.is_some() { return None; }
        let projection = self.projected.lock().ok()?;
        let projected = projection.as_ref()?;
        self.switch_authority(projected, &effective, row)
    }

    fn switch_authority(&self, projected: &Projection, effective: &str, row: &Action) -> Option<Authority> {
        if projected.query != effective { return None; }
        let mut matches = projected.rows.iter().filter(|(action, _)| action == row);
        let identity = matches.next()?.1?;
        if matches.next().is_some() || !matches!(multi_launcher::commands::parse_action(row),
            Ok(Command::System(multi_launcher::commands::SystemCommand::ProcessSwitch(pid))) if pid == identity.pid()) { return None; }
        Some(Authority { identity, epoch: self.shutdown.epoch.clone(), revision: self.shutdown.epoch.load(Ordering::Acquire), quick_snapshot: None })
    }

    pub(super) fn quick_tool_switch(&self, query: &str, row: &LauncherSearchResult, enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>) -> Option<QuickSwitch> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "processes")
            || !eligible(query, enabled, caps) || !self.shutdown.provider.lock().ok()?.is_some() { return None; }
        let (effective, _) = split_action_filters(query);
        let projected = self.projected.lock().ok()?;
        let projected = projected.as_ref()?;
        if !projected.complete_for_query(query) { return None; }
        let mut authority = self.switch_authority(projected, &effective, &row.action)?;
        let snapshot = projected.snapshot.as_ref()?.clone();
        if !snapshot.current() || !authority.live() { return None; }
        authority.quick_snapshot = Some(snapshot);
        Some(QuickSwitch { query: query.into(), action: row.action.clone(), authority })
    }

    pub(super) fn quick_tool_switch_current(&self, issued: &QuickSwitch, query: &str, row: &LauncherSearchResult,
        enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        issued.query == query && issued.action == row.action && issued.authority.live()
            && self.quick_tool_switch(query, row, enabled, caps).is_some_and(|current|
                Arc::ptr_eq(&issued.authority.epoch, &current.authority.epoch)
                    && issued.authority.revision == current.authority.revision && issued.authority.identity == current.authority.identity
                    && issued.authority.quick_snapshot.as_ref().zip(current.authority.quick_snapshot.as_ref())
                        .is_some_and(|(issued, current)| issued.same_snapshot(current)))
    }

    /// Display stock rows even when their creation time is unavailable.
    /// Dispatch still requires a known identity through `identity` or `kill_identity`.
    pub(super) fn publishable(&self, query: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters};
        if !eligible(query, enabled, caps) || row.args.is_some()
            || !self.shutdown.provider.lock().is_ok_and(|provider| provider.is_some())
        { return false; }
        let (effective, filters) = split_action_filters(query);
        if !action_matches_filters(&ActionFilterMetadata::from_action(row), &filters) { return false; }
        let Ok(projection) = self.projected.lock() else { return false; };
        let Some(projected) = projection.as_ref() else { return false; };
        if projected.query != effective { return false; }
        let mut matches = projected.rows.iter().filter(|(action, _)| action == row);
        let Some((_, identity)) = matches.next() else { return false; };
        if matches.next().is_some() { return false; }
        matches!(parse_action(row), Ok(Command::System(
            multi_launcher::commands::SystemCommand::ProcessSwitch(pid) | multi_launcher::commands::SystemCommand::ProcessKill(pid)
        )) if identity.is_none_or(|identity| identity.pid() == pid))
    }

    pub(super) fn current(&self, query: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        self.identity(query, row, enabled, caps).is_some() || self.kill_identity(query, row, enabled, caps).is_some()
    }

    pub(super) fn kill_identity(&self, query: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<KillAuthority> {
        let effective = split_action_filters(query).0;
        if !eligible(query, enabled, caps) || !self.shutdown.provider.lock().ok()?.is_some() { return None; }
        let projection = self.projected.lock().ok()?;
        let projected = projection.as_ref()?;
        if projected.query != effective { return None; }
        let mut matches = projected.rows.iter().filter(|(action, _)| action == row);
        let identity = matches.next()?.1?;
        if matches.next().is_some() || !matches!(parse_action(row),
            Ok(Command::System(multi_launcher::commands::SystemCommand::ProcessKill(pid))) if pid == identity.pid()) { return None; }
        Some(KillAuthority { identity, epoch: self.shutdown.epoch.clone(), revision: self.shutdown.epoch.load(Ordering::Acquire),
            claimed: Arc::new(AtomicBool::new(false)), snapshot: None })
    }

    fn accepts_wake(&self, signal: &Arc<HashWakeSignal>, query: &str, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        Arc::ptr_eq(&self.shutdown.signal, signal) && eligible(query, enabled, caps)
            && self.shutdown.provider.lock().is_ok_and(|p| p.is_some())
    }
}

impl Plugin for Owner {
    fn name(&self) -> &str { "processes" }
    fn description(&self) -> &str { "Enumerate running processes (prefixes: `ps`, `psk`, `pss`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn commands(&self) -> Vec<Action> {
        self.shutdown.provider.lock().ok().and_then(|p| p.as_ref().map(Plugin::commands)).unwrap_or_default()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        let (rows, snapshot) = self.shutdown.provider.lock().ok()
            .and_then(|p| p.as_ref().map(|p| p.search_identity_projection(query))).unwrap_or_default();
        let actions = rows.iter().map(|(action, _)| action.clone()).collect();
        if let Ok(mut projection) = self.projected.lock() {
            if !projection.as_ref().is_some_and(|current| current.query == query && current.rows == rows) {
                self.shutdown.epoch.fetch_add(1, Ordering::AcqRel);
            }
            *projection = Some(Projection { query: query.to_owned(), rows, snapshot: snapshot.map(SnapshotWitness::Live) });
        }
        actions
    }
}

impl RootWindow {
    pub(super) fn project_processes(&self, query: &str) -> bool { self.resume_processes(query) }

    fn processes_visible(&self) -> bool {
        !self.restart_admission.is_fenced() && json_utility::native_host_current(
            &self.root_visibility, self.root_visibility.request_revision.load(Ordering::Acquire), self.native_window, false)
    }

    pub(super) fn resume_processes(&self, query: &str) -> bool {
        let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        eligible(query, enabled.as_deref(), self.enabled_capabilities.as_ref()) && self.processes_visible()
    }

    pub(super) fn start_process_search_watch(&mut self, cx: &mut Context<Self>) {
        let signal = self.search_catalog.providers.processes.shutdown.signal.clone();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while signal.wait().await {
                if root.update(cx, |root, cx| {
                    root.drive_dashboard_processes(false, cx);
                    let query = root.query.read(cx).value().to_string();
                    let enabled = plugin_editor::effective_membership(root.enabled_plugins.as_ref(), root.plugin_membership_pending);
                    if root.search_catalog.providers.processes.accepts_wake(&signal, &query, enabled.as_deref(), root.enabled_capabilities.as_ref())
                        && root.processes_visible() {
                        root.refresh_launcher_results_with_viewport(query, false, cx);
                        cx.notify();
                    }
                }).is_err() { break; }
            }
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn dashboard_kill_requires_exact_fresh_typed_identity_and_single_use() {
        use std::sync::atomic::AtomicUsize;
        let kill = Action { label: "Kill sample.exe".into(), desc: "PID 42".into(),
            action: "process:kill:42".into(), args: None };
        let switch = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None };
        let identity = ProcessIdentity::from_snapshot(42, 123).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let epoch = Arc::new(AtomicU64::new(7));
        let mut projection = DashboardProjection { rows: vec![(kill.clone(), Some(identity)), (switch.clone(), Some(identity))],
            stamp: SnapshotWitness::Fixture(live.clone()), epoch: epoch.clone(), revision: 7 };
        assert!(projection.kill_authority(&switch, identity).is_none());
        assert!(projection.switch_authority(&kill, identity).is_none());
        assert!(projection.kill_authority(&kill, ProcessIdentity::from_snapshot(42, 124).unwrap()).is_none());
        let authority = projection.kill_authority(&kill, identity).unwrap();
        let effects = AtomicUsize::new(0);
        assert!(authority.execute_with(&|| false, |_| panic!("cancelled before claim")).is_err());
        assert!(authority.execute_with(&|| true, |current| {
            live.store(false, Ordering::Release);
            if !current() { return Err("revoked before effect".into()); }
            effects.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }).is_err());
        live.store(true, Ordering::Release);
        assert!(authority.execute_with(&|| true, |_| panic!("duplicate")).is_err());
        let authority = projection.kill_authority(&kill, identity).unwrap();
        assert!(authority.execute_with(&|| true, |current| {
            assert!(current());
            effects.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }).is_ok());
        assert!(authority.execute_with(&|| true, |_| panic!("duplicate")).is_err());
        assert_eq!(effects.load(Ordering::Acquire), 1);
        projection.rows.push((kill.clone(), Some(identity)));
        assert!(projection.kill_authority(&kill, identity).is_none());
        projection.rows = vec![(kill.clone(), None)];
        assert!(projection.kill_authority(&kill, identity).is_none());
        projection.rows = vec![(kill.clone(), Some(identity))];
        live.store(false, Ordering::Release);
        assert!(projection.kill_authority(&kill, identity).is_none());
        live.store(true, Ordering::Release);
        epoch.store(8, Ordering::Release);
        assert!(projection.kill_authority(&kill, identity).is_none());
    }

    #[::core::prelude::v1::test]
    fn dashboard_switch_requires_unique_exact_fresh_process_identity() {
        let row = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None };
        let identity = ProcessIdentity::from_snapshot(42, 123).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let epoch = Arc::new(AtomicU64::new(7));
        let mut projection = DashboardProjection {
            rows: vec![(row.clone(), Some(identity))],
            stamp: SnapshotWitness::Fixture(live.clone()), epoch: epoch.clone(), revision: 7,
        };
        assert!(projection.switch_authority(&row, identity).is_some());
        assert!(projection.switch_authority(&row, ProcessIdentity::from_snapshot(42, 124).unwrap()).is_none());
        projection.rows.push((row.clone(), Some(identity)));
        assert!(projection.switch_authority(&row, identity).is_none());
        projection.rows = vec![(row.clone(), None)];
        assert!(projection.switch_authority(&row, identity).is_none());
        projection.rows = vec![(row.clone(), Some(identity))];
        live.store(false, Ordering::Release);
        assert!(projection.switch_authority(&row, identity).is_none());
        live.store(true, Ordering::Release);
        epoch.store(8, Ordering::Release);
        assert!(projection.switch_authority(&row, identity).is_none());
    }

    #[::core::prelude::v1::test]
    fn kill_requires_exact_known_identity_and_is_single_use() {
        use std::sync::atomic::AtomicUsize;
        let owner = Owner::default();
        let row = Action { label: "Kill sample.exe".into(), desc: "PID 42".into(), action: "process:kill:42".into(), args: None };
        let identity = ProcessIdentity::from_snapshot(42, 123).unwrap();
        *owner.projected.lock().unwrap() = Some(Projection { query: "psk sample".into(), rows: vec![(row.clone(), Some(identity))], snapshot: None });
        assert!(owner.identity("psk sample", &row, None, None).is_none());
        assert!(owner.kill_identity("psk sample", &row, Some(&HashSet::new()), None).is_none());
        let authority = owner.kill_identity("psk sample", &row, None, None).unwrap();
        let effects = AtomicUsize::new(0);
        assert!(authority.execute_with(&|| true, |_| { effects.fetch_add(1, Ordering::AcqRel); Err("failed".into()) }).is_err());
        assert!(authority.execute_with(&|| true, |_| { effects.fetch_add(1, Ordering::AcqRel); Ok(()) }).is_err());
        assert_eq!(effects.load(Ordering::Acquire), 1);
        let authority = owner.kill_identity("psk sample", &row, None, None).unwrap();
        assert!(authority.execute_with(&|| false, |_| panic!("blocked")).is_err());
        owner.retire();
        assert!(authority.execute_with(&|| true, |_| panic!("retired")).is_err());
        *owner.projected.lock().unwrap() = Some(Projection { query: "psk sample".into(), rows: vec![(row.clone(), None)], snapshot: None });
        assert!(owner.kill_identity("psk sample", &row, None, None).is_none());
    }

    #[::core::prelude::v1::test]
    fn unknown_birth_and_revoked_projection_never_authorize_a_switch() {
        let owner = Owner::default();
        let row = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None };
        *owner.projected.lock().unwrap() = Some(Projection { query: "ps sample".into(), rows: vec![(row.clone(), None)], snapshot: None });
        assert!(owner.identity("ps sample", &row, None, None).is_none());
        let epoch = owner.shutdown.epoch.load(Ordering::Acquire);
        owner.retire();
        assert_ne!(epoch, owner.shutdown.epoch.load(Ordering::Acquire));
        assert!(owner.projected.lock().unwrap().is_none());
        assert!(!owner.current("ps sample", &row, None, None));
    }

    #[::core::prelude::v1::test]
    fn unknown_birth_rows_are_displayed_without_dispatch_authority() {
        let owner = Owner::default();
        let switch = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None };
        let kill = Action { label: "Kill sample.exe".into(), desc: "PID 42".into(),
            action: "process:kill:42".into(), args: None };
        let known = Action { label: "Switch to other.exe".into(), desc: "PID 43".into(),
            action: "process:switch:43".into(), args: None };
        let identity = ProcessIdentity::from_snapshot(43, 123).unwrap();
        let install = |rows| *owner.projected.lock().unwrap() = Some(Projection {
            query: "ps".into(), rows, snapshot: Some(SnapshotWitness::Fixture(Arc::new(AtomicBool::new(true)))),
        });
        install(vec![(switch.clone(), None), (kill.clone(), None), (known.clone(), Some(identity))]);
        let enabled = HashSet::from(["processes".to_owned()]);
        for row in [&switch, &kill, &known] {
            assert!(owner.publishable("ps", row, Some(&enabled), None));
            assert!(!owner.publishable("ps other", row, Some(&enabled), None));
            assert!(!owner.publishable("ps", row, Some(&HashSet::new()), None));
            let denied = HashMap::from([("processes".to_owned(), Vec::new())]);
            assert!(!owner.publishable("ps", row, Some(&enabled), Some(&denied)));
        }
        assert!(!owner.publishable("ps !id:process:switch:42", &switch, None, None));
        assert!(owner.publishable("ps id:process:kill:42", &kill, None, None));
        assert!(!owner.current("ps", &switch, None, None));
        assert!(!owner.current("ps", &kill, None, None));
        assert!(owner.current("ps", &known, None, None));
        let result = LauncherSearchResult { action: known.clone(), origin: LauncherResultOrigin::Provider("processes".into()),
            display_label: None, hide_description: false };
        assert!(owner.quick_tool_switch("ps", &result, None, None).is_none());
        let mut forged = switch.clone();
        forged.label.push('!');
        assert!(!owner.publishable("ps", &forged, None, None));
        install(vec![(switch.clone(), None), (switch.clone(), None)]);
        assert!(!owner.publishable("ps", &switch, None, None));
        install(vec![(switch.clone(), Some(identity))]);
        assert!(!owner.publishable("ps", &switch, None, None));
        owner.retire();
        assert!(!owner.publishable("ps", &switch, None, None));
    }

    #[::core::prelude::v1::test]
    fn wake_requires_same_owner_query_and_search_membership() {
        let owner = Owner::default();
        let other = Owner::default();
        let enabled = HashSet::from(["processes".to_owned()]);
        let denied = HashMap::from([("processes".to_owned(), Vec::new())]);
        assert!(owner.accepts_wake(&owner.shutdown.signal, "pss sample", Some(&enabled), None));
        assert!(!owner.accepts_wake(&other.shutdown.signal, "pss sample", Some(&enabled), None));
        assert!(!owner.accepts_wake(&owner.shutdown.signal, "pss sample", Some(&HashSet::new()), None));
        assert!(!owner.accepts_wake(&owner.shutdown.signal, "pss sample", Some(&enabled), Some(&denied)));
        assert!(!owner.accepts_wake(&owner.shutdown.signal, "unrelated", Some(&enabled), None));
    }

    #[::core::prelude::v1::test]
    fn dashboard_quick_tool_process_switch_requires_exact_fresh_snapshot_and_identity() {
        let owner = Owner::default();
        let query = "pss sample";
        let action = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(), action: "process:switch:42".into(), args: None };
        let row = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Provider("processes".into()), display_label: None, hide_description: false };
        let identity = ProcessIdentity::from_snapshot(42, 123).unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let install = |rows, snapshot| *owner.projected.lock().unwrap() = Some(Projection { query: query.into(), rows, snapshot });
        install(vec![(action.clone(), Some(identity))], None);
        assert!(owner.identity(query, &action, None, None).is_some()); // Ordinary Search can use last-known rows.
        assert!(owner.quick_tool_switch(query, &row, None, None).is_none());
        install(vec![(action.clone(), Some(identity))], Some(SnapshotWitness::Fixture(live.clone())));
        let issued = owner.quick_tool_switch(query, &row, None, None).unwrap();
        assert!(owner.quick_tool_switch_current(&issued, query, &row, None, None));
        assert!(!owner.quick_tool_switch_current(&issued, "pss other", &row, None, None));
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, Some(&HashSet::new()), None));
        let denied = HashMap::from([("processes".to_owned(), Vec::new())]);
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, None, Some(&denied)));
        let mut forged = row.clone();
        forged.action.label.push('!');
        assert!(owner.quick_tool_switch(query, &forged, None, None).is_none());
        forged = row.clone();
        forged.origin = LauncherResultOrigin::Saved;
        assert!(owner.quick_tool_switch(query, &forged, None, None).is_none());
        install(vec![(action.clone(), Some(identity)), (action.clone(), Some(identity))], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(owner.quick_tool_switch(query, &row, None, None).is_none());
        let unknown = Action { label: "Switch to another sample".into(), desc: "PID 43".into(), action: "process:switch:43".into(), args: None };
        install(vec![(action.clone(), Some(identity)), (unknown, None)], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(owner.identity(query, &action, None, None).is_some());
        assert!(owner.quick_tool_switch(query, &row, None, None).is_none());
        install(vec![(action.clone(), None)], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(owner.quick_tool_switch(query, &row, None, None).is_none());
        install(vec![(action.clone(), ProcessIdentity::from_snapshot(43, 123))], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(owner.quick_tool_switch(query, &row, None, None).is_none());
        install(vec![(action.clone(), ProcessIdentity::from_snapshot(42, 124))], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, None, None));
        install(vec![(action.clone(), Some(identity))], Some(SnapshotWitness::Fixture(Arc::new(AtomicBool::new(true)))));
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, None, None));
        let mut kill = row.clone();
        kill.action.action = "process:kill:42".into();
        install(vec![(kill.action.clone(), Some(identity))], Some(SnapshotWitness::Fixture(live.clone())));
        assert!(owner.quick_tool_switch(query, &kill, None, None).is_none());
        install(vec![(action.clone(), Some(identity))], Some(SnapshotWitness::Fixture(live.clone())));
        live.store(false, Ordering::Release);
        assert!(!issued.authority.live());
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, None, None));
        assert!(owner.identity(query, &action, None, None).is_some());
        owner.retire();
        assert!(!owner.quick_tool_switch_current(&issued, query, &row, None, None));
    }

    #[::core::prelude::v1::test]
    fn process_membership_pending_disable_and_reenable_retires_previous_birth_and_wake_authority() {
        use multi_launcher::settings::PluginMembershipTarget;
        let owner = Owner::default();
        let query = "pss fixture";
        let action = Action { label: "Switch to fixture.exe".into(), desc: "PID 42".into(), action: "process:switch:42".into(), args: None };
        let row = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Provider("processes".into()), display_label: None, hide_description: false };
        let birth = ProcessIdentity::from_snapshot(42, 123).unwrap();
        let canonical = HashSet::from(["processes".to_owned(), "sysinfo".to_owned(), "custom".to_owned()]);
        let install = |identity| *owner.projected.lock().unwrap() = Some(Projection { query: query.into(), rows: vec![(action.clone(), Some(identity))], snapshot: Some(SnapshotWitness::Fixture(Arc::new(AtomicBool::new(true)))) });
        install(birth);
        let ordinary = owner.identity(query, &action, Some(&canonical), None).unwrap();
        let quick = owner.quick_tool_switch(query, &row, Some(&canonical), None).unwrap();
        assert!(owner.accepts_wake(&owner.shutdown.signal, query, Some(&canonical), None));
        owner.retire(); // Admission fences the installed owner before membership is persisted.
        let pending = plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::Processes)).unwrap();
        assert!(pending.contains("sysinfo") && pending.contains("custom") && !pending.contains("processes"));
        assert!(!ordinary.live() && !quick.authority.live());
        assert!(!owner.accepts_wake(&owner.shutdown.signal, query, Some(pending.as_ref()), None));
        assert!(owner.identity(query, &action, Some(pending.as_ref()), None).is_none());
        assert!(owner.quick_tool_switch(query, &row, Some(pending.as_ref()), None).is_none());
        owner.retire(); // Settled disable reuses the same retained provider.
        let disabled = pending.into_owned();
        install(birth);
        assert!(!owner.accepts_wake(&owner.shutdown.signal, query, Some(&disabled), None));
        assert!(owner.identity(query, &action, Some(&disabled), None).is_none());
        assert!(owner.quick_tool_switch(query, &row, Some(&disabled), None).is_none());
        owner.retire(); // Re-enable admission and acknowledgement never revive the old epoch.
        assert!(owner.identity(query, &action, Some(&canonical), None).is_none());
        owner.retire();
        install(ProcessIdentity::from_snapshot(42, 456).unwrap());
        assert!(owner.accepts_wake(&owner.shutdown.signal, query, Some(&canonical), None));
        let fresh = owner.quick_tool_switch(query, &row, Some(&canonical), None).unwrap();
        assert!(fresh.authority.live());
        assert_ne!(fresh.authority.identity(), ordinary.identity());
        assert!(!ordinary.live() && !owner.quick_tool_switch_current(&quick, query, &row, Some(&canonical), None));
    }
}
