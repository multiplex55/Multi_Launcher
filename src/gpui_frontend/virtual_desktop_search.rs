//! Snapshot-backed Virtual Desktop search and checked desktop switching.
use super::*;
use multi_launcher::commands::{VirtualDesktopCommand, parse_action};
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::virtual_desktop::VirtualDesktopPlugin;
use multi_launcher::virtual_desktop::{
    AdjacentDirection, VirtualDesktopId, VirtualDesktopService, VirtualDesktopSnapshot,
    adjacent_index,
};
use std::sync::atomic::AtomicBool;

trait DesktopBackend: Send + Sync {
    fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String>;
    fn switch(
        &self,
        id: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot,
        current: &dyn Fn() -> bool,
    ) -> Result<(), String>;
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Information(VirtualDesktopId),
    Switch(Option<VirtualDesktopId>),
}

struct Projection {
    query: String,
    snapshot: Option<VirtualDesktopSnapshot>,
    rows: Vec<(Action, Target)>,
    diagnostics: Vec<Action>,
}

fn project(query: &str, snapshot: VirtualDesktopSnapshot) -> Projection {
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
    }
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
}

impl Authority {
    pub(super) fn matches_action(&self, action: &Action) -> bool {
        self.action == *action
    }
    pub(super) fn live(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision
    }

    pub(super) fn destination_current(&self) -> bool {
        let Target::Switch(Some(id)) = &self.target else {
            return false;
        };
        self.backend
            .snapshot()
            .is_ok_and(|snapshot| snapshot.current().is_ok_and(|desktop| &desktop.id == id))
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
        }
    }
}

pub(super) struct Owner {
    backend: Arc<dyn DesktopBackend>,
    epoch: Arc<AtomicU64>,
    projected: Mutex<Option<Projection>>,
    pending: Mutex<Option<(String, u64)>>,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            backend: Arc::new(NativeDesktop),
            epoch: Arc::new(AtomicU64::new(0)),
            projected: Mutex::new(None),
            pending: Mutex::new(None),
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
    pub(super) fn retire(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        *self.projected.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn has_projection(&self, query: &str) -> bool {
        self.projected
            .lock()
            .is_ok_and(|p| p.as_ref().is_some_and(|p| p.query == query))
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
        if projection.query != effective {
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
        })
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
            "vd next",
            "vd previous",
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
        let enabled = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        eligible(
            query,
            enabled.as_deref(),
            self.enabled_capabilities.as_ref(),
        ) && self.virtual_desktop_visible()
    }

    /// Returns true while a background snapshot is being prepared.
    pub(super) fn start_virtual_desktop_search(
        &mut self,
        query: &str,
        scroll: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let owner = &self.search_catalog.providers.virtual_desktop;
        if !self.project_virtual_desktop(query) {
            owner.retire();
            return false;
        }
        let effective = split_action_filters(query).0;
        if owner.has_projection(&effective) {
            return false;
        }
        if !matches!(
            self.relationship_search,
            search_providers::RelationshipFlight::Idle
        ) && owner.pending.lock().is_ok_and(|p| {
            p.as_ref().is_some_and(|(q, generation)| {
                q == &effective && *generation == self.launcher_results.generation
            })
        }) {
            return true;
        }
        owner.retire();
        let epoch = owner.epoch.clone();
        let revision = epoch.load(Ordering::Acquire);
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native_window;
        let admission = self.restart_admission.clone();
        let backend = owner.backend.clone();
        let query_for_worker = effective.clone();
        let was_idle = matches!(
            self.relationship_search,
            search_providers::RelationshipFlight::Idle
        );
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
                let snapshot = backend.snapshot();
                if !current() {
                    return None;
                }
                Some((
                    revision,
                    match snapshot {
                        Ok(snapshot) => project(&query_for_worker, snapshot),
                        Err(error) => Projection {
                            query: query_for_worker,
                            snapshot: None,
                            rows: Vec::new(),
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
                ))
            },
            |root, (revision, projection)| {
                if !root.project_virtual_desktop(&projection.query) {
                    return false;
                }
                let owner = &root.search_catalog.providers.virtual_desktop;
                if owner.epoch.load(Ordering::Acquire) != revision {
                    return false;
                }
                owner.retire();
                *owner.projected.lock().unwrap_or_else(|e| e.into_inner()) = Some(projection);
                true
            },
            query.to_owned(),
            scroll,
            cx,
        );
        if was_idle {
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
                ..Default::default()
            },
        }
    }

    struct FakeDesktop {
        state: Mutex<Result<VirtualDesktopSnapshot, String>>,
        switches: AtomicUsize,
        fail: AtomicBool,
    }

    impl DesktopBackend for FakeDesktop {
        fn snapshot(&self) -> Result<VirtualDesktopSnapshot, String> {
            self.state.lock().unwrap().clone()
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
    }

    fn owner(query: &str) -> (Owner, Arc<FakeDesktop>) {
        let backend = Arc::new(FakeDesktop {
            state: Mutex::new(Ok(snapshot())),
            switches: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
        });
        let owner = Owner {
            backend: backend.clone(),
            epoch: Arc::new(AtomicU64::new(0)),
            projected: Mutex::new(Some(project(query, snapshot()))),
            pending: Mutex::new(None),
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
}
