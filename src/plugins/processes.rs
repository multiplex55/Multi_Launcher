use crate::actions::Action;
use crate::plugin::{Plugin, PluginSearchUpdates};
use crate::plugins::system_data::{ProcessSnapshot, SystemDataCache, SystemDataRuntime};
use std::sync::Arc;

pub struct ProcessesPlugin {
    cache: SystemDataCache,
    _runtime: Option<SystemDataRuntime>,
}

/// Identity of the process represented by a stock Switch search result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pid: u32,
    birth: u64,
}

impl ProcessIdentity {
    pub fn pid(self) -> u32 { self.pid }

    pub fn is_current(self) -> bool {
        self.matches_birth(crate::window_catalog::process_creation_filetime(self.pid))
    }

    fn matches_birth(self, observed: Option<u64>) -> bool {
        self.pid != 0 && self.birth != 0 && observed == Some(self.birth)
    }

    /// Find the first visible unowned window for this exact process, as the
    /// stock process switch does. Capture its native identity for activation.
    #[cfg(windows)]
    pub fn switch_window(self) -> Option<crate::window_catalog::WindowSwitchIdentity> {
        use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER};
        struct Search { pid: u32, hwnd: usize }
        unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
            let search = unsafe { &mut *(param.0 as *mut Search) };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
            if pid == search.pid && unsafe { IsWindowVisible(hwnd) }.as_bool()
                && unsafe { GetWindow(hwnd, GW_OWNER) }.unwrap_or_default().0.is_null() {
                search.hwnd = hwnd.0 as usize;
                return BOOL(0);
            }
            BOOL(1)
        }
        if !self.is_current() { return None; }
        let mut search = Search { pid: self.pid, hwnd: 0 };
        unsafe { let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)); }
        let selected = crate::window_catalog::current_switch_identity(search.hwnd)?;
        (selected.native.pid == self.pid && self.is_current()).then_some(selected)
    }

    #[cfg(not(windows))]
    pub fn switch_window(self) -> Option<crate::window_catalog::WindowSwitchIdentity> { None }
}

impl ProcessesPlugin {
    /// Starts the same bounded system-data worker with process identities enabled.
    pub fn with_identity_wake(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let runtime = SystemDataRuntime::start_process_search(wake);
        Self { cache: runtime.cache(), _runtime: Some(runtime) }
    }

    pub fn is_process_query(query: &str) -> bool { parse_query(query).is_some() }

    /// Projects rows and their identities from one immutable snapshot.
    pub fn search_with_identity(&self, query: &str) -> Vec<(Action, Option<ProcessIdentity>)> {
        let Some((mode, filter)) = parse_query(query) else { return Vec::new(); };
        let Some(snapshot) = self.cache.snapshot_and_refresh() else { return Vec::new(); };
        snapshot.processes.iter()
            .filter(|process| filter.is_empty() || process.name.to_lowercase().contains(&filter))
            .flat_map(|process| {
                let identity = process.birth.map(|birth| ProcessIdentity { pid: process.pid, birth });
                let actions = actions_from_processes(mode, "", [(process.name.clone(), process.pid)]);
                actions.into_iter().map(move |action| {
                    let identity = action.action.starts_with("process:switch:").then_some(identity).flatten();
                    (action, identity)
                })
            }).collect()
    }

    pub(crate) fn new(cache: SystemDataCache) -> Self {
        Self {
            cache,
            _runtime: None,
        }
    }
}

impl Default for ProcessesPlugin {
    fn default() -> Self {
        let runtime = SystemDataRuntime::start(Arc::new(PluginSearchUpdates::default()));
        let cache = runtime.cache();
        Self {
            cache,
            _runtime: Some(runtime),
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Both,
    Kill,
    Switch,
}

fn parse_query(query: &str) -> Option<(Mode, String)> {
    let (mode, rest) = if let Some(rest) = crate::common::strip_prefix_ci(query, "psk") {
        (Mode::Kill, rest)
    } else if let Some(rest) = crate::common::strip_prefix_ci(query, "pss") {
        (Mode::Switch, rest)
    } else if let Some(rest) = crate::common::strip_prefix_ci(query, "ps") {
        (Mode::Both, rest)
    } else {
        return None;
    };
    Some((mode, rest.trim().to_lowercase()))
}

fn actions_from_processes(
    mode: Mode,
    filter: &str,
    processes: impl IntoIterator<Item = (String, u32)>,
) -> Vec<Action> {
    processes
        .into_iter()
        .filter(|(name, _)| filter.is_empty() || name.to_lowercase().contains(filter))
        .flat_map(|(name, pid)| {
            let switch_action = Action {
                label: format!("Switch to {name}"),
                desc: format!("PID {pid}"),
                action: format!("process:switch:{pid}"),
                args: None,
            };
            let kill_action = Action {
                label: format!("Kill {name}"),
                desc: format!("PID {pid}"),
                action: format!("process:kill:{pid}"),
                args: None,
            };
            match mode {
                Mode::Both => vec![switch_action, kill_action],
                Mode::Kill => vec![kill_action],
                Mode::Switch => vec![switch_action],
            }
        })
        .collect()
}

pub(crate) fn actions_from_snapshot(query: &str, processes: &[ProcessSnapshot]) -> Vec<Action> {
    let Some((mode, filter)) = parse_query(query) else {
        return Vec::new();
    };
    actions_from_processes(
        mode,
        &filter,
        processes
            .iter()
            .map(|process| (process.name.clone(), process.pid)),
    )
}

impl Plugin for ProcessesPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let Some((mode, filter)) = parse_query(query) else {
            return Vec::new();
        };
        let Some(snapshot) = self.cache.snapshot_and_refresh() else {
            return Vec::new();
        };
        actions_from_processes(
            mode,
            &filter,
            snapshot
                .processes
                .iter()
                .map(|ProcessSnapshot { name, pid, .. }| (name.clone(), *pid)),
        )
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Enumerate running processes (prefixes: `ps`, `psk`, `pss`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "ps".into(),
                desc: "Processes".into(),
                action: "query:ps ".into(),
                args: None,
            },
            Action {
                label: "psk".into(),
                desc: "Kill process".into(),
                action: "query:psk ".into(),
                args: None,
            },
            Action {
                label: "pss".into(),
                desc: "Switch process".into(),
                action: "query:pss ".into(),
                args: None,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::system_data::SystemDataSnapshot;

    fn plugin() -> ProcessesPlugin {
        ProcessesPlugin::new(SystemDataCache::from_snapshot(SystemDataSnapshot {
            processes: Arc::new(vec![
                ProcessSnapshot {
                    name: "alpha.exe".into(),
                    pid: 7,
                    birth: None,
                },
                ProcessSnapshot {
                    name: "beta.exe".into(),
                    pid: 9,
                    birth: None,
                },
            ]),
            ..SystemDataSnapshot::default()
        }))
    }

    #[test]
    fn cached_process_results_preserve_modes_and_filtering() {
        let plugin = plugin();
        let both = plugin.search("ps alpha");
        assert_eq!(both.len(), 2);
        assert!(both.iter().all(|action| action.desc == "PID 7"));

        let kill = plugin.search("psk beta");
        assert_eq!(kill.len(), 1);
        assert_eq!(kill[0].action, "process:kill:9");

        let switch = plugin.search("pss beta");
        assert_eq!(switch.len(), 1);
        assert_eq!(switch[0].action, "process:switch:9");
    }

    #[test]
    fn switch_identity_requires_the_same_live_process_birth() {
        let identity = ProcessIdentity { pid: 42, birth: 123 };
        assert!(identity.matches_birth(Some(123)));
        assert!(!identity.matches_birth(Some(124)));
        assert!(!identity.matches_birth(None));
        assert!(!ProcessIdentity { pid: 42, birth: 0 }.matches_birth(Some(0)));
    }

    #[test]
    fn switch_projection_keeps_identity_from_the_same_snapshot_only() {
        let plugin = ProcessesPlugin::new(SystemDataCache::from_snapshot(SystemDataSnapshot {
            processes: Arc::new(vec![
                ProcessSnapshot { name: "alpha.exe".into(), pid: 7, birth: Some(123) },
                ProcessSnapshot { name: "beta.exe".into(), pid: 9, birth: None },
            ]), ..Default::default()
        }));
        let rows = plugin.search_with_identity("ps ");
        assert_eq!(rows[0].1, Some(ProcessIdentity { pid: 7, birth: 123 }));
        assert!(rows[1].1.is_none());
        assert!(rows[2].1.is_none());
        assert!(rows[3].1.is_none());
        assert!(plugin.search_with_identity("psk alpha").iter().all(|(_, id)| id.is_none()));
    }
}
