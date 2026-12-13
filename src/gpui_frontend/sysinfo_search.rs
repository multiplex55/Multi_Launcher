//! Informational Search rows from the stock counter-only SysInfo provider.
use super::{HashWakeSignal, RootWindow, json_utility, plugin_editor};
use gpui_kit::Context;
use multi_launcher::actions::Action;
use multi_launcher::common::query::split_action_filters;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::sysinfo::SysInfoPlugin;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

pub(super) struct Owner {
    shutdown: Shutdown,
    name: String,
    description: String,
    projected: Mutex<Option<(String, Vec<Action>)>>,
}

/// App quit can run after the restart path has removed the root. Keep the
/// plugin alive until the app-scope drain can transfer its join off the UI.
#[derive(Clone)]
pub(super) struct Shutdown {
    provider: Arc<Mutex<Option<SysInfoPlugin>>>,
    signal: Arc<HashWakeSignal>,
}

impl Shutdown {
    pub(super) fn take(&self) -> Option<SysInfoPlugin> {
        self.signal.close();
        self.provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

impl Default for Owner {
    fn default() -> Self {
        let signal = Arc::new(HashWakeSignal::default());
        let wake = signal.clone();
        let provider = SysInfoPlugin::aggregate_with_wake(Arc::new(move || wake.notify()));
        Self {
            name: provider.name().to_owned(),
            description: provider.description().to_owned(),
            shutdown: Shutdown {
                provider: Arc::new(Mutex::new(Some(provider))),
                signal,
            },
            projected: Mutex::new(None),
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shutdown.signal.close();
    }
}

fn eligible(
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("sysinfo"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "sysinfo")
        && SysInfoPlugin::is_aggregate_query(&split_action_filters(query).0)
}

impl Owner {
    pub(super) fn shutdown_handle(&self) -> Shutdown {
        self.shutdown.clone()
    }

    // Verify the exact rows returned by one cache read. A refresh may have
    // completed between Search and publication, so never sample again here.
    pub(super) fn current(
        &self,
        query: &str,
        row: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        eligible(query, enabled, caps)
            && self
                .shutdown
                .provider
                .lock()
                .is_ok_and(|slot| slot.is_some())
            && self.projected.lock().is_ok_and(|projection| {
                projection.as_ref().is_some_and(|(effective, rows)| {
                    effective == &split_action_filters(query).0 && rows.contains(row)
                })
            })
    }

    fn accepts_wake(
        &self,
        signal: &Arc<HashWakeSignal>,
        query: &str,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        Arc::ptr_eq(&self.shutdown.signal, signal)
            && self
                .shutdown
                .provider
                .lock()
                .is_ok_and(|slot| slot.is_some())
            && eligible(query, enabled, caps)
    }
}

impl Plugin for Owner {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        self.shutdown
            .provider
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Plugin::commands))
            .unwrap_or_default()
    }

    fn query_prefixes(&self) -> &[&str] {
        &["info"]
    }

    fn search(&self, query: &str) -> Vec<Action> {
        let rows = self
            .shutdown
            .provider
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|provider| provider.search(query)))
            .unwrap_or_default();
        if let Ok(mut projected) = self.projected.lock() {
            *projected = (!rows.is_empty()).then(|| (query.to_owned(), rows.clone()));
        }
        rows
    }
}

impl RootWindow {
    fn sysinfo_visible(&self) -> bool {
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

    pub(super) fn resume_sysinfo(&self, query: &str) -> bool {
        let enabled = plugin_editor::effective_membership(
            self.enabled_plugins.as_ref(),
            self.plugin_membership_pending,
        );
        eligible(
            query,
            enabled.as_deref(),
            self.enabled_capabilities.as_ref(),
        ) && self.sysinfo_visible()
    }

    pub(super) fn start_sysinfo_watch(&mut self, cx: &mut Context<Self>) {
        let signal = self
            .search_catalog
            .providers
            .sysinfo
            .shutdown
            .signal
            .clone();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while signal.wait().await {
                if root
                    .update(cx, |root, cx| {
                        let query = root.query.read(cx).value().to_string();
                        let enabled = plugin_editor::effective_membership(
                            root.enabled_plugins.as_ref(),
                            root.plugin_membership_pending,
                        );
                        if root.search_catalog.providers.sysinfo.accepts_wake(
                            &signal,
                            &query,
                            enabled.as_deref(),
                            root.enabled_capabilities.as_ref(),
                        ) && root.sysinfo_visible()
                        {
                            root.refresh_launcher_results_with_viewport(query, false, cx);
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
    use super::{Action, HashMap, HashSet, Owner, Plugin};
    use crate::gpui_frontend::{
        LauncherResultOrigin, provider_action_is_publishable, search_providers,
        tests::completion_catalog,
    };

    #[test]
    fn sysinfo_wake_requires_current_instance_query_and_search_permission() {
        let owner = Owner::default();
        let other = Owner::default();
        let enabled = HashSet::from(["sysinfo".to_owned()]);
        let denied = HashMap::from([("sysinfo".to_owned(), Vec::new())]);
        for query in ["info", "info cpu", "info mem", "info disk"] {
            assert!(owner.accepts_wake(&owner.shutdown.signal, query, Some(&enabled), None));
            assert!(!owner.accepts_wake(&other.shutdown.signal, query, Some(&enabled), None));
            assert!(!owner.accepts_wake(
                &owner.shutdown.signal,
                query,
                Some(&HashSet::new()),
                None
            ));
            assert!(!owner.accepts_wake(
                &owner.shutdown.signal,
                query,
                Some(&enabled),
                Some(&denied)
            ));
        }
        for query in [
            "",
            "other",
            "info cpu list 2",
            "info cpu extra",
            "information",
        ] {
            assert!(!owner.accepts_wake(&owner.shutdown.signal, query, Some(&enabled), None));
            assert!(owner.search(query).is_empty());
        }
    }

    #[test]
    fn sysinfo_quit_owns_the_plugin_once_even_after_root_removal() {
        let owner = Owner::default();
        let shutdown = owner.shutdown_handle();
        drop(owner);
        assert!(shutdown.signal.state.lock().unwrap().closed);
        assert!(shutdown.take().is_some());
        assert!(shutdown.take().is_none());

        let owner = Owner::default();
        let shutdown = owner.shutdown_handle();
        let plugin = shutdown.take().unwrap();
        assert!(shutdown.signal.state.lock().unwrap().closed);
        assert!(!owner.accepts_wake(&shutdown.signal, "info", None, None));
        assert!(owner.search("info").is_empty());
        assert!(shutdown.take().is_none());
        drop(plugin);
    }

    #[test]
    fn sysinfo_cached_rows_compose_only_for_the_projected_aggregate_query() {
        let enabled = HashSet::from(["sysinfo".to_owned()]);
        let catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        let providers = &catalog.providers;
        let commands = providers.cached_commands(Some(&enabled));
        assert_eq!(
            commands
                .iter()
                .map(|a| a.label.as_str())
                .collect::<Vec<_>>(),
            ["info", "info cpu", "info disk", "info mem"]
        );
        assert!(
            search_providers::search_routed(
                providers.plugins(),
                "info cpu list 2",
                Some(&enabled),
                None,
            )
            .is_empty()
        );
        let rows: Vec<_> = [
            ("CPU usage 12%", "sysinfo:cpu"),
            ("Memory usage 25%", "sysinfo:mem"),
            ("Disk usage 75%", "sysinfo:disk"),
        ]
        .into_iter()
        .map(|(label, action)| Action {
            label: label.into(),
            desc: "SysInfo".into(),
            action: action.into(),
            args: None,
        })
        .collect();
        *providers.sysinfo.projected.lock().unwrap() = Some(("info".into(), rows.clone()));
        let current = |query, row: &Action, enabled, caps| {
            provider_action_is_publishable(providers, "sysinfo", query, row, enabled, caps)
        };
        let denied = HashMap::from([("sysinfo".to_owned(), Vec::new())]);
        let disabled = HashSet::new();
        for row in &rows {
            assert!(current("info", row, Some(&enabled), None));
            assert!(!current("info cpu", row, Some(&enabled), None));
            assert!(!current("info", row, Some(&disabled), None));
            assert!(!current("info", row, Some(&enabled), Some(&denied)));
            let mut forged = row.clone();
            forged.label.push('!');
            assert!(!current("info", &forged, Some(&enabled), None));
        }
        let results = catalog.compose(
            "info",
            rows.iter()
                .cloned()
                .map(|row| ("sysinfo".into(), row))
                .collect(),
            false,
        );
        assert_eq!(results.len(), rows.len());
        for (result, expected) in results.iter().zip(rows) {
            assert_eq!(result.action, expected);
            assert!(
                matches!(&result.origin, LauncherResultOrigin::Provider(id) if id == "sysinfo")
            );
        }
    }
}
