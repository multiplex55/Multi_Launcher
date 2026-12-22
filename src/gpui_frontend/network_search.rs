//! Passive local interface rates. Only the current Search owner may request
//! native sampling. Plugin projection and activation never inspect interfaces.
use super::*;
use multi_launcher::common::query::{apply_action_filters, split_action_filters};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::network::{
    NetworkPluginSettings, NetworkSampler, NetworkSnapshot, is_network_query, network_command,
};
use multi_launcher::settings::NetUnit;
use std::time::Instant;
use utility_mount::{MountOwner, MountReceipt};

const ID: &str = "network";

fn enabled(
    membership: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    membership.is_none_or(|set| set.contains(ID))
        && multi_launcher::settings::provider_search_capability_enabled(caps, ID)
}

pub(super) fn passive(result: &LauncherSearchResult) -> bool {
    matches!(&result.origin,LauncherResultOrigin::Provider(name) if name==ID)
}

#[derive(Clone)]
struct Ticket {
    lease: MountReceipt,
    query: String,
    effective: String,
    settings: NetworkPluginSettings,
    revision: u64,
    native: Option<NativeWindow>,
}
impl Ticket {
    fn same(&self, other: &Self) -> bool {
        self.lease.is_current()
            && self.lease.matches(&other.lease)
            && self.query == other.query
            && self.settings == other.settings
            && self.revision == other.revision
            && self.native == other.native
    }
    fn sample_if_current<T>(&self, sample: impl FnOnce() -> T) -> Option<T> {
        self.lease.is_current().then(sample)
    }
}

#[derive(Clone, Default)]
pub(super) struct Shutdown {
    owner: MountOwner,
    wake: Arc<HashWakeSignal>,
    closed: Arc<AtomicBool>,
}
impl Shutdown {
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.owner.retire();
        self.wake.close();
    }
}

#[derive(Default)]
pub(super) struct Owner {
    shutdown: Shutdown,
    settings: NetworkPluginSettings,
    ticket: Option<Ticket>,
    snapshot: Option<NetworkSnapshot>,
    rows: Vec<Action>,
    fresh: bool,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shutdown.close();
    }
}

impl Owner {
    pub(super) fn shutdown_handle(&self) -> Shutdown {
        self.shutdown.clone()
    }

    pub(super) fn configure(&mut self, unit: NetUnit, value: Option<&serde_json::Value>) {
        let settings = NetworkPluginSettings::from_saved(unit, value);
        if self.settings != settings {
            self.retire();
            self.settings = settings;
            // Settings adoption is passive. Only the root can re-admit the
            // current query after checking effective membership and visibility.
        }
    }

    pub(super) fn retire_membership(&mut self) {
        if self.ticket.is_some() {
            self.retire();
        } else {
            self.shutdown.owner.retire();
            self.snapshot = None;
            self.rows.clear();
            self.fresh = false;
            self.shutdown.wake.notify();
        }
    }

    pub(super) fn retire(&mut self) {
        if self.ticket.take().is_some() {
            self.shutdown.owner.retire();
            self.snapshot = None;
            self.rows.clear();
            self.fresh = false;
            self.shutdown.wake.notify();
        }
    }

    pub(super) fn revoke_changed_query(&mut self, query: &str) {
        if self
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.query != query)
        {
            self.retire();
        }
    }

    fn admit(&mut self, query: &str, revision: u64, native: Option<NativeWindow>) {
        if self.shutdown.closed.load(Ordering::Acquire) {
            return;
        }
        let effective = split_action_filters(query).0;
        if !is_network_query(&effective) {
            self.retire();
            return;
        }
        if self.ticket.as_ref().is_some_and(|ticket| {
            ticket.query == query
                && ticket.revision == revision
                && ticket.native == native
                && ticket.lease.is_current()
        }) {
            if !std::mem::take(&mut self.fresh)
                && let Some(snapshot) = &self.snapshot
            {
                self.rows = snapshot.cached(Instant::now(), self.settings.unit);
            }
            return;
        }
        self.retire();
        self.ticket = Some(Ticket {
            lease: self.shutdown.owner.attach(),
            query: query.to_owned(),
            effective,
            revision,
            native,
            settings: self.settings,
        });
        self.shutdown.wake.notify();
    }

    fn admit_for_membership(&mut self, query: &str, revision: u64, native: Option<NativeWindow>,
        membership: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) {
        if enabled(membership, caps) { self.admit(query, revision, native); }
        else { self.retire(); }
    }

    fn publish(&mut self, ticket: &Ticket, rows: Vec<Action>) -> bool {
        if !self
            .ticket
            .as_ref()
            .is_some_and(|current| ticket.same(current))
            || rows == self.rows
        {
            return false;
        }
        self.rows = rows;
        self.fresh = true;
        true
    }

    pub(super) fn current(
        &self,
        query: &str,
        action: &Action,
        membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        enabled(membership, caps)
            && self.ticket.as_ref().is_some_and(|ticket| {
                ticket.lease.is_current()
                    && ticket.query == query
                    && ticket.settings == self.settings
            })
            && self.rows.contains(action)
            && !apply_action_filters(vec![action.clone()], &split_action_filters(query).1)
                .is_empty()
    }
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        ID
    }
    fn description(&self) -> &str {
        "Show network usage per interface (prefix: `net`)"
    }
    fn query_prefixes(&self) -> &[&str] {
        &["net"]
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn commands(&self) -> Vec<Action> {
        vec![network_command()]
    }
    fn search(&self, query: &str) -> Vec<Action> {
        if self
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.lease.is_current() && ticket.effective == query)
        {
            self.rows.clone()
        } else {
            Vec::new()
        }
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if serde_json::from_value::<NetworkPluginSettings>(value.clone()).is_ok() {
            self.configure(self.settings.unit, Some(value));
        }
    }
}

impl RootWindow {
    fn network_visible(&self, query: &str, cx: &App) -> Option<u64> {
        let effective = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if !is_network_query(&split_action_filters(query).0)
            || self.query.read(cx).value().as_str() != query
            || self.restart_admission.is_fenced()
            || !enabled(
                effective.as_deref(),
                self.enabled_capabilities.as_ref(),
            )
        {
            return None;
        }
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        json_utility::native_host_current(
            &self.root_visibility,
            revision,
            self.native_window,
            false,
        )
        .then_some(revision)
    }

    pub(super) fn project_network(&mut self, query: &str, cx: &App) {
        if let Some(revision) = self.network_visible(query, cx) {
            let effective = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
            self.search_catalog
                .providers
                .network
                .admit_for_membership(query, revision, self.native_window, effective.as_deref(), self.enabled_capabilities.as_ref());
        } else {
            self.search_catalog.providers.network.retire();
        }
    }

    pub(super) fn resume_network(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        let Some(revision) = self.network_visible(&query, cx) else {
            return;
        };
        if !self
            .search_catalog
            .providers
            .network
            .ticket
            .as_ref()
            .is_some_and(|ticket| {
                ticket.query == query
                    && ticket.revision == revision
                    && ticket.native == self.native_window
                    && ticket.lease.is_current()
            })
        {
            self.refresh_launcher_results_with_viewport(query, false, cx);
            cx.notify();
        }
    }

    fn network_request(&self, cx: &App) -> Option<(Ticket, Duration)> {
        let owner = &self.search_catalog.providers.network;
        let ticket = owner.ticket.as_ref()?;
        if !ticket.lease.is_current()
            || self.launcher_results.query != ticket.query
            || self.network_visible(&ticket.query, cx) != Some(ticket.revision)
            || ticket.native != self.native_window
            || ticket.settings != owner.settings
        {
            return None;
        }
        let delay = owner.snapshot.as_ref().map_or(Duration::ZERO, |snapshot| {
            snapshot.delay_until_due(Instant::now(), ticket.settings.refresh_rate)
        });
        Some((ticket.clone(), delay))
    }

    fn accept_network(
        &mut self,
        ticket: &Ticket,
        snapshot: NetworkSnapshot,
        cx: &mut Context<Self>,
    ) {
        if !self
            .network_request(cx)
            .is_some_and(|(current, _)| ticket.same(&current))
        {
            return;
        }
        let rows = snapshot.actions(ticket.settings.unit);
        let owner = &mut self.search_catalog.providers.network;
        owner.snapshot = Some(snapshot);
        if !owner.publish(ticket, rows) {
            return;
        }
        let selected = self
            .launcher_results
            .selected
            .and_then(|index| self.launcher_results.actions.get(index))
            .filter(|row| passive(row))
            .map(|row| row.action.action.clone());
        let scroll = self.launcher_results_scroll.position();
        self.refresh_launcher_results_with_viewport(ticket.query.clone(), false, cx);
        if self.launcher_results.query == ticket.query {
            self.launcher_results_scroll.restore(scroll);
            if let Some(id) = selected {
                self.launcher_results.selected = self
                    .launcher_results
                    .actions
                    .iter()
                    .position(|row| passive(row) && row.action.action == id);
            }
        }
        cx.notify();
    }

    pub(super) fn start_network_watch(&self, cx: &mut Context<Self>) -> gpui::Task<()> {
        let shutdown = self.search_catalog.providers.network.shutdown_handle();
        let visibility = self.root_visibility.clone();
        let restart = self.restart_admission.clone();
        cx.spawn(async move |root, cx| {
            let mut session: Option<(Ticket, NetworkSampler)> = None;
            while !shutdown.closed.load(Ordering::Acquire) {
                let Ok(demand) = root.update(cx, |root, cx| {
                    let demand = root.network_request(cx);
                    if demand.is_none() {
                        root.search_catalog.providers.network.retire();
                    }
                    demand
                }) else {
                    break;
                };
                if session
                    .as_ref()
                    .is_some_and(|(old, _)| !demand.as_ref().is_some_and(|(new, _)| old.same(new)))
                {
                    let retired = session.take();
                    cx.background_executor()
                        .spawn(async move { drop(retired) })
                        .await;
                    continue;
                }
                let Some((ticket, delay)) = demand else {
                    if !shutdown.wake.wait().await {
                        break;
                    }
                    continue;
                };
                if !delay.is_zero() {
                    // A query change or terminal drain interrupts even a long
                    // saved interval. A wake is only a request to revalidate.
                    let timer = cx.background_executor().timer(delay);
                    if !wait_for_refresh(&shutdown.wake, timer).await {
                        break;
                    }
                    continue;
                }
                let mut sampler = session
                    .take()
                    .map(|(_, sampler)| sampler)
                    .unwrap_or_default();
                let work = ticket.clone();
                let visibility = visibility.clone();
                let restart = restart.clone();
                let (sampler, snapshot) = cx
                    .background_executor()
                    .spawn(async move {
                        let snapshot = if !restart.is_fenced()
                            && json_utility::native_host_current(
                                &visibility,
                                work.revision,
                                work.native,
                                false,
                            ) {
                            work.sample_if_current(|| sampler.sample(work.settings))
                        } else {
                            None
                        };
                        (sampler, snapshot)
                    })
                    .await;
                if let Some(snapshot) = snapshot {
                    let _ = root.update(cx, |root, cx| root.accept_network(&ticket, snapshot, cx));
                }
                session = Some((ticket, sampler));
            }
            if let Some(retired) = session {
                cx.background_executor()
                    .spawn(async move { drop(retired) })
                    .await;
            }
        })
    }
}

async fn wait_for_refresh(wake: &Arc<HashWakeSignal>, timer: impl Future) -> bool {
    let mut timer = std::pin::pin!(timer);
    let mut signal = std::pin::pin!(wake.wait());
    std::future::poll_fn(|cx| match signal.as_mut().poll(cx) {
        Poll::Ready(open) => Poll::Ready(open),
        Poll::Pending => timer.as_mut().poll(cx).map(|_| true),
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{
        Action, HashMap, HashSet, NetUnit, Owner, Plugin, Ticket, passive, wait_for_refresh,
    };
    use crate::gpui_frontend::{
        provider_action_is_publishable, search_providers, tests::completion_catalog,
    };
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };

    fn interface() -> Action {
        Action {
            label: "Fixture Rx 1 B/s Tx 2 B/s AvgRx 3 B/s AvgTx 4 B/s".into(),
            desc: "Network".into(),
            action: "net:Fixture".into(),
            args: None,
        }
    }

    fn admit(owner: &mut Owner, query: &str, revision: u64) -> Ticket {
        owner.admit(query, revision, None);
        owner.ticket.clone().unwrap()
    }

    #[test]
    fn installed_network_rows_are_passive_filtered_and_snapshot_exact() {
        let enabled = HashSet::from(["network".to_owned()]);
        let denied = HashMap::from([("network".to_owned(), Vec::new())]);
        let mut catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        let providers = &mut catalog.providers;
        let command = providers.cached_commands(Some(&enabled));
        assert_eq!(command.len(), 1);
        assert_eq!(command[0].action, "query:net");
        assert!(providers.network.search("net").is_empty());
        assert!(providers.network.ticket.is_none());
        for invalid in ["", "network", "net ip", "net Fixture"] {
            providers.network.admit(invalid, 1, None);
            assert!(providers.network.ticket.is_none());
        }
        let query = "NET !id:unrelated";
        let ticket = admit(&mut providers.network, query, 1);
        assert!(providers.network.publish(&ticket, vec![interface()]));
        let rows =
            search_providers::search_routed(providers.plugins(), query, Some(&enabled), None);
        assert_eq!(rows, vec![("network".to_owned(), interface())]);
        assert!(provider_action_is_publishable(
            providers,
            "network",
            query,
            &interface(),
            Some(&enabled),
            None
        ));
        assert!(!provider_action_is_publishable(
            providers,
            "network",
            query,
            &interface(),
            Some(&enabled),
            Some(&denied)
        ));
        assert!(!provider_action_is_publishable(
            providers,
            "network",
            query,
            &interface(),
            Some(&HashSet::new()),
            None
        ));
        let mut forged = interface();
        forged.label.push('!');
        assert!(!providers.network.current(query, &forged, None, None));
        assert!(!providers.network.current("net", &interface(), None, None));
        let composed = catalog.compose(query, rows, false);
        assert_eq!(composed.len(), 1);
        assert!(passive(&composed[0]));
        let excluded = "net !id:net:Fixture";
        let ticket = admit(&mut catalog.providers.network, excluded, 2);
        assert!(
            catalog
                .providers
                .network
                .publish(&ticket, vec![interface()])
        );
        assert!(
            !catalog
                .providers
                .network
                .current(excluded, &interface(), None, None)
        );
        assert!(
            search_providers::search_routed(
                catalog.providers.plugins(),
                excluded,
                Some(&enabled),
                None
            )
            .is_empty()
        );
    }

    #[test]
    fn accepted_network_settings_supersede_seed_and_retire_queued_samples() {
        let mut owner = Owner::default();
        owner.configure(NetUnit::Kb, Some(&serde_json::json!({"unit":"invalid"})));
        assert_eq!(owner.settings.unit, NetUnit::Kb);
        assert_eq!(owner.settings.refresh_rate, 1.);
        let initial = admit(&mut owner, "net", 8);
        owner.apply_settings(&serde_json::json!({"unit":"mb","refresh_rate":2.5}));
        assert_eq!(owner.settings.unit, NetUnit::Mb);
        assert_eq!(owner.settings.refresh_rate, 2.5);
        assert_eq!(initial.sample_if_current(|| true), None);
        assert!(!owner.publish(&initial, vec![interface()]));
        assert!(owner.ticket.is_none()); // Settings adoption never issues a sampling ticket.
        let current = admit(&mut owner, "net", 8);
        assert_eq!(current.sample_if_current(|| true), Some(true));
        owner.apply_settings(&serde_json::json!({"unit":"garbage"}));
        assert!(current.same(owner.ticket.as_ref().unwrap()));
    }

    #[test]
    fn network_queued_entry_and_late_publication_require_unbroken_query_permission_and_visibility()
    {
        for reason in ["query", "permission", "visibility", "quit"] {
            let mut owner = Owner::default();
            let initial = admit(&mut owner, "net", 1);
            let queued = initial.clone();
            let (release, held) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                held.recv().unwrap();
                queued.sample_if_current(interface)
            });
            match reason {
                "query" => owner.revoke_changed_query("net ip"),
                "permission" => owner.retire(),
                "visibility" => owner.admit("net", 2, None),
                _ => owner.shutdown_handle().close(),
            }
            owner.admit("net", 1, None);
            release.send(()).unwrap();
            assert!(worker.join().unwrap().is_none(), "{reason}");
            assert!(!owner.publish(&initial, vec![interface()]));
            assert!(owner.search("net").is_empty());
        }
    }

    #[test]
    fn network_deadline_is_interrupted_by_close_and_query_retirement() {
        let mut owner = Owner::default();
        let lifetime = owner.shutdown_handle();
        let mut cx = Context::from_waker(Waker::noop());
        let mut waiting = std::pin::pin!(wait_for_refresh(
            &lifetime.wake,
            std::future::pending::<()>()
        ));
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Pending);
        owner.admit("net", 3, None);
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(true));
        let mut active = std::pin::pin!(wait_for_refresh(
            &lifetime.wake,
            std::future::pending::<()>()
        ));
        assert_eq!(active.as_mut().poll(&mut cx), Poll::Pending);
        owner.retire();
        assert_eq!(active.as_mut().poll(&mut cx), Poll::Ready(true));
        lifetime.close();
        let mut closed = std::pin::pin!(wait_for_refresh(
            &lifetime.wake,
            std::future::pending::<()>()
        ));
        assert_eq!(closed.as_mut().poll(&mut cx), Poll::Ready(false));
    }

    #[test]
    fn network_membership_revokes_ticket_late_sample_and_timer_without_recreating_watcher() {
        use multi_launcher::settings::PluginMembershipTarget;
        let mut owner = Owner::default();
        let lifetime = owner.shutdown_handle();
        let canonical = HashSet::from(["network".to_owned(), "sysinfo".to_owned(), "virtual_desktop".to_owned(), "custom".to_owned()]);
        let pending = crate::gpui_frontend::plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::Network)).unwrap();
        assert!(!pending.contains("network") && pending.contains("sysinfo") && pending.contains("virtual_desktop"));
        owner.admit_for_membership("net", 3, None, Some(&canonical), None);
        let initial = owner.ticket.clone().unwrap();
        assert!(owner.publish(&initial, vec![interface()]));
        let mut cx = Context::from_waker(Waker::noop());
        let mut admitted = std::pin::pin!(wait_for_refresh(&lifetime.wake, std::future::pending::<()>()));
        assert_eq!(admitted.as_mut().poll(&mut cx), Poll::Ready(true));
        let mut timer = std::pin::pin!(wait_for_refresh(&lifetime.wake, std::future::pending::<()>()));
        assert_eq!(timer.as_mut().poll(&mut cx), Poll::Pending);
        owner.retire_membership(); // Admission cancels any queued sample and interrupts a long interval.
        assert_eq!(timer.as_mut().poll(&mut cx), Poll::Ready(true));
        assert!(initial.sample_if_current(|| -> bool { panic!("retired sample") }).is_none());
        assert!(!owner.publish(&initial, vec![interface()]));
        assert!(owner.rows.is_empty() && owner.ticket.is_none());
        owner.admit_for_membership("net", 3, None, Some(pending.as_ref()), None);
        owner.configure(NetUnit::Mb, Some(&serde_json::json!({"refresh_rate":2.0})));
        assert!(owner.ticket.is_none());
        assert!(!owner.current("net", &interface(), Some(pending.as_ref()), None));
        owner.retire_membership(); // Known cancellation permits only a fresh root admission.
        owner.admit_for_membership("net", 3, None, Some(&canonical), None);
        let canceled_then_current = owner.ticket.clone().unwrap();
        assert!(!initial.same(&canceled_then_current));
        assert_eq!(canceled_then_current.settings.unit, NetUnit::Mb);
        assert!(owner.publish(&canceled_then_current, vec![interface()]));
        owner.retire_membership();
        let disabled = pending.into_owned();
        owner.retire_membership(); // Settled or unverified disable remains excluded.
        owner.admit_for_membership("net", 3, None, Some(&disabled), None);
        assert!(owner.ticket.is_none());
        assert!(!owner.publish(&canceled_then_current, vec![interface()]));
        owner.retire_membership();
        owner.admit_for_membership("net", 3, None, Some(&canonical), None);
        let renewed = owner.ticket.as_ref().unwrap();
        assert!(!initial.same(renewed) && !canceled_then_current.same(renewed));
        assert!(std::sync::Arc::ptr_eq(&lifetime.wake, &owner.shutdown_handle().wake));
        assert!(!lifetime.closed.load(std::sync::atomic::Ordering::Acquire));
    }
}
