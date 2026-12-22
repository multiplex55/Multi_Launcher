use crate::plugin::PluginSearchUpdates;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use sysinfo::{Disks, System};

const REFRESH_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SystemDataSnapshot {
    pub processes: Arc<Vec<ProcessSnapshot>>,
    pub cpu_usage: f32,
    pub total_memory: u64,
    pub used_memory: u64,
    pub total_disk: u64,
    pub available_disk: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProcessSnapshot {
    pub name: String,
    pub pid: u32,
    pub birth: Option<u64>,
}

trait SystemDataProvider: Send + 'static {
    fn refresh(&mut self) -> SystemDataSnapshot;
}

#[derive(Default)]
struct ProductionSystemDataProvider;

impl SystemDataProvider for ProductionSystemDataProvider {
    fn refresh(&mut self) -> SystemDataSnapshot {
        let mut system = System::new_all();
        system.refresh_cpu_usage();
        system.refresh_memory();
        let processes = system
            .processes()
            .values()
            .map(|process| ProcessSnapshot {
                name: process.name().to_string_lossy().into_owned(),
                pid: process.pid().as_u32(),
                birth: None,
            })
            .collect();
        system_snapshot(&system, processes)
    }
}

/// Process search captures the Windows identity together with its snapshot.
/// The start-time check prevents pairing a reused PID with an older sysinfo row.
struct ProcessIdentityProvider;

#[cfg(windows)]
fn process_name_and_birth(pid: u32) -> Option<(String, u64)> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    if pid == 0 { return None; }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let result = (|| {
        let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
        if exited.dwHighDateTime != 0 || exited.dwLowDateTime != 0 { return None; }
        let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        if birth == 0 { return None; }
        let mut path = vec![0u16; 32768];
        let mut size = path.len() as u32;
        unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(path.as_mut_ptr()), &mut size) }.ok()?;
        let path = String::from_utf16_lossy(path.get(..size as usize)?);
        let name = std::path::Path::new(&path).file_name()?.to_string_lossy().into_owned();
        Some((name, birth))
    })();
    unsafe { let _ = CloseHandle(handle); }
    result
}

#[cfg(not(windows))]
fn process_name_and_birth(_: u32) -> Option<(String, u64)> { None }

impl SystemDataProvider for ProcessIdentityProvider {
    fn refresh(&mut self) -> SystemDataSnapshot {
        let mut system = System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let processes = system.processes().values().map(|process| {
            let pid = process.pid().as_u32();
            let name = process.name().to_string_lossy().into_owned();
            let birth = process_name_and_birth(pid).filter(|(native_name, birth)| {
                native_name.eq_ignore_ascii_case(&name) &&
                birth.checked_div(10_000_000)
                    .and_then(|seconds| seconds.checked_sub(11_644_473_600))
                    .is_some_and(|seconds| seconds == process.start_time() && seconds != 0)
            }).map(|(_, birth)| birth);
            ProcessSnapshot { name, pid, birth }
        }).collect();
        SystemDataSnapshot { processes: Arc::new(processes), ..Default::default() }
    }
}

/// Retain the CPU baseline between requests. Only the refresh worker touches
/// the system counters, including the first measurement interval.
#[derive(Default)]
struct AggregateSystemDataProvider {
    system: Option<System>,
}

impl SystemDataProvider for AggregateSystemDataProvider {
    fn refresh(&mut self) -> SystemDataSnapshot {
        let system = self.system.get_or_insert_with(|| {
            let mut system = System::new();
            system.refresh_cpu_usage();
            thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
            system
        });
        system.refresh_cpu_usage();
        system.refresh_memory();
        system_snapshot(system, Vec::new())
    }
}

fn system_snapshot(system: &System, processes: Vec<ProcessSnapshot>) -> SystemDataSnapshot {
    let disks = Disks::new_with_refreshed_list();
    let (total_disk, available_disk) =
        disks
            .list()
            .iter()
            .fold((0_u64, 0_u64), |(total, available), disk| {
                (
                    total.saturating_add(disk.total_space()),
                    available.saturating_add(disk.available_space()),
                )
            });
    SystemDataSnapshot {
        processes: Arc::new(processes),
        cpu_usage: system.global_cpu_usage(),
        total_memory: system.total_memory(),
        used_memory: system.used_memory(),
        total_disk,
        available_disk,
    }
}

#[derive(Default)]
struct CacheState {
    snapshot: Option<Arc<SystemDataSnapshot>>,
    fresh_until: Option<Instant>,
    in_flight: bool,
    in_flight_ticket: Option<u64>,
    shutting_down: bool,
    terminal: bool,
}

#[derive(Clone)]
pub(crate) struct SystemDataCache {
    state: Arc<Mutex<CacheState>>,
    wake: SyncSender<()>,
    updates: Arc<PluginSearchUpdates>,
}

impl SystemDataCache {
    pub(crate) fn request_refresh(&self) {
        if let Ok(mut state) = self.state.lock() {
            if !state.in_flight { state.fresh_until = None; }
        }
        let _ = self.snapshot_and_refresh();
    }
    #[cfg(test)]
    pub(crate) fn from_snapshot(snapshot: SystemDataSnapshot) -> Self {
        let (wake, _receiver) = sync_channel(1);
        Self {
            state: Arc::new(Mutex::new(CacheState {
                snapshot: Some(Arc::new(snapshot)),
                fresh_until: Some(Instant::now() + REFRESH_TTL),
                in_flight: false,
                in_flight_ticket: None,
                shutting_down: false,
                terminal: false,
            })),
            wake,
            updates: Arc::new(PluginSearchUpdates::default()),
        }
    }
    pub(crate) fn snapshot_and_refresh(&self) -> Option<Arc<SystemDataSnapshot>> {
        let now = Instant::now();
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        if !state.terminal && !state.fresh_until.is_some_and(|deadline| now < deadline) {
            let ticket = self.updates.schedule_or_join("system_data");
            crate::plugin::record_search_refresh_ticket("system_data", ticket.id);
            if ticket.start {
                state.in_flight = true;
                state.in_flight_ticket = Some(ticket.id);
            }
            if ticket.start && self.wake.try_send(()).is_err() {
                state.in_flight = false;
                state.in_flight_ticket = None;
                state.terminal = true;
                self.updates.cancel_ticket("system_data", ticket.id);
            }
        }
        state.snapshot.as_ref().map(Arc::clone)
    }

    pub(crate) fn fresh_snapshot_is_current(&self, snapshot: &Arc<SystemDataSnapshot>) -> bool {
        self.state.lock().is_ok_and(|state| !state.in_flight && !state.shutting_down && !state.terminal
            && state.fresh_until.is_some_and(|deadline| Instant::now() < deadline)
            && state.snapshot.as_ref().is_some_and(|current| Arc::ptr_eq(current, snapshot)))
    }
}

pub(crate) struct SystemDataRuntime {
    cache: SystemDataCache,
    publication: Arc<Mutex<()>>,
    worker: Option<JoinHandle<()>>,
}

impl SystemDataRuntime {
    pub(crate) fn start_process_search(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(wake);
        Self::start_with_provider(ProcessIdentityProvider, updates)
    }

    pub(crate) fn start(updates: Arc<PluginSearchUpdates>) -> Self {
        Self::start_with_provider(ProductionSystemDataProvider, updates)
    }

    pub(crate) fn start_aggregate(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(wake);
        Self::start_with_provider(AggregateSystemDataProvider::default(), updates)
    }

    fn start_with_provider(
        provider: impl SystemDataProvider,
        updates: Arc<PluginSearchUpdates>,
    ) -> Self {
        let (wake, receiver) = sync_channel(1);
        let state = Arc::new(Mutex::new(CacheState::default()));
        let worker_state = Arc::clone(&state);
        let publication = Arc::new(Mutex::new(()));
        let worker = thread::Builder::new()
            .name("plugin-system-data-refresh".into())
            .spawn({
                let publication = Arc::clone(&publication);
                let worker_updates = Arc::clone(&updates);
                move || {
                    let cleanup_state = Arc::clone(&worker_state);
                    let cleanup_publication = Arc::clone(&publication);
                    let cleanup_updates = Arc::clone(&worker_updates);
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        run_worker(
                            receiver,
                            worker_state,
                            publication,
                            provider,
                            worker_updates,
                        )
                    }));
                    terminate_worker(&cleanup_state, &cleanup_publication, &cleanup_updates);
                }
            })
            .expect("start plugin system-data worker");
        Self {
            cache: SystemDataCache {
                state,
                wake,
                updates,
            },
            publication,
            worker: Some(worker),
        }
    }

    pub(crate) fn cache(&self) -> SystemDataCache {
        self.cache.clone()
    }
}

impl Drop for SystemDataRuntime {
    fn drop(&mut self) {
        {
            let _publication = self.publication.lock().ok();
            if let Ok(mut state) = self.cache.state.lock() {
                state.shutting_down = true;
                if let Some(ticket) = state.in_flight_ticket.take() {
                    self.cache.updates.cancel_ticket("system_data", ticket);
                }
            }
        }
        let _ = self.cache.wake.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
#[test]
fn process_terminal_witness_requires_exact_fresh_idle_snapshot() {
    let cache = SystemDataCache::from_snapshot(SystemDataSnapshot::default());
    let snapshot = cache.snapshot_and_refresh().unwrap();
    assert!(cache.fresh_snapshot_is_current(&snapshot));
    assert!(!cache.fresh_snapshot_is_current(&Arc::new((*snapshot).clone())));
    cache.state.lock().unwrap().in_flight = true;
    assert!(!cache.fresh_snapshot_is_current(&snapshot));
    {
        let mut state = cache.state.lock().unwrap();
        state.in_flight = false;
        state.fresh_until = Some(Instant::now());
    }
    assert!(!cache.fresh_snapshot_is_current(&snapshot));
    {
        let mut state = cache.state.lock().unwrap();
        state.snapshot = Some(Arc::new((*snapshot).clone()));
        state.fresh_until = Some(Instant::now() + REFRESH_TTL);
    }
    assert!(!cache.fresh_snapshot_is_current(&snapshot));
    let replacement = cache.snapshot_and_refresh().unwrap();
    assert!(cache.fresh_snapshot_is_current(&replacement));
    cache.state.lock().unwrap().terminal = true;
    assert!(!cache.fresh_snapshot_is_current(&replacement));
}

fn run_worker(
    receiver: Receiver<()>,
    state: Arc<Mutex<CacheState>>,
    publication: Arc<Mutex<()>>,
    mut provider: impl SystemDataProvider,
    updates: Arc<PluginSearchUpdates>,
) {
    while receiver.recv().is_ok() {
        if state
            .lock()
            .map(|state| state.shutting_down)
            .unwrap_or(true)
        {
            break;
        }
        let result = catch_unwind(AssertUnwindSafe(|| provider.refresh()));
        let panicked = result.is_err();
        let Ok(_publication) = publication.lock() else {
            break;
        };
        let ticket = if let Ok(mut state) = state.lock() {
            if state.shutting_down {
                break;
            }
            state.in_flight = false;
            if let Ok(snapshot) = result {
                state.snapshot = Some(Arc::new(snapshot));
                state.fresh_until = Some(Instant::now() + REFRESH_TTL);
            } else {
                state.terminal = true;
                tracing::error!("system data provider panicked");
            }
            state.in_flight_ticket.take()
        } else {
            None
        };
        if let Some(ticket) = ticket {
            if panicked {
                updates.cancel_ticket("system_data", ticket);
            } else {
                updates.publish_ticket("system_data", ticket);
            }
        }
        if panicked {
            break;
        }
    }
}

fn terminate_worker(
    state: &Mutex<CacheState>,
    publication: &Mutex<()>,
    updates: &PluginSearchUpdates,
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
        state.in_flight_ticket.take()
    };
    if let Some(ticket) = ticket {
        updates.cancel_ticket("system_data", ticket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, TryRecvError, channel};

    struct ControlledProvider {
        started: Sender<()>,
        release: Receiver<()>,
        snapshot: SystemDataSnapshot,
    }

    #[test]
    fn disconnected_wake_cancels_once_and_stays_terminal() {
        let (wake, receiver) = sync_channel(1);
        drop(receiver);
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let cache = SystemDataCache {
            state: Arc::new(Mutex::new(CacheState::default())),
            wake,
            updates: Arc::clone(&updates),
        };
        let (_, tickets) =
            crate::plugin::capture_search_refresh_tickets(|| cache.snapshot_and_refresh());
        assert_eq!(tickets.len(), 1);
        let (source, ticket) = tickets[0];
        assert_eq!(source, "system_data");
        assert!(updates.ticket_resolved(source, ticket));
        assert_eq!(updates.active_ticket(source), None);
        repaint_rx.recv().unwrap();
        let generation = updates.generation();

        for _ in 0..4 {
            assert!(cache.snapshot_and_refresh().is_none());
        }
        assert!(cache.state.lock().unwrap().terminal);
        assert_eq!(updates.generation(), generation);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    impl SystemDataProvider for ControlledProvider {
        fn refresh(&mut self) -> SystemDataSnapshot {
            self.started.send(()).unwrap();
            self.release.recv().unwrap();
            self.snapshot.clone()
        }
    }

    #[test]
    fn aggregate_refresh_reuses_fresh_snapshot_and_resamples_after_expiry() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let runtime = SystemDataRuntime::start_with_provider(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
                snapshot: SystemDataSnapshot {
                    cpu_usage: 34.0,
                    ..Default::default()
                },
            },
            updates,
        );
        let cache = runtime.cache();
        assert!(cache.snapshot_and_refresh().is_none());
        started_rx.recv().unwrap();
        release_tx.send(()).unwrap();
        repaint_rx.recv().unwrap();
        let first = cache.snapshot_and_refresh().unwrap();
        assert!(first.processes.is_empty());
        assert!(Arc::ptr_eq(&first, &cache.snapshot_and_refresh().unwrap()));
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));

        cache.state.lock().unwrap().fresh_until = Some(Instant::now());
        assert!(Arc::ptr_eq(&first, &cache.snapshot_and_refresh().unwrap()));
        started_rx.recv().unwrap();
        release_tx.send(()).unwrap();
        repaint_rx.recv().unwrap();
        assert!(!Arc::ptr_eq(&first, &cache.snapshot_and_refresh().unwrap()));
    }

    #[test]
    fn refresh_is_single_flight_and_publishes_one_snapshot() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let runtime = SystemDataRuntime::start_with_provider(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
                snapshot: SystemDataSnapshot {
                    processes: Arc::new(vec![ProcessSnapshot {
                        name: "sample.exe".into(),
                        pid: 42,
                        birth: None,
                    }]),
                    cpu_usage: 12.0,
                    total_memory: 100,
                    used_memory: 40,
                    total_disk: 200,
                    available_disk: 50,
                },
            },
            Arc::clone(&updates),
        );
        let cache = runtime.cache();
        cache.snapshot_and_refresh();
        started_rx.recv().unwrap();
        assert!(cache.snapshot_and_refresh().is_none());
        assert!(matches!(started_rx.try_recv(), Err(TryRecvError::Empty)));
        release_tx.send(()).unwrap();
        repaint_rx.recv().unwrap();
        assert_eq!(updates.generation(), 1);
        let snapshot = cache.snapshot_and_refresh().unwrap();
        assert_eq!(snapshot.processes[0].pid, 42);
        assert_eq!(snapshot.used_memory, 40);
        drop(runtime);
    }

    #[test]
    fn dropping_idle_runtime_joins_worker() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let runtime = SystemDataRuntime::start_with_provider(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
                snapshot: SystemDataSnapshot::default(),
            },
            updates,
        );
        runtime.cache().snapshot_and_refresh();
        started_rx.recv().unwrap();
        release_tx.send(()).unwrap();
        repaint_rx.recv().unwrap();
        drop(runtime);
    }

    #[test]
    fn drop_during_active_refresh_suppresses_publication_and_repaint() {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let runtime = SystemDataRuntime::start_with_provider(
            ControlledProvider {
                started: started_tx,
                release: release_rx,
                snapshot: SystemDataSnapshot::default(),
            },
            Arc::clone(&updates),
        );
        let state = Arc::clone(&runtime.cache.state);
        runtime.cache().snapshot_and_refresh();
        started_rx.recv().unwrap();
        let (dropped_tx, dropped_rx) = channel();
        std::thread::spawn(move || {
            drop(runtime);
            dropped_tx.send(()).unwrap();
        });
        while !state.lock().unwrap().shutting_down {
            std::thread::yield_now();
        }
        release_tx.send(()).unwrap();
        dropped_rx.recv().unwrap();
        repaint_rx.recv().unwrap();
        assert_eq!(updates.generation(), 1);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }

    struct PanicProvider;

    impl SystemDataProvider for PanicProvider {
        fn refresh(&mut self) -> SystemDataSnapshot {
            panic!("controlled system provider panic")
        }
    }

    #[test]
    fn provider_panic_resolves_ticket_and_disables_rearming() {
        let (repaint_tx, repaint_rx) = channel();
        let updates = Arc::new(PluginSearchUpdates::default());
        updates.set_repaint_callback(Arc::new(move || repaint_tx.send(()).unwrap()));
        let runtime = SystemDataRuntime::start_with_provider(PanicProvider, Arc::clone(&updates));
        let cache = runtime.cache();

        cache.snapshot_and_refresh();
        repaint_rx.recv().unwrap();
        assert!(cache.state.lock().unwrap().terminal);
        assert!(!cache.state.lock().unwrap().in_flight);
        assert_eq!(updates.active_ticket("system_data"), None);
        let generation = updates.generation();
        for _ in 0..4 {
            cache.snapshot_and_refresh();
        }
        assert_eq!(updates.generation(), generation);
        assert!(matches!(repaint_rx.try_recv(), Err(TryRecvError::Empty)));
    }
}
