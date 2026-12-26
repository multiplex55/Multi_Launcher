//! IP Search owns the public cache and samples native adapters away from the UI.
use super::*;
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::ip::IpPlugin;

const ID: &str = "ip";

pub(super) fn gesture_copy_payload(row: &Action) -> Option<&str> {
    let value = row.action.strip_prefix("clipboard:")?;
    (row.desc == "IP" && row.args.is_none() && value.parse::<std::net::IpAddr>().is_ok()
        && row.label.strip_suffix(value).is_some_and(|label| label.ends_with(": ")))
        .then_some(value)
}

fn gesture_published_payload<'a>(results: &LauncherSearchResults, query: &str, action: &'a Action, generation: u64) -> Option<&'a str> {
    let result = results.resolve_result(generation, 0, query)?;
    if !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == ID) || result.action != *action { return None; }
    gesture_copy_payload(action)
}

fn eligible(
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains(ID))
        && multi_launcher::settings::provider_search_capability_enabled(caps, ID)
        && multi_launcher::common::strip_prefix_ci(split_action_filters(query).0.trim(), ID)
            .is_some()
}

pub(super) trait Source: Send + Sync {
    fn sample(&self, query: &str) -> Vec<Action>;
}

impl Source for IpPlugin {
    fn sample(&self, query: &str) -> Vec<Action> {
        self.search(query)
    }
}

#[derive(Clone)]
pub(super) struct Shutdown {
    source: Arc<Mutex<Option<Arc<dyn Source>>>>,
    projection: Arc<Mutex<Projection>>,
    signal: Arc<HashWakeSignal>,
    request_epoch: Arc<AtomicU64>,
    row_epoch: Arc<AtomicU64>,
}

impl Shutdown {
    pub(super) fn take(&self) -> Option<Arc<dyn Source>> {
        let mut source = self.source.lock().unwrap_or_else(|e| e.into_inner());
        let retired = source.take();
        self.signal.close();
        self.request_epoch.fetch_add(1, Ordering::AcqRel);
        self.row_epoch.fetch_add(1, Ordering::AcqRel);
        *self.projection.lock().unwrap_or_else(|e| e.into_inner()) = Projection::default();
        retired
    }
}

#[derive(Clone)]
struct Request {
    query: String,
    revision: u64,
    native: Option<NativeWindow>,
    epoch: u64,
}

impl Request {
    fn same(&self, other: &Self) -> bool {
        self.epoch == other.epoch && self.query == other.query
            && self.revision == other.revision && self.native == other.native
    }
}

#[cfg(any(test, windows))]
fn take_owned_gesture<T>(pending: &mut Option<(Request, u64, T)>, request: &Request) -> Option<(u64, T)> {
    if !pending.as_ref().is_some_and(|(owned, _, _)| owned.same(request)) { return None; }
    pending.take().map(|(_, generation, execution)| (generation, execution))
}

// Revalidate after the background task is scheduled, before adapter enumeration
// or the public cache can start work.
fn sample_if_current(
    request: &Request,
    epoch: &AtomicU64,
    host_current: impl FnOnce() -> bool,
    source: &dyn Source,
) -> Option<Vec<Action>> {
    if epoch.load(Ordering::Acquire) != request.epoch
        || !host_current()
        || epoch.load(Ordering::Acquire) != request.epoch
    {
        return None;
    }
    Some(source.sample(&split_action_filters(&request.query).0))
}

#[derive(Default)]
struct Projection {
    request: Option<Request>,
    rows: Vec<Action>,
    published: bool,
    #[cfg(windows)]
    gesture: Option<(Request, u64, super::gesture_query::PendingExecution)>,
}

pub(super) struct Owner {
    shutdown: Shutdown,
    projection: Arc<Mutex<Projection>>,
}

impl Default for Owner {
    fn default() -> Self {
        let signal = Arc::new(HashWakeSignal::default());
        let wake = signal.clone();
        let source = Arc::new(IpPlugin::with_wake(Arc::new(move || wake.notify())));
        Self::with_source(signal, source)
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shutdown.signal.close();
        self.shutdown.request_epoch.fetch_add(1, Ordering::AcqRel);
        self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub(super) struct Authority {
    value: String,
    epoch: Arc<AtomicU64>,
    revision: u64,
}

impl Authority {
    pub(super) fn live(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.revision
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }
}

impl Owner {
    fn with_source(signal: Arc<HashWakeSignal>, source: Arc<dyn Source>) -> Self {
        let projection = Arc::new(Mutex::new(Projection::default()));
        Self {
            shutdown: Shutdown {
                source: Arc::new(Mutex::new(Some(source))),
                projection: projection.clone(),
                signal,
                request_epoch: Arc::new(AtomicU64::new(0)),
                row_epoch: Arc::new(AtomicU64::new(0)),
            },
            projection,
        }
    }

    pub(super) fn shutdown_handle(&self) -> Shutdown {
        self.shutdown.clone()
    }

    pub(super) fn retire(&self) {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if projection.request.take().is_some() {
            projection.rows.clear();
            projection.published = false;
            #[cfg(windows)]
            { projection.gesture = None; }
            self.shutdown.request_epoch.fetch_add(1, Ordering::AcqRel);
            self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
            self.shutdown.signal.notify();
        }
    }

    fn admit(&self, query: &str, revision: u64, native: Option<NativeWindow>) {
        let source = self.shutdown.source.lock().unwrap_or_else(|e| e.into_inner());
        if source.is_none() {
            drop(source);
            self.retire();
            return;
        }
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if projection
            .request
            .as_ref()
            .is_some_and(|r| r.query == query && r.revision == revision && r.native == native)
        {
            return;
        }
        let epoch = self.shutdown.request_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
        projection.rows.clear();
        projection.published = false;
        #[cfg(windows)]
        { projection.gesture = None; }
        projection.request = Some(Request {
            query: query.to_owned(),
            revision,
            native,
            epoch,
        });
        self.shutdown.signal.notify();
    }

    /// A successful unchanged sample is terminal too, including an empty sample.
    fn publish(&self, request: &Request, rows: Vec<Action>) -> Option<bool> {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if !projection
            .request
            .as_ref()
            .is_some_and(|r| r.same(request))
            || self.shutdown.request_epoch.load(Ordering::Acquire) != request.epoch
        {
            return None;
        }
        projection.published = true;
        if projection.rows == rows { return Some(false); }
        self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
        projection.rows = rows;
        Some(true)
    }

    #[cfg(windows)]
    pub(super) fn defer_gesture(&self, execution: super::gesture_query::PendingExecution, query: &str, generation: u64)
        -> Result<(), super::gesture_query::PendingExecution> {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        let Some(request) = projection.request.as_ref().filter(|r| r.query == query).cloned() else { return Err(execution); };
        if projection.published { return Err(execution); }
        projection.gesture = Some((request, generation, execution));
        Ok(())
    }

    #[cfg(windows)]
    fn take_gesture(&self, request: &Request) -> Option<(u64, super::gesture_query::PendingExecution)> {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        take_owned_gesture(&mut projection.gesture, request)
    }

    pub(super) fn authority(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Authority> {
        let source = self.shutdown.source.lock().ok()?;
        if !eligible(query, enabled, caps) || source.is_none() {
            return None;
        }
        let projection = self.projection.lock().ok()?;
        if !projection
            .request
            .as_ref()
            .is_some_and(|r| r.query == query)
            || !projection.rows.contains(row)
        {
            return None;
        }
        let value = row.action.strip_prefix("clipboard:")?;
        if value.is_empty() || value.contains('\0') || row.desc != "IP" {
            return None;
        }
        Some(Authority {
            value: value.to_owned(),
            epoch: self.shutdown.row_epoch.clone(),
            revision: self.shutdown.row_epoch.load(Ordering::Acquire),
        })
    }

    pub(super) fn current(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        self.authority(query, row, enabled, caps).is_some()
    }

    fn request(&self, query: &str) -> Option<Request> {
        let projection = self.projection.lock().ok()?;
        projection
            .request
            .as_ref()
            .filter(|r| r.query == query)
            .cloned()
    }
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        ID
    }
    fn description(&self) -> &str {
        "Show local and public IP addresses (prefix: `ip`)"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn commands(&self) -> Vec<Action> {
        vec![Action {
            label: "ip".into(),
            desc: "IP".into(),
            action: "query:ip".into(),
            args: None,
        }]
    }
    fn search(&self, query: &str) -> Vec<Action> {
        let projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if projection
            .request
            .as_ref()
            .is_some_and(|r| split_action_filters(&r.query).0 == query)
        {
            projection.rows.clone()
        } else {
            Vec::new()
        }
    }
}

impl RootWindow {
    pub(super) fn ip_gesture_copy_current(&self, query: &str, action: &Action, generation: u64, cx: &App) -> Option<Authority> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
        let value = gesture_published_payload(&self.launcher_results, query, action, generation)?;
        let authority = self.ip_authority(query, action)?;
        (authority.value() == value).then_some(authority)
    }

    pub(super) fn ip_authority(&self, query: &str, action: &Action) -> Option<Authority> {
        let enabled = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(), self.plugin_membership_pending,
        );
        self.search_catalog.providers.ip.authority(query, action, enabled.as_deref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn ip_direct_current(&self, query: &str, action: &Action) -> bool {
        self.ip_authority(query, action).is_some()
    }

    fn ip_visible(&self) -> bool {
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

    pub(super) fn resume_ip(&self, query: &str) -> bool {
        let enabled = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        eligible(
            query,
            enabled.as_deref(),
            self.enabled_capabilities.as_ref(),
        ) && self.ip_visible()
    }

    pub(super) fn project_ip(&self, query: &str) -> bool {
        let owner = &self.search_catalog.providers.ip;
        if !self.resume_ip(query) {
            owner.retire();
            return false;
        }
        owner.admit(
            query,
            self.root_visibility
                .request_revision
                .load(Ordering::Acquire),
            self.native_window,
        );
        true
    }

    fn ip_request(&self, cx: &App) -> Option<Request> {
        let query = self.query.read(cx).value().to_string();
        if !self.resume_ip(&query) || self.launcher_results.query != query {
            return None;
        }
        let request = self.search_catalog.providers.ip.request(&query)?;
        (request.revision
            == self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire)
            && request.native == self.native_window)
            .then_some(request)
    }

    pub(super) fn start_ip_search_watch(&mut self, cx: &mut Context<Self>) {
        let shutdown = self.search_catalog.providers.ip.shutdown_handle();
        let visibility = self.root_visibility.clone();
        let restart = self.restart_admission.clone();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while shutdown.signal.wait().await {
                let Ok(request) = root.update(cx, |root, cx| {
                    let request = root.ip_request(cx);
                    #[cfg(windows)]
                    if request.is_none() {
                        // No current visible request can own this waiter. A
                        // future sample must never revive it after a hide.
                        root.search_catalog.providers.ip.projection.lock().unwrap_or_else(|e| e.into_inner()).gesture.take();
                    }
                    request
                }) else {
                    break;
                };
                let Some(request) = request else { continue };
                let source = shutdown
                    .source
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let Some(source) = source else { break };
                let epoch = shutdown.request_epoch.clone();
                let work = request.clone();
                let visibility = visibility.clone();
                let restart = restart.clone();
                let rows = cx
                    .background_executor()
                    .spawn(async move {
                        sample_if_current(
                            &work,
                            &epoch,
                            || {
                                !restart.is_fenced()
                                    && json_utility::native_host_current(
                                        &visibility,
                                        work.revision,
                                        work.native,
                                        false,
                                    )
                            },
                            source.as_ref(),
                        )
                    })
                    .await;
                let Some(rows) = rows else {
                    #[cfg(windows)]
                    let _ = root.update(cx, |root, _| { root.search_catalog.providers.ip.take_gesture(&request); });
                    continue;
                };
                if root
                    .update(cx, |root, cx| {
                        if !root.ip_request(cx).is_some_and(|r| r.same(&request)) {
                            #[cfg(windows)]
                            { root.search_catalog.providers.ip.take_gesture(&request); }
                            return;
                        }
                        let Some(changed) = root.search_catalog.providers.ip.publish(&request, rows) else {
                            #[cfg(windows)]
                            { root.search_catalog.providers.ip.take_gesture(&request); }
                            return;
                        };
                        #[cfg(windows)]
                        let execution = root.search_catalog.providers.ip.take_gesture(&request)
                            .filter(|(generation, _)| *generation == root.launcher_results.generation);
                        #[cfg(not(windows))]
                        let has_execution = false;
                        #[cfg(windows)]
                        let has_execution = execution.is_some();
                        if changed || has_execution {
                            root.refresh_launcher_results_with_viewport(
                                request.query.clone(),
                                false,
                                cx,
                            );
                            cx.notify();
                        }
                        #[cfg(windows)]
                        if let Some((generation, execution)) = execution {
                            if root.launcher_results.generation == generation.wrapping_add(1).max(1) {
                                root.schedule_gesture_query_execution(execution, true, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeSource {
        rows: Mutex<Vec<Action>>,
    }

    impl Source for FakeSource {
        fn sample(&self, _: &str) -> Vec<Action> {
            self.rows.lock().unwrap().clone()
        }
    }

    struct CountingSource(AtomicU64);

    impl Source for CountingSource {
        fn sample(&self, _: &str) -> Vec<Action> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        }
    }

    #[::core::prelude::v1::test]
    fn queued_sample_never_starts_after_host_or_request_revocation() {
        let request = Request {
            query: "ip".into(),
            revision: 7,
            native: None,
            epoch: 3,
        };
        let epoch = AtomicU64::new(3);
        let source = CountingSource(AtomicU64::new(0));
        assert!(sample_if_current(&request, &epoch, || false, &source).is_none());
        assert!(
            sample_if_current(
                &request,
                &epoch,
                || {
                    epoch.store(4, Ordering::Release);
                    true
                },
                &source
            )
            .is_none()
        );
        assert!(sample_if_current(&request, &epoch, || true, &source).is_none());
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
        epoch.store(3, Ordering::Release);
        assert!(sample_if_current(&request, &epoch, || true, &source).is_some());
        assert_eq!(source.0.load(Ordering::Relaxed), 1);
    }

    fn row(value: &str) -> Action {
        Action {
            label: format!("Public: {value}"),
            desc: "IP".into(),
            action: format!("clipboard:{value}"),
            args: None,
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_copy_requires_the_exact_first_published_ip_row() {
        let local = Action { label: "Ethernet: 192.0.2.1".into(), desc: "IP".into(),
            action: "clipboard:192.0.2.1".into(), args: None };
        let public = row("2001:db8::1");
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("ip".into(), vec![local.clone(), public.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider(ID.into());
        results.actions[1].origin = LauncherResultOrigin::Provider(ID.into());
        let generation = results.generation;
        assert_eq!(gesture_published_payload(&results, "ip", &local, generation), Some("192.0.2.1"));
        assert!(gesture_published_payload(&results, "ip", &public, generation).is_none());
        assert!(gesture_published_payload(&results, "other", &local, generation).is_none());
        results.actions.swap(0, 1);
        assert_eq!(gesture_published_payload(&results, "ip", &public, generation), Some("2001:db8::1"));
        results.actions[0].origin = LauncherResultOrigin::Provider("other".into());
        assert!(gesture_published_payload(&results, "ip", &public, generation).is_none());
        for invalid in [
            Action { args: Some("forged".into()), ..local.clone() },
            Action { desc: "Timestamp".into(), ..local.clone() },
            Action { action: "clipboard:not-an-ip".into(), ..local.clone() },
            Action { label: "Ethernet: 192.0.2.2".into(), ..local.clone() },
        ] { assert!(gesture_copy_payload(&invalid).is_none()); }
        results.replace_test_actions("ip".into(), vec![local.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider(ID.into());
        assert!(gesture_published_payload(&results, "ip", &local, generation).is_none());
    }

    #[::core::prelude::v1::test]
    fn first_sample_is_terminal_even_when_empty_and_later_public_refresh_revokes_authority() {
        let source = Arc::new(CountingSource(AtomicU64::new(0)));
        let owner = Owner::with_source(Arc::new(HashWakeSignal::default()), source.clone());
        owner.admit("ip", 1, None);
        let request = owner.request("ip").unwrap();
        assert_eq!(owner.publish(&request, Vec::new()), Some(false));
        assert!(owner.projection.lock().unwrap().published);
        let local = Action { label: "Ethernet: 192.0.2.1".into(), desc: "IP".into(),
            action: "clipboard:192.0.2.1".into(), args: None };
        assert_eq!(owner.publish(&request, vec![local.clone()]), Some(true));
        let authority = owner.authority("ip", &local, None, None).unwrap();
        assert!(authority.live());
        assert_eq!(owner.publish(&request, vec![local, row("203.0.113.1")]), Some(true));
        assert!(!authority.live());
        assert_eq!(source.0.load(Ordering::Acquire), 0); // Publication never samples or starts a lookup.
        owner.retire();
        assert_eq!(owner.publish(&request, Vec::new()), None);
    }

    #[::core::prelude::v1::test]
    fn rejected_or_superseded_sample_cannot_take_a_newer_gesture() {
        let old = Request { query: "ip".into(), revision: 1, native: None, epoch: 1 };
        let newer = Request { query: "ip other".into(), revision: 1, native: None, epoch: 2 };
        let mut pending = Some((newer.clone(), 7, "new"));
        assert!(take_owned_gesture(&mut pending, &old).is_none());
        assert_eq!(take_owned_gesture(&mut pending, &newer), Some((7, "new")));
        assert!(take_owned_gesture(&mut pending, &newer).is_none());
    }

    #[::core::prelude::v1::test]
    fn cached_projection_checks_membership_exact_row_and_revokes_old_authority() {
        let source = Arc::new(FakeSource {
            rows: Mutex::new(vec![row("203.0.113.1")]),
        });
        let owner = Owner::with_source(Arc::new(HashWakeSignal::default()), source.clone());
        let enabled = HashSet::from([ID.to_owned()]);
        let denied = HashMap::from([(ID.to_owned(), Vec::new())]);
        assert!(owner.search("ip").is_empty());
        owner.admit("ip", 1, None);
        let request = owner.request("ip").unwrap();
        assert_eq!(owner.publish(&request, source.sample("ip")), Some(true));
        let first = row("203.0.113.1");
        assert_eq!(owner.search("ip"), vec![first.clone()]);
        let authority = owner.authority("ip", &first, Some(&enabled), None).unwrap();
        assert_eq!(authority.value(), "203.0.113.1");
        assert!(authority.live());
        assert!(!owner.current("ip", &first, Some(&HashSet::new()), None));
        assert!(!owner.current("ip", &first, Some(&enabled), Some(&denied)));
        let mut forged = first.clone();
        forged.label.push('!');
        assert!(!owner.current("ip", &forged, Some(&enabled), None));
        assert!(!owner.current("ip other", &first, Some(&enabled), None));

        *source.rows.lock().unwrap() = vec![row("203.0.113.2")];
        assert_eq!(owner.publish(&request, source.sample("ip")), Some(true));
        assert!(!authority.live());
        assert!(!owner.current("ip", &first, Some(&enabled), None));
        let second = owner
            .authority("ip", &row("203.0.113.2"), Some(&enabled), None)
            .unwrap();
        owner.retire();
        assert!(!second.live());
        assert_eq!(owner.publish(&request, source.sample("ip")), None);
        assert!(owner.search("ip").is_empty());
    }

    #[::core::prelude::v1::test]
    fn membership_transition_retires_samples_and_copy_before_fresh_same_query() {
        use multi_launcher::settings::PluginMembershipTarget;
        let source = Arc::new(CountingSource(AtomicU64::new(0)));
        let owner = Owner::with_source(Arc::new(HashWakeSignal::default()), source.clone());
        let canonical = HashSet::from(["ip".to_owned(), "system".to_owned()]);
        let pending = plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::Ip)).unwrap();
        assert!(!eligible("ip", Some(pending.as_ref()), None));
        assert!(pending.contains("system"));
        owner.admit("ip", 1, None);
        let old = owner.request("ip").unwrap();
        let first = row("192.0.2.1");
        assert_eq!(owner.publish(&old, vec![first.clone()]), Some(true));
        let authority = owner.authority("ip", &first, Some(&canonical), None).unwrap();
        owner.retire();
        assert!(!authority.live());
        assert!(owner.authority("ip", &first, Some(pending.as_ref()), None).is_none());
        let epoch = owner.shutdown.request_epoch.clone();
        assert!(sample_if_current(&old, &epoch, || true, source.as_ref()).is_none());
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
        owner.admit("ip", 1, None);
        let fresh = owner.request("ip").unwrap();
        assert_ne!(old.epoch, fresh.epoch);
        assert_eq!(owner.publish(&old, vec![first.clone()]), None);
        assert_eq!(owner.publish(&fresh, vec![first.clone()]), Some(true));
        assert!(!authority.live());
        assert!(owner.authority("ip", &first, Some(&canonical), None).unwrap().live());
    }

    #[::core::prelude::v1::test]
    fn wake_and_shutdown_do_not_authorize_stale_work() {
        let signal = Arc::new(HashWakeSignal::default());
        let source = Arc::new(FakeSource {
            rows: Mutex::new(vec![row("192.0.2.1")]),
        });
        let owner = Owner::with_source(signal.clone(), source.clone());
        let shutdown = owner.shutdown_handle();
        owner.admit("ip", 1, None);
        let old = owner.request("ip").unwrap();
        owner.admit("ip other", 2, None);
        assert_eq!(owner.publish(&old, source.sample("ip")), None);
        let current = owner.request("ip other").unwrap();
        assert_eq!(owner.publish(&current, source.sample("ip other")), Some(true));
        let authority = owner
            .authority("ip other", &row("192.0.2.1"), None, None)
            .unwrap();
        signal.notify();
        assert!(shutdown.take().is_some());
        assert!(shutdown.take().is_none());
        assert!(!authority.live());
        assert_eq!(owner.publish(&current, source.sample("ip other")), None);
        assert!(!owner.current("ip other", &row("192.0.2.1"), None, None));
        assert!(signal.state.lock().unwrap().closed);
    }
}
