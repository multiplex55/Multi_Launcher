use crate::coordinate_tool::{ClickButton, ClickPressEvent, ClickPressSink, PhysicalPoint};
use crate::mouse_gestures::db::{
    GESTURES_FILE, GestureCandidate, GestureMatchType, SharedGestureDb, format_gesture_label,
    load_gestures,
};
use crate::mouse_gestures::engine::{DirMode, GestureTracker, token_from_delta};
use crate::mouse_gestures::overlay::{
    DefaultOverlayBackend, HintOverlay, OverlayBackend, TrailOverlay,
};
use crate::mouse_gestures::usage::{GESTURES_USAGE_FILE, GestureUsageEntry, record_usage};
use anyhow::anyhow;
use chrono::Local;
use once_cell::sync::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_TRAIL_INTERVAL_MS: u64 = 16;
pub(crate) const DEFAULT_RECOGNITION_INTERVAL_MS: u64 = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct MouseGestureConfig {
    pub enabled: bool,
    pub debug_logging: bool,
    pub trail_interval_ms: u64,
    pub recognition_interval_ms: u64,
    pub deadzone_px: f32,
    pub trail_start_move_px: f32,
    pub show_trail: bool,
    pub trail_color: [u8; 4],
    pub trail_width: f32,
    pub show_hint: bool,
    pub hint_offset: (f32, f32),
    pub dir_mode: DirMode,
    pub threshold_px: f32,
    pub long_threshold_x: f32,
    pub long_threshold_y: f32,
    pub max_tokens: usize,
    pub cancel_behavior: CancelBehavior,
    pub no_match_behavior: NoMatchBehavior,
    pub wheel_cycle_gate: WheelCycleGate,
    pub practice_mode: bool,
    pub ignore_window_titles: Vec<String>,
}

impl Default for MouseGestureConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            debug_logging: false,
            trail_interval_ms: DEFAULT_TRAIL_INTERVAL_MS,
            recognition_interval_ms: DEFAULT_RECOGNITION_INTERVAL_MS,
            deadzone_px: 12.0,
            trail_start_move_px: 8.0,
            show_trail: true,
            trail_color: [0xff, 0x00, 0x00, 0xff],
            trail_width: 2.0,
            show_hint: true,
            hint_offset: (16.0, 16.0),
            dir_mode: DirMode::Four,
            threshold_px: 8.0,
            long_threshold_x: 30.0,
            long_threshold_y: 30.0,
            max_tokens: 10,
            cancel_behavior: CancelBehavior::DoNothing,
            no_match_behavior: NoMatchBehavior::PassThroughClick,
            wheel_cycle_gate: WheelCycleGate::Deadzone,
            practice_mode: false,
            ignore_window_titles: Vec::new(),
        }
    }
}

use crate::gui::{WatchEvent, send_event};

/// Frontend-specific, nonblocking admission for a selected release.
pub trait GestureReleaseSink: Send + Sync {
    fn stroke_generation(&self) -> u64;
    fn release(&self, generation: u64, sequence: Option<u64>, foreground: Option<GestureForeground>, visibility_revision: Option<u64>, tokens: &str, mode: DirMode, index: usize, action: crate::actions::Action) -> GestureReleaseDisposition;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureReleaseDisposition { Accepted, PassThrough, Ignore }

#[cfg(any(windows, test))]
fn passive_hook_ready(has_thread_id: bool, stopping: bool, finished: bool) -> bool {
    has_thread_id && !stopping && !finished
}

#[cfg(any(windows, test))]
fn gesture_capture_ready(gpui_active: Option<bool>) -> bool { gpui_active.unwrap_or(true) }

#[cfg(any(windows, test))]
fn route_right_button(is_down: bool, enabled: bool, ready: bool, paired_up: bool) -> bool {
    if is_down { enabled && ready } else { paired_up }
}

#[cfg(windows)]
fn gesture_root_ready() -> bool {
    gesture_capture_ready(GESTURE_VISIBILITY_ACTIVE.get().map(|active| active.load(Ordering::Acquire)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureForeground { pub hwnd: usize, pub process_id: u32, pub thread_id: u32 }

fn stroke_origin_current(
    origin: (Option<GestureForeground>, Option<u64>),
    release: (Option<GestureForeground>, Option<u64>),
) -> bool {
    origin.0.is_some() && origin.1.is_some() && origin == release
}

#[cfg(windows)]
fn gesture_visibility_revision() -> Option<u64> {
    GESTURE_VISIBILITY_ACTIVE.get().filter(|active| active.load(Ordering::Acquire))
        .and_then(|active| GESTURE_VISIBILITY_REVISION.get().map(|revision| revision.load(Ordering::Acquire))
            .filter(|_| active.load(Ordering::Acquire)))
}

#[cfg(windows)]
fn gesture_foreground() -> Option<GestureForeground> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() { return None; }
    let mut process_id = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    (process_id != 0 && thread_id != 0).then_some(GestureForeground { hwnd: hwnd.0 as usize, process_id, thread_id })
}
#[cfg(not(windows))]
fn gesture_foreground() -> Option<GestureForeground> { None }

fn deliver_release(sink: &dyn GestureReleaseSink, foreground: Option<GestureForeground>, visibility_revision: Option<u64>, generation: u64, sequence: Option<u64>, tokens: &str, mode: DirMode, index: usize, action: crate::actions::Action, right_click: &dyn RightClickBackend) {
    if foreground.is_none() || gesture_foreground() != foreground { return; }
    if sink.release(generation, sequence, foreground, visibility_revision, tokens, mode, index, action) == GestureReleaseDisposition::PassThrough
        && foreground.is_some() && gesture_foreground() == foreground {
        right_click.send_right_click();
    }
}

pub fn should_ignore_window_title(ignore: &[String], title: &str) -> bool {
    if ignore.is_empty() {
        return false;
    }
    let normalized_title = title.trim().to_lowercase();
    if normalized_title.is_empty() {
        return false;
    }
    ignore.iter().any(|entry| {
        let normalized_entry = entry.trim().to_lowercase();
        !normalized_entry.is_empty() && normalized_title.contains(&normalized_entry)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelBehavior {
    DoNothing,
    PassThroughClick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoMatchBehavior {
    DoNothing,
    PassThroughClick,
    ShowNoMatchHint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelCycleGate {
    Deadzone,
    Shift,
}

impl WheelCycleGate {
    fn as_usize(self) -> usize {
        match self {
            WheelCycleGate::Deadzone => 0,
            WheelCycleGate::Shift => 1,
        }
    }

    fn from_usize(value: usize) -> Self {
        match value {
            1 => WheelCycleGate::Shift,
            _ => WheelCycleGate::Deadzone,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum HookEvent {
    RButtonDown(Option<u64>, Option<u64>, Option<GestureForeground>, Option<u64>),
    RButtonUp(Option<GestureForeground>, Option<u64>),
    CycleNext,
    CyclePrev,
    SelectBinding(usize),
    Cancel,
}

pub trait HookBackend: Send {
    fn install(&mut self, sender: Sender<HookEvent>) -> anyhow::Result<()>;
    fn set_enabled(&mut self, _enabled: bool) {}

    /// Install the same native hook for passive physical click observation.
    /// Backends without this capability must return an explicit unsupported
    /// error; gesture-only backends continue to use `install` unchanged.
    fn install_click_observation(&mut self, _target: ClickObservationTarget) -> anyhow::Result<()> {
        Err(anyhow!(
            "passive click observation is not supported by this hook backend"
        ))
    }

    /// Replace or clear a passive observer while retaining an installed hook.
    fn set_click_observation(
        &mut self,
        target: Option<ClickObservationTarget>,
    ) -> anyhow::Result<()> {
        if target.is_some() {
            Err(anyhow!(
                "passive click observation is not supported by this hook backend"
            ))
        } else {
            Ok(())
        }
    }

    /// Drop gesture dispatch while leaving an independently leased observer
    /// attached to the shared hook.
    fn clear_gesture_consumer(&mut self) {
        self.set_enabled(false);
    }

    /// Disables dispatch while keeping an installed process-wide hook alive.
    ///
    /// Backends may return `true` only when they can guarantee that callbacks
    /// stay inert until re-enabled. The default preserves the legacy lifecycle:
    /// disable best-effort, then let the service uninstall the hook.
    fn suspend_without_uninstall(&mut self) -> bool {
        self.set_enabled(false);
        false
    }

    fn uninstall(&mut self) -> anyhow::Result<()>;
    /// Checked terminal retirement may wait briefly for a captured physical release.
    fn uninstall_checked(&mut self) -> anyhow::Result<()> { self.uninstall() }
    fn is_installed(&self) -> bool;
}

#[derive(Clone)]
pub struct ClickObservationTarget {
    generation: u64,
    sink: Arc<dyn ClickPressSink>,
}

impl ClickObservationTarget {
    pub(crate) fn new(generation: u64, sink: Arc<dyn ClickPressSink>) -> Self {
        Self { generation, sink }
    }

    fn offer(&self, button: ClickButton, position: PhysicalPoint) {
        let _ = self.sink.try_send(ClickPressEvent {
            button,
            position,
            observed_at: Instant::now(),
            generation: self.generation,
        });
    }
}

pub trait OverlayFactory: Send + Sync {
    fn trail_backend(&self) -> Box<dyn OverlayBackend>;
    fn hint_backend(&self) -> Box<dyn OverlayBackend>;
}

#[derive(Debug)]
struct DefaultOverlayFactory;

impl OverlayFactory for DefaultOverlayFactory {
    fn trail_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(DefaultOverlayBackend::default())
    }

    fn hint_backend(&self) -> Box<dyn OverlayBackend> {
        Box::new(DefaultOverlayBackend::default())
    }
}

pub trait RightClickBackend: Send + Sync {
    fn send_right_click(&self);
}

#[derive(Debug)]
struct DefaultRightClickBackend;

impl RightClickBackend for DefaultRightClickBackend {
    fn send_right_click(&self) {
        send_right_click();
    }
}

pub trait CursorPositionProvider: Send + Sync {
    fn cursor_position(&self) -> Option<(f32, f32)>;
}

#[derive(Debug)]
struct DefaultCursorPositionProvider;

impl CursorPositionProvider for DefaultCursorPositionProvider {
    fn cursor_position(&self) -> Option<(f32, f32)> {
        get_cursor_position()
    }
}

#[derive(Debug)]
struct WorkerHandle {
    stop_tx: Sender<()>,
    join: JoinHandle<()>,
}

pub struct MouseGestureService {
    config: MouseGestureConfig,
    runtime_suppressions: HashSet<GestureSuppressionToken>,
    next_suppression_token: u64,
    click_observer: Option<ClickObserverLease>,
    next_click_observation_token: u64,
    db: Option<SharedGestureDb>,
    release_sink: Option<Arc<dyn GestureReleaseSink>>,
    backend: Box<dyn HookBackend>,
    overlay_factory: Arc<dyn OverlayFactory>,
    right_click_backend: Arc<dyn RightClickBackend>,
    cursor_provider: Arc<dyn CursorPositionProvider>,
    worker: Option<WorkerHandle>,
    last_install_error: Option<String>,
    frontend_restart_reserved: bool,
    frontend_restart_retired: bool,
}

struct ClickObserverLease {
    token: ClickObservationToken,
    target: ClickObservationTarget,
    retired: Arc<AtomicBool>,
}

impl Default for MouseGestureService {
    fn default() -> Self {
        Self::new_with_backend(Box::new(DefaultHookBackend::default()))
    }
}

impl MouseGestureService {
    pub fn new_with_backend(backend: Box<dyn HookBackend>) -> Self {
        Self::new_with_backend_and_overlays(
            backend,
            Arc::new(DefaultOverlayFactory),
            Arc::new(DefaultRightClickBackend),
            Arc::new(DefaultCursorPositionProvider),
        )
    }

    pub fn new_with_backend_and_overlays(
        backend: Box<dyn HookBackend>,
        overlay_factory: Arc<dyn OverlayFactory>,
        right_click_backend: Arc<dyn RightClickBackend>,
        cursor_provider: Arc<dyn CursorPositionProvider>,
    ) -> Self {
        let db = match load_gestures(GESTURES_FILE) {
            Ok(db) => Some(Arc::new(Mutex::new(db))),
            Err(error) => {
                tracing::error!(
                    ?error,
                    "failed to load mouse gestures; service starts without definitions"
                );
                None
            }
        };
        Self {
            config: MouseGestureConfig::default(),
            runtime_suppressions: HashSet::new(),
            next_suppression_token: 0,
            click_observer: None,
            next_click_observation_token: 0,
            db,
            release_sink: None,
            backend,
            overlay_factory,
            right_click_backend,
            cursor_provider,
            worker: None,
            last_install_error: None,
            frontend_restart_reserved: false,
            frontend_restart_retired: false,
        }
    }

    pub fn start(&mut self) {
        if self.frontend_restart_reserved || self.frontend_restart_retired {
            return;
        }
        self.config.enabled = true;
        self.reconcile_running_state(false);
    }

    pub fn stop(&mut self) {
        self.config.enabled = false;
        self.reconcile_running_state(false);
    }

    /// Retire only the gesture consumer, preserving any independent click lease.
    pub fn stop_gesture_checked(&mut self) -> Result<(), String> {
        self.config.enabled = false;
        self.backend.set_enabled(false);
        let mut errors = Vec::new();
        if let Some(worker) = self.worker.take() {
            let _ = worker.stop_tx.send(());
            if worker.join.join().is_err() { errors.push("mouse gesture worker panicked during shutdown".to_owned()); }
        }
        if self.click_observer.is_some() {
            self.backend.clear_gesture_consumer();
        } else if self.backend.is_installed() {
            if let Err(error) = self.backend.uninstall_checked() { errors.push(format!("mouse gesture hook uninstall failed: {error}")); }
            if self.backend.is_installed() { errors.push("mouse gesture hook remained installed".to_owned()); }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    pub fn gesture_capture_status(&self) -> Result<(), String> {
        if !self.should_run() || (self.worker.as_ref().is_some_and(|worker| !worker.join.is_finished()) && self.backend.is_installed()) { return Ok(()); }
        Err(self.last_install_error.clone().unwrap_or_else(|| "mouse gesture hook is not running".to_owned()))
    }

    pub fn update_config(&mut self, config: MouseGestureConfig) {
        if self.frontend_restart_reserved || self.frontend_restart_retired {
            return;
        }
        if self.config == config {
            return;
        }

        let should_restart = self.worker.is_some();
        self.config = config;
        #[cfg(windows)]
        hook_dispatch().set_ignore_window_titles(self.config.ignore_window_titles.clone());

        self.reconcile_running_state(should_restart);
    }

    pub fn update_db(&mut self, db: Option<SharedGestureDb>) {
        if self.frontend_restart_reserved || self.frontend_restart_retired {
            return;
        }
        if match (&self.db, &db) { (Some(current), Some(next)) => Arc::ptr_eq(current, next), (None, None) => true, _ => false } { return; }
        self.db = db;
        // If the worker is already running, it captured the old Option<db> by value.
        // Restart so the worker sees the new DB.
        self.reconcile_running_state(self.worker.is_some());
    }

    pub fn update_release_sink(&mut self, sink: Option<Arc<dyn GestureReleaseSink>>) {
        self.release_sink = sink;
        self.reconcile_running_state(self.worker.is_some());
    }

    pub fn is_running(&self) -> bool {
        self.worker.is_some()
    }

    /// Retry the current committed configuration after a failed hook install.
    pub fn reconcile_current(&mut self) {
        if !self.frontend_restart_reserved && !self.frontend_restart_retired {
            self.reconcile_running_state(false);
        }
    }

    /// Temporarily prevents the gesture hook from running without changing the
    /// configured enabled state.
    pub fn acquire_runtime_suppression(&mut self) -> GestureSuppressionToken {
        let token = loop {
            let token = GestureSuppressionToken(self.next_suppression_token);
            self.next_suppression_token = self.next_suppression_token.wrapping_add(1);
            if !self.runtime_suppressions.contains(&token) {
                break token;
            }
        };
        self.runtime_suppressions.insert(token);
        self.reconcile_running_state(false);
        token
    }

    /// Releases a suppression token. Returns `true` only for the first release
    /// of a token acquired from this service.
    pub fn release_runtime_suppression(&mut self, token: GestureSuppressionToken) -> bool {
        if !self.runtime_suppressions.remove(&token) {
            return false;
        }
        self.reconcile_running_state(false);
        true
    }

    fn acquire_click_observation(
        &mut self,
        target: ClickObservationTarget,
        retired: Arc<AtomicBool>,
    ) -> anyhow::Result<ClickObservationToken> {
        if self.frontend_restart_reserved || self.frontend_restart_retired {
            return Err(anyhow!("mouse gesture service is retiring for frontend restart"));
        }
        if self
            .click_observer
            .as_ref()
            .is_some_and(|lease| !lease.retired.load(Ordering::Acquire))
        {
            return Err(anyhow!("passive click observation is already active"));
        }

        if self.backend.is_installed() {
            self.backend.set_click_observation(Some(target.clone()))?;
        } else {
            self.backend.install_click_observation(target.clone())?;
        }

        let token = loop {
            let token = ClickObservationToken(self.next_click_observation_token);
            self.next_click_observation_token = self.next_click_observation_token.wrapping_add(1);
            if self
                .click_observer
                .as_ref()
                .is_none_or(|active| active.token != token)
            {
                break token;
            }
        };
        self.click_observer = Some(ClickObserverLease {
            token,
            target,
            retired,
        });
        Ok(token)
    }

    fn frontend_restart_blocker(&self) -> Option<&'static str> {
        if self.frontend_restart_retired {
            return Some("mouse gesture service is already retired");
        }
        if self.frontend_restart_reserved {
            return Some("mouse gesture service is already reserved for restart");
        }
        if self.worker.is_some() {
            return Some("mouse gesture hook worker is active");
        }
        if self.backend.is_installed() {
            return Some("mouse gesture hook backend is still installed");
        }
        if self.click_observer.is_some() {
            return Some("passive click observation is still leased");
        }
        None
    }

    fn reserve_frontend_restart(&mut self) -> Result<(), String> {
        if let Some(reason) = self.frontend_restart_blocker() {
            return Err(reason.to_owned());
        }
        self.frontend_restart_reserved = true;
        Ok(())
    }

    fn shutdown_for_frontend_restart(&mut self) -> Result<(), String> {
        if !self.frontend_restart_reserved {
            return Err("mouse gesture service has no restart reservation".to_owned());
        }
        let mut failures = Vec::new();
        self.config.enabled = false;
        self.backend.set_enabled(false);
        if self.click_observer.is_some() {
            failures.push("passive click observation remained leased".to_owned());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.stop_tx.send(());
            if worker.join.join().is_err() {
                failures.push("mouse gesture hook worker panicked during shutdown".to_owned());
            }
        }
        if self.backend.is_installed()
            && let Err(error) = self.backend.uninstall()
        {
            failures.push(format!("mouse gesture hook uninstall failed: {error}"));
        }
        if self.backend.is_installed() {
            failures.push("mouse gesture hook backend remained installed".to_owned());
        }
        self.frontend_restart_retired = failures.is_empty();
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }

    fn release_click_observation(&mut self, token: ClickObservationToken) -> bool {
        if self
            .click_observer
            .as_ref()
            .is_none_or(|active| active.token != token)
        {
            return false;
        }

        if let Some(active) = self.click_observer.as_ref() {
            active.retired.store(true, Ordering::Release);
        }
        self.click_observer = None;
        if let Err(error) = self.backend.set_click_observation(None) {
            tracing::error!(?error, "failed to clear passive click observer");
        }
        if !self.config.enabled
            && self.worker.is_none()
            && self.backend.is_installed()
            && let Err(error) = self.backend.uninstall()
        {
            tracing::error!(?error, "failed to uninstall unused mouse hook");
        }
        true
    }

    fn should_run(&self) -> bool {
        self.config.enabled && self.runtime_suppressions.is_empty()
    }

    fn reconcile_running_state(&mut self, restart_if_running: bool) {
        if !self.config.enabled {
            self.stop_running();
            return;
        }

        if !self.runtime_suppressions.is_empty() {
            self.suspend_running();
            return;
        }

        if restart_if_running && self.worker.is_some() {
            self.stop_running();
        }
        self.start_running();
    }

    fn start_running(&mut self) {
        if self.worker.is_some() || !self.should_run() {
            return;
        }

        #[cfg(windows)]
        {
            hook_dispatch().set_wheel_gate(self.config.wheel_cycle_gate);
            hook_dispatch().set_ignore_window_titles(self.config.ignore_window_titles.clone());
        }

        let (event_tx, event_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel();

        self.backend.set_enabled(false);
        self.last_install_error = None;
        if let Err(err) = self.backend.install(event_tx) {
            self.backend.set_enabled(false);
            self.last_install_error = Some(format!("failed to install mouse gesture hook: {err}"));
            tracing::error!(?err, "failed to install mouse hook");
            return;
        }

        let config = self.config.clone();
        let db = self.db.clone();
        let release_sink = self.release_sink.clone();
        let overlay_factory = Arc::clone(&self.overlay_factory);
        let right_click_backend = Arc::clone(&self.right_click_backend);
        let cursor_provider = Arc::clone(&self.cursor_provider);
        let join = thread::spawn(move || {
            worker_loop(
                config,
                db,
                event_rx,
                stop_rx,
                overlay_factory,
                right_click_backend,
                cursor_provider,
                release_sink,
            )
        });
        self.worker = Some(WorkerHandle { stop_tx, join });
        self.backend.set_enabled(true);
    }

    fn suspend_running(&mut self) {
        if self.backend.suspend_without_uninstall() {
            // Capable backends keep the process-wide hook chain alive and
            // forward callbacks inertly while the gesture worker is retired.
            self.stop_worker();
        } else {
            // Legacy backends have no in-place suppression guarantee. Preserve
            // their prior contract by removing the hook for the lease duration.
            self.stop_running();
        }
    }

    fn stop_running(&mut self) {
        if self.worker.is_none() && !self.backend.is_installed() {
            return;
        }

        self.backend.set_enabled(false);
        self.stop_worker();
        if self.click_observer.is_some() {
            self.backend.clear_gesture_consumer();
        } else if let Err(err) = self.backend.uninstall() {
            tracing::error!(?err, "failed to uninstall mouse hook");
        }
    }

    fn stop_worker(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.stop_tx.send(());
            let _ = worker.join.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GestureSuppressionToken(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ClickObservationToken(u64);

/// Owns one runtime suppression and releases it on explicit release or drop.
///
/// The guard is `Send`, so a native input worker can own it and restore mouse
/// gestures directly during fail-safe teardown.
#[must_use = "dropping the guard immediately releases gesture suppression"]
pub struct GestureSuppressionGuard {
    service: Arc<Mutex<MouseGestureService>>,
    token: Option<GestureSuppressionToken>,
}

impl GestureSuppressionGuard {
    fn acquire(service: Arc<Mutex<MouseGestureService>>) -> Self {
        let token = match service.lock() {
            Ok(mut service) => service.acquire_runtime_suppression(),
            Err(error) => {
                tracing::error!("mouse gesture service lock was poisoned while suppressing");
                error.into_inner().acquire_runtime_suppression()
            }
        };
        Self {
            service,
            token: Some(token),
        }
    }

    pub fn release(&mut self) {
        let Some(token) = self.token.take() else {
            return;
        };
        release_guard_token(Arc::clone(&self.service), token);
    }

    /// Release the lease synchronously from a background teardown owner.
    /// Unlike `release`, this waits for the service mutex so a capture session
    /// can acknowledge completion only after gesture suppression is restored.
    pub fn release_synchronously(&mut self) {
        let Some(token) = self.token.take() else {
            return;
        };
        match self.service.lock() {
            Ok(mut service) => {
                service.release_runtime_suppression(token);
            }
            Err(error) => {
                tracing::error!("mouse gesture service lock was poisoned while restoring");
                error.into_inner().release_runtime_suppression(token);
            }
        }
    }
}

impl Drop for GestureSuppressionGuard {
    fn drop(&mut self) {
        self.release();
    }
}

/// Owns one passive click observer attached to the process-wide mouse hook.
/// Dropping the guard releases that consumer without changing gesture settings.
#[must_use = "dropping the guard immediately releases passive click observation"]
pub struct ClickObservationGuard {
    service: Arc<Mutex<MouseGestureService>>,
    token: Option<ClickObservationToken>,
    retired: Arc<AtomicBool>,
}

impl ClickObservationGuard {
    pub(crate) fn acquire(
        service: Arc<Mutex<MouseGestureService>>,
        generation: u64,
        sink: Arc<dyn ClickPressSink>,
    ) -> anyhow::Result<Self> {
        let target = ClickObservationTarget::new(generation, sink);
        let retired = Arc::new(AtomicBool::new(false));
        let token = match service.lock() {
            Ok(mut service) => service.acquire_click_observation(target, Arc::clone(&retired))?,
            Err(error) => {
                tracing::error!("mouse gesture service lock was poisoned while observing clicks");
                error
                    .into_inner()
                    .acquire_click_observation(target, Arc::clone(&retired))?
            }
        };
        Ok(Self {
            service,
            token: Some(token),
            retired,
        })
    }

    pub fn release(&mut self) {
        self.release_with_completion(None);
    }

    fn release_with_completion(&mut self, completion: Option<Sender<()>>) {
        let Some(token) = self.token.take() else {
            return;
        };
        self.retired.store(true, Ordering::Release);
        release_click_observation_token(Arc::clone(&self.service), token, completion);
    }
}

impl Drop for ClickObservationGuard {
    fn drop(&mut self) {
        self.release();
    }
}

fn release_guard_token(service: Arc<Mutex<MouseGestureService>>, token: GestureSuppressionToken) {
    let deferred_service = Arc::clone(&service);
    match service.try_lock() {
        Ok(mut service) => {
            service.release_runtime_suppression(token);
        }
        Err(std::sync::TryLockError::Poisoned(error)) => {
            tracing::error!("mouse gesture service lock was poisoned while restoring");
            error.into_inner().release_runtime_suppression(token);
        }
        Err(std::sync::TryLockError::WouldBlock) => {
            if let Err(error) = thread::Builder::new()
                .name("gesture-suppression-release".into())
                .spawn(move || match deferred_service.lock() {
                    Ok(mut service) => {
                        service.release_runtime_suppression(token);
                    }
                    Err(error) => {
                        tracing::error!("mouse gesture service lock was poisoned while restoring");
                        error.into_inner().release_runtime_suppression(token);
                    }
                })
            {
                tracing::error!(?error, "failed to defer mouse gesture suppression release");
            }
        }
    }
}

fn release_click_observation_token(
    service: Arc<Mutex<MouseGestureService>>,
    token: ClickObservationToken,
    completion: Option<Sender<()>>,
) {
    let deferred_service = Arc::clone(&service);
    match service.try_lock() {
        Ok(mut service) => {
            service.release_click_observation(token);
            notify_click_release_completion(completion);
        }
        Err(std::sync::TryLockError::Poisoned(error)) => {
            tracing::error!("mouse gesture service lock was poisoned while disabling clicks");
            error.into_inner().release_click_observation(token);
            notify_click_release_completion(completion);
        }
        Err(std::sync::TryLockError::WouldBlock) => {
            if let Err(error) = thread::Builder::new()
                .name("click-observation-release".into())
                .spawn(move || match deferred_service.lock() {
                    Ok(mut service) => {
                        service.release_click_observation(token);
                        notify_click_release_completion(completion);
                    }
                    Err(error) => {
                        tracing::error!(
                            "mouse gesture service lock was poisoned while disabling clicks"
                        );
                        error.into_inner().release_click_observation(token);
                        notify_click_release_completion(completion);
                    }
                })
            {
                tracing::error!(?error, "failed to defer click observer release");
            }
        }
    }
}

fn notify_click_release_completion(completion: Option<Sender<()>>) {
    if let Some(completion) = completion {
        let _ = completion.send(());
    }
}

static SERVICE: OnceCell<Arc<Mutex<MouseGestureService>>> = OnceCell::new();

fn global_service() -> &'static Arc<Mutex<MouseGestureService>> {
    SERVICE.get_or_init(|| Arc::new(Mutex::new(MouseGestureService::default())))
}

/// Reversible fence for the actual shared mouse hook. New gesture hook and
/// passive click-observer admissions fail while it is held.
pub struct FrontendRestartReservation {
    service: Arc<Mutex<MouseGestureService>>,
}

impl FrontendRestartReservation {
    pub fn is_current(&self) -> bool {
        SERVICE
            .get()
            .is_some_and(|current| Arc::ptr_eq(current, &self.service))
            && self.service.lock().is_ok_and(|service| {
                service.frontend_restart_reserved && !service.frontend_restart_retired
            })
    }

    pub fn shutdown_checked(&self) -> Result<(), String> {
        if !SERVICE
            .get()
            .is_some_and(|current| Arc::ptr_eq(current, &self.service))
        {
            return Err("mouse gesture service owner changed before shutdown".to_owned());
        }
        self.service
            .lock()
            .map_err(|_| "mouse gesture service state is unavailable".to_owned())?
            .shutdown_for_frontend_restart()
    }
}

impl Drop for FrontendRestartReservation {
    fn drop(&mut self) {
        if let Ok(mut service) = self.service.lock()
            && !service.frontend_restart_retired
        {
            service.frontend_restart_reserved = false;
        }
    }
}

pub fn reserve_frontend_restart() -> Result<FrontendRestartReservation, String> {
    let service = Arc::clone(global_service());
    service
        .lock()
        .map_err(|_| "mouse gesture service state is unavailable".to_owned())?
        .reserve_frontend_restart()?;
    Ok(FrontendRestartReservation { service })
}

/// Suppresses the process-wide mouse gesture runtime until the returned guard
/// is released or dropped.
pub fn acquire_gesture_suppression() -> GestureSuppressionGuard {
    GestureSuppressionGuard::acquire(Arc::clone(global_service()))
}

/// Attaches a passive click sink to the existing process-wide mouse hook.
/// Returns an error when the active hook backend cannot observe clicks.
pub fn acquire_click_observation(
    generation: u64,
    sink: Arc<dyn ClickPressSink>,
) -> anyhow::Result<ClickObservationGuard> {
    ClickObservationGuard::acquire(Arc::clone(global_service()), generation, sink)
}

pub fn with_service<F>(f: F)
where
    F: FnOnce(&mut MouseGestureService),
{
    match global_service().lock() {
        Ok(mut guard) => f(&mut guard),
        Err(err) => tracing::error!(?err, "failed to lock mouse gesture service"),
    }
}

fn worker_loop(
    config: MouseGestureConfig,
    db: Option<SharedGestureDb>,
    event_rx: Receiver<HookEvent>,
    stop_rx: Receiver<()>,
    overlay_factory: Arc<dyn OverlayFactory>,
    right_click_backend: Arc<dyn RightClickBackend>,
    cursor_provider: Arc<dyn CursorPositionProvider>,
    release_sink: Option<Arc<dyn GestureReleaseSink>>,
) {
    let mut tracker = GestureTracker::new(
        config.dir_mode,
        config.threshold_px,
        config.long_threshold_x,
        config.long_threshold_y,
        config.max_tokens,
    );
    let mut trail_overlay = TrailOverlay::new(
        overlay_factory.trail_backend(),
        config.show_trail,
        config.trail_color,
        config.trail_width,
        config.trail_start_move_px,
    );
    let mut hint_overlay = HintOverlay::new(
        overlay_factory.hint_backend(),
        config.show_hint,
        config.hint_offset,
    );
    let poll_interval = Duration::from_millis(
        config
            .trail_interval_ms
            .max(1)
            .min(config.recognition_interval_ms.max(1)),
    );
    let recognition_interval = Duration::from_millis(config.recognition_interval_ms.max(1));
    let mut active = false;
    let mut exceeded_deadzone = false;
    let mut start_pos = (0.0_f32, 0.0_f32);
    let mut last_trail = Instant::now();
    let mut last_recognition = Instant::now();
    let mut start_time = Instant::now();
    let mut cheat_sheet_visible = false;
    let mut pending_selection_idx: Option<usize> = None;
    let mut selected_binding_idx: usize = 0;
    let mut cached_tokens = String::new();
    let mut cached_actions_tokens = String::new();
    let mut cached_actions: Vec<crate::actions::Action> = Vec::new();
    let mut cached_candidates: Vec<GestureCandidate> = Vec::new();
    let mut selection_state = load_selection_state(GESTURES_STATE_FILE);
    let mut exact_selection_key: Option<String> = None;
    let mut exact_binding_count: usize = 0;
    let mut stroke_generation = 0;
    let mut stroke_sequence = None;
    let mut stroke_origin = (None, None);

    loop {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
            };

            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        if stop_rx.try_recv().is_ok() {
            break;
        }
        match event_rx.recv_timeout(poll_interval) {
            Ok(event) => match event {
                HookEvent::RButtonDown(physical_generation, physical_sequence, foreground, revision) => {
                    stroke_origin = (foreground, revision);
                    stroke_sequence = physical_sequence;
                    stroke_generation = release_sink.as_ref().map_or(0, |sink| {
                        let generation = sink.stroke_generation();
                        if physical_generation == Some(generation) { generation } else { 0 }
                    });
                    active = true;
                    exceeded_deadzone = false;
                    tracker.reset();
                    #[cfg(windows)]
                    hook_dispatch().set_tracking(false);
                    selected_binding_idx = 0;
                    pending_selection_idx = None;
                    cached_tokens.clear();
                    cached_actions_tokens.clear();
                    cached_actions.clear();
                    cached_candidates.clear();
                    exact_selection_key = None;
                    exact_binding_count = 0;
                    cheat_sheet_visible = false;
                    start_time = Instant::now();
                    let pos = cursor_provider.cursor_position().unwrap_or(start_pos);
                    start_pos = pos;
                    let ms = start_time.elapsed().as_millis() as u64;
                    tracker.feed_point(pos, ms);
                    trail_overlay.reset(pos);
                    hint_overlay.reset();
                    last_trail = Instant::now();
                    last_recognition = last_trail;
                    #[cfg(windows)]
                    hook_dispatch().set_active(true);
                }

                HookEvent::RButtonUp(foreground, visibility_revision) => {
                    let (foreground, visibility_revision) = if stroke_origin_current(stroke_origin, (foreground, visibility_revision)) {
                        (foreground, visibility_revision)
                    } else {
                        (None, None)
                    };
                    if active {
                        // Sample cursor pos once on release so we tokenize the final motion.
                        let cursor_pos = cursor_provider.cursor_position().unwrap_or(start_pos);

                        // Always feed the final point so quick gestures still tokenize.
                        let ms = start_time.elapsed().as_millis() as u64;
                        let _ = tracker.feed_point(cursor_pos, ms);

                        let dx = cursor_pos.0 - start_pos.0;
                        let dy = cursor_pos.1 - start_pos.1;
                        let moved_enough =
                            dx * dx + dy * dy >= config.threshold_px * config.threshold_px;

                        let mut tokens = tracker.tokens_string();
                        if tokens.is_empty()
                            && moved_enough
                            && let Some(token) = token_from_delta(dx, dy, config.dir_mode)
                        {
                            tokens = token.to_string();
                        }
                        if config.debug_logging {
                            tracing::debug!(tokens = %tokens, "mouse gesture tokens");
                        }

                        // If we produced any tokens, treat it as a gesture (swallow right click).
                        if !tokens.is_empty() {
                            // Execute the currently selected binding (wheel-cycled) if there are multiple.
                            if let Some(prepared) = prepare_release_execution(
                                &tokens,
                                selected_binding_idx,
                                &cached_actions_tokens,
                                &cached_actions,
                                &cached_candidates,
                            ) {
                                let key = selection_key(&prepared.gesture_label, &tokens);
                                if selection_state
                                    .selections
                                    .get(&key)
                                    .copied()
                                    .unwrap_or(usize::MAX)
                                    != prepared.binding_idx
                                {
                                    selection_state.selections.insert(key, prepared.binding_idx);
                                    save_selection_state(GESTURES_STATE_FILE, &selection_state);
                                }
                                record_usage(
                                    GESTURES_USAGE_FILE,
                                    GestureUsageEntry {
                                        timestamp: Local::now().timestamp(),
                                        gesture_label: prepared.gesture_label,
                                        tokens: tokens.clone(),
                                        dir_mode: config.dir_mode,
                                        binding_idx: prepared.binding_idx,
                                    },
                                );
                                if config.practice_mode {
                                    tracing::info!(
                                        tokens = %tokens,
                                        action = %prepared.action.action,
                                        "mouse gesture practice match"
                                    );
                                } else {
                                    if let Some(sink) = &release_sink {
                                        deliver_release(sink.as_ref(), foreground, visibility_revision, stroke_generation, stroke_sequence, &tokens, config.dir_mode, prepared.binding_idx, prepared.action, right_click_backend.as_ref());
                                    } else { send_event(WatchEvent::ExecuteAction(prepared.action)); }
                                }
                            } else if let Some((gesture_label, actions)) =
                                match_binding_actions(&db, &tokens, config.dir_mode)
                            {
                                if let Some((idx, action)) =
                                    selected_action(selected_binding_idx, &actions)
                                {
                                    let key = selection_key(&gesture_label, &tokens);
                                    if selection_state
                                        .selections
                                        .get(&key)
                                        .copied()
                                        .unwrap_or(usize::MAX)
                                        != idx
                                    {
                                        selection_state.selections.insert(key, idx);
                                        save_selection_state(GESTURES_STATE_FILE, &selection_state);
                                    }
                                    record_usage(
                                        GESTURES_USAGE_FILE,
                                        GestureUsageEntry {
                                            timestamp: Local::now().timestamp(),
                                            gesture_label: gesture_label.clone(),
                                            tokens: tokens.clone(),
                                            dir_mode: config.dir_mode,
                                            binding_idx: idx,
                                        },
                                    );
                                    if config.practice_mode {
                                        tracing::info!(
                                            tokens = %tokens,
                                            action = %action.action,
                                            "mouse gesture practice match"
                                        );
                                    } else {
                                        if let Some(sink) = &release_sink {
                                            deliver_release(sink.as_ref(), foreground, visibility_revision, stroke_generation, stroke_sequence, &tokens, config.dir_mode, idx, action, right_click_backend.as_ref());
                                        } else { send_event(WatchEvent::ExecuteAction(action)); }
                                    }
                                }
                            } else {
                                if config.practice_mode {
                                    let suggestion = cached_candidates
                                        .first()
                                        .map(|candidate| candidate.gesture_label.as_str())
                                        .unwrap_or("none");
                                    tracing::info!(
                                        tokens = %tokens,
                                        suggestion = suggestion,
                                        "mouse gesture practice miss"
                                    );
                                }
                                match release_fallback_outcome(
                                    false,
                                    true,
                                    config.no_match_behavior,
                                ) {
                                    ReleaseFallbackOutcome::DoNothing => {}
                                    ReleaseFallbackOutcome::PassThroughClick => {
                                        right_click_backend.send_right_click();
                                    }
                                    ReleaseFallbackOutcome::ShowNoMatchHint => {
                                        hint_overlay.update("No match", cursor_pos);
                                    }
                                }
                            }
                        } else if matches!(
                            release_fallback_outcome(true, moved_enough, config.no_match_behavior),
                            ReleaseFallbackOutcome::PassThroughClick
                        ) {
                            // No tokens => normal right click
                            right_click_backend.send_right_click();
                        }

                        // Always clear visuals on release
                        trail_overlay.clear();
                        hint_overlay.reset();

                        // Reset state
                        active = false;
                        exceeded_deadzone = false;
                        tracker.reset();
                        selected_binding_idx = 0;
                        pending_selection_idx = None;
                        cached_tokens.clear();
                        cached_actions_tokens.clear();
                        cached_actions.clear();
                        cached_candidates.clear();
                        exact_selection_key = None;
                        exact_binding_count = 0;
                        cheat_sheet_visible = false;
                        #[cfg(windows)]
                        hook_dispatch().set_active(false);
                    }
                }

                HookEvent::SelectBinding(idx) => {
                    if active {
                        pending_selection_idx = Some(idx);
                        let binding_len = if exact_binding_count > 0 {
                            exact_binding_count
                        } else {
                            cached_actions.len()
                        };
                        if binding_len > 0 {
                            selected_binding_idx = idx.min(binding_len.saturating_sub(1));
                            pending_selection_idx = None;

                            if let Some(key) = exact_selection_key.as_ref()
                                && exact_binding_count > 0
                            {
                                let stored_idx = selected_binding_idx % exact_binding_count;
                                if selection_state
                                    .selections
                                    .get(key)
                                    .copied()
                                    .unwrap_or(usize::MAX)
                                    != stored_idx
                                {
                                    selection_state.selections.insert(key.clone(), stored_idx);
                                    save_selection_state(GESTURES_STATE_FILE, &selection_state);
                                }
                            }

                            if let Some(pos) = cursor_provider.cursor_position()
                                && let Some(text) = format_hint_text(
                                    &cached_tokens,
                                    &cached_candidates,
                                    selected_binding_idx,
                                    config.no_match_behavior,
                                    config.wheel_cycle_gate,
                                )
                            {
                                hint_overlay.update(&text, pos);
                            }
                        }
                    }
                }
                HookEvent::CycleNext | HookEvent::CyclePrev => {
                    let allow_cycle =
                        should_allow_wheel_cycle(config.wheel_cycle_gate, exceeded_deadzone);
                    if active && allow_cycle && !cached_actions.is_empty() {
                        let len = cached_actions.len();
                        match event {
                            HookEvent::CycleNext if len > 1 => {
                                selected_binding_idx = (selected_binding_idx + 1) % len;
                            }
                            HookEvent::CyclePrev if len > 1 => {
                                selected_binding_idx = (selected_binding_idx + len - 1) % len;
                            }
                            _ => {}
                        }

                        if let Some(key) = exact_selection_key.as_ref()
                            && exact_binding_count > 0
                        {
                            let stored_idx = selected_binding_idx % exact_binding_count;
                            if selection_state
                                .selections
                                .get(key)
                                .copied()
                                .unwrap_or(usize::MAX)
                                != stored_idx
                            {
                                selection_state.selections.insert(key.clone(), stored_idx);
                                save_selection_state(GESTURES_STATE_FILE, &selection_state);
                            }
                        }

                        if let Some(pos) = cursor_provider.cursor_position()
                            && let Some(text) = format_hint_text(
                                &cached_tokens,
                                &cached_candidates,
                                selected_binding_idx,
                                config.no_match_behavior,
                                config.wheel_cycle_gate,
                            )
                        {
                            hint_overlay.update(&text, pos);
                        }
                    }
                }

                HookEvent::Cancel => {
                    if active {
                        if cancel_should_pass_through(config.cancel_behavior) {
                            right_click_backend.send_right_click();
                        }
                        trail_overlay.clear();
                        hint_overlay.reset();
                        active = false;
                        exceeded_deadzone = false;
                        tracker.reset();
                        selected_binding_idx = 0;
                        pending_selection_idx = None;
                        cached_tokens.clear();
                        cached_actions_tokens.clear();
                        cached_actions.clear();
                        cached_candidates.clear();
                        exact_selection_key = None;
                        exact_binding_count = 0;
                        cheat_sheet_visible = false;
                        #[cfg(windows)]
                        {
                            hook_dispatch().set_tracking(false);
                            hook_dispatch().set_active(false);
                        }
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if active && last_trail.elapsed() >= poll_interval {
            if let Some(pos) = cursor_provider.cursor_position() {
                let dx = pos.0 - start_pos.0;
                let dy = pos.1 - start_pos.1;
                let dist_sq = dx * dx + dy * dy;
                if crossed_deadzone(exceeded_deadzone, dist_sq, config.deadzone_px) {
                    exceeded_deadzone = true;
                    #[cfg(windows)]
                    hook_dispatch().set_tracking(true);
                    if cheat_sheet_visible {
                        hint_overlay.update("", pos);
                        cheat_sheet_visible = false;
                    }
                }

                trail_overlay.update_position(pos);

                if !exceeded_deadzone
                    && cached_tokens.is_empty()
                    && !cheat_sheet_visible
                    && start_time.elapsed() >= CHEATSHEET_DELAY
                    && let Some(text) = format_cheatsheet_text(&db, CHEATSHEET_MAX_GESTURES)
                {
                    hint_overlay.update(&text, pos);
                    cheat_sheet_visible = true;
                }

                if last_recognition.elapsed() >= recognition_interval {
                    let ms = start_time.elapsed().as_millis() as u64;
                    let _ = tracker.feed_point(pos, ms);
                    let mut tokens = tracker.tokens_string();
                    if tokens.is_empty() {
                        let dx = pos.0 - start_pos.0;
                        let dy = pos.1 - start_pos.1;
                        if dx * dx + dy * dy >= config.threshold_px * config.threshold_px
                            && let Some(token) = token_from_delta(dx, dy, config.dir_mode)
                        {
                            tokens = token.to_string();
                        }
                    }
                    if should_recompute_candidates(&tokens, &cached_tokens) {
                        cached_tokens = tokens.to_string();
                        selected_binding_idx = 0;
                        pending_selection_idx = None;
                        cached_candidates =
                            candidate_matches(&db, &tokens, config.dir_mode, MAX_HINT_CANDIDATES);
                        let exact_tokens =
                            exact_candidate_tokens(&cached_candidates).unwrap_or_default();
                        if !exact_tokens.is_empty() {
                            if exact_tokens != cached_actions_tokens {
                                cached_actions_tokens = exact_tokens;
                                if let Some((_gesture_label, actions)) = match_binding_actions(
                                    &db,
                                    &cached_actions_tokens,
                                    config.dir_mode,
                                ) {
                                    cached_actions = actions;
                                } else {
                                    cached_actions.clear();
                                    cached_actions_tokens.clear();
                                }
                            }
                        } else {
                            cached_actions_tokens.clear();
                            cached_actions.clear();
                        }
                        if !cached_actions_tokens.is_empty() && cached_actions.is_empty() {
                            if let Some((_gesture_label, actions)) =
                                match_binding_actions(&db, &cached_actions_tokens, config.dir_mode)
                            {
                                cached_actions = actions;
                            } else {
                                cached_actions.clear();
                                cached_actions_tokens.clear();
                            }
                        }
                    }

                    if let Some(candidate) = cached_candidates
                        .iter()
                        .find(|candidate| candidate.match_type == GestureMatchType::Exact)
                    {
                        let new_key = selection_key(&candidate.gesture_label, &candidate.tokens);
                        if exact_selection_key.as_deref() != Some(new_key.as_str()) {
                            selected_binding_idx = selection_state
                                .selections
                                .get(&new_key)
                                .copied()
                                .unwrap_or(0);
                        }
                        exact_selection_key = Some(new_key);
                        exact_binding_count = candidate.bindings.len();
                    } else {
                        exact_selection_key = None;
                        exact_binding_count = 0;
                    }

                    if let Some(pending_idx) = pending_selection_idx.take()
                        && !cached_actions.is_empty()
                    {
                        let len = cached_actions.len();
                        selected_binding_idx = pending_idx.min(len.saturating_sub(1));
                        if let Some(key) = exact_selection_key.as_ref()
                            && exact_binding_count > 0
                        {
                            let stored_idx = selected_binding_idx % exact_binding_count;
                            if selection_state
                                .selections
                                .get(key)
                                .copied()
                                .unwrap_or(usize::MAX)
                                != stored_idx
                            {
                                selection_state.selections.insert(key.clone(), stored_idx);
                                save_selection_state(GESTURES_STATE_FILE, &selection_state);
                            }
                        }
                    }

                    if let Some(text) = format_hint_text(
                        &tokens,
                        &cached_candidates,
                        selected_binding_idx,
                        config.no_match_behavior,
                        config.wheel_cycle_gate,
                    ) {
                        hint_overlay.update(&text, pos);
                        cheat_sheet_visible = false;
                    } else if !cheat_sheet_visible {
                        hint_overlay.update("", pos);
                    }
                    last_recognition = Instant::now();
                }
            }
            last_trail = Instant::now();
        }
    }
}

#[allow(dead_code)]
fn match_binding_action(
    db: &Option<SharedGestureDb>,
    tokens: &str,
    dir_mode: DirMode,
) -> Option<crate::actions::Action> {
    let db = db.as_ref()?;
    let guard = db.lock().ok()?;
    guard
        .match_binding_owned(tokens, dir_mode)
        .map(|(label, binding)| binding.to_action(&label))
}

fn match_binding_actions(
    db: &Option<SharedGestureDb>,
    tokens: &str,
    dir_mode: DirMode,
) -> Option<(String, Vec<crate::actions::Action>)> {
    let db = db.as_ref()?;
    let guard = db.lock().ok()?;
    let (gesture_label, bindings) = guard.match_bindings_owned(tokens, dir_mode)?;
    let actions = bindings
        .iter()
        .map(|binding| binding.to_action(&gesture_label))
        .collect::<Vec<_>>();
    Some((gesture_label, actions))
}

#[derive(Debug, Clone)]
struct PreparedReleaseExecution {
    gesture_label: String,
    binding_idx: usize,
    action: crate::actions::Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReleaseFallbackOutcome {
    DoNothing,
    PassThroughClick,
    ShowNoMatchHint,
}

fn should_recompute_candidates(tokens: &str, cached_tokens: &str) -> bool {
    tokens != cached_tokens
}

fn should_allow_wheel_cycle(gate: WheelCycleGate, exceeded_deadzone: bool) -> bool {
    match gate {
        WheelCycleGate::Deadzone => exceeded_deadzone,
        WheelCycleGate::Shift => true,
    }
}

fn crossed_deadzone(exceeded_deadzone: bool, dist_sq: f32, deadzone_px: f32) -> bool {
    !exceeded_deadzone && dist_sq >= deadzone_px * deadzone_px
}

fn exact_candidate<'a>(
    candidates: &'a [GestureCandidate],
    tokens: &str,
) -> Option<&'a GestureCandidate> {
    candidates.iter().find(|candidate| {
        candidate.match_type == GestureMatchType::Exact && candidate.tokens == tokens
    })
}

fn exact_candidate_tokens(candidates: &[GestureCandidate]) -> Option<String> {
    candidates
        .iter()
        .find(|candidate| candidate.match_type == GestureMatchType::Exact)
        .map(|candidate| candidate.tokens.clone())
}

fn selected_action(
    selected_binding_idx: usize,
    actions: &[crate::actions::Action],
) -> Option<(usize, crate::actions::Action)> {
    if actions.is_empty() {
        return None;
    }
    let idx = selected_binding_idx % actions.len();
    actions.get(idx).cloned().map(|action| (idx, action))
}

fn prepare_release_execution(
    tokens: &str,
    selected_binding_idx: usize,
    cached_actions_tokens: &str,
    cached_actions: &[crate::actions::Action],
    cached_candidates: &[GestureCandidate],
) -> Option<PreparedReleaseExecution> {
    if tokens.is_empty() || tokens != cached_actions_tokens {
        return None;
    }
    let (binding_idx, action) = selected_action(selected_binding_idx, cached_actions)?;
    let gesture_label = exact_candidate(cached_candidates, tokens)?
        .gesture_label
        .clone();
    Some(PreparedReleaseExecution {
        gesture_label,
        binding_idx,
        action,
    })
}

fn release_fallback_outcome(
    tokens_empty: bool,
    moved_enough: bool,
    no_match_behavior: NoMatchBehavior,
) -> ReleaseFallbackOutcome {
    if tokens_empty && !moved_enough {
        return ReleaseFallbackOutcome::PassThroughClick;
    }
    match no_match_behavior {
        NoMatchBehavior::DoNothing => ReleaseFallbackOutcome::DoNothing,
        NoMatchBehavior::PassThroughClick => ReleaseFallbackOutcome::PassThroughClick,
        NoMatchBehavior::ShowNoMatchHint => ReleaseFallbackOutcome::ShowNoMatchHint,
    }
}

fn cancel_should_pass_through(cancel_behavior: CancelBehavior) -> bool {
    cancel_behavior == CancelBehavior::PassThroughClick
}

const MAX_HINT_CANDIDATES: usize = 5;
const CHEATSHEET_MAX_GESTURES: usize = 5;
const CHEATSHEET_DELAY: Duration = Duration::from_millis(250);

#[allow(dead_code)]
fn best_match_name(
    db: &Option<SharedGestureDb>,
    tokens: &str,
    dir_mode: DirMode,
) -> Option<String> {
    let db = db.as_ref()?;
    let guard = db.lock().ok()?;
    guard
        .match_binding_owned(tokens, dir_mode)
        .map(|(label, binding)| format!("{}: {}", label, binding.label))
}

fn candidate_matches(
    db: &Option<SharedGestureDb>,
    tokens: &str,
    dir_mode: DirMode,
    limit: usize,
) -> Vec<GestureCandidate> {
    let db = match db.as_ref() {
        Some(db) => db,
        None => return Vec::new(),
    };
    let guard = match db.lock() {
        Ok(guard) => guard,
        Err(_) => return Vec::new(),
    };
    let mut candidates = guard.candidate_matches(tokens, dir_mode);
    candidates.truncate(limit);
    candidates
}

fn format_hint_text(
    tokens: &str,
    candidates: &[GestureCandidate],
    selected_binding_idx: usize,
    no_match_behavior: NoMatchBehavior,
    wheel_cycle_gate: WheelCycleGate,
) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }

    let mut lines = Vec::new();
    let exact_candidate = candidates
        .iter()
        .find(|candidate| candidate.match_type == GestureMatchType::Exact);
    if let Some(candidate) = exact_candidate {
        let bindings = &candidate.bindings;
        let binding_count = bindings.len();
        let selected_idx = if binding_count == 0 {
            0
        } else {
            selected_binding_idx % binding_count
        };
        let binding_label = bindings
            .get(selected_idx)
            .map(|binding| binding.label.as_str())
            .unwrap_or("No binding");
        let mut line = format!("{tokens} — {binding_label}");
        if binding_count > 1 {
            line.push_str(&format!(" ({}/{})", selected_idx + 1, binding_count));
        }
        line.push_str(" [exact]");
        lines.push(line);

        if binding_count > 1 {
            for (idx, binding) in bindings.iter().enumerate() {
                lines.push(format!("{}) {}", idx + 1, binding.label));
            }
        }
    } else if no_match_behavior == NoMatchBehavior::ShowNoMatchHint {
        lines.push(format!("{tokens} — No match"));
    } else {
        lines.push(tokens.to_string());
    }

    if exact_candidate.is_none()
        && let Some(candidate) = candidates.first()
    {
        lines.push(format!(
            "Closest: {} [{}]",
            candidate.gesture_label,
            match_type_label(candidate.match_type)
        ));
    }

    let cycle_hint = match wheel_cycle_gate {
        WheelCycleGate::Deadzone => "Wheel: cycle",
        WheelCycleGate::Shift => "Shift+Wheel: cycle",
    };
    lines.insert(
        1,
        format!("{cycle_hint} • 1-9: select • Release: run • Esc: cancel"),
    );
    Some(lines.join("\n"))
}

fn match_type_label(match_type: GestureMatchType) -> &'static str {
    match match_type {
        GestureMatchType::Exact => "exact",
        GestureMatchType::Prefix => "prefix",
        GestureMatchType::Fuzzy => "fuzzy",
    }
}

fn format_cheatsheet_text(db: &Option<SharedGestureDb>, limit: usize) -> Option<String> {
    let db = db.as_ref()?;
    let guard = db.lock().ok()?;
    let mut lines = Vec::new();
    lines.push("Cheat sheet".to_string());
    let mut count = 0;
    for gesture in guard.gestures.iter().filter(|gesture| gesture.enabled) {
        lines.push(format!("• {}", format_gesture_label(gesture)));
        count += 1;
        if count >= limit {
            break;
        }
    }
    if count == 0 {
        lines.push("No gestures configured".to_string());
    }
    Some(lines.join("\n"))
}

pub(crate) const GESTURES_STATE_FILE: &str = "mouse_gestures_state.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct GestureSelectionState {
    selections: HashMap<String, usize>,
    #[serde(skip, default = "default_true")]
    persistence_valid: bool,
}

impl Default for GestureSelectionState {
    fn default() -> Self {
        Self {
            selections: HashMap::new(),
            persistence_valid: true,
        }
    }
}

pub(crate) fn decode_selection_state(
    bytes: &[u8],
) -> Result<GestureSelectionState, serde_json::Error> {
    serde_json::from_slice(bytes)
}

fn load_selection_state_typed(
    path: &str,
) -> Result<
    crate::common::persistence::LoadState<GestureSelectionState>,
    crate::common::persistence::PersistenceError,
> {
    use crate::common::persistence::{LoadState, PersistenceError, read_bytes};

    match read_bytes(path)? {
        LoadState::Missing => Ok(LoadState::Missing),
        LoadState::Empty => Ok(LoadState::Empty),
        LoadState::Loaded(bytes) => decode_selection_state(&bytes)
            .map(LoadState::Loaded)
            .map_err(|source| PersistenceError::MalformedJson {
                path: path.into(),
                source,
            }),
    }
}

fn default_true() -> bool {
    true
}

fn selection_key(label: &str, tokens: &str) -> String {
    format!("{label}::{tokens}")
}

pub(crate) fn load_selection_state(path: &str) -> GestureSelectionState {
    match load_selection_state_typed(path) {
        Ok(crate::common::persistence::LoadState::Missing)
        | Ok(crate::common::persistence::LoadState::Empty) => GestureSelectionState::default(),
        Ok(crate::common::persistence::LoadState::Loaded(state)) => state,
        Err(error) => {
            tracing::error!(%error, "mouse gesture selection state is invalid; persistence disabled for this session");
            GestureSelectionState {
                persistence_valid: false,
                ..Default::default()
            }
        }
    }
}

fn save_selection_state(path: &str, state: &GestureSelectionState) {
    if !state.persistence_valid {
        tracing::error!(
            path,
            "mouse gesture selection state update skipped because the existing file is invalid"
        );
        return;
    }
    if let Err(error) = crate::common::persistence::load_json::<GestureSelectionState>(path) {
        tracing::error!(%error, "mouse gesture selection state update skipped because the current file is invalid");
        return;
    }
    if let Err(err) = crate::common::persistence::save_json_atomic_replaceable(path, state) {
        tracing::error!(?err, "failed to save mouse gesture selection state");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mouse_gestures::db::BindingEntry;

    fn action(label: &str) -> crate::actions::Action {
        crate::actions::Action {
            label: label.to_string(),
            desc: String::new(),
            action: format!("cmd:{label}"),
            args: None,
        }
    }

    fn binding(label: &str) -> BindingEntry {
        BindingEntry {
            label: label.to_string(),
            kind: Default::default(),
            action: format!("cmd:{label}"),
            args: None,
            enabled: true,
        }
    }

    struct ChannelClickSink(mpsc::SyncSender<ClickPressEvent>);

    impl ClickPressSink for ChannelClickSink {
        fn try_send(&self, event: ClickPressEvent) -> bool {
            self.0.try_send(event).is_ok()
        }
    }

    #[test]
    fn malformed_selection_state_disables_writes_and_preserves_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gesture-state.json");
        let invalid = b"not gesture state";
        std::fs::write(&path, invalid).unwrap();
        let state = load_selection_state(path.to_str().unwrap());
        assert!(!state.persistence_valid);
        save_selection_state(path.to_str().unwrap(), &state);
        assert_eq!(std::fs::read(path).unwrap(), invalid);
    }

    #[test]
    fn exact_match_release_uses_fast_path() {
        let candidates = vec![GestureCandidate {
            gesture_label: "Open".to_string(),
            tokens: "R".to_string(),
            bindings: vec![binding("One")],
            match_type: GestureMatchType::Exact,
            score: 1.0,
        }];
        let actions = vec![action("One")];

        let prepared = prepare_release_execution("R", 0, "R", &actions, &candidates)
            .expect("exact gesture should be executable on release");

        assert_eq!(prepared.gesture_label, "Open");
        assert_eq!(prepared.binding_idx, 0);
        assert_eq!(prepared.action.label, "One");
    }

    #[test]
    fn multi_binding_selection_idx_is_respected() {
        let candidates = vec![GestureCandidate {
            gesture_label: "Tabs".to_string(),
            tokens: "LR".to_string(),
            bindings: vec![binding("One"), binding("Two"), binding("Three")],
            match_type: GestureMatchType::Exact,
            score: 1.0,
        }];
        let actions = vec![action("One"), action("Two"), action("Three")];

        let prepared = prepare_release_execution("LR", 5, "LR", &actions, &candidates)
            .expect("should resolve with modulo indexing");

        assert_eq!(prepared.binding_idx, 2);
        assert_eq!(prepared.action.label, "Three");
    }

    #[test]
    fn no_match_and_cancel_behaviors_are_unchanged() {
        assert_eq!(
            release_fallback_outcome(false, true, NoMatchBehavior::DoNothing),
            ReleaseFallbackOutcome::DoNothing
        );
        assert_eq!(
            release_fallback_outcome(false, true, NoMatchBehavior::PassThroughClick),
            ReleaseFallbackOutcome::PassThroughClick
        );
        assert_eq!(
            release_fallback_outcome(false, true, NoMatchBehavior::ShowNoMatchHint),
            ReleaseFallbackOutcome::ShowNoMatchHint
        );
        assert_eq!(
            release_fallback_outcome(true, false, NoMatchBehavior::DoNothing),
            ReleaseFallbackOutcome::PassThroughClick
        );
        assert_eq!(
            release_fallback_outcome(true, true, NoMatchBehavior::DoNothing),
            ReleaseFallbackOutcome::DoNothing
        );
        assert!(cancel_should_pass_through(CancelBehavior::PassThroughClick));
        assert!(!cancel_should_pass_through(CancelBehavior::DoNothing));
    }

    #[test]
    fn deadzone_and_wheel_gate_semantics_are_unchanged() {
        assert!(!crossed_deadzone(false, 80.0, 10.0));
        assert!(crossed_deadzone(false, 100.0, 10.0));
        assert!(!crossed_deadzone(true, 1000.0, 10.0));

        assert!(!should_allow_wheel_cycle(WheelCycleGate::Deadzone, false));
        assert!(should_allow_wheel_cycle(WheelCycleGate::Deadzone, true));
        assert!(should_allow_wheel_cycle(WheelCycleGate::Shift, false));
    }

    #[test]
    fn passive_click_observation_shares_the_gesture_hook_and_keeps_press_policy() {
        let (backend, handle) = MockHookBackend::new();
        let mut service = MouseGestureService::new_with_backend(Box::new(backend));
        let (event_tx, event_rx) = mpsc::sync_channel(1);
        let target = ClickObservationTarget::new(41, Arc::new(ChannelClickSink(event_tx)));
        let token = service
            .acquire_click_observation(target, Arc::new(AtomicBool::new(false)))
            .unwrap();

        assert!(!service.is_running());
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);

        let left_point = PhysicalPoint::new(-1700, 240);
        assert!(!handle.emit_physical_button_down(ClickButton::Left, left_point, false, false));
        let left = event_rx.try_recv().unwrap();
        assert_eq!(left.button, ClickButton::Left);
        assert_eq!(left.position, left_point);
        assert_eq!(left.generation, 41);

        let right_point = PhysicalPoint::new(80, -30);
        assert!(!handle.emit_physical_button_down(ClickButton::Right, right_point, false, false));
        // The observer queue is full, so the next visual event is dropped.
        // This never consumes or synthesizes a mouse action.
        assert!(!handle.emit_physical_button_down(
            ClickButton::Middle,
            PhysicalPoint::new(9, 10),
            false,
            false
        ));
        let right = event_rx.try_recv().unwrap();
        assert_eq!(right.button, ClickButton::Right);
        assert_eq!(right.position, right_point);
        assert!(event_rx.try_recv().is_err());
        assert!(!handle.emit_physical_button_down(
            ClickButton::Left,
            PhysicalPoint::new(1, 2),
            true,
            false
        ));
        assert!(!handle.emit_physical_button_down(
            ClickButton::Left,
            PhysicalPoint::new(1, 2),
            false,
            true
        ));
        assert!(event_rx.try_recv().is_err());

        service.start();
        assert!(service.is_running());
        assert_eq!(
            handle.install_count(),
            1,
            "gesture mode reuses the click hook"
        );
        assert!(handle.emit_physical_button_down(ClickButton::Right, right_point, false, false));
        let right = event_rx.try_recv().unwrap();
        assert_eq!(right.position, right_point);
        assert_eq!(right.button, ClickButton::Right);

        let mut config = service.config.clone();
        config.debug_logging = true;
        service.update_config(config);
        service.update_db(None);
        assert!(service.is_running());
        assert_eq!(handle.install_count(), 1, "restarts retain the shared hook");
        assert!(!handle.emit_physical_button_down(
            ClickButton::Middle,
            PhysicalPoint::new(-5, -6),
            false,
            false
        ));
        assert_eq!(event_rx.try_recv().unwrap().button, ClickButton::Middle);

        let suppression = service.acquire_runtime_suppression();
        assert!(!service.is_running());
        assert!(!handle.emit_physical_button_down(ClickButton::Right, right_point, false, false));
        assert_eq!(event_rx.try_recv().unwrap().position, right_point);
        assert!(service.release_runtime_suppression(suppression));
        assert!(service.is_running());

        assert!(service.release_click_observation(token));
        assert_eq!(
            handle.uninstall_count(),
            0,
            "gesture consumer keeps the hook"
        );
        assert!(handle.emit_physical_button_down(ClickButton::Right, right_point, false, false));
        assert!(event_rx.try_recv().is_err());
        service.stop();
        assert_eq!(handle.uninstall_count(), 1);
    }

    #[test]
    fn passive_click_lease_survives_gesture_stop_and_releases_the_last_hook_consumer() {
        let (backend, handle) = MockHookBackend::new();
        let mut service = MouseGestureService::new_with_backend(Box::new(backend));
        let (event_tx, event_rx) = mpsc::sync_channel(4);
        let token = service
            .acquire_click_observation(
                ClickObservationTarget::new(9, Arc::new(ChannelClickSink(event_tx))),
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        service.start();
        service.stop();
        service.start();
        service.stop_gesture_checked().unwrap();

        assert!(!service.is_running());
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);
        assert!(!handle.emit_physical_button_down(
            ClickButton::Middle,
            PhysicalPoint::new(-12, 34),
            false,
            false
        ));
        let click = event_rx.try_recv().unwrap();
        assert_eq!(click.position, PhysicalPoint::new(-12, 34));
        assert_eq!(click.generation, 9);

        assert!(service.release_click_observation(token));
        assert_eq!(handle.uninstall_count(), 1);
        assert!(!handle.emit_physical_button_down(
            ClickButton::Middle,
            PhysicalPoint::new(0, 0),
            false,
            false
        ));
        assert!(event_rx.try_recv().is_err());
    }

    #[test]
    fn click_observation_guard_drop_releases_without_changing_gesture_configuration() {
        let (backend, handle) = MockHookBackend::new();
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            backend,
        ))));
        let (event_tx, _event_rx) = mpsc::sync_channel(2);
        let guard = ClickObservationGuard::acquire(
            Arc::clone(&service),
            3,
            Arc::new(ChannelClickSink(event_tx)),
        )
        .unwrap();

        assert!(!service.lock().unwrap().config.enabled);
        assert!(!service.lock().unwrap().is_running());
        assert_eq!(handle.install_count(), 1);
        drop(guard);

        assert!(!service.lock().unwrap().config.enabled);
        assert!(!service.lock().unwrap().is_running());
        assert_eq!(handle.uninstall_count(), 1);
    }

    #[test]
    fn deferred_click_release_cannot_remove_a_replacement_observer() {
        let (backend, handle) = MockHookBackend::new();
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            backend,
        ))));
        let (old_event_tx, _old_event_rx) = mpsc::sync_channel(2);
        let mut old_guard = ClickObservationGuard::acquire(
            Arc::clone(&service),
            3,
            Arc::new(ChannelClickSink(old_event_tx)),
        )
        .unwrap();
        let old_token = old_guard.token.unwrap();

        // Hold the service mutex while dropping the guard so its actual release
        // path must defer the token cleanup to its release worker.
        let mut service_lock = service.lock().unwrap();
        let (release_done_tx, release_done_rx) = mpsc::channel();
        old_guard.release_with_completion(Some(release_done_tx));
        assert!(old_guard.token.is_none());

        let (new_event_tx, new_event_rx) = mpsc::sync_channel(2);
        let new_retired = Arc::new(AtomicBool::new(false));
        let new_token = service_lock
            .acquire_click_observation(
                ClickObservationTarget::new(44, Arc::new(ChannelClickSink(new_event_tx))),
                Arc::clone(&new_retired),
            )
            .unwrap();
        let mut new_guard = ClickObservationGuard {
            service: Arc::clone(&service),
            token: Some(new_token),
            retired: new_retired,
        };

        assert!(
            !service_lock.release_click_observation(old_token),
            "a late release must not clear a replacement token"
        );
        drop(service_lock);

        let completion_timeout = Duration::from_secs(2);
        release_done_rx
            .recv_timeout(completion_timeout)
            .expect("the deferred old-token release should complete");
        let point = PhysicalPoint::new(-1400, 275);
        assert!(!handle.emit_physical_button_down(ClickButton::Middle, point, false, false));
        let event = new_event_rx.try_recv().unwrap();
        assert_eq!(event.position, point);
        assert_eq!(event.generation, 44);
        assert!(new_event_rx.try_recv().is_err());

        // The old release can signal before it drops the service mutex, so
        // releasing the replacement can also defer cleanup to its own worker.
        let (replacement_done_tx, replacement_done_rx) = mpsc::channel();
        new_guard.release_with_completion(Some(replacement_done_tx));
        replacement_done_rx
            .recv_timeout(completion_timeout)
            .expect("the replacement-token release should complete");
        assert_eq!(handle.uninstall_count(), 1);
    }

    #[test]
    fn hook_backends_without_passive_observation_report_unsupported() {
        struct GestureOnlyBackend {
            installed: bool,
        }

        impl HookBackend for GestureOnlyBackend {
            fn install(&mut self, _sender: Sender<HookEvent>) -> anyhow::Result<()> {
                self.installed = true;
                Ok(())
            }

            fn uninstall(&mut self) -> anyhow::Result<()> {
                self.installed = false;
                Ok(())
            }

            fn is_installed(&self) -> bool {
                self.installed
            }
        }

        let mut service = MouseGestureService::new_with_backend(Box::new(GestureOnlyBackend {
            installed: false,
        }));
        let (event_tx, _event_rx) = mpsc::sync_channel(1);
        let target = ClickObservationTarget::new(0, Arc::new(ChannelClickSink(event_tx)));
        let error = service
            .acquire_click_observation(target, Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert!(error.to_string().contains("not supported"));
        assert!(!service.backend.is_installed());
        service.start();
        assert!(service.is_running());
        service.stop();
    }

    #[test]
    fn suppression_guard_reuses_installed_hook_and_restores_enabled_service() {
        fn assert_send<T: Send>() {}
        assert_send::<GestureSuppressionGuard>();

        let (backend, handle) = MockHookBackend::new();
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            backend,
        ))));
        service.lock().unwrap().start();
        assert!(handle.emit(HookEvent::SelectBinding(0)));

        let first_guard = GestureSuppressionGuard::acquire(Arc::clone(&service));
        let second_guard = GestureSuppressionGuard::acquire(Arc::clone(&service));
        assert!(!service.lock().unwrap().is_running());
        assert!(!handle.emit(HookEvent::SelectBinding(0)));
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);
        drop(first_guard);
        assert!(!service.lock().unwrap().is_running());
        assert!(!handle.emit(HookEvent::SelectBinding(0)));
        drop(second_guard);

        assert!(service.lock().unwrap().is_running());
        assert!(handle.emit(HookEvent::SelectBinding(0)));
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);

        let guard = GestureSuppressionGuard::acquire(Arc::clone(&service));
        assert!(!service.lock().unwrap().is_running());
        service.lock().unwrap().stop();
        assert_eq!(handle.uninstall_count(), 1);
        drop(guard);
        assert!(!service.lock().unwrap().is_running());
        assert_eq!(handle.install_count(), 1);
        service.lock().unwrap().stop();
    }

    #[test]
    fn synchronous_suppression_release_restores_gestures_before_returning() {
        let (backend, handle) = MockHookBackend::new();
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            backend,
        ))));
        service.lock().unwrap().start();
        let mut guard = GestureSuppressionGuard::acquire(Arc::clone(&service));
        assert!(!service.lock().unwrap().is_running());

        // Capture teardown runs on its worker, so this acknowledgment can wait
        // for the service lock without blocking the GUI or a hook callback.
        guard.release_synchronously();

        assert!(service.lock().unwrap().is_running());
        assert!(handle.emit(HookEvent::SelectBinding(0)));
        service.lock().unwrap().stop();
    }

    #[test]
    fn checked_gesture_stop_reports_worker_join_failure() {
        let (backend, _) = MockHookBackend::new();
        let mut service = MouseGestureService::new_with_backend(Box::new(backend));
        let (stop_tx, _stop_rx) = mpsc::channel();
        service.worker = Some(WorkerHandle { stop_tx, join: thread::spawn(|| panic!("owned fake worker")) });
        assert!(service.stop_gesture_checked().unwrap_err().contains("panicked"));
        assert!(service.worker.is_none());
    }

    #[test]
    fn checked_capture_status_reports_hook_install_failure() {
        struct FailingHook;
        impl HookBackend for FailingHook {
            fn install(&mut self, _: Sender<HookEvent>) -> anyhow::Result<()> { Err(anyhow!("owned fake install failure")) }
            fn uninstall(&mut self) -> anyhow::Result<()> { Ok(()) }
            fn is_installed(&self) -> bool { false }
        }
        let mut service = MouseGestureService::new_with_backend(Box::new(FailingHook));
        service.start();
        assert!(service.gesture_capture_status().unwrap_err().contains("owned fake install failure"));
        service.stop_gesture_checked().unwrap();
    }

    #[test]
    fn passive_observer_requires_ready_live_hook_pump() {
        assert!(passive_hook_ready(true, false, false));
        assert!(!passive_hook_ready(false, false, false));
        assert!(!passive_hook_ready(true, true, false));
        assert!(!passive_hook_ready(true, false, true));
    }

    #[test]
    fn gpui_gesture_hook_does_not_capture_before_root_ready() {
        assert!(gesture_capture_ready(None));
        assert!(!gesture_capture_ready(Some(false)));
        assert!(gesture_capture_ready(Some(true)));
    }

    #[test]
    fn gesture_release_requires_the_original_foreground_and_visibility_revision() {
        let foreground = GestureForeground { hwnd: 1, process_id: 2, thread_id: 3 };
        let other = GestureForeground { hwnd: 4, ..foreground };
        let origin = (Some(foreground), Some(7));
        assert!(stroke_origin_current(origin, origin));
        assert!(!stroke_origin_current(origin, (Some(other), Some(7))));
        assert!(!stroke_origin_current(origin, (Some(foreground), Some(8))));
        assert!(!stroke_origin_current((None, None), (None, None)));
    }

    #[test]
    fn right_button_release_follows_the_original_down_decision() {
        assert!(!route_right_button(true, true, false, false));
        assert!(!route_right_button(false, true, true, false));
        assert!(route_right_button(true, true, true, false));
        assert!(route_right_button(false, false, false, true));
        assert!(!route_right_button(false, true, true, false));
    }

    #[cfg(windows)]
    #[test]
    fn captured_release_drain_is_bounded_and_observes_release() {
        let dispatch = HookDispatch::new();
        assert!(dispatch.wait_for_captured_release(Duration::ZERO));
        dispatch.captured_right_press.store(true, Ordering::Release);
        assert!(!dispatch.wait_for_captured_release(Duration::ZERO));
        dispatch.captured_right_press.store(false, Ordering::Release);
        dispatch.release_wake.notify_all();
        assert!(dispatch.wait_for_captured_release(Duration::ZERO));
    }

    #[test]
    fn legacy_hook_backend_is_uninstalled_during_suppression() {
        #[derive(Clone)]
        struct LegacyHookCounts {
            installs: Arc<AtomicUsize>,
            uninstalls: Arc<AtomicUsize>,
        }

        struct LegacyHookBackend {
            counts: LegacyHookCounts,
            installed: bool,
        }

        impl HookBackend for LegacyHookBackend {
            fn install(&mut self, _sender: Sender<HookEvent>) -> anyhow::Result<()> {
                self.counts.installs.fetch_add(1, Ordering::SeqCst);
                self.installed = true;
                Ok(())
            }

            fn uninstall(&mut self) -> anyhow::Result<()> {
                if self.installed {
                    self.counts.uninstalls.fetch_add(1, Ordering::SeqCst);
                }
                self.installed = false;
                Ok(())
            }

            fn is_installed(&self) -> bool {
                self.installed
            }
        }

        let counts = LegacyHookCounts {
            installs: Arc::new(AtomicUsize::new(0)),
            uninstalls: Arc::new(AtomicUsize::new(0)),
        };
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            LegacyHookBackend {
                counts: counts.clone(),
                installed: false,
            },
        ))));

        service.lock().unwrap().start();
        assert_eq!(counts.installs.load(Ordering::SeqCst), 1);
        assert_eq!(counts.uninstalls.load(Ordering::SeqCst), 0);

        let suppression = GestureSuppressionGuard::acquire(Arc::clone(&service));
        assert!(!service.lock().unwrap().is_running());
        assert_eq!(counts.uninstalls.load(Ordering::SeqCst), 1);
        assert!(!service.lock().unwrap().backend.is_installed());

        drop(suppression);
        assert!(service.lock().unwrap().is_running());
        assert!(service.lock().unwrap().backend.is_installed());
        assert_eq!(counts.installs.load(Ordering::SeqCst), 2);
        assert_eq!(counts.uninstalls.load(Ordering::SeqCst), 1);

        service.lock().unwrap().stop();
        assert_eq!(counts.uninstalls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn suppression_guard_drop_does_not_deadlock_when_service_is_locked() {
        let (backend, handle) = MockHookBackend::new();
        let service = Arc::new(Mutex::new(MouseGestureService::new_with_backend(Box::new(
            backend,
        ))));
        service.lock().unwrap().start();
        let guard = GestureSuppressionGuard::acquire(Arc::clone(&service));

        let service_lock = service.lock().unwrap();
        drop(guard);
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);
        drop(service_lock);

        let deadline = Instant::now() + Duration::from_secs(2);
        while !service.lock().unwrap().is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(service.lock().unwrap().is_running());
        assert_eq!(handle.install_count(), 1);
        assert_eq!(handle.uninstall_count(), 0);
        service.lock().unwrap().stop();
    }
}

#[cfg(windows)]
fn get_cursor_position() -> Option<(f32, f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point).is_ok() } {
        Some((point.x as f32, point.y as f32))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn get_cursor_position() -> Option<(f32, f32)> {
    None
}

#[cfg(windows)]
fn get_foreground_window_title() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (len + 1) as usize];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied == 0 {
        return None;
    }
    buffer.truncate(copied as usize);
    String::from_utf16(&buffer).ok()
}

#[cfg(windows)]
pub(crate) const MG_INJECT_TAG: usize = 0x004D_4749_4E4A; // "MG_INJ"

#[cfg(windows)]
fn send_right_click() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT,
        SendInput,
    };

    // Prevent the hook from consuming the injected click (and re-triggering itself)
    hook_dispatch().set_injecting(true);

    let down = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_RIGHTDOWN,
                time: 0,
                dwExtraInfo: MG_INJECT_TAG,
            },
        },
    };

    let up = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_RIGHTUP,
                time: 0,
                dwExtraInfo: MG_INJECT_TAG,
            },
        },
    };

    let _ = unsafe { SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32) };

    hook_dispatch().set_injecting(false);
}

#[cfg(not(windows))]
fn send_right_click() {}

#[cfg(windows)]
struct HookThread {
    thread_id: Option<u32>,
    ready: Option<Receiver<anyhow::Result<u32>>>,
    join: std::thread::JoinHandle<anyhow::Result<()>>,
    stopping: bool,
}

#[cfg(windows)]
#[derive(Default)]
pub struct DefaultHookBackend {
    hook_thread: Option<HookThread>,
}

#[cfg(windows)]
unsafe impl Send for DefaultHookBackend {}

#[cfg(windows)]
impl HookBackend for DefaultHookBackend {
    fn install(&mut self, sender: Sender<HookEvent>) -> anyhow::Result<()> {
        hook_dispatch().set_enabled(false);
        hook_dispatch().set_tracking(false);
        hook_dispatch().set_active(false);
        hook_dispatch().set_sender(Some(sender));
        self.ensure_hook_thread()
    }

    fn install_click_observation(&mut self, target: ClickObservationTarget) -> anyhow::Result<()> {
        hook_dispatch().set_click_observer(Some(target));
        if let Err(error) = self.ensure_hook_thread() {
            hook_dispatch().set_click_observer(None);
            return Err(error);
        }
        Ok(())
    }

    fn set_click_observation(
        &mut self,
        target: Option<ClickObservationTarget>,
    ) -> anyhow::Result<()> {
        if target.is_some() && !self.hook_thread.as_ref().is_some_and(|thread| {
            passive_hook_ready(thread.thread_id.is_some(), thread.stopping, thread.join.is_finished())
        }) {
            return Err(anyhow!("mouse hook pump is not ready for passive observation"));
        }
        hook_dispatch().set_click_observer(target);
        Ok(())
    }

    fn clear_gesture_consumer(&mut self) {
        hook_dispatch().set_enabled(false);
        hook_dispatch().set_tracking(false);
        hook_dispatch().set_active(false);
        hook_dispatch().set_sender(None);
    }

    fn uninstall(&mut self) -> anyhow::Result<()> {
        self.uninstall_hook(false)
    }

    fn uninstall_checked(&mut self) -> anyhow::Result<()> {
        hook_dispatch().set_enabled(false);
        if !hook_dispatch().wait_for_captured_release(Duration::from_secs(2)) {
            tracing::warn!("captured right button remained held during shutdown; retiring the hook without synthesizing input");
        }
        self.uninstall_hook(true)
    }

    fn is_installed(&self) -> bool {
        self.hook_thread.is_some()
    }

    fn set_enabled(&mut self, enabled: bool) {
        hook_dispatch().set_enabled(enabled);
        if !enabled {
            hook_dispatch().set_tracking(false);
            hook_dispatch().set_active(false);
        }
    }

    fn suspend_without_uninstall(&mut self) -> bool {
        self.set_enabled(false);
        self.is_installed()
    }
}

#[cfg(windows)]
impl DefaultHookBackend {
    fn uninstall_hook(&mut self, allow_held: bool) -> anyhow::Result<()> {
        // Stop dispatch first to avoid any new work while shutting down.
        hook_dispatch().set_enabled(false);
        hook_dispatch().set_tracking(false);
        hook_dispatch().set_active(false);
        if !allow_held && hook_dispatch().captured_right_press.load(Ordering::Acquire) {
            return Err(anyhow!("mouse gesture is waiting for its captured right-button release"));
        }
        hook_dispatch().set_sender(None);
        hook_dispatch().set_click_observer(None);

        if let Some(th) = self.hook_thread.as_mut() {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
            th.stopping = true;
            if th.thread_id.is_none() && let Some(ready) = th.ready.as_ref() {
                match ready.try_recv() {
                    Ok(Ok(thread_id)) => { th.thread_id = Some(thread_id); th.ready = None; }
                    Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => { th.ready = None; }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            if !th.join.is_finished() {
                let Some(thread_id) = th.thread_id else {
                    return Err(anyhow!("mouse hook thread has not completed startup; ownership retained"));
                };
                if let Err(error) = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) } {
                    if !th.join.is_finished() { return Err(anyhow!("could not post mouse hook shutdown: {error}; ownership retained")); }
                }
            }
            let Some(th) = self.hook_thread.take() else { unreachable!() };
            let result = th.join.join().map_err(|_| anyhow!("mouse hook pump panicked"));
            hook_dispatch().captured_right_press.store(false, Ordering::Release);
            result??;
        }

        hook_dispatch().captured_right_press.store(false, Ordering::Release);

        Ok(())
    }
    fn ensure_hook_thread(&mut self) -> anyhow::Result<()> {
        if self.hook_thread.is_some() {
            let thread = self.hook_thread.as_ref().unwrap();
            return if !thread.stopping && thread.thread_id.is_some() && !thread.join.is_finished() { Ok(()) }
                else { Err(anyhow!("previous mouse hook thread is not available; ownership retained")) };
        }

        use std::time::Duration;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, TranslateMessage,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
        };

        // Handshake so install() only returns once the hook thread is actually ready.
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<anyhow::Result<u32>>(1);

        let join = std::thread::spawn(move || {
            // Ensure the thread has a message queue.
            let mut msg = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            }

            let thread_id = unsafe { GetCurrentThreadId() };

            let hmodule = match unsafe { GetModuleHandleW(None) } {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!(e.to_string())));
                    return Err(anyhow!(e));
                }
            };

            let mouse_hook = match unsafe {
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), hmodule, 0)
            } {
                Ok(h) if !h.0.is_null() => h,
                Ok(_) => {
                    let _ = ready_tx.send(Err(anyhow!(windows::core::Error::from_win32())));
                    return Err(anyhow!("mouse hook installation returned a null handle"));
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!(e.to_string())));
                    return Err(anyhow!(e));
                }
            };

            let keyboard_hook = match unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), hmodule, 0)
            } {
                Ok(h) if !h.0.is_null() => h,
                Ok(_) => {
                    let _ = ready_tx.send(Err(anyhow!(windows::core::Error::from_win32())));
                    return unsafe { UnhookWindowsHookEx(mouse_hook) }.map_err(|error| anyhow!("mouse hook cleanup failed: {error}"));
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!(e)));
                    return unsafe { UnhookWindowsHookEx(mouse_hook) }.map_err(|error| anyhow!("mouse hook cleanup failed: {error}"));
                }
            };

            let _ = ready_tx.send(Ok(thread_id));

            // Message loop keeps WH_MOUSE_LL callbacks flowing.
            let mut failures = Vec::new();
            loop {
                let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                if r.0 == 0 {
                    // WM_QUIT
                    break;
                }
                if r.0 == -1 {
                    failures.push(format!("mouse hook message pump failed: {}", windows::core::Error::from_win32()));
                    break;
                }
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            if let Err(error) = unsafe { UnhookWindowsHookEx(mouse_hook) } { failures.push(format!("mouse hook uninstall failed: {error}")); }
            if let Err(error) = unsafe { UnhookWindowsHookEx(keyboard_hook) } { failures.push(format!("keyboard hook uninstall failed: {error}")); }
            if failures.is_empty() { Ok(()) } else { Err(anyhow!(failures.join("; "))) }
        });

        match ready_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(thread_id)) => {
                self.hook_thread = Some(HookThread { thread_id: Some(thread_id), ready: None, join, stopping: false });
                Ok(())
            }
            Ok(Err(error)) => {
                self.hook_thread = Some(HookThread { thread_id: None, ready: None, join, stopping: true });
                Err(error)
            }
            Err(error) => {
                self.hook_thread = Some(HookThread { thread_id: None, ready: Some(ready_rx), join, stopping: true });
                Err(anyhow!("hook thread did not signal readiness: {error}; ownership retained"))
            }
        }
    }
}

#[cfg(not(windows))]
#[derive(Default)]
pub struct DefaultHookBackend;

#[cfg(not(windows))]
impl HookBackend for DefaultHookBackend {
    fn install(&mut self, _sender: Sender<HookEvent>) -> anyhow::Result<()> {
        Err(anyhow!("mouse hooks are not supported on this platform"))
    }

    fn set_enabled(&mut self, _enabled: bool) {}

    fn install_click_observation(&mut self, _target: ClickObservationTarget) -> anyhow::Result<()> {
        Err(anyhow!(
            "passive click observation is not supported on this platform"
        ))
    }

    fn set_click_observation(
        &mut self,
        target: Option<ClickObservationTarget>,
    ) -> anyhow::Result<()> {
        if target.is_some() {
            Err(anyhow!(
                "passive click observation is not supported on this platform"
            ))
        } else {
            Ok(())
        }
    }

    fn uninstall(&mut self) -> anyhow::Result<()> {
        Ok(())
    }

    fn is_installed(&self) -> bool {
        false
    }
}

#[derive(Clone)]
pub struct MockHookBackend {
    state: Arc<MockHookState>,
}

#[derive(Default)]
struct MockHookState {
    install_count: AtomicUsize,
    uninstall_count: AtomicUsize,
    installed: AtomicBool,
    enabled: AtomicBool,
    sender: Mutex<Option<Sender<HookEvent>>>,
    click_observer: Mutex<Option<ClickObservationTarget>>,
}

impl MockHookBackend {
    pub fn new() -> (Self, MockHookHandle) {
        let state = Arc::new(MockHookState::default());
        (
            Self {
                state: Arc::clone(&state),
            },
            MockHookHandle { state },
        )
    }
}

impl HookBackend for MockHookBackend {
    fn install(&mut self, sender: Sender<HookEvent>) -> anyhow::Result<()> {
        if !self.state.installed.swap(true, Ordering::SeqCst) {
            self.state.install_count.fetch_add(1, Ordering::SeqCst);
        }
        let mut guard = self.state.sender.lock().map_err(|_| anyhow!("lock"))?;
        *guard = Some(sender);
        Ok(())
    }

    fn install_click_observation(&mut self, target: ClickObservationTarget) -> anyhow::Result<()> {
        if !self.state.installed.swap(true, Ordering::SeqCst) {
            self.state.install_count.fetch_add(1, Ordering::SeqCst);
        }
        *self
            .state
            .click_observer
            .lock()
            .map_err(|_| anyhow!("lock"))? = Some(target);
        Ok(())
    }

    fn set_click_observation(
        &mut self,
        target: Option<ClickObservationTarget>,
    ) -> anyhow::Result<()> {
        *self
            .state
            .click_observer
            .lock()
            .map_err(|_| anyhow!("lock"))? = target;
        Ok(())
    }

    fn clear_gesture_consumer(&mut self) {
        self.state.enabled.store(false, Ordering::SeqCst);
        if let Ok(mut sender) = self.state.sender.lock() {
            *sender = None;
        }
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.state.enabled.store(enabled, Ordering::SeqCst);
    }

    fn suspend_without_uninstall(&mut self) -> bool {
        self.set_enabled(false);
        self.is_installed()
    }

    fn uninstall(&mut self) -> anyhow::Result<()> {
        self.state.enabled.store(false, Ordering::SeqCst);
        if self.state.installed.swap(false, Ordering::SeqCst) {
            self.state.uninstall_count.fetch_add(1, Ordering::SeqCst);
        }
        let mut guard = self.state.sender.lock().map_err(|_| anyhow!("lock"))?;
        *guard = None;
        *self
            .state
            .click_observer
            .lock()
            .map_err(|_| anyhow!("lock"))? = None;
        Ok(())
    }

    fn is_installed(&self) -> bool {
        self.state.installed.load(Ordering::SeqCst)
    }
}

pub struct MockHookHandle {
    state: Arc<MockHookState>,
}

impl MockHookHandle {
    pub fn install_count(&self) -> usize {
        self.state.install_count.load(Ordering::SeqCst)
    }

    pub fn uninstall_count(&self) -> usize {
        self.state.uninstall_count.load(Ordering::SeqCst)
    }

    pub fn emit(&self, event: HookEvent) -> bool {
        if !self.state.enabled.load(Ordering::SeqCst) {
            return false;
        }
        match self.state.sender.lock() {
            Ok(guard) => guard
                .as_ref()
                .map(|sender| sender.send(event).is_ok())
                .unwrap_or(false),
            Err(_) => false,
        }
    }

    /// Simulate the passive observer and the original right-button gesture
    /// decision. `true` means the gesture hook keeps its existing consume path.
    pub fn emit_physical_button_down(
        &self,
        button: ClickButton,
        position: PhysicalPoint,
        injected: bool,
        tagged: bool,
    ) -> bool {
        if !injected && !tagged {
            let target = self
                .state
                .click_observer
                .try_lock()
                .ok()
                .and_then(|guard| guard.clone());
            if let Some(target) = target {
                target.offer(button, position);
            }
        }

        if self.state.enabled.load(Ordering::SeqCst)
            && !injected
            && !tagged
            && button == ClickButton::Right
        {
            if let Ok(guard) = self.state.sender.try_lock()
                && let Some(sender) = guard.as_ref()
            {
                let _ = sender.send(HookEvent::RButtonDown(None, None, None, None));
            }
            true
        } else {
            false
        }
    }
}

#[cfg(windows)]
struct HookDispatch {
    enabled: AtomicBool,
    tracking: AtomicBool,
    injecting: AtomicBool,
    active: AtomicBool,
    wheel_gate: AtomicUsize,
    ignore_window_titles: Mutex<Vec<String>>,
    sender: Mutex<Option<Sender<HookEvent>>>,
    click_observer: Mutex<Option<ClickObservationTarget>>,
    captured_right_press: AtomicBool,
    release_wait: Mutex<()>,
    release_wake: std::sync::Condvar,
}

#[cfg(windows)]
impl HookDispatch {
    fn new() -> Self {
        Self { enabled: AtomicBool::new(false), tracking: AtomicBool::new(false), injecting: AtomicBool::new(false), active: AtomicBool::new(false), wheel_gate: AtomicUsize::new(WheelCycleGate::Deadzone.as_usize()), ignore_window_titles: Mutex::new(Vec::new()), sender: Mutex::new(None), click_observer: Mutex::new(None), captured_right_press: AtomicBool::new(false), release_wait: Mutex::new(()), release_wake: std::sync::Condvar::new() }
    }
    fn wait_for_captured_release(&self, timeout: Duration) -> bool {
        if !self.captured_right_press.load(Ordering::Acquire) { return true; }
        if let Ok(guard) = self.release_wait.lock() {
            drop(self.release_wake.wait_timeout_while(guard, timeout, |_| self.captured_right_press.load(Ordering::Acquire)));
        }
        !self.captured_right_press.load(Ordering::Acquire)
    }
    fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    fn set_tracking(&self, tracking: bool) {
        self.tracking.store(tracking, Ordering::Release);
    }

    fn is_tracking(&self) -> bool {
        self.tracking.load(Ordering::Acquire)
    }

    fn set_injecting(&self, injecting: bool) {
        self.injecting.store(injecting, Ordering::Release);
    }

    fn is_injecting(&self) -> bool {
        self.injecting.load(Ordering::Acquire)
    }

    fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn set_wheel_gate(&self, gate: WheelCycleGate) {
        self.wheel_gate.store(gate.as_usize(), Ordering::Release);
    }

    fn wheel_gate(&self) -> WheelCycleGate {
        WheelCycleGate::from_usize(self.wheel_gate.load(Ordering::Acquire))
    }

    fn set_ignore_window_titles(&self, titles: Vec<String>) {
        if let Ok(mut guard) = self.ignore_window_titles.lock() {
            *guard = titles;
        }
    }

    fn should_ignore_window_title(&self, title: &str) -> bool {
        if let Ok(guard) = self.ignore_window_titles.lock() {
            should_ignore_window_title(&guard, title)
        } else {
            false
        }
    }

    fn set_sender(&self, sender: Option<Sender<HookEvent>>) {
        if let Ok(mut guard) = self.sender.lock() {
            *guard = sender;
        }
    }

    fn set_click_observer(&self, target: Option<ClickObservationTarget>) {
        if let Ok(mut guard) = self.click_observer.lock() {
            *guard = target;
        }
    }

    fn observe_click(&self, button: ClickButton, position: PhysicalPoint) {
        let target = self
            .click_observer
            .try_lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(target) = target {
            target.offer(button, position);
        }
    }
}

#[cfg(windows)]
static HOOK_DISPATCH: OnceCell<HookDispatch> = OnceCell::new();
static GESTURE_VISIBILITY_REVISION: OnceCell<Arc<AtomicU64>> = OnceCell::new();
static GESTURE_VISIBILITY_ACTIVE: OnceCell<Arc<AtomicBool>> = OnceCell::new();
static GESTURE_DATABASE_GENERATION: OnceCell<Arc<AtomicU64>> = OnceCell::new();
static GESTURE_STROKE_SEQUENCE: OnceCell<Arc<AtomicU64>> = OnceCell::new();

pub fn install_gesture_visibility_revision(revision: Arc<AtomicU64>, active: Arc<AtomicBool>) -> Result<(), String> {
    if let Some(current) = GESTURE_VISIBILITY_REVISION.get() {
        return if Arc::ptr_eq(current, &revision) && GESTURE_VISIBILITY_ACTIVE.get().is_some_and(|existing| Arc::ptr_eq(existing, &active)) { Ok(()) } else { Err("Mouse Gestures visibility owner changed".into()) };
    }
    GESTURE_VISIBILITY_ACTIVE.set(active).map_err(|_| "Mouse Gestures visibility owner already installed".to_owned())?;
    GESTURE_VISIBILITY_REVISION.set(revision).map_err(|_| "Mouse Gestures visibility owner already installed".to_owned())
}

pub fn gesture_database_generation() -> Arc<AtomicU64> {
    GESTURE_DATABASE_GENERATION.get_or_init(|| Arc::new(AtomicU64::new(1))).clone()
}

pub fn gesture_stroke_sequence() -> Arc<AtomicU64> {
    GESTURE_STROKE_SEQUENCE.get_or_init(|| Arc::new(AtomicU64::new(0))).clone()
}

#[cfg(windows)]
fn hook_dispatch() -> &'static HookDispatch {
    HOOK_DISPATCH.get_or_init(HookDispatch::new)
}

/// Read-only indication that the global gesture hook currently owns the
/// pointer sequence. UI keyboard navigation must not compete with an active
/// gesture; this accessor does not start or reconfigure the hook.
pub(crate) fn gesture_capture_active() -> bool {
    #[cfg(windows)]
    {
        hook_dispatch().is_active()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
unsafe extern "system" fn mouse_hook_proc(
    n_code: i32,
    w_param: windows::Win32::Foundation::WPARAM,
    l_param: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
        WM_RBUTTONUP,
    };

    use windows::Win32::UI::WindowsAndMessaging::MSLLHOOKSTRUCT;

    if n_code == HC_ACTION as i32 {
        let msg = w_param.0 as u32;
        let dispatch = hook_dispatch();

        let click_button = match msg {
            WM_LBUTTONDOWN => Some(ClickButton::Left),
            WM_RBUTTONDOWN => Some(ClickButton::Right),
            WM_MBUTTONDOWN => Some(ClickButton::Middle),
            _ => None,
        };
        if let Some(button) = click_button {
            // Observation is passive and independent of gesture enablement.
            // Copy the physical edge and exact hook coordinates before gesture
            // policy can consume a right press. The sink uses try-send only.
            let info = unsafe { &*(l_param.0 as *const MSLLHOOKSTRUCT) };
            let injected_flagged = (info.flags & 0x1) != 0 || (info.flags & 0x2) != 0;
            let injected_tagged = info.dwExtraInfo == MG_INJECT_TAG;
            if !dispatch.is_injecting() && !injected_flagged && !injected_tagged {
                dispatch.observe_click(button, PhysicalPoint::new(info.pt.x, info.pt.y));
            }
        }

        let is_gesture_message = msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP || msg == WM_MOUSEWHEEL;
        let physical = if is_gesture_message {
            let info = unsafe { &*(l_param.0 as *const MSLLHOOKSTRUCT) };
            !dispatch.is_injecting() && (info.flags & 0x3) == 0 && info.dwExtraInfo != MG_INJECT_TAG
        } else { false };
        let paired_up = physical && msg == WM_RBUTTONUP && dispatch.captured_right_press.swap(false, Ordering::AcqRel);
        if paired_up { dispatch.release_wake.notify_all(); }
        let capture_new = dispatch.enabled.load(Ordering::Acquire) && gesture_root_ready();
        if physical && (((msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP)
            && route_right_button(msg == WM_RBUTTONDOWN, dispatch.enabled.load(Ordering::Acquire), gesture_root_ready(), paired_up))
            || (msg == WM_MOUSEWHEEL && capture_new && dispatch.captured_right_press.load(Ordering::Acquire))) {
            // If we're injecting (or the event is injected), do NOT consume it and do NOT forward to worker.
            let info = unsafe { &*(l_param.0 as *const MSLLHOOKSTRUCT) };

            // Flags: 0x1 = LLMHF_INJECTED, 0x2 = LLMHF_LOWER_IL_INJECTED
            let injected_flagged = (info.flags & 0x1) != 0 || (info.flags & 0x2) != 0;
            let injected_tagged = info.dwExtraInfo == MG_INJECT_TAG;

            if dispatch.is_injecting() || injected_flagged || injected_tagged {
                return unsafe {
                    CallNextHookEx(
                        windows::Win32::UI::WindowsAndMessaging::HHOOK(std::ptr::null_mut()),
                        n_code,
                        w_param,
                        l_param,
                    )
                };
            }

            if msg != WM_RBUTTONUP && let Some(title) = get_foreground_window_title()
                && dispatch.should_ignore_window_title(&title)
            {
                return unsafe {
                    CallNextHookEx(
                        windows::Win32::UI::WindowsAndMessaging::HHOOK(std::ptr::null_mut()),
                        n_code,
                        w_param,
                        l_param,
                    )
                };
            }

            // Only consume wheel events while a gesture is actively being tracked.
            if msg == WM_MOUSEWHEEL {
                let allow = match dispatch.wheel_gate() {
                    WheelCycleGate::Deadzone => dispatch.is_tracking(),
                    WheelCycleGate::Shift => {
                        use windows::Win32::UI::Input::KeyboardAndMouse::{
                            GetAsyncKeyState, VK_SHIFT,
                        };
                        let shift_down =
                            unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
                        dispatch.is_active() && shift_down
                    }
                };
                if !allow {
                    return unsafe {
                        CallNextHookEx(
                            windows::Win32::UI::WindowsAndMessaging::HHOOK(std::ptr::null_mut()),
                            n_code,
                            w_param,
                            l_param,
                        )
                    };
                }
            }

            let mut captured_down = false;
            if let Ok(guard) = dispatch.sender.try_lock()
                && let Some(sender) = guard.as_ref()
            {
                if msg == WM_RBUTTONDOWN {
                    // Wheel-cycling is only enabled after worker exceeds deadzone.
                    dispatch.set_tracking(false);
                    let generation = GESTURE_DATABASE_GENERATION.get().map(|generation| generation.load(Ordering::Acquire));
                    let sequence = GESTURE_STROKE_SEQUENCE.get().map(|sequence| sequence.fetch_add(1, Ordering::AcqRel).wrapping_add(1));
                    captured_down = sender.send(HookEvent::RButtonDown(generation, sequence, gesture_foreground(), gesture_visibility_revision())).is_ok();
                    if captured_down { dispatch.captured_right_press.store(true, Ordering::Release); }
                } else if msg == WM_RBUTTONUP {
                    dispatch.set_tracking(false);
                    let revision = gesture_visibility_revision();
                    let _ = sender.send(HookEvent::RButtonUp(gesture_foreground(), revision));
                } else if msg == WM_MOUSEWHEEL {
                    // mouseData high word contains signed wheel delta (WHEEL_DELTA multiples).
                    let delta = ((info.mouseData >> 16) & 0xFFFF) as i16;
                    if delta > 0 {
                        let _ = sender.send(HookEvent::CycleNext);
                    } else if delta < 0 {
                        let _ = sender.send(HookEvent::CyclePrev);
                    }
                }
            }

            // Consume while MG is enabled (RMB always, wheel only when tracking).
            if msg != WM_RBUTTONDOWN || captured_down { return windows::Win32::Foundation::LRESULT(1); }
        }
    }

    unsafe {
        CallNextHookEx(
            windows::Win32::UI::WindowsAndMessaging::HHOOK(std::ptr::null_mut()),
            n_code,
            w_param,
            l_param,
        )
    }
}

#[cfg(windows)]
unsafe extern "system" fn keyboard_hook_proc(
    n_code: i32,
    w_param: windows::Win32::Foundation::WPARAM,
    l_param: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_1, VK_2, VK_3, VK_4, VK_5, VK_6, VK_7, VK_8, VK_9, VK_ESCAPE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, KBDLLHOOKSTRUCT_FLAGS, WM_KEYDOWN,
        WM_SYSKEYDOWN,
    };

    if n_code == HC_ACTION as i32 {
        let msg = w_param.0 as u32;
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let info = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
            let injected = (info.flags & KBDLLHOOKSTRUCT_FLAGS(0x10)) != KBDLLHOOKSTRUCT_FLAGS(0);
            if !injected {
                let dispatch = hook_dispatch();
                if dispatch.enabled.load(Ordering::Acquire)
                    && gesture_root_ready()
                    && dispatch.is_active()
                    && let Ok(guard) = dispatch.sender.try_lock()
                    && let Some(sender) = guard.as_ref()
                {
                    if info.vkCode == VK_ESCAPE.0 as u32 {
                        let _ = sender.send(HookEvent::Cancel);
                        return windows::Win32::Foundation::LRESULT(1);
                    }
                    let selection = match info.vkCode {
                        code if code == VK_1.0 as u32 => Some(0),
                        code if code == VK_2.0 as u32 => Some(1),
                        code if code == VK_3.0 as u32 => Some(2),
                        code if code == VK_4.0 as u32 => Some(3),
                        code if code == VK_5.0 as u32 => Some(4),
                        code if code == VK_6.0 as u32 => Some(5),
                        code if code == VK_7.0 as u32 => Some(6),
                        code if code == VK_8.0 as u32 => Some(7),
                        code if code == VK_9.0 as u32 => Some(8),
                        _ => None,
                    };
                    if let Some(idx) = selection {
                        let _ = sender.send(HookEvent::SelectBinding(idx));
                        return windows::Win32::Foundation::LRESULT(1);
                    }
                }
            }
        }
    }

    unsafe {
        CallNextHookEx(
            windows::Win32::UI::WindowsAndMessaging::HHOOK(std::ptr::null_mut()),
            n_code,
            w_param,
            l_param,
        )
    }
}
