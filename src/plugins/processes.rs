use crate::actions::Action;
use crate::plugin::{Plugin, PluginSearchUpdates};
use crate::plugins::system_data::{ProcessSnapshot, SystemDataCache, SystemDataRuntime, SystemDataSnapshot};
use std::sync::Arc;

pub struct ProcessesPlugin {
    cache: SystemDataCache,
    _runtime: Option<SystemDataRuntime>,
}

/// Read-only witness for the exact immutable snapshot that produced rows.
#[derive(Clone)]
pub struct ProcessProjectionStamp {
    cache: SystemDataCache,
    snapshot: Arc<SystemDataSnapshot>,
}

impl ProcessProjectionStamp {
    pub fn current(&self) -> bool { self.cache.fresh_snapshot_is_current(&self.snapshot) }
    pub fn same_snapshot(&self, other: &Self) -> bool { Arc::ptr_eq(&self.snapshot, &other.snapshot) }
}

/// Identity of the process represented by a stock process search result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pid: u32,
    birth: u64,
}

impl ProcessIdentity {
    pub fn from_snapshot(pid: u32, birth: u64) -> Option<Self> {
        (pid != 0 && birth != 0).then_some(Self { pid, birth })
    }

    pub fn pid(self) -> u32 { self.pid }

    pub fn is_current(self) -> bool {
        self.matches_birth(crate::window_catalog::process_creation_filetime(self.pid))
    }

    fn matches_birth(self, observed: Option<u64>) -> bool {
        self.pid != 0 && self.birth != 0 && observed == Some(self.birth)
    }

    /// Terminate only the process represented by this identity. The same
    /// handle supplies the creation time and receives the termination request.
    pub fn terminate_checked(self, current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
            use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
            struct ProcessHandle(HANDLE);
            impl Drop for ProcessHandle {
                fn drop(&mut self) {
                    // The handle is uniquely owned after a successful OpenProcess.
                    let _ = unsafe { CloseHandle(self.0) };
                }
            }
            self.terminate_with(current, claim,
                || unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, self.pid) }
                    .map(ProcessHandle).map_err(|e| format!("Could not open process {}: {e}", self.pid)),
                |handle| {
                    let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                    unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) }
                        .map_err(|e| format!("Could not verify process creation time: {e}"))?;
                    if exited.dwHighDateTime != 0 || exited.dwLowDateTime != 0 { return Err("Process has exited".into()); }
                    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
                },
                |handle| unsafe { TerminateProcess(handle.0, 1) }.map_err(|e| format!("Could not terminate process {}: {e}", self.pid)),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (current, claim);
            Err("Process termination is available only on Windows".into())
        }
    }

    fn terminate_with<H>(self, current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool,
        open: impl FnOnce() -> Result<H, String>, birth: impl FnOnce(&H) -> Result<u64, String>,
        terminate: impl FnOnce(&H) -> Result<(), String>) -> Result<(), String> {
        if self.pid == 0 || self.birth == 0 || !current() { return Err("Process request was superseded".into()); }
        let handle = open()?;
        if !self.matches_birth(Some(birth(&handle)?)) || !current() || !claim() || !current() {
            return Err("Process identity or request changed".into());
        }
        terminate(&handle)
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
    /// Dashboard cards share the search worker and its immutable identity snapshot.
    pub fn dashboard_projection(&self, refresh: bool) -> (Vec<(Action, Option<ProcessIdentity>)>, Option<ProcessProjectionStamp>) {
        if refresh { self.cache.request_refresh(); }
        self.search_identity_projection("ps")
    }
    /// Starts the same bounded system-data worker with process identities enabled.
    pub fn with_identity_wake(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let runtime = SystemDataRuntime::start_process_search(wake);
        Self { cache: runtime.cache(), _runtime: Some(runtime) }
    }

    pub fn is_process_query(query: &str) -> bool { parse_query(query).is_some() }

    /// Projects rows and their identities from one immutable snapshot.
    pub fn search_with_identity(&self, query: &str) -> Vec<(Action, Option<ProcessIdentity>)> {
        self.search_identity_projection(query).0
    }

    pub fn search_identity_projection(&self, query: &str) -> (Vec<(Action, Option<ProcessIdentity>)>, Option<ProcessProjectionStamp>) {
        let Some((mode, filter)) = parse_query(query) else { return (Vec::new(), None); };
        let Some(snapshot) = self.cache.snapshot_and_refresh() else { return (Vec::new(), None); };
        let rows = snapshot.processes.iter()
            .filter(|process| filter.is_empty() || process.name.to_lowercase().contains(&filter))
            .flat_map(|process| {
                let identity = process.birth.and_then(|birth| ProcessIdentity::from_snapshot(process.pid, birth));
                let actions = actions_from_processes(mode, "", [(process.name.clone(), process.pid)]);
                actions.into_iter().map(move |action| {
                    let identity = (action.action.starts_with("process:switch:") || action.action.starts_with("process:kill:"))
                        .then_some(identity).flatten();
                    (action, identity)
                })
            }).collect();
        (rows, Some(ProcessProjectionStamp { cache: self.cache.clone(), snapshot }))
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
        assert_eq!(both.iter().map(|action| action.action.as_str()).collect::<Vec<_>>(),
            ["process:switch:7", "process:kill:7"]);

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
        assert_eq!(rows[1].1, Some(ProcessIdentity { pid: 7, birth: 123 }));
        assert!(rows[2].1.is_none());
        assert!(rows[3].1.is_none());
        assert_eq!(plugin.search_with_identity("psk alpha")[0].1, Some(ProcessIdentity { pid: 7, birth: 123 }));
    }

    #[test]
    fn terminate_checks_and_closes_the_same_handle() {
        use std::cell::Cell;
        struct Handle<'a>(&'a Cell<u32>);
        impl Drop for Handle<'_> { fn drop(&mut self) { self.0.set(self.0.get() + 1); } }
        let identity = ProcessIdentity { pid: 42, birth: 123 };
        let closed = Cell::new(0);
        let effects = Cell::new(0);
        for birth in [124, 123] {
            let result = identity.terminate_with(&|| true, &|| true, || Ok(Handle(&closed)),
                |_| Ok(birth), |_| { effects.set(effects.get() + 1); Err("termination failed".into()) });
            assert!(result.is_err());
        }
        assert_eq!(closed.get(), 2);
        assert_eq!(effects.get(), 1);
        assert!(identity.terminate_with(&|| false, &|| true, || Ok(Handle(&closed)),
            |_| Ok(123), |_| panic!("revoked" )).is_err());
        assert_eq!(closed.get(), 2);
        assert!(identity.terminate_with(&|| true, &|| false, || Ok(Handle(&closed)),
            |_| Ok(123), |_| panic!("unclaimed")).is_err());
        assert_eq!(closed.get(), 3);
    }
}
