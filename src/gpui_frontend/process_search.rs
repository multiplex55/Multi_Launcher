//! Process search shares the bounded system-data refresh worker. Only a
//! snapshot-backed Switch row with a known creation time can be dispatched.
use super::*;
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::processes::{ProcessIdentity, ProcessesPlugin};

#[derive(Clone)]
pub(super) struct Authority {
    identity: ProcessIdentity,
    epoch: Arc<AtomicU64>,
    revision: u64,
}

impl Authority {
    pub(super) fn identity(&self) -> ProcessIdentity { self.identity }
    pub(super) fn live(&self) -> bool { self.epoch.load(Ordering::Acquire) == self.revision }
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
    projected: Mutex<Option<(String, Vec<(Action, Option<ProcessIdentity>)>)>>,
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

impl Owner {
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
        let (projected, rows) = projection.as_ref()?;
        if projected != &effective { return None; }
        let mut matches = rows.iter().filter(|(action, _)| action == row);
        let identity = matches.next()?.1?;
        if matches.next().is_some() || !matches!(multi_launcher::commands::parse_action(row),
            Ok(Command::System(multi_launcher::commands::SystemCommand::ProcessSwitch(pid))) if pid == identity.pid()) { return None; }
        Some(Authority { identity, epoch: self.shutdown.epoch.clone(), revision: self.shutdown.epoch.load(Ordering::Acquire) })
    }

    pub(super) fn current(&self, query: &str, row: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
        self.identity(query, row, enabled, caps).is_some()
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
        let rows = self.shutdown.provider.lock().ok()
            .and_then(|p| p.as_ref().map(|p| p.search_with_identity(query))).unwrap_or_default();
        let actions = rows.iter().map(|(action, _)| action.clone()).collect();
        if let Ok(mut projection) = self.projected.lock() {
            let next = Some((query.to_owned(), rows));
            if *projection != next {
                self.shutdown.epoch.fetch_add(1, Ordering::AcqRel);
                *projection = next;
            }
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
    fn unknown_birth_and_revoked_projection_never_authorize_a_switch() {
        let owner = Owner::default();
        let row = Action { label: "Switch to sample.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None };
        *owner.projected.lock().unwrap() = Some(("ps sample".into(), vec![(row.clone(), None)]));
        assert!(owner.identity("ps sample", &row, None, None).is_none());
        let epoch = owner.shutdown.epoch.load(Ordering::Acquire);
        owner.retire();
        assert_ne!(epoch, owner.shutdown.epoch.load(Ordering::Acquire));
        assert!(owner.projected.lock().unwrap().is_none());
        assert!(!owner.current("ps sample", &row, None, None));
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
}
