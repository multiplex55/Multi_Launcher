use crate::plugin::{PluginSearchUpdates, record_search_refresh_ticket};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const REFRESH_TTL: Duration = Duration::from_secs(2);
const WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const UPDATE_SOURCE: &str = "windows";
static PRODUCTION_ENUMERATION_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDescriptor {
    pub title: String,
    pub hwnd: usize,
    pub pid: u32,
    pub executable: Option<String>,
    pub process_path: Option<String>,
    pub class_name: Option<String>,
}

/// Stable process/window identity captured for an invocation-scoped target.
/// Window titles are deliberately excluded because applications may change them
/// without replacing the underlying target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowTargetIdentity {
    pub hwnd: usize,
    pub pid: u32,
    pub executable: Option<String>,
    pub process_path: Option<String>,
    pub class_name: Option<String>,
}

impl WindowTargetIdentity {
    pub fn from_descriptor(window: &WindowDescriptor) -> Self {
        Self {
            hwnd: window.hwnd,
            pid: window.pid,
            executable: window.executable.clone(),
            process_path: window.process_path.clone(),
            class_name: window.class_name.clone(),
        }
    }

    pub fn matches(&self, window: &WindowDescriptor) -> bool {
        window.hwnd == self.hwnd
            && window.pid == self.pid
            && window.executable == self.executable
            && window.process_path == self.process_path
            && window.class_name == self.class_name
    }
}

/// Exact native window identity; titles are not part of identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowNativeIdentity {
    pub hwnd: usize,
    pub pid: u32,
    pub tid: u32,
}

/// The process creation FILETIME distinguishes reused process and window IDs.
#[cfg(windows)]
pub fn process_creation_filetime(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 { return None; }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    let result = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (birth != 0 && exited.dwHighDateTime == 0 && exited.dwLowDateTime == 0).then_some(birth)
}

#[cfg(not(windows))]
pub fn process_creation_filetime(_: u32) -> Option<u64> { None }

/// Enriched identity captured for a stock Switch row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSwitchIdentity {
    pub native: WindowNativeIdentity,
    pub descriptor: WindowTargetIdentity,
}

#[cfg(windows)]
pub fn native_window_identity(hwnd: usize) -> Option<WindowNativeIdentity> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};
    let handle = HWND(hwnd as *mut _);
    if hwnd == 0 || !unsafe { IsWindow(handle) }.as_bool() { return None; }
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(handle, Some(&mut pid)) };
    (pid != 0 && tid != 0).then_some(WindowNativeIdentity { hwnd, pid, tid })
}

#[cfg(not(windows))]
pub fn native_window_identity(_: usize) -> Option<WindowNativeIdentity> { None }

/// Capture a visible, unowned top-level target with its full descriptor.
#[cfg(windows)]
pub fn current_switch_window(hwnd: usize) -> Option<(WindowDescriptor, WindowSwitchIdentity)> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetWindow, IsWindowVisible, GA_ROOT, GW_OWNER};
    let handle = HWND(hwnd as *mut _);
    let native = native_window_identity(hwnd)?;
    if !unsafe { IsWindowVisible(handle) }.as_bool()
        || unsafe { GetAncestor(handle, GA_ROOT) } != handle
        || !unsafe { GetWindow(handle, GW_OWNER) }.unwrap_or_default().0.is_null()
    { return None; }
    let descriptor = describe_window(hwnd)?;
    if descriptor.pid != native.pid || native_window_identity(hwnd) != Some(native) { return None; }
    let identity = WindowSwitchIdentity { native, descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
    Some((descriptor, identity))
}

#[cfg(not(windows))]
pub fn current_switch_window(_: usize) -> Option<(WindowDescriptor, WindowSwitchIdentity)> { None }

pub fn current_switch_identity(hwnd: usize) -> Option<WindowSwitchIdentity> {
    current_switch_window(hwnd).map(|(_, identity)| identity)
}

type CurrentWindowDescriptor = dyn Fn(usize) -> Option<WindowDescriptor> + Send + Sync + 'static;

#[derive(Clone)]
pub struct WindowCatalogSnapshot {
    pub windows: Arc<Vec<WindowDescriptor>>,
    pub desktop_ids: Arc<HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>>>,
    pub desktop_ids_ready: bool,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowDiscoveryStatus {
    Never,
    Loading,
    Ready,
    Failed,
}

pub(crate) struct WindowDiscoverySnapshot {
    pub windows: Arc<Vec<WindowDescriptor>>,
    pub generation: u64,
    pub status: WindowDiscoveryStatus,
}

pub(crate) trait WindowProvider: Send + 'static {
    fn enumerate(&mut self) -> Vec<WindowDescriptor>;
    fn desktop_memberships(
        &mut self,
        _windows: &[WindowDescriptor],
    ) -> HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>> {
        HashMap::new()
    }
}

struct ProductionWindowProvider;

impl WindowProvider for ProductionWindowProvider {
    fn enumerate(&mut self) -> Vec<WindowDescriptor> {
        if PRODUCTION_ENUMERATION_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Vec::new();
        }
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                PRODUCTION_ENUMERATION_ACTIVE.store(false, Ordering::Release);
            }
        }
        let _guard = Guard;
        enumerate_windows()
    }

    fn desktop_memberships(
        &mut self,
        windows: &[WindowDescriptor],
    ) -> HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>> {
        crate::virtual_desktop::VirtualDesktopService
            .desktops_for_windows(&windows.iter().map(|window| window.hwnd).collect::<Vec<_>>())
            .map(|memberships| memberships.into_iter().collect())
            .unwrap_or_default()
    }
}

struct CatalogState {
    windows: Arc<Vec<WindowDescriptor>>,
    fresh_until: Option<Instant>,
    in_flight: bool,
    in_flight_ticket: Option<u64>,
    shutting_down: bool,
    terminal: bool,
    worker_retired: bool,
    generation: u64,
    desktop_ids: Arc<HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>>>,
    desktop_ids_ready: bool,
    enrichment_requested: bool,
    refresh_after_flight: bool,
}

pub struct WindowCatalog {
    state: Arc<Mutex<CatalogState>>,
    wake: SyncSender<()>,
    worker: Mutex<Option<JoinHandle<()>>>,
    publication: Arc<Mutex<()>>,
    changed: Arc<Condvar>,
    updates: Arc<PluginSearchUpdates>,
    current_window: Arc<CurrentWindowDescriptor>,
}

impl WindowCatalog {
    pub(crate) fn production(updates: Arc<PluginSearchUpdates>) -> Arc<Self> {
        Arc::new(Self::start(ProductionWindowProvider, updates))
    }

    /// Stop catalog refresh admission and join the real worker. The regular
    /// Drop path remains nonblocking; committed frontend replacement consumes
    /// this checked shutdown before the old process releases its instance guard.
    pub(crate) fn shutdown_checked(&self) -> Result<(), String> {
        {
            let _publication = self
                .publication
                .lock()
                .map_err(|_| "Window Catalog publication state is unavailable".to_owned())?;
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Window Catalog state is unavailable".to_owned())?;
            state.shutting_down = true;
            if let Some(ticket) = state.in_flight_ticket.take() {
                self.updates.cancel_ticket(UPDATE_SOURCE, ticket);
            }
        }
        let _ = self.wake.try_send(());
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| "Window Catalog worker state is unavailable".to_owned())?;
        if worker.is_none() {
            let state = self.state.lock().map_err(|_| {
                "Window Catalog state is unavailable".to_owned()
            })?;
            return if state.shutting_down && state.worker_retired {
                Ok(())
            } else {
                Err("Window Catalog worker is unavailable before shutdown completed".to_owned())
            };
        }
        let state = self
            .state
            .lock()
            .map_err(|_| "Window Catalog state is unavailable".to_owned())?;
        let (state, wait) = self
            .changed
            .wait_timeout_while(state, WORKER_SHUTDOWN_TIMEOUT, |state| {
                !state.worker_retired
            })
            .map_err(|_| "Window Catalog state is unavailable".to_owned())?;
        if !state.worker_retired {
            return Err(if wait.timed_out() {
                "Window Catalog worker did not retire before the shutdown deadline".to_owned()
            } else {
                "Window Catalog worker did not retire".to_owned()
            });
        }
        drop(state);
        let Some(join) = worker.take() else {
            return Err("Window Catalog worker disappeared during checked shutdown".to_owned());
        };
        // Keep the worker slot locked through join so a concurrent checked
        // caller cannot mistake an in-progress join for a retired worker.
        join
            .join()
            .map_err(|_| "Window Catalog worker panicked during shutdown".to_owned())?;
        Ok(())
    }

    pub(crate) fn start(provider: impl WindowProvider, updates: Arc<PluginSearchUpdates>) -> Self {
        Self::start_with_descriptor(provider, updates, describe_window)
    }

    fn start_with_descriptor(
        provider: impl WindowProvider,
        updates: Arc<PluginSearchUpdates>,
        current_window: impl Fn(usize) -> Option<WindowDescriptor> + Send + Sync + 'static,
    ) -> Self {
        let state = Arc::new(Mutex::new(CatalogState {
            windows: Arc::new(Vec::new()),
            fresh_until: None,
            in_flight: false,
            in_flight_ticket: None,
            shutting_down: false,
            terminal: false,
            worker_retired: false,
            generation: 0,
            desktop_ids: Arc::new(HashMap::new()),
            desktop_ids_ready: false,
            enrichment_requested: false,
            refresh_after_flight: false,
        }));
        let (wake, receiver) = sync_channel(1);
        let publication = Arc::new(Mutex::new(()));
        let worker_state = Arc::clone(&state);
        let worker_publication = Arc::clone(&publication);
        let worker_updates = Arc::clone(&updates);
        let changed = Arc::new(Condvar::new());
        let worker_changed = Arc::clone(&changed);
        let worker = thread::Builder::new()
            .name("window-catalog-refresh".into())
            .spawn(move || {
                let cleanup_state = Arc::clone(&worker_state);
                let cleanup_publication = Arc::clone(&worker_publication);
                let cleanup_updates = Arc::clone(&worker_updates);
                let cleanup_changed = Arc::clone(&worker_changed);
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    run_worker(
                        receiver,
                        worker_state,
                        worker_publication,
                        provider,
                        worker_updates,
                        worker_changed,
                    )
                }));
                terminate_worker(
                    &cleanup_state,
                    &cleanup_publication,
                    &cleanup_updates,
                    &cleanup_changed,
                );
            })
            .expect("start window catalog worker");
        Self {
            state,
            wake,
            worker: Mutex::new(Some(worker)),
            publication,
            changed,
            updates,
            current_window: Arc::new(current_window),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_snapshot(windows: Vec<WindowDescriptor>) -> Arc<Self> {
        let current = windows.clone();
        Self::from_test_snapshot(windows, HashMap::new(), false, move |hwnd| {
            current.iter().find(|window| window.hwnd == hwnd).cloned()
        })
    }

    #[cfg(test)]
    pub(crate) fn has_worker_for_test(&self) -> bool {
        self.worker
            .lock()
            .map(|worker| worker.is_some())
            .unwrap_or(true)
    }

    #[cfg(test)]
    pub(crate) fn from_snapshot_with_descriptor(
        windows: Vec<WindowDescriptor>,
        current_window: impl Fn(usize) -> Option<WindowDescriptor> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::from_test_snapshot(windows, HashMap::new(), false, current_window)
    }

    #[cfg(test)]
    pub(crate) fn from_enriched_snapshot(
        windows: Vec<WindowDescriptor>,
        desktop_ids: HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>>,
    ) -> Arc<Self> {
        let current = windows.clone();
        Self::from_test_snapshot(windows, desktop_ids, true, move |hwnd| {
            current.iter().find(|window| window.hwnd == hwnd).cloned()
        })
    }

    #[cfg(test)]
    fn from_test_snapshot(
        windows: Vec<WindowDescriptor>,
        desktop_ids: HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>>,
        desktop_ids_ready: bool,
        current_window: impl Fn(usize) -> Option<WindowDescriptor> + Send + Sync + 'static,
    ) -> Arc<Self> {
        let (wake, receiver) = sync_channel(1);
        drop(receiver);
        Arc::new(Self {
            state: Arc::new(Mutex::new(CatalogState {
                windows: Arc::new(windows),
                fresh_until: Some(Instant::now() + Duration::from_secs(60)),
                in_flight: false,
                in_flight_ticket: None,
                shutting_down: false,
                terminal: true,
                worker_retired: true,
                generation: 0,
                desktop_ids: Arc::new(desktop_ids),
                desktop_ids_ready,
                enrichment_requested: false,
                refresh_after_flight: false,
            })),
            wake,
            worker: Mutex::new(None),
            publication: Arc::new(Mutex::new(())),
            changed: Arc::new(Condvar::new()),
            updates: Arc::new(PluginSearchUpdates::default()),
            current_window: Arc::new(current_window),
        })
    }

    /// Query exactly one known HWND through the live native boundary.
    ///
    /// This never enumerates the catalog and rejects a provider result for a
    /// different handle. The production provider validates `IsWindow` before
    /// returning its bounded descriptor.
    pub fn describe_current(&self, hwnd: usize) -> Option<WindowDescriptor> {
        (self.current_window)(hwnd).filter(|window| window.hwnd == hwnd)
    }

    /// Return the last published snapshot and request one refresh if it is stale.
    /// This method never waits for native enumeration.
    pub fn snapshot_and_refresh(&self) -> Arc<Vec<WindowDescriptor>> {
        self.snapshot_and_refresh_with_generation().0
    }

    /// Capture the published rows and their generation under the same lock.
    pub fn snapshot_and_refresh_with_generation(&self) -> (Arc<Vec<WindowDescriptor>>, u64) {
        let Ok(mut state) = self.state.lock() else {
            return (Arc::new(Vec::new()), 0);
        };
        if !state.shutting_down
            && !state.terminal
            && !state
                .fresh_until
                .is_some_and(|deadline| Instant::now() < deadline)
        {
            self.schedule(&mut state);
        }
        (Arc::clone(&state.windows), state.generation)
    }

    pub fn snapshot(&self) -> Arc<Vec<WindowDescriptor>> {
        self.state
            .lock()
            .map(|state| Arc::clone(&state.windows))
            .unwrap_or_else(|_| Arc::new(Vec::new()))
    }

    /// Observe discovery without scheduling enumeration, under one state lock.
    pub(crate) fn discovery_snapshot(&self) -> WindowDiscoverySnapshot {
        match self.state.lock() {
            Ok(state) => WindowDiscoverySnapshot {
                windows: Arc::clone(&state.windows),
                generation: state.generation,
                status: if state.terminal {
                    WindowDiscoveryStatus::Failed
                } else if state.in_flight {
                    WindowDiscoveryStatus::Loading
                } else if state.generation == 0 {
                    WindowDiscoveryStatus::Never
                } else {
                    WindowDiscoveryStatus::Ready
                },
            },
            Err(_) => WindowDiscoverySnapshot {
                windows: Arc::new(Vec::new()),
                generation: 0,
                status: WindowDiscoveryStatus::Failed,
            },
        }
    }

    pub fn generation(&self) -> u64 {
        self.state.lock().map(|state| state.generation).unwrap_or(0)
    }

    /// Explicitly request a fresh publication, used by bounded background discovery.
    pub fn request_refresh(&self) {
        if let Ok(mut state) = self.state.lock() {
        if state.shutting_down || state.terminal {
                return;
            }
            if state.in_flight {
                state.refresh_after_flight = true;
                return;
            }
            state.fresh_until = None;
            self.schedule(&mut state);
        }
    }

    pub fn refresh_and_wait(
        &self,
        timeout: Duration,
    ) -> Result<WindowCatalogSnapshot, &'static str> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "window catalog lock poisoned")?;
        if state.shutting_down || state.terminal {
            return Err("window catalog worker is unavailable");
        }
        let target_generation = if state.in_flight {
            // An enumeration already in progress may have sampled before this request. Queue one
            // more pass so the returned baseline is necessarily post-request.
            state.refresh_after_flight = true;
            state.generation.saturating_add(2)
        } else {
            state.fresh_until = None;
            self.schedule(&mut state);
            state.generation.saturating_add(1)
        };
        let (state, wait) = self
            .changed
            .wait_timeout_while(state, timeout, |state| {
                !state.shutting_down && !state.terminal && state.generation < target_generation
            })
            .map_err(|_| "window catalog lock poisoned")?;
        if state.shutting_down || state.terminal {
            return Err("window catalog worker is unavailable");
        }
        if wait.timed_out() && state.generation < target_generation {
            return Err("window catalog refresh timed out");
        }
        Ok(snapshot_from_state(&state))
    }

    pub fn snapshot_with_desktops_and_refresh(&self) -> WindowCatalogSnapshot {
        let Ok(mut state) = self.state.lock() else {
            return WindowCatalogSnapshot {
                windows: Arc::new(Vec::new()),
                desktop_ids: Arc::new(HashMap::new()),
                desktop_ids_ready: false,
                generation: 0,
            };
        };
        let stale = !state
            .fresh_until
            .is_some_and(|deadline| Instant::now() < deadline);
        if !state.shutting_down && !state.terminal && (stale || !state.desktop_ids_ready) {
            state.enrichment_requested = true;
            if stale {
                state.fresh_until = None;
            }
            self.schedule(&mut state);
        }
        snapshot_from_state(&state)
    }

    pub fn invalidate_desktop_memberships(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.desktop_ids_ready = false;
            state.desktop_ids = Arc::new(HashMap::new());
        }
    }

    fn schedule(&self, state: &mut CatalogState) {
        if state.shutting_down || state.terminal {
            return;
        }
        let ticket = self.updates.schedule_or_join(UPDATE_SOURCE);
        record_search_refresh_ticket(UPDATE_SOURCE, ticket.id);
        if ticket.start {
            state.in_flight = true;
            state.in_flight_ticket = Some(ticket.id);
            if self.wake.try_send(()).is_err() {
                state.in_flight = false;
                state.in_flight_ticket = None;
                state.terminal = true;
                self.updates.cancel_ticket(UPDATE_SOURCE, ticket.id);
                self.changed.notify_all();
            }
        }
    }
}

fn snapshot_from_state(state: &CatalogState) -> WindowCatalogSnapshot {
    WindowCatalogSnapshot {
        windows: Arc::clone(&state.windows),
        desktop_ids: Arc::clone(&state.desktop_ids),
        desktop_ids_ready: state.desktop_ids_ready,
        generation: state.generation,
    }
}

impl Drop for WindowCatalog {
    fn drop(&mut self) {
        {
            let _publication = self.publication.lock().ok();
            if let Ok(mut state) = self.state.lock() {
                state.shutting_down = true;
                if let Some(ticket) = state.in_flight_ticket.take() {
                    self.updates.cancel_ticket(UPDATE_SOURCE, ticket);
                }
            }
        }
        let _ = self.wake.try_send(());
        if let Ok(worker) = self.worker.get_mut()
            && let Some(worker) = worker.take()
        {
            if worker.is_finished() {
                let _ = worker.join();
            } else {
                let _ = thread::Builder::new()
                    .name("window-catalog-reaper".into())
                    .spawn(move || {
                        let _ = worker.join();
                    });
            }
        }
    }
}

fn run_worker(
    receiver: Receiver<()>,
    state: Arc<Mutex<CatalogState>>,
    publication: Arc<Mutex<()>>,
    mut provider: impl WindowProvider,
    updates: Arc<PluginSearchUpdates>,
    changed: Arc<Condvar>,
) {
    'worker: while receiver.recv().is_ok() {
        loop {
            if state.lock().map(|s| s.shutting_down).unwrap_or(true) {
                break 'worker;
            }
            let (enumerate, enrich, prior) = match state.lock() {
                Ok(mut state) => {
                    let enumerate = !state
                        .fresh_until
                        .is_some_and(|deadline| Instant::now() < deadline);
                    let enrich = state.enrichment_requested;
                    state.enrichment_requested = false;
                    (enumerate, enrich, Arc::clone(&state.windows))
                }
                Err(_) => break 'worker,
            };
            let result = catch_unwind(AssertUnwindSafe(|| {
                let windows = if enumerate {
                    provider.enumerate()
                } else {
                    (*prior).clone()
                };
                let desktops = enrich.then(|| provider.desktop_memberships(&windows));
                (windows, desktops)
            }));
            let panicked = result.is_err();
            let Ok(publication_guard) = publication.lock() else {
                break 'worker;
            };
            let (published, cancelled, followup) = if let Ok(mut state) = state.lock() {
                if state.shutting_down {
                    break 'worker;
                }
                if let Ok((windows, desktops)) = result {
                    state.windows = Arc::new(windows);
                    if enumerate {
                        state.fresh_until = Some(Instant::now() + REFRESH_TTL);
                    }
                    if let Some(desktops) = desktops {
                        state.desktop_ids = Arc::new(desktops);
                        state.desktop_ids_ready = true;
                    } else if enumerate {
                        state.desktop_ids = Arc::new(HashMap::new());
                        state.desktop_ids_ready = false;
                    }
                    state.generation = state.generation.wrapping_add(1).max(1);
                } else {
                    state.terminal = true;
                    tracing::error!("window catalog provider panicked");
                }
                let followup = !panicked && state.refresh_after_flight;
                state.refresh_after_flight = false;
                if followup {
                    state.fresh_until = None;
                }
                let ticket = state.in_flight_ticket.take();
                if panicked {
                    state.in_flight = false;
                    (false, ticket, false)
                } else if let Some(ticket) = ticket {
                    let (published, next) =
                        updates.publish_ticket_with_followup(UPDATE_SOURCE, ticket, followup);
                    state.in_flight = next.is_some();
                    state.in_flight_ticket = next.map(|ticket| ticket.id);
                    (published, None, next.is_some())
                } else {
                    state.in_flight = false;
                    (false, None, false)
                }
            } else {
                (false, None, false)
            };
            drop(publication_guard);
            if let Some(ticket) = cancelled {
                updates.cancel_ticket(UPDATE_SOURCE, ticket);
            }
            if published {
                updates.notify(UPDATE_SOURCE);
            }
            changed.notify_all();
            if panicked {
                break 'worker;
            }
            if !followup {
                break;
            }
        }
    }
}

fn terminate_worker(
    state: &Mutex<CatalogState>,
    publication: &Mutex<()>,
    updates: &PluginSearchUpdates,
    changed: &Condvar,
) {
    let _publication = publication
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ticket = {
        let mut state = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.in_flight = false;
        state.terminal = true;
        state.worker_retired = true;
        state.in_flight_ticket.take()
    };
    if let Some(ticket) = ticket {
        updates.cancel_ticket(UPDATE_SOURCE, ticket);
    }
    changed.notify_all();
}

#[cfg(windows)]
fn enumerate_windows() -> Vec<WindowDescriptor> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, IsWindowVisible,
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = unsafe { &mut *(lparam.0 as *mut Vec<WindowDescriptor>) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool()
            || !unsafe { GetWindow(hwnd, GW_OWNER) }
                .unwrap_or_default()
                .0
                .is_null()
        {
            return BOOL(1);
        }
        if let Some(window) = describe_window_minimal(hwnd.0 as usize)
            && !window.title.is_empty()
        {
            out.push(window);
        }
        BOOL(1)
    }
    let mut out = Vec::new();
    unsafe {
        let out_ptr = &mut out as *mut Vec<WindowDescriptor>;
        let _ = EnumWindows(Some(enum_cb), LPARAM(out_ptr as isize));
    }
    out
}

#[cfg(windows)]
fn describe_window_minimal(hwnd: usize) -> Option<WindowDescriptor> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    };
    let hwnd = HWND(hwnd as *mut _);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return None;
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut title_buf = vec![0u16; len + 1];
    let read = unsafe { GetWindowTextW(hwnd, &mut title_buf) }.max(0) as usize;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0).then(|| WindowDescriptor {
        title: String::from_utf16_lossy(&title_buf[..read]),
        hwnd: hwnd.0 as usize,
        pid,
        executable: None,
        process_path: None,
        class_name: None,
    })
}

#[cfg(windows)]
pub(crate) fn current_window_title(hwnd: usize) -> Option<String> {
    describe_window_minimal(hwnd).map(|window| window.title)
}

/// Read metadata for one known HWND without starting another enumeration worker.
///
/// Foreground-event consumers use this after leaving the native callback. Empty
/// titles are retained because process-only rules remain meaningful for such windows.
#[cfg(windows)]
pub(crate) fn describe_window(hwnd: usize) -> Option<WindowDescriptor> {
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    };

    let hwnd = HWND(hwnd as *mut _);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return None;
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut title_buf = vec![0u16; len + 1];
    let read = unsafe { GetWindowTextW(hwnd, &mut title_buf) }.max(0) as usize;
    let title = String::from_utf16_lossy(&title_buf[..read]);
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) }.max(0) as usize;
    let class_name = (class_len > 0).then(|| String::from_utf16_lossy(&class_buf[..class_len]));
    let process_path = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok();
        handle.and_then(|handle| {
            let mut path = vec![0u16; 32768];
            let mut size = path.len() as u32;
            let result = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                windows::core::PWSTR(path.as_mut_ptr()),
                &mut size,
            );
            let _ = CloseHandle(handle);
            result
                .ok()
                .map(|_| String::from_utf16_lossy(&path[..size as usize]))
        })
    };
    let executable = process_path.as_deref().and_then(|path| {
        std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    Some(WindowDescriptor {
        title,
        hwnd: hwnd.0 as usize,
        pid,
        executable,
        process_path,
        class_name,
    })
}

#[cfg(not(windows))]
pub(crate) fn describe_window(_hwnd: usize) -> Option<WindowDescriptor> {
    None
}

/// Describe one window outside the enumeration callback.
pub fn describe_window_for_search(hwnd: usize) -> Option<WindowDescriptor> {
    describe_window(hwnd)
}

#[cfg(not(windows))]
fn enumerate_windows() -> Vec<WindowDescriptor> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{Sender, TryRecvError, channel};

    struct ControlledProvider {
        started: Sender<()>,
        release: Receiver<Vec<WindowDescriptor>>,
    }

    struct DropControlledProvider {
        started: Sender<()>,
        release: Receiver<Vec<WindowDescriptor>>,
        finished: Sender<()>,
    }

    impl WindowProvider for DropControlledProvider {
        fn enumerate(&mut self) -> Vec<WindowDescriptor> {
            self.started.send(()).unwrap();
            let windows = self.release.recv().unwrap();
            self.finished.send(()).unwrap();
            windows
        }
    }

    impl WindowProvider for ControlledProvider {
        fn enumerate(&mut self) -> Vec<WindowDescriptor> {
            self.started.send(()).unwrap();
            self.release.recv().unwrap()
        }
    }

    fn window(title: &str, hwnd: usize) -> WindowDescriptor {
        WindowDescriptor {
            title: title.into(),
            hwnd,
            pid: 1,
            executable: None,
            process_path: None,
            class_name: None,
        }
    }

    #[test]
    fn production_enumeration_keeps_expensive_metadata_on_the_single_window_path() {
        let source = include_str!("window_catalog.rs");
        let callback = source
            .split("unsafe extern \"system\" fn enum_cb")
            .nth(1)
            .unwrap()
            .split("let mut out")
            .next()
            .unwrap();
        assert!(callback.contains("describe_window_minimal"));
        assert!(!callback.contains("describe_window(hwnd"));
        let minimal = source
            .split("fn describe_window_minimal")
            .nth(1)
            .unwrap()
            .split("pub(crate) fn describe_window")
            .next()
            .unwrap();
        assert!(!minimal.contains("OpenProcess"));
        assert!(!minimal.contains("GetClassNameW"));
    }

    #[test]
    fn shared_consumers_are_nonblocking_and_single_flight() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let catalog = Arc::new(WindowCatalog::start(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
            },
            Arc::clone(&updates),
        ));
        let consumer_two = Arc::clone(&catalog);
        assert!(catalog.snapshot_and_refresh().is_empty());
        started_rx.recv().unwrap();
        assert!(consumer_two.snapshot_and_refresh().is_empty());
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
        release_tx.send(vec![window("Editor", 42)]).unwrap();
        repaint_rx.recv().unwrap();
        let (rows, generation) = catalog.snapshot_and_refresh_with_generation();
        assert_eq!(rows.as_slice(), [window("Editor", 42)]);
        assert_eq!(generation, 1);
    }

    #[test]
    fn discovery_snapshot_is_coherent_idle_and_refresh_coalesces_followup() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || {
            let _ = repaint_tx.send(());
        }));
        let catalog = WindowCatalog::start(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
            },
            updates,
        );
        for _ in 0..4 {
            let view = catalog.discovery_snapshot();
            assert_eq!(view.status, WindowDiscoveryStatus::Never);
            assert_eq!(view.generation, 0);
            assert!(view.windows.is_empty());
        }
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
        catalog.request_refresh();
        started_rx.recv().unwrap();
        assert_eq!(
            catalog.discovery_snapshot().status,
            WindowDiscoveryStatus::Loading
        );
        catalog.request_refresh();
        catalog.request_refresh();
        release_tx.send(vec![window("Editor", 42)]).unwrap();
        repaint_rx.recv().unwrap();
        started_rx.recv().unwrap();
        let view = catalog.discovery_snapshot();
        assert_eq!(
            (view.generation, view.status),
            (1, WindowDiscoveryStatus::Loading)
        );
        assert_eq!(view.windows[0].hwnd, 42);
        release_tx.send(Vec::new()).unwrap();
        repaint_rx.recv().unwrap();
        let view = catalog.discovery_snapshot();
        assert_eq!(
            (view.generation, view.status),
            (2, WindowDiscoveryStatus::Ready)
        );
        assert!(view.windows.is_empty());
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn checked_shutdown_joins_worker_and_fences_all_refresh_entrypoints() {
        let updates = Arc::new(PluginSearchUpdates::default());
        let catalog = Arc::new(WindowCatalog::start(PanicProvider, updates));

        catalog.shutdown_checked().unwrap();
        catalog.shutdown_checked().unwrap();

        assert!(catalog
            .state
            .lock()
            .unwrap()
            .shutting_down);
        assert!(catalog.state.lock().unwrap().terminal);
        assert!(catalog.worker.lock().unwrap().is_none());
        let generation = catalog.generation();
        catalog.request_refresh();
        let _ = catalog.snapshot_and_refresh();
        let _ = catalog.snapshot_with_desktops_and_refresh();
        assert!(catalog.refresh_and_wait(Duration::from_millis(1)).is_err());
        assert_eq!(catalog.generation(), generation);
        let state = catalog.state.lock().unwrap();
        assert!(!state.in_flight);
        assert!(!state.refresh_after_flight);
        assert!(!state.enrichment_requested);
    }

    #[test]
    fn checked_shutdown_refuses_blocked_provider_without_detaching_handle() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (finished_tx, finished_rx) = channel();
        let catalog = Arc::new(WindowCatalog::start(
            DropControlledProvider {
                started: started_tx,
                release: release_rx,
                finished: finished_tx,
            },
            Arc::new(PluginSearchUpdates::default()),
        ));
        catalog.request_refresh();
        started_rx.recv().unwrap();

        let error = catalog.shutdown_checked().unwrap_err();
        assert!(error.contains("shutdown deadline"));
        assert!(catalog.worker.lock().unwrap().is_some());
        assert!(!catalog.state.lock().unwrap().worker_retired);

        release_tx.send(Vec::new()).unwrap();
        finished_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        catalog.shutdown_checked().unwrap();
        assert!(catalog.worker.lock().unwrap().is_none());
    }

    #[test]
    fn drop_while_blocked_resolves_ticket_and_suppresses_stale_publication() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (finished_tx, finished_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let catalog = WindowCatalog::start(
            DropControlledProvider {
                started: started_tx,
                release: release_rx,
                finished: finished_tx,
            },
            Arc::clone(&updates),
        );
        assert!(catalog.snapshot_and_refresh().is_empty());
        started_rx.recv().unwrap();
        drop(catalog);
        repaint_rx.recv().unwrap();
        release_tx.send(vec![window("stale", 9)]).unwrap();
        finished_rx.recv().unwrap();
        while Arc::strong_count(&updates) > 1 {
            std::thread::yield_now();
        }
        assert_eq!(updates.generation(), 1);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    struct PanicProvider;
    impl WindowProvider for PanicProvider {
        fn enumerate(&mut self) -> Vec<WindowDescriptor> {
            panic!("controlled provider panic")
        }
    }

    #[test]
    fn provider_panic_resolves_ticket_and_disables_rearming() {
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let catalog = WindowCatalog::start(PanicProvider, Arc::clone(&updates));
        catalog.snapshot_and_refresh();
        repaint_rx.recv().unwrap();
        assert!(catalog.state.lock().unwrap().terminal);
        assert_eq!(
            catalog.discovery_snapshot().status,
            WindowDiscoveryStatus::Failed
        );
        assert!(!catalog.state.lock().unwrap().in_flight);
        assert_eq!(updates.active_ticket(UPDATE_SOURCE), None);
        let generation = updates.generation();
        for _ in 0..4 {
            catalog.snapshot_and_refresh();
            catalog.request_refresh();
        }
        assert_eq!(updates.generation(), generation);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn disconnected_request_channel_cancels_once_and_stays_terminal() {
        let (wake, receiver) = sync_channel(1);
        drop(receiver);
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let catalog = WindowCatalog {
            state: Arc::new(Mutex::new(CatalogState {
                windows: Arc::new(Vec::new()),
                fresh_until: None,
                in_flight: false,
                in_flight_ticket: None,
                shutting_down: false,
                terminal: false,
                worker_retired: true,
                generation: 0,
                desktop_ids: Arc::new(HashMap::new()),
                desktop_ids_ready: false,
                enrichment_requested: false,
                refresh_after_flight: false,
            })),
            wake,
            worker: Mutex::new(None),
            publication: Arc::new(Mutex::new(())),
            changed: Arc::new(Condvar::new()),
            updates: Arc::clone(&updates),
            current_window: Arc::new(describe_window),
        };
        catalog.snapshot_and_refresh();
        repaint_rx.recv().unwrap();
        let generation = updates.generation();
        for _ in 0..4 {
            catalog.snapshot_and_refresh();
        }
        assert!(catalog.state.lock().unwrap().terminal);
        assert_eq!(updates.generation(), generation);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn refresh_and_wait_returns_only_after_a_new_generation_is_published() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let catalog = Arc::new(WindowCatalog::start(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
            },
            Arc::new(PluginSearchUpdates::default()),
        ));
        let waiter = {
            let catalog = Arc::clone(&catalog);
            std::thread::spawn(move || catalog.refresh_and_wait(Duration::from_secs(2)).unwrap())
        };
        started_rx.recv().unwrap();
        assert_eq!(catalog.generation(), 0);
        release_tx.send(vec![window("fresh", 77)]).unwrap();
        let snapshot = waiter.join().unwrap();
        assert_eq!(snapshot.generation, 1);
        assert_eq!(snapshot.windows[0].hwnd, 77);
    }

    #[test]
    fn refresh_and_wait_queues_a_post_request_generation_when_work_is_already_in_flight() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let catalog = Arc::new(WindowCatalog::start(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
            },
            Arc::new(PluginSearchUpdates::default()),
        ));
        catalog.snapshot_and_refresh();
        started_rx.recv().unwrap();
        let waiter = {
            let catalog = Arc::clone(&catalog);
            std::thread::spawn(move || catalog.refresh_and_wait(Duration::from_secs(2)).unwrap())
        };
        release_tx.send(vec![window("pre-request", 11)]).unwrap();
        started_rx.recv().unwrap();
        assert_eq!(catalog.generation(), 1);
        assert!(!waiter.is_finished());
        release_tx.send(vec![window("post-request", 22)]).unwrap();
        let snapshot = waiter.join().unwrap();
        assert_eq!(snapshot.generation, 2);
        assert_eq!(snapshot.windows[0].hwnd, 22);
    }

    #[test]
    fn repaint_during_ticket_handoff_joins_the_reserved_post_request_generation() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (callback_tx, callback_rx) = channel();
        let catalog_slot = Arc::new(Mutex::new(std::sync::Weak::<WindowCatalog>::new()));
        let callback_slot = Arc::clone(&catalog_slot);
        let callback_count = Arc::new(AtomicUsize::new(0));
        let callback_counter = Arc::clone(&callback_count);
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || {
            if callback_counter.fetch_add(1, Ordering::SeqCst) == 0 {
                if let Some(catalog) = callback_slot.lock().unwrap().upgrade() {
                    catalog.snapshot_and_refresh();
                }
                callback_tx.send(()).unwrap();
            }
        }));
        let catalog = Arc::new(WindowCatalog::start(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
            },
            updates,
        ));
        *catalog_slot.lock().unwrap() = Arc::downgrade(&catalog);
        catalog.snapshot_and_refresh();
        started_rx.recv().unwrap();
        let waiter = {
            let catalog = Arc::clone(&catalog);
            std::thread::spawn(move || catalog.refresh_and_wait(Duration::from_secs(2)).unwrap())
        };
        release_tx.send(vec![window("pre-request", 11)]).unwrap();
        callback_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        release_tx.send(vec![window("post-request", 22)]).unwrap();
        let snapshot = waiter.join().unwrap();
        assert_eq!(snapshot.generation, 2);
        assert_eq!(snapshot.windows[0].hwnd, 22);
        assert_eq!(callback_count.load(Ordering::SeqCst), 2);
    }

    struct EnrichmentProvider {
        enumerations: Arc<AtomicUsize>,
    }
    impl WindowProvider for EnrichmentProvider {
        fn enumerate(&mut self) -> Vec<WindowDescriptor> {
            self.enumerations.fetch_add(1, Ordering::Relaxed);
            vec![window("Editor", 42)]
        }
        fn desktop_memberships(
            &mut self,
            windows: &[WindowDescriptor],
        ) -> HashMap<usize, Option<crate::virtual_desktop::VirtualDesktopId>> {
            windows.iter().map(|window| (window.hwnd, None)).collect()
        }
    }

    #[test]
    fn lazy_desktop_enrichment_reuses_fresh_basic_snapshot_without_reenumerating_windows() {
        let enumerations = Arc::new(AtomicUsize::new(0));
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let catalog = WindowCatalog::start(
            EnrichmentProvider {
                enumerations: Arc::clone(&enumerations),
            },
            updates,
        );
        catalog.snapshot_and_refresh();
        repaint_rx.recv().unwrap();
        assert_eq!(enumerations.load(Ordering::Relaxed), 1);
        assert!(
            !catalog
                .snapshot_with_desktops_and_refresh()
                .desktop_ids_ready
        );
        repaint_rx.recv().unwrap();
        assert_eq!(enumerations.load(Ordering::Relaxed), 1);
        assert!(
            catalog
                .snapshot_with_desktops_and_refresh()
                .desktop_ids_ready
        );
    }
}
