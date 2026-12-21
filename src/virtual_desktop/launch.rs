use crate::actions::exec::{LaunchIdentity, launch_with_identity, launch_with_identity_if_current};
use crate::commands::VirtualDesktopLaunchPayload;
use crate::virtual_desktop::{
    VirtualDesktopId, VirtualDesktopSelector, VirtualDesktopService, VirtualDesktopSnapshot,
};
use crate::window_activation::{WindowActivationRequest, activate_window};
use crate::window_catalog::{WindowCatalog, WindowDescriptor};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchWindowIdentity {
    pub window: crate::window_catalog::WindowSwitchIdentity,
    pub birth: u64,
}

fn current_launch_window(hwnd: usize) -> Option<LaunchWindowIdentity> {
    let window = crate::window_catalog::current_switch_identity(hwnd)?;
    let birth = crate::window_catalog::process_creation_filetime(window.native.pid)?;
    Some(LaunchWindowIdentity { window, birth })
}

pub fn launch_window_current(identity: &LaunchWindowIdentity) -> bool {
    current_launch_window(identity.window.native.hwnd).as_ref() == Some(identity)
}

const DISCOVERY_CADENCE: Duration = Duration::from_millis(250);
const CATALOG_WAIT: Duration = Duration::from_secs(2);

trait LaunchWorkflowBackend {
    fn monotonic_now(&mut self) -> Duration;
    fn desktop_snapshot(&mut self) -> anyhow::Result<VirtualDesktopSnapshot>;
    fn fresh_windows(&mut self, timeout: Duration) -> anyhow::Result<Arc<Vec<WindowDescriptor>>>;
    fn launch(&mut self, application: &str, args: Option<&str>) -> anyhow::Result<LaunchIdentity>;
    fn foreground_window(&mut self) -> Option<usize>;
    fn describe_window(&mut self, hwnd: usize) -> Option<WindowDescriptor>;
    fn wait_for_input_idle(&mut self, pid: Option<u32>, timeout: Duration);
    fn pause(&mut self, duration: Duration);
    fn move_window(&mut self, hwnd: usize, desktop: &VirtualDesktopId) -> anyhow::Result<()>;
    fn switch_desktop(&mut self, desktop: &VirtualDesktopId) -> anyhow::Result<()>;
    fn activate(&mut self, hwnd: usize) -> anyhow::Result<()>;
    fn resolve_path(&mut self, path: &str) -> Option<std::path::PathBuf> {
        std::fs::canonicalize(path).ok()
    }
    fn launch_guarded(&mut self, application: &str, args: Option<&str>, current: &dyn Fn() -> bool) -> anyhow::Result<LaunchIdentity> {
        anyhow::ensure!(current(), "Launch was superseded");
        self.launch(application, args)
    }
    fn window_identity(&mut self, _: &WindowDescriptor) -> Option<LaunchWindowIdentity> { None }
    fn move_guarded(&mut self, _: &LaunchWindowIdentity, _: &VirtualDesktopId, _: &VirtualDesktopSnapshot, _: &dyn Fn() -> bool) -> anyhow::Result<()> {
        anyhow::bail!("Checked window movement is unavailable")
    }
    fn follow_guarded(&mut self, _: &LaunchWindowIdentity, _: &VirtualDesktopId, _: &VirtualDesktopSnapshot,
        _: crate::window_catalog::WindowNativeIdentity, _: Arc<dyn Fn() -> bool + Send + Sync>) -> anyhow::Result<()> {
        anyhow::bail!("Checked window activation is unavailable")
    }
}

struct ProductionLaunchBackend {
    catalog: Arc<WindowCatalog>,
    clock_origin: Instant,
}

impl LaunchWorkflowBackend for ProductionLaunchBackend {
    fn launch_guarded(&mut self, application: &str, args: Option<&str>, current: &dyn Fn() -> bool) -> anyhow::Result<LaunchIdentity> {
        launch_with_identity_if_current(application, args, current)
    }
    fn window_identity(&mut self, window: &WindowDescriptor) -> Option<LaunchWindowIdentity> {
        current_launch_window(window.hwnd).filter(|identity| identity.window.native.pid == window.pid)
    }
    fn move_guarded(&mut self, window: &LaunchWindowIdentity, desktop: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot, current: &dyn Fn() -> bool) -> anyhow::Result<()> {
        VirtualDesktopService.move_window_snapshot_guarded(window.window.native.hwnd, desktop, expected,
            &|| current() && current_launch_window(window.window.native.hwnd).as_ref() == Some(window)).map_err(Into::into)
    }
    fn follow_guarded(&mut self, window: &LaunchWindowIdentity, desktop: &VirtualDesktopId,
        expected: &VirtualDesktopSnapshot, initiating: crate::window_catalog::WindowNativeIdentity,
        current: Arc<dyn Fn() -> bool + Send + Sync>) -> anyhow::Result<()> {
        let selected = window.clone();
        let expected = expected.clone();
        let desktop = desktop.clone();
        let checked = crate::window_activation::CheckedWindowSwitch {
            initiating, selected: window.window.clone(),
            is_current: Arc::new(move || {
                let hwnd = selected.window.native.hwnd;
                if !current() || current_launch_window(hwnd).as_ref() != Some(&selected) { return false; }
                let Ok(snapshot) = VirtualDesktopService.snapshot() else { return false; };
                let same_order = snapshot.desktops.iter().map(|d| (&d.id, &d.name))
                    .eq(expected.desktops.iter().map(|d| (&d.id, &d.name)));
                let current_ok = snapshot.current().is_ok_and(|d| d.id == desktop
                    || expected.current().is_ok_and(|old| old.id == d.id));
                same_order && current_ok && VirtualDesktopService.desktops_for_windows(&[hwnd])
                    .is_ok_and(|ids| ids.iter().any(|(h, id)| *h == hwnd && id.as_ref() == Some(&desktop)))
            }),
        };
        crate::window_activation::activate_checked_window_switch(checked).map_err(Into::into)
    }
    fn monotonic_now(&mut self) -> Duration {
        self.clock_origin.elapsed()
    }
    fn desktop_snapshot(&mut self) -> anyhow::Result<VirtualDesktopSnapshot> {
        VirtualDesktopService.snapshot().map_err(Into::into)
    }
    fn fresh_windows(&mut self, timeout: Duration) -> anyhow::Result<Arc<Vec<WindowDescriptor>>> {
        self.catalog
            .refresh_and_wait(timeout)
            .map(|snapshot| snapshot.windows)
            .map_err(|error| anyhow::anyhow!(error))
    }
    fn launch(&mut self, application: &str, args: Option<&str>) -> anyhow::Result<LaunchIdentity> {
        launch_with_identity(application, args)
    }
    fn foreground_window(&mut self) -> Option<usize> {
        #[cfg(windows)]
        {
            let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            (!hwnd.0.is_null()).then_some(hwnd.0 as usize)
        }
        #[cfg(not(windows))]
        None
    }
    fn describe_window(&mut self, hwnd: usize) -> Option<WindowDescriptor> {
        crate::window_catalog::describe_window(hwnd)
    }
    fn wait_for_input_idle(&mut self, pid: Option<u32>, timeout: Duration) {
        #[cfg(windows)]
        if let Some(pid) = pid {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, WaitForInputIdle,
            };
            if let Ok(process) =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            {
                let _ = unsafe {
                    WaitForInputIdle(process, timeout.as_millis().min(u32::MAX as u128) as u32)
                };
                let _ = unsafe { CloseHandle(process) };
            }
        }
        #[cfg(not(windows))]
        let _ = (pid, timeout);
    }
    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
    fn move_window(&mut self, hwnd: usize, desktop: &VirtualDesktopId) -> anyhow::Result<()> {
        #[cfg(windows)]
        return VirtualDesktopService
            .move_window_to_desktop(windows::Win32::Foundation::HWND(hwnd as *mut _), desktop)
            .map_err(Into::into);
        #[cfg(not(windows))]
        {
            let _ = (hwnd, desktop);
            anyhow::bail!("Window movement is available only on Windows")
        }
    }
    fn switch_desktop(&mut self, desktop: &VirtualDesktopId) -> anyhow::Result<()> {
        VirtualDesktopService
            .switch_to_id(desktop)
            .map_err(Into::into)
    }
    fn activate(&mut self, hwnd: usize) -> anyhow::Result<()> {
        activate_window(WindowActivationRequest::follow_window(hwnd)).map_err(Into::into)
    }
}

pub fn launch_on_desktop(
    payload: &VirtualDesktopLaunchPayload,
    catalog: Arc<WindowCatalog>,
) -> anyhow::Result<()> {
    launch_with_backend(
        payload,
        &mut ProductionLaunchBackend {
            catalog,
            clock_origin: Instant::now(),
        },
    )
}

pub fn launch_on_desktop_guarded(
    payload: &VirtualDesktopLaunchPayload, catalog: Arc<WindowCatalog>,
    expected: &VirtualDesktopSnapshot, initiating: crate::window_catalog::WindowNativeIdentity,
    before: &dyn Fn() -> bool, claim: &dyn Fn() -> bool, after: Arc<dyn Fn() -> bool + Send + Sync>,
) -> anyhow::Result<LaunchWindowIdentity> {
    launch_guarded_with_backend(payload, expected, initiating, before, claim, after,
        &mut ProductionLaunchBackend { catalog, clock_origin: Instant::now() })
}

fn launch_guarded_with_backend(
    payload: &VirtualDesktopLaunchPayload, expected: &VirtualDesktopSnapshot,
    initiating: crate::window_catalog::WindowNativeIdentity,
    before: &dyn Fn() -> bool, claim: &dyn Fn() -> bool, after: Arc<dyn Fn() -> bool + Send + Sync>,
    backend: &mut impl LaunchWorkflowBackend,
) -> anyhow::Result<LaunchWindowIdentity> {
    anyhow::ensure!(before(), "Launch was superseded");
    anyhow::ensure!(backend.desktop_snapshot()? == *expected && expected.capabilities.window_movement,
        "Virtual Desktop selection changed or movement is unavailable");
    let target = expected.resolve(&VirtualDesktopSelector::parse(&payload.target)?)?.id.clone();
    anyhow::ensure!(!payload.follow || expected.capabilities.direct_switching, "Desktop switching is unavailable");
    let executable_path = if payload.application.contains(['\\', '/']) {
        Some(backend.resolve_path(&payload.application).ok_or_else(|| anyhow::anyhow!("Cannot resolve application path"))?)
    } else { None };
    let baseline = backend.fresh_windows(CATALOG_WAIT)?;
    let before_hwnds = baseline.iter().map(|w| w.hwnd).collect::<HashSet<_>>();
    let foreground_before = backend.foreground_window();
    anyhow::ensure!(before() && backend.desktop_snapshot()? == *expected, "Launch was superseded");
    let spawn_current = || before() && claim() && before();
    let launch = backend.launch_guarded(&payload.application, payload.args.as_deref(), &spawn_current)?;
    let result = (|| -> anyhow::Result<LaunchWindowIdentity> {
        anyhow::ensure!(launch.pid.is_none() || launch.birth.is_some(), "Launched process identity is unavailable");
        let timeout = Duration::from_millis(payload.timeout_ms.clamp(100, 120_000));
        let deadline = backend.monotonic_now().saturating_add(timeout);
        let idle = remaining_until(deadline, backend.monotonic_now()).min(Duration::from_secs(1));
        if !idle.is_zero() && after() { backend.wait_for_input_idle(launch.pid, idle); }
        let mut enriched = std::collections::HashMap::<(usize, u32), Option<(WindowDescriptor, LaunchWindowIdentity)>>::new();
        loop {
            anyhow::ensure!(after(), "Request was superseded");
            let remaining = remaining_until(deadline, backend.monotonic_now());
            anyhow::ensure!(!remaining.is_zero(), "No movable top-level window was identified within {} seconds", timeout.as_secs_f32());
            backend.pause(DISCOVERY_CADENCE.min(remaining));
            anyhow::ensure!(after(), "Request was superseded");
            let remaining = remaining_until(deadline, backend.monotonic_now());
            anyhow::ensure!(!remaining.is_zero(), "No movable top-level window was identified within {} seconds", timeout.as_secs_f32());
            let windows = backend.fresh_windows(CATALOG_WAIT.min(remaining))?;
            anyhow::ensure!(after() && !remaining_until(deadline, backend.monotonic_now()).is_zero(), "Discovery was superseded or timed out");
            let foreground_after = backend.foreground_window();
            let mut found = launch.pid.and_then(|pid| windows.iter().find(|w| w.pid == pid)).cloned();
            let mut bound_identity = None;
            if found.is_none() {
                // The shared catalog contains minimal descriptors. Enrich only new windows
                // and a changed foreground window, with a bounded budget across polls.
                let foreground = foreground_after.filter(|h| Some(*h) != foreground_before);
                let candidates = windows.iter().filter(|w|
                    (!before_hwnds.contains(&w.hwnd) || foreground == Some(w.hwnd))
                    && (w.executable.is_none() || launch_target_matches(w, &launch)));
                let mut candidates = candidates.collect::<Vec<_>>();
                candidates.sort_by_key(|w| foreground != Some(w.hwnd));
                let mut budget = 8;
                for candidate in candidates {
                    let key = (candidate.hwnd, candidate.pid);
                    if !enriched.contains_key(&key) {
                        if budget == 0 || enriched.len() >= 64 { continue; }
                        budget -= 1;
                        let description = backend.describe_window(candidate.hwnd).filter(|w| w.pid == candidate.pid)
                            .and_then(|window| {
                                let identity = backend.window_identity(&window)?;
                                (identity.window.descriptor == crate::window_catalog::WindowTargetIdentity::from_descriptor(&window))
                                    .then_some((window, identity))
                            });
                        enriched.insert(key, description);
                    }
                    if let Some(Some((description, identity))) = enriched.get(&key) {
                        let matches = if let Some(path) = &executable_path {
                            description.process_path.as_deref().and_then(|p| backend.resolve_path(p))
                                .is_some_and(|actual| executable_paths_equal(path, &actual))
                        } else { launch_target_matches(description, &launch) };
                        if matches {
                            found = Some(description.clone());
                            bound_identity = Some(identity.clone());
                            break;
                        }
                    }
                }
            }
            anyhow::ensure!(!remaining_until(deadline, backend.monotonic_now()).is_zero(),
                "Discovery timed out");
            if let Some(found) = found {
                let identity = backend.window_identity(&found)
                    .ok_or_else(|| anyhow::anyhow!("Window identity is unavailable"))?;
                anyhow::ensure!(bound_identity.as_ref().is_none_or(|bound| bound == &identity),
                    "Discovered window identity changed");
                if launch.pid == Some(found.pid) {
                    anyhow::ensure!(launch.birth == Some(identity.birth), "Launched process identity changed");
                }
                anyhow::ensure!(after() && backend.desktop_snapshot()? == *expected, "Desktop selection changed");
                backend.move_guarded(&identity, &target, expected, &*after)?;
                if payload.follow {
                    anyhow::ensure!(after(), "Follow was superseded after moving the window");
                    backend.follow_guarded(&identity, &target, expected, initiating, after.clone())?;
                }
                return Ok(identity);
            }
        }
    })();
    result.map_err(|error| anyhow::anyhow!("Application was launched, but desktop placement did not complete: {error}"))
}

fn launch_with_backend(
    payload: &VirtualDesktopLaunchPayload,
    backend: &mut impl LaunchWorkflowBackend,
) -> anyhow::Result<()> {
    let snapshot = backend.desktop_snapshot()?;
    let target = snapshot
        .resolve(&VirtualDesktopSelector::parse(&payload.target)?)?
        .clone();

    // The baseline must be a completed post-request generation before process creation. A stale
    // cached omission must never make an unrelated pre-existing window look newly launched.
    let before = backend.fresh_windows(CATALOG_WAIT)?;
    let before_hwnds = before
        .iter()
        .map(|window| window.hwnd)
        .collect::<HashSet<_>>();
    let foreground_before = backend.foreground_window();
    let launch = backend.launch(&payload.application, payload.args.as_deref())?;
    let timeout = Duration::from_millis(payload.timeout_ms.clamp(100, 120_000));
    let deadline = backend.monotonic_now().saturating_add(timeout);
    let idle_wait = remaining_until(deadline, backend.monotonic_now()).min(Duration::from_secs(1));
    if !idle_wait.is_zero() {
        backend.wait_for_input_idle(launch.pid, idle_wait);
    }
    let mut found = None;
    loop {
        let remaining = remaining_until(deadline, backend.monotonic_now());
        if remaining.is_zero() {
            break;
        }
        backend.pause(DISCOVERY_CADENCE.min(remaining));
        let remaining = remaining_until(deadline, backend.monotonic_now());
        if remaining.is_zero() {
            break;
        }
        let windows = backend.fresh_windows(CATALOG_WAIT.min(remaining))?;
        if remaining_until(deadline, backend.monotonic_now()).is_zero() {
            break;
        }
        let foreground_after = backend.foreground_window();
        if let Some(window) = select_launch_window(
            &before_hwnds,
            &windows,
            &launch,
            foreground_before,
            foreground_after,
        ) {
            found = Some(window.clone());
            break;
        }
        // The shared catalog intentionally keeps process metadata lazy. If a direct executable
        // reuses an existing single-instance window, enrich only the newly foreground HWND.
        if let Some(hwnd) = foreground_after.filter(|after| Some(*after) != foreground_before)
            && windows.iter().any(|window| window.hwnd == hwnd)
            && let Some(window) = backend.describe_window(hwnd)
            && launch_target_matches(&window, &launch)
        {
            found = Some(window);
            break;
        }
    }
    let found = found.ok_or_else(|| anyhow::anyhow!(
        "Application was launched, but no movable top-level window could be identified within {} seconds",
        timeout.as_secs_f32()
    ))?;
    backend.move_window(found.hwnd, &target.id)?;
    if payload.follow {
        backend.switch_desktop(&target.id)?;
        backend.activate(found.hwnd)?;
    }
    Ok(())
}

fn remaining_until(deadline: Duration, now: Duration) -> Duration {
    deadline.saturating_sub(now)
}

fn launch_target_matches(window: &WindowDescriptor, launch: &LaunchIdentity) -> bool {
    let Some(target_name) = Path::new(&launch.target)
        .file_name()
        .and_then(|name| name.to_str())
    else {
        return false;
    };
    window
        .executable
        .as_deref()
        .is_some_and(|exe| exe.eq_ignore_ascii_case(target_name))
}

fn executable_paths_equal(expected: &Path, actual: &Path) -> bool {
    let normalize = |path: &Path| path.to_string_lossy().replace('/', "\\")
        .trim_start_matches("\\\\?\\").to_ascii_lowercase();
    normalize(expected) == normalize(actual)
}

pub(crate) fn select_launch_window<'a>(
    before: &HashSet<usize>,
    windows: &'a [WindowDescriptor],
    launch: &LaunchIdentity,
    foreground_before: Option<usize>,
    foreground_after: Option<usize>,
) -> Option<&'a WindowDescriptor> {
    if let Some(pid) = launch.pid
        && let Some(window) = windows.iter().find(|window| window.pid == pid)
    {
        return Some(window);
    }
    let matches = |window: &&WindowDescriptor| launch_target_matches(window, launch);
    windows
        .iter()
        .filter(matches)
        .find(|window| !before.contains(&window.hwnd))
        .or_else(|| {
            let foreground = foreground_after.filter(|after| Some(*after) != foreground_before)?;
            windows
                .iter()
                .filter(matches)
                .find(|window| window.hwnd == foreground)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::virtual_desktop::{VirtualDesktopCapabilities, VirtualDesktopInfo};
    use std::collections::VecDeque;

    fn id(n: u32) -> VirtualDesktopId {
        VirtualDesktopId::parse(&format!("{n:08x}-0000-0000-0000-000000000000")).unwrap()
    }
    fn window(hwnd: usize, pid: u32, exe: &str) -> WindowDescriptor {
        WindowDescriptor {
            title: exe.into(),
            hwnd,
            pid,
            executable: Some(exe.into()),
            process_path: None,
            class_name: None,
        }
    }
    fn payload(follow: bool) -> VirtualDesktopLaunchPayload {
        VirtualDesktopLaunchPayload {
            target: "2".into(),
            application: "app.exe".into(),
            args: None,
            follow,
            timeout_ms: 500,
        }
    }

    struct FakeBackend {
        identity_valid: bool,
        identity_reads: usize,
        reuse_identity: bool,
        describe_delay: Duration,
        windows: VecDeque<anyhow::Result<Arc<Vec<WindowDescriptor>>>>,
        launch: Option<anyhow::Result<LaunchIdentity>>,
        foreground: VecDeque<Option<usize>>,
        now: Duration,
        idle_delay: Duration,
        refresh_delays: VecDeque<Duration>,
        refresh_timeouts: Vec<Duration>,
        descriptions: std::collections::HashMap<usize, WindowDescriptor>,
        log: Vec<String>,
    }
    impl FakeBackend {
        fn new(windows: Vec<anyhow::Result<Vec<WindowDescriptor>>>) -> Self {
            Self {
                identity_valid: true,
                identity_reads: 0,
                reuse_identity: false,
                describe_delay: Duration::ZERO,
                windows: windows
                    .into_iter()
                    .map(|result| result.map(Arc::new))
                    .collect(),
                launch: Some(Ok(LaunchIdentity {
                    pid: Some(22),
                    target: "app.exe".into(),
                    birth: Some(1),
                })),
                foreground: VecDeque::from([Some(1), Some(8), Some(8)]),
                now: Duration::ZERO,
                idle_delay: Duration::ZERO,
                refresh_delays: VecDeque::new(),
                refresh_timeouts: Vec::new(),
                descriptions: std::collections::HashMap::new(),
                log: Vec::new(),
            }
        }
    }
    impl LaunchWorkflowBackend for FakeBackend {
        fn resolve_path(&mut self, path: &str) -> Option<std::path::PathBuf> {
            match path {
                r".\alias\app.exe" | r"C:\Apps\app.exe" => Some(r"C:\Apps\app.exe".into()),
                r"C:\Other\app.exe" => Some(r"C:\Other\app.exe".into()),
                _ => None,
            }
        }
        fn monotonic_now(&mut self) -> Duration {
            self.now
        }
        fn desktop_snapshot(&mut self) -> anyhow::Result<VirtualDesktopSnapshot> {
            Ok(VirtualDesktopSnapshot {
                desktops: vec![
                    VirtualDesktopInfo {
                        id: id(1),
                        index: 1,
                        name: None,
                        is_current: true,
                    },
                    VirtualDesktopInfo {
                        id: id(2),
                        index: 2,
                        name: Some("Work".into()),
                        is_current: false,
                    },
                ],
                capabilities: VirtualDesktopCapabilities { window_movement: true, direct_switching: true,
                    ..Default::default() },
            })
        }
        fn fresh_windows(
            &mut self,
            timeout: Duration,
        ) -> anyhow::Result<Arc<Vec<WindowDescriptor>>> {
            self.log.push("refresh".into());
            self.refresh_timeouts.push(timeout);
            let delay = self.refresh_delays.pop_front().unwrap_or_default();
            self.now = self.now.saturating_add(delay.min(timeout));
            self.windows
                .pop_front()
                .unwrap_or_else(|| Ok(Arc::new(Vec::new())))
        }
        fn launch(&mut self, _: &str, _: Option<&str>) -> anyhow::Result<LaunchIdentity> {
            self.log.push("launch".into());
            self.launch.take().unwrap()
        }
        fn foreground_window(&mut self) -> Option<usize> {
            self.foreground.pop_front().flatten()
        }
        fn describe_window(&mut self, hwnd: usize) -> Option<WindowDescriptor> {
            self.now = self.now.saturating_add(self.describe_delay);
            self.descriptions.get(&hwnd).cloned().or_else(|| {
                self.windows
                    .iter()
                    .filter_map(|result| result.as_ref().ok())
                    .flat_map(|windows| windows.iter())
                    .find(|window| window.hwnd == hwnd)
                    .cloned()
            })
        }
        fn wait_for_input_idle(&mut self, _: Option<u32>, timeout: Duration) {
            self.log.push("idle".into());
            self.now = self.now.saturating_add(self.idle_delay.min(timeout));
        }
        fn pause(&mut self, duration: Duration) {
            self.log.push("pause".into());
            self.now = self.now.saturating_add(duration);
        }
        fn move_window(&mut self, hwnd: usize, _: &VirtualDesktopId) -> anyhow::Result<()> {
            self.log.push(format!("move:{hwnd}"));
            Ok(())
        }
        fn switch_desktop(&mut self, _: &VirtualDesktopId) -> anyhow::Result<()> {
            self.log.push("switch".into());
            Ok(())
        }
        fn activate(&mut self, hwnd: usize) -> anyhow::Result<()> {
            self.log.push(format!("activate:{hwnd}"));
            Ok(())
        }
        fn window_identity(&mut self, window: &WindowDescriptor) -> Option<LaunchWindowIdentity> {
            if !self.identity_valid { return None; }
            self.identity_reads += 1;
            Some(LaunchWindowIdentity {
                window: crate::window_catalog::WindowSwitchIdentity {
                    native: crate::window_catalog::WindowNativeIdentity { hwnd: window.hwnd, pid: window.pid, tid: 1 },
                    descriptor: crate::window_catalog::WindowTargetIdentity::from_descriptor(window),
                }, birth: if self.reuse_identity && self.identity_reads > 1 { 2 } else { 1 },
            })
        }
        fn move_guarded(&mut self, window: &LaunchWindowIdentity, _: &VirtualDesktopId,
            _: &VirtualDesktopSnapshot, current: &dyn Fn() -> bool) -> anyhow::Result<()> {
            anyhow::ensure!(current(), "superseded");
            self.log.push(format!("move:{}", window.window.native.hwnd));
            Ok(())
        }
        fn follow_guarded(&mut self, window: &LaunchWindowIdentity, _: &VirtualDesktopId,
            _: &VirtualDesktopSnapshot, _: crate::window_catalog::WindowNativeIdentity,
            current: Arc<dyn Fn() -> bool + Send + Sync>) -> anyhow::Result<()> {
            anyhow::ensure!(current(), "superseded");
            self.log.push("switch".into());
            self.log.push(format!("activate:{}", window.window.native.hwnd));
            Ok(())
        }
    }

    #[test]
    fn default_launch_moves_without_switching_or_activation() {
        let mut backend = FakeBackend::new(vec![
            Ok(vec![window(1, 1, "other.exe")]),
            Ok(vec![window(1, 1, "other.exe"), window(8, 22, "app.exe")]),
        ]);
        launch_with_backend(&payload(false), &mut backend).unwrap();
        assert_eq!(
            backend.log,
            ["refresh", "launch", "idle", "pause", "refresh", "move:8"]
        );
    }

    #[::core::prelude::v1::test]
    fn checked_launch_cancels_before_spawn_and_reports_partial_after_spawn() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        let mut backend = FakeBackend::new(vec![Ok(Vec::new())]);
        let expected = backend.desktop_snapshot().unwrap();
        assert!(launch_guarded_with_backend(&payload(false), &expected, initiating, &|| false,
            &|| true, Arc::new(|| true), &mut backend).is_err());
        assert!(backend.log.is_empty());
        let mut backend = FakeBackend::new(vec![Ok(Vec::new())]);
        let error = launch_guarded_with_backend(&payload(false), &expected, initiating, &|| true,
            &|| true, Arc::new(|| false), &mut backend).unwrap_err().to_string();
        assert!(error.contains("Application was launched"));
        assert_eq!(backend.log, ["refresh", "launch"]);
    }

    #[::core::prelude::v1::test]
    fn checked_spawn_claim_and_child_birth_cannot_be_replaced() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        let mut backend = FakeBackend::new(vec![Ok(Vec::new())]);
        let expected = backend.desktop_snapshot().unwrap();
        assert!(launch_guarded_with_backend(&payload(false), &expected, initiating, &|| true,
            &|| false, Arc::new(|| true), &mut backend).is_err());
        assert_eq!(backend.log, ["refresh"]);
        for birth in [None, Some(2)] {
            let mut backend = FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![window(8, 22, "app.exe")])]);
            backend.launch = Some(Ok(LaunchIdentity { pid: Some(22), target: "app.exe".into(), birth }));
            let error = launch_guarded_with_backend(&payload(false), &expected, initiating, &|| true,
                &|| true, Arc::new(|| true), &mut backend).unwrap_err();
            assert!(error.to_string().contains("Application was launched"));
            assert!(!backend.log.iter().any(|entry| entry.starts_with("move:")));
        }
    }

    #[::core::prelude::v1::test]
    fn guarded_fallback_enriches_nonforeground_and_resolves_alias_without_basename_substitution() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        for (path, succeeds) in [(r"C:\Apps\app.exe", true), (r"C:\Other\app.exe", false)] {
            let mut minimal = window(8, 70, "app.exe");
            minimal.executable = None;
            let mut backend = FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![minimal])]);
            backend.launch = Some(Ok(LaunchIdentity { pid: None, target: r".\alias\app.exe".into(), birth: None }));
            backend.foreground = VecDeque::from([Some(1), Some(99)]);
            let mut description = window(8, 70, "app.exe");
            description.process_path = Some(path.into());
            backend.descriptions.insert(8, description);
            let expected = backend.desktop_snapshot().unwrap();
            let mut request = payload(false);
            request.application = r".\alias\app.exe".into();
            let result = launch_guarded_with_backend(&request, &expected, initiating, &|| true,
                &|| true, Arc::new(|| true), &mut backend);
            assert_eq!(result.is_ok(), succeeds);
            assert_eq!(backend.log.iter().any(|entry| entry == "move:8"), succeeds);
        }
    }

    #[::core::prelude::v1::test]
    fn guarded_fallback_rejects_reused_identity_and_expired_enrichment() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        for delayed in [false, true] {
            let mut minimal = window(8, 70, "app.exe");
            minimal.executable = None;
            let mut backend = FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![minimal])]);
            backend.launch = Some(Ok(LaunchIdentity { pid: None, target: "app.exe".into(), birth: None }));
            backend.foreground = VecDeque::from([Some(1), Some(99)]);
            backend.descriptions.insert(8, window(8, 70, "app.exe"));
            backend.reuse_identity = !delayed;
            if delayed { backend.describe_delay = Duration::from_secs(1); }
            let expected = backend.desktop_snapshot().unwrap();
            let error = launch_guarded_with_backend(&payload(false), &expected, initiating, &|| true,
                &|| true, Arc::new(|| true), &mut backend).unwrap_err();
            assert!(error.to_string().contains("Application was launched"));
            assert!(!backend.log.iter().any(|entry| entry.starts_with("move:")));
        }
    }

    #[::core::prelude::v1::test]
    fn checked_follow_orders_effects_and_rejects_stale_snapshot() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        let mut backend = FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![window(8, 22, "app.exe")])]);
        let expected = backend.desktop_snapshot().unwrap();
        launch_guarded_with_backend(&payload(true), &expected, initiating, &|| true,
            &|| true, Arc::new(|| true), &mut backend).unwrap();
        assert!(backend.log.ends_with(&["move:8".into(), "switch".into(), "activate:8".into()]));
        let mut backend = FakeBackend::new(vec![]);
        let mut stale = expected;
        stale.desktops.swap(0, 1);
        assert!(launch_guarded_with_backend(&payload(true), &stale, initiating, &|| true,
            &|| true, Arc::new(|| true), &mut backend).is_err());
        assert!(backend.log.is_empty());
    }

    #[::core::prelude::v1::test]
    fn checked_discovery_timeout_or_missing_window_identity_never_moves() {
        let initiating = crate::window_catalog::WindowNativeIdentity { hwnd: 1, pid: 1, tid: 1 };
        for missing_identity in [false, true] {
            let mut backend = if missing_identity {
                FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![window(8, 22, "app.exe")])])
            } else { FakeBackend::new(vec![Ok(Vec::new())]) };
            backend.identity_valid = !missing_identity;
            let expected = backend.desktop_snapshot().unwrap();
            let error = launch_guarded_with_backend(&payload(true), &expected, initiating, &|| true,
                &|| true, Arc::new(|| true), &mut backend).unwrap_err();
            assert!(error.to_string().contains("Application was launched"));
            assert!(!backend.log.iter().any(|entry| entry.starts_with("move:") || entry == "switch"));
        }
    }
    #[test]
    fn follow_orders_move_then_switch_then_activate() {
        let mut backend =
            FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![window(8, 22, "app.exe")])]);
        launch_with_backend(&payload(true), &mut backend).unwrap();
        assert!(
            backend
                .log
                .ends_with(&["move:8".into(), "switch".into(), "activate:8".into()])
        );
    }
    #[test]
    fn single_instance_existing_window_is_reused_only_after_foreground_transition() {
        let existing = window(7, 70, "app.exe");
        let mut backend = FakeBackend::new(vec![Ok(vec![existing.clone()]), Ok(vec![existing])]);
        backend.launch = Some(Ok(LaunchIdentity {
            pid: None,
            target: "app.exe".into(),
            birth: None,
        }));
        backend.foreground = VecDeque::from([Some(1), Some(7)]);
        launch_with_backend(&payload(false), &mut backend).unwrap();
        assert!(backend.log.ends_with(&["refresh".into(), "move:7".into()]));
    }

    #[test]
    fn single_instance_uses_only_foreground_hwnd_metadata_enrichment() {
        let minimal = WindowDescriptor {
            title: "App".into(),
            hwnd: 7,
            pid: 70,
            executable: None,
            process_path: None,
            class_name: None,
        };
        let mut backend = FakeBackend::new(vec![Ok(vec![minimal.clone()]), Ok(vec![minimal])]);
        backend.launch = Some(Ok(LaunchIdentity {
            pid: None,
            target: "app.exe".into(),
            birth: None,
        }));
        backend.foreground = VecDeque::from([Some(1), Some(7)]);
        backend.descriptions.insert(7, window(7, 70, "app.exe"));
        launch_with_backend(&payload(false), &mut backend).unwrap();
        assert!(backend.log.ends_with(&["refresh".into(), "move:7".into()]));
    }
    #[test]
    fn stale_baseline_failure_prevents_launch() {
        let mut backend = FakeBackend::new(vec![Err(anyhow::anyhow!("baseline timeout"))]);
        assert!(
            launch_with_backend(&payload(false), &mut backend)
                .unwrap_err()
                .to_string()
                .contains("baseline timeout")
        );
        assert!(!backend.log.contains(&"launch".into()));
    }
    #[test]
    fn timeout_rejects_unrelated_windows_and_does_not_move_or_kill() {
        let mut backend = FakeBackend::new(vec![
            Ok(vec![window(1, 1, "other.exe")]),
            Ok(vec![window(1, 1, "other.exe")]),
            Ok(vec![window(2, 2, "unrelated.exe")]),
        ]);
        assert!(launch_with_backend(&payload(false), &mut backend).is_err());
        assert!(
            !backend
                .log
                .iter()
                .any(|entry| entry.starts_with("move") || entry == "kill")
        );
    }
    #[test]
    fn matching_preexisting_window_without_a_foreground_transition_is_not_reused() {
        let existing = window(7, 70, "app.exe");
        let mut backend = FakeBackend::new(vec![
            Ok(vec![existing.clone()]),
            Ok(vec![existing.clone()]),
            Ok(vec![existing]),
        ]);
        backend.launch = Some(Ok(LaunchIdentity {
            pid: None,
            target: "app.exe".into(),
            birth: None,
        }));
        backend.foreground = VecDeque::from([Some(1), Some(1), Some(1)]);
        assert!(launch_with_backend(&payload(false), &mut backend).is_err());
        assert!(!backend.log.iter().any(|entry| entry.starts_with("move")));
    }
    #[test]
    fn slow_refresh_is_capped_by_the_real_monotonic_deadline() {
        let mut backend =
            FakeBackend::new(vec![Ok(Vec::new()), Ok(vec![window(8, 22, "app.exe")])]);
        backend.refresh_delays = VecDeque::from([Duration::ZERO, Duration::from_secs(5)]);
        assert!(launch_with_backend(&payload(false), &mut backend).is_err());
        assert_eq!(backend.now, Duration::from_millis(500));
        assert_eq!(
            backend.refresh_timeouts,
            [CATALOG_WAIT, Duration::from_millis(250)]
        );
        assert!(!backend.log.iter().any(|entry| entry.starts_with("move")));
    }
    #[test]
    fn launch_and_refresh_errors_propagate_without_movement() {
        let mut launch_error = FakeBackend::new(vec![Ok(Vec::new())]);
        launch_error.launch = Some(Err(anyhow::anyhow!("spawn failed")));
        assert!(
            launch_with_backend(&payload(false), &mut launch_error)
                .unwrap_err()
                .to_string()
                .contains("spawn failed")
        );
        let mut refresh_error =
            FakeBackend::new(vec![Ok(Vec::new()), Err(anyhow::anyhow!("refresh failed"))]);
        assert!(
            launch_with_backend(&payload(false), &mut refresh_error)
                .unwrap_err()
                .to_string()
                .contains("refresh failed")
        );
    }
}
