//! Launcher-lifetime polling for committed MultiManager workspace hotkeys.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{HashWakeSignal, RestartAdmission, RootWindow};
use multi_launcher::multi_manager::{checked, runtime, state, store};

#[derive(Clone, PartialEq, Eq)]
struct Configuration {
    path: PathBuf,
    poll: Duration,
}

#[derive(Default)]
pub(super) struct Owner {
    configuration: Mutex<Option<Configuration>>,
    reconnect: Mutex<Option<Arc<checked::ReconnectCatalogPlan>>>,
    reconnect_revision: AtomicU64,
    generation: AtomicU64,
    shutdown: AtomicBool,
    worker: Mutex<Option<JoinHandle<()>>>,
    last_workspace: Mutex<Option<(u64, String)>>,
    pub(super) wake: Arc<HashWakeSignal>,
}

impl RootWindow {
    pub(super) fn configure_multi_manager_hotkeys(&self) {
        let settings = &self.search_catalog.multi_manager_settings;
        let enabled = settings.enabled
            && self.plugin_membership_pending != Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
            && !self.plugin_membership_uncertain
            && self
                .enabled_plugins
                .as_ref()
                .is_none_or(|plugins| plugins.contains("MultiManager"))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "MultiManager",
            );
        let config = enabled.then(|| Configuration {
            path: state::resolve_relative_to(
                self.search_catalog
                    .multi_manager_settings_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new(".")),
                &settings.workspaces_path,
            ),
            poll: Duration::from_millis(settings.hotkey_poll_ms.clamp(10, 5000)),
        });
        self.multi_manager_hotkeys.configure(config);
    }
}

impl Owner {
    pub(super) fn publish_reconnect(&self, plan: Option<Arc<checked::ReconnectCatalogPlan>>) {
        let mut previous = self.reconnect.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *previous = plan;
        self.reconnect_revision.fetch_add(1, Ordering::AcqRel);
    }

    fn configure(&self, desired: Option<Configuration>) {
        let mut config = self
            .configuration
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *config != desired {
            *config = desired;
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.publish_reconnect(None);
            if let Some(worker) = &*self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                worker.thread().unpark();
            }
        }
    }

    pub(super) fn last_workspace(&self) -> Option<String> {
        let last = self
            .last_workspace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        last.as_ref()
            .filter(|(generation, _)| *generation == self.generation.load(Ordering::Acquire))
            .map(|(_, name)| name.clone())
    }

    pub(super) fn start(self: &Arc<Self>, admission: Arc<RestartAdmission>) {
        #[cfg(windows)]
        {
            let mut worker = self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if worker.is_some() {
                return;
            }
            let owner = self.clone();
            match thread::Builder::new()
                .name("gpui-mm-hotkeys".into())
                .spawn(move || owner.run(admission))
            {
                Ok(handle) => *worker = Some(handle),
                Err(error) => tracing::warn!(%error, "Could not start MultiManager hotkey polling"),
            }
        }
        #[cfg(not(windows))]
        let _ = admission;
    }

    pub(super) fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(worker) = worker {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }

    #[cfg(windows)]
    fn run(&self, admission: Arc<RestartAdmission>) {
        let mut debounce = HashMap::new();
        let mut rotation = HashMap::new();
        let mut snapshot: Option<store::CheckedWorkspaceSnapshot> = None;
        let mut generation_seen = u64::MAX;
        let mut reload = Instant::now();
        while !self.shutdown.load(Ordering::Acquire) {
            let (configuration, generation) = {
                let config = self
                    .configuration
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (config.clone(), self.generation.load(Ordering::Acquire))
            };
            if generation != generation_seen {
                generation_seen = generation;
                snapshot = None;
                debounce.clear();
                rotation.clear();
                reload = Instant::now();
            }
            let Some(configuration) = configuration else {
                thread::park_timeout(Duration::from_millis(500));
                continue;
            };
            let current = || {
                self.generation.load(Ordering::Acquire) == generation
                    && !self.shutdown.load(Ordering::Acquire)
                    && !admission.is_fenced()
            };
            if !current() {
                thread::park_timeout(configuration.poll);
                continue;
            }
            let now = Instant::now();
            if now >= reload {
                reload = now + Duration::from_millis(250);
                let fresh =
                    checked::load_workspace_catalog_checked(&configuration.path, current).ok();
                if snapshot.as_ref().map(|old| old.source())
                    != fresh.as_ref().map(|new| new.source())
                {
                    debounce.clear();
                    rotation.clear();
                    snapshot = fresh;
                }
            }
            if let Some(source) = &snapshot {
                for (index, workspace) in source.workspaces().iter().enumerate() {
                    if !current()
                        || !runtime::claim_workspace_hotkey(
                            workspace,
                            &mut debounce,
                            Duration::from_millis(250),
                            &runtime::WinHotkeyOps,
                            now,
                        )
                    {
                        continue;
                    }
                    let Some(_permit) = admission.admit() else {
                        break;
                    };
                    let (previous, revision) = {
                        let plan = self.reconnect.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        (plan.clone(), self.reconnect_revision.load(Ordering::Acquire))
                    };
                    let current = || current() && self.reconnect_revision.load(Ordering::Acquire) == revision;
                    let result = match previous.filter(|plan| plan.matches_raw_source(source)) {
                        Some(previous) => checked::reconnect_catalog_with_previous_checked(
                            source, &previous, current, &checked::NativeReconnect, &checked::NativeRestore,
                        ),
                        None => checked::reconnect_catalog_checked(source, current, &checked::NativeReconnect),
                    }
                    .and_then(|plan| {
                        checked::toggle_catalog_workspace_checked(
                            &plan,
                            index,
                            *rotation.get(&index).unwrap_or(&0),
                            &current,
                        )
                    });
                    match result {
                        Ok((report, offset)) => {
                            rotation.insert(index, offset);
                            if current() {
                                *self
                                    .last_workspace
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                    Some((generation, workspace.name.clone()));
                                self.wake.notify();
                            }
                            if !report.movement_errors.is_empty() {
                                tracing::warn!(errors = ?report.movement_errors, "MultiManager workspace hotkey placement failed");
                            }
                        }
                        Err(error) => {
                            tracing::debug!(%error, "MultiManager workspace hotkey unavailable")
                        }
                    }
                }
            }
            thread::park_timeout(configuration.poll);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_transition_revokes_queued_generation() {
        let owner = Owner::default();
        let configuration = Configuration {
            path: "workspaces.json".into(),
            poll: Duration::from_millis(100),
        };
        owner.configure(Some(configuration.clone()));
        let issued = owner.generation.load(Ordering::Acquire);
        owner.configure(Some(configuration.clone()));
        assert_eq!(owner.generation.load(Ordering::Acquire), issued);
        owner.configure(None);
        assert_ne!(owner.generation.load(Ordering::Acquire), issued);
        owner.configure(Some(configuration));
        assert_ne!(owner.generation.load(Ordering::Acquire), issued);
    }
}
