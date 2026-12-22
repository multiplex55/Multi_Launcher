//! Aggregate counters and the passive CPU List opener share one SysInfo provider.
use super::{
    ActivationSource, HashWakeSignal, LauncherResultActivationOrigin, LauncherResultOrigin,
    LauncherSearchResult, RootWindow, json_utility, plugin_editor,
};
use gpui_kit::Context;
use multi_launcher::actions::Action;
use multi_launcher::commands::{Command, SystemCommand, parse_action};
use multi_launcher::common::query::{apply_action_filters, split_action_filters};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::sysinfo::{SysInfoPlugin, cpu_list_opener};
use multi_launcher::settings::PluginMembershipTarget;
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

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::SysInfo)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::SysInfo.id()))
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
    /// Drop published rows without replacing or stopping the aggregate worker.
    pub(super) fn retire_projection(&self) {
        if let Ok(mut projected) = self.projected.lock() {
            *projected = None;
        }
    }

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
        let (effective, filters) = split_action_filters(query);
        if !self.available(enabled, caps) {
            return false;
        }
        if let Some(opener) = cpu_list_opener(&effective) {
            return opener == *row && !apply_action_filters(vec![opener], &filters).is_empty();
        }
        SysInfoPlugin::is_aggregate_query(&effective)
            && self.projected.lock().is_ok_and(|projection| {
                projection
                    .as_ref()
                    .is_some_and(|(projected, rows)| projected == &effective && rows.contains(row))
            })
    }

    pub(super) fn available(
        &self,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        enabled.is_none_or(|set| set.contains("sysinfo"))
            && multi_launcher::settings::provider_search_capability_enabled(caps, "sysinfo")
            && self
                .shutdown
                .provider
                .lock()
                .is_ok_and(|slot| slot.is_some())
    }

    pub(super) fn cpu_list_activation(
        &self,
        origin: LauncherResultActivationOrigin,
        source: ActivationSource,
        query: &str,
        result: &LauncherSearchResult,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<usize> {
        if !matches!(
            (origin, source),
            (
                LauncherResultActivationOrigin::DeferredSearchEnter,
                ActivationSource::Enter
            ) | (
                LauncherResultActivationOrigin::ResultWidget,
                ActivationSource::Click | ActivationSource::Enter
            )
        ) || !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name=="sysinfo")
            || !self.current(query, &result.action, enabled, caps)
        {
            return None;
        }
        match parse_action(&result.action) {
            Ok(Command::System(SystemCommand::CpuList(count))) => Some(count),
            _ => None,
        }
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
        if let Some(opener) = cpu_list_opener(query) {
            if let Ok(mut projected) = self.projected.lock() {
                *projected = None;
            }
            return self
                .shutdown
                .provider
                .lock()
                .is_ok_and(|slot| slot.is_some())
                .then_some(opener)
                .into_iter()
                .collect();
        }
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
    pub(super) fn sysinfo_membership_enabled(&self) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
    }

    pub(super) fn retire_sysinfo_membership(&mut self, cx: &mut Context<Self>) {
        self.search_catalog.providers.sysinfo.retire_projection();
        self.revoke_cpu_list(cx);
    }

    pub(super) fn sysinfo_direct_current(&self, query: &str, row: &Action) -> bool {
        self.sysinfo_membership_enabled() && self.search_catalog.providers.sysinfo.current(
            query, row, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
        )
    }

    pub(super) fn project_sysinfo(&self, query: &str) -> bool {
        self.sysinfo_membership_enabled()
            && (cpu_list_opener(&split_action_filters(query).0).is_some() || self.resume_sysinfo(query))
    }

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

    #[::core::prelude::v1::test]
    fn sysinfo_membership_retires_projection_without_replacing_worker() {
        use super::{membership_enabled, PluginMembershipTarget};
        use crate::gpui_frontend::plugin_editor::effective_membership;
        let owner = Owner::default();
        let signal = owner.shutdown.signal.clone();
        let canonical = HashSet::from(["sysinfo".to_owned(), "volume".to_owned()]);
        let row = Action { label: "CPU usage 12%".into(), desc: "SysInfo".into(),
            action: "sysinfo:cpu".into(), args: None };
        *owner.projected.lock().unwrap() = Some(("info".into(), vec![row.clone()]));
        assert!(owner.current("info", &row, Some(&canonical), None));
        assert!(!membership_enabled(Some(&canonical), Some(PluginMembershipTarget::SysInfo)));
        assert!(membership_enabled(Some(&canonical), Some(PluginMembershipTarget::Media)));
        let pending = effective_membership(Some(&canonical), Some(PluginMembershipTarget::SysInfo)).unwrap();
        assert!(!owner.current("info", &row, Some(&pending), None));
        assert!(!owner.accepts_wake(&signal, "info", Some(&pending), None));
        let opener = multi_launcher::plugins::sysinfo::cpu_list_opener("info cpu list 2").unwrap();
        assert!(!owner.current("info cpu list 2", &opener, Some(&pending), None));
        owner.retire_projection();
        assert!(!owner.current("info", &row, Some(&canonical), None));
        assert!(owner.accepts_wake(&signal, "info", Some(&canonical), None));
        *owner.projected.lock().unwrap() = Some(("info".into(), vec![row.clone()]));
        assert!(owner.current("info", &row, Some(&canonical), None));
    }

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
            "info cpu list invalid",
            "info cpu extra",
            "information",
        ] {
            assert!(!owner.accepts_wake(&owner.shutdown.signal, query, Some(&enabled), None));
            assert!(owner.search(query).is_empty());
        }
    }

    #[test]
    fn cpu_list_opener_is_passive_exact_filtered_and_only_current_click_or_enter_dispatches() {
        use super::{ActivationSource, LauncherResultActivationOrigin as Origin};
        use crate::gpui_frontend::{LauncherSearchResults, ResolvedQueryResultsLayout};
        let enabled = HashSet::from(["sysinfo".to_owned()]);
        let denied = HashMap::from([("sysinfo".to_owned(), Vec::new())]);
        let catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        let owner = &catalog.providers.sysinfo;
        let query = "info cpu list 2 !id:unrelated";
        let search = |query| {
            search_providers::search_routed(
                catalog.providers.plugins(),
                query,
                Some(&enabled),
                None,
            )
        };
        assert!(!owner.accepts_wake(&owner.shutdown.signal, query, Some(&enabled), None));
        assert_eq!(search("info cpu list 0")[0].1.label, "Top 0 CPU processes");
        for invalid in [
            "info cpu list",
            "info cpu list -1",
            "info cpu list x",
            "info cpu list 1 extra",
            "info cpu list 2 !id:sysinfo:cpu_list:2",
        ] {
            assert!(search(invalid).is_empty(), "{invalid}");
        }
        let rows = search(query);
        assert_eq!(rows.len(), 1);
        assert!(owner.projected.lock().unwrap().is_none());
        let row = &rows[0].1;
        assert!(provider_action_is_publishable(
            &catalog.providers,
            "sysinfo",
            query,
            row,
            Some(&enabled),
            None
        ));
        assert!(!owner.current(
            "info cpu list 2 !id:sysinfo:cpu_list:2",
            row,
            Some(&enabled),
            None
        ));
        assert!(!owner.current("info cpu list 3", row, Some(&enabled), None));
        assert!(!owner.current(query, row, Some(&HashSet::new()), None));
        assert!(!owner.current(query, row, Some(&enabled), Some(&denied)));
        let mut forged = row.clone();
        forged.label.push('!');
        assert!(!owner.current(query, &forged, Some(&enabled), None));
        let composed = catalog.compose(query, rows, false);
        let mut results = LauncherSearchResults::default();
        results.replace(
            query.to_owned(),
            composed,
            ResolvedQueryResultsLayout::default(),
            0,
        );
        assert!(
            results
                .resolve_result(results.generation.wrapping_add(1), 0, query)
                .is_none()
        );
        let mut result = results
            .resolve_result(results.generation, 0, query)
            .unwrap();
        let activate = |origin, source, result: &super::LauncherSearchResult| {
            owner.cpu_list_activation(origin, source, query, result, Some(&enabled), None)
        };
        assert_eq!(
            activate(Origin::ResultWidget, ActivationSource::Click, &result),
            Some(2)
        );
        assert_eq!(
            activate(
                Origin::DeferredSearchEnter,
                ActivationSource::Enter,
                &result
            ),
            Some(2)
        );
        assert_eq!(
            activate(Origin::DeferredGesture, ActivationSource::Gesture, &result),
            None
        );
        result.origin = LauncherResultOrigin::CachedCommand;
        assert_eq!(
            activate(Origin::ResultWidget, ActivationSource::Click, &result),
            None
        );
        let _ = owner.shutdown_handle().take();
        assert!(search(query).is_empty());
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
                "info cpu list 2 extra",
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
