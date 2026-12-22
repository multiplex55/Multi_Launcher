//! IP Search owns the public cache and samples native adapters away from the UI.
use super::*;
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::ip::IpPlugin;

const ID: &str = "ip";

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
    signal: Arc<HashWakeSignal>,
    request_epoch: Arc<AtomicU64>,
    row_epoch: Arc<AtomicU64>,
}

impl Shutdown {
    pub(super) fn take(&self) -> Option<Arc<dyn Source>> {
        self.signal.close();
        self.request_epoch.fetch_add(1, Ordering::AcqRel);
        self.row_epoch.fetch_add(1, Ordering::AcqRel);
        self.source.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[derive(Clone)]
struct Request {
    query: String,
    revision: u64,
    native: Option<NativeWindow>,
    epoch: u64,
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
}

pub(super) struct Owner {
    shutdown: Shutdown,
    projection: Mutex<Projection>,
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
        Self {
            shutdown: Shutdown {
                source: Arc::new(Mutex::new(Some(source))),
                signal,
                request_epoch: Arc::new(AtomicU64::new(0)),
                row_epoch: Arc::new(AtomicU64::new(0)),
            },
            projection: Mutex::new(Projection::default()),
        }
    }

    pub(super) fn shutdown_handle(&self) -> Shutdown {
        self.shutdown.clone()
    }

    pub(super) fn retire(&self) {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if projection.request.take().is_some() {
            projection.rows.clear();
            self.shutdown.request_epoch.fetch_add(1, Ordering::AcqRel);
            self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
            self.shutdown.signal.notify();
        }
    }

    fn admit(&self, query: &str, revision: u64, native: Option<NativeWindow>) {
        if self
            .shutdown
            .source
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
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
        projection.request = Some(Request {
            query: query.to_owned(),
            revision,
            native,
            epoch,
        });
        self.shutdown.signal.notify();
    }

    fn publish(&self, request: &Request, rows: Vec<Action>) -> bool {
        let mut projection = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        if !projection
            .request
            .as_ref()
            .is_some_and(|r| r.epoch == request.epoch)
            || self.shutdown.request_epoch.load(Ordering::Acquire) != request.epoch
            || projection.rows == rows
        {
            return false;
        }
        self.shutdown.row_epoch.fetch_add(1, Ordering::AcqRel);
        projection.rows = rows;
        true
    }

    pub(super) fn authority(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Authority> {
        if !eligible(query, enabled, caps) || self.shutdown.source.lock().ok()?.is_none() {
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
                let Ok(request) = root.update(cx, |root, cx| root.ip_request(cx)) else {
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
                let Some(rows) = rows else { continue };
                if root
                    .update(cx, |root, cx| {
                        if root
                            .ip_request(cx)
                            .is_some_and(|r| r.epoch == request.epoch)
                            && root.search_catalog.providers.ip.publish(&request, rows)
                        {
                            root.refresh_launcher_results_with_viewport(
                                request.query.clone(),
                                false,
                                cx,
                            );
                            cx.notify();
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
        assert!(owner.publish(&request, source.sample("ip")));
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
        assert!(owner.publish(&request, source.sample("ip")));
        assert!(!authority.live());
        assert!(!owner.current("ip", &first, Some(&enabled), None));
        let second = owner
            .authority("ip", &row("203.0.113.2"), Some(&enabled), None)
            .unwrap();
        owner.retire();
        assert!(!second.live());
        assert!(!owner.publish(&request, source.sample("ip")));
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
        assert!(owner.publish(&old, vec![first.clone()]));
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
        assert!(!owner.publish(&old, vec![first.clone()]));
        assert!(owner.publish(&fresh, vec![first.clone()]));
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
        assert!(!owner.publish(&old, source.sample("ip")));
        let current = owner.request("ip other").unwrap();
        assert!(owner.publish(&current, source.sample("ip other")));
        let authority = owner
            .authority("ip other", &row("192.0.2.1"), None, None)
            .unwrap();
        signal.notify();
        assert!(shutdown.take().is_some());
        assert!(shutdown.take().is_none());
        assert!(!authority.live());
        assert!(!owner.publish(&current, source.sample("ip other")));
        assert!(!owner.current("ip other", &row("192.0.2.1"), None, None));
        assert!(signal.state.lock().unwrap().closed);
    }
}
