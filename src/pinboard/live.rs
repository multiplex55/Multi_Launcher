//! Bounded window-content capture sessions and their latest completed frame.
//!
//! The pinboard owns the immutable RGBA leases. Each live session owns a
//! source-bound worker, while its shared frame slot is the only publication
//! path used by future pin-window callbacks.

use super::{ImageBudgetReservation, PinImageHandle};
use crate::activity::{
    ActivityCenter, ActivityDiagnostic, ActivityIncarnation, ActivityOperation, ActivityOutcome,
    ActivityOwner, ActivityRetirement, ActivitySlot, ActivityTask,
};
use crate::pinboard::PinCaptureGeneration;
use crate::pinboard::source::{PinSourceBinding, PinSourceCrop};
use image::RgbaImage;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MIB: usize = 1024 * 1024;
const FRAME_POOL_BUFFERS: usize = 2;
const FRAME_INTERVAL: Duration = Duration::from_millis(34);
#[cfg(all(windows, feature = "dev-smoke-binaries"))]
const GENERATED_SMOKE_IDLE_POLL_INTERVAL: Duration = Duration::from_millis(100);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_GPU_BYTES: usize = 256 * MIB;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinLiveStatus {
    Live,
    Paused,
    TemporarilyUnavailable(String),
    SourceClosed,
    Cancelled,
    Error(String),
}

/// Child viewport repaint hook. The presenter supplies a notifier scoped to
/// one child pin; live publication never wakes the launcher root.
pub type PinLiveChildWake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct PinLiveFrameLease {
    pub sequence: u64,
    pub image: PinImageHandle,
    pub source_content_size: (u32, u32),
}

impl fmt::Debug for PinLiveFrameLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinLiveFrameLease")
            .field("sequence", &self.sequence)
            .field("dimensions", &self.image.pixels().dimensions())
            .field("source_content_size", &self.source_content_size)
            .finish()
    }
}

struct FrameSlotState {
    frame: Option<PinLiveFrameLease>,
    status: PinLiveStatus,
    cancelled: bool,
    retain_cancelled_frame: bool,
    publication_epoch: u64,
}

/// Stable, bounded latest-frame handoff. Publishing replaces the old lease;
/// consumers that still hold that lease remain charged until they drop it.
struct PinLiveFrameSlot {
    generation: PinCaptureGeneration,
    state: Mutex<FrameSlotState>,
    child_wake: Mutex<Option<PinLiveChildWake>>,
}

impl PinLiveFrameSlot {
    fn new(generation: PinCaptureGeneration) -> Self {
        Self {
            generation,
            child_wake: Mutex::new(None),
            state: Mutex::new(FrameSlotState {
                frame: None,
                status: PinLiveStatus::TemporarilyUnavailable(
                    "Waiting for the first source frame".into(),
                ),
                cancelled: false,
                retain_cancelled_frame: false,
                publication_epoch: 0,
            }),
        }
    }

    fn publish(
        &self,
        generation: PinCaptureGeneration,
        publication_epoch: u64,
        frame: PinLiveFrameLease,
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if generation != self.generation
            || state.cancelled
            || state.publication_epoch != publication_epoch
            || matches!(state.status, PinLiveStatus::Paused)
            || matches!(
                state.status,
                PinLiveStatus::SourceClosed | PinLiveStatus::Error(_)
            )
            || state
                .frame
                .as_ref()
                .is_some_and(|current| frame.sequence <= current.sequence)
        {
            return false;
        }
        state.frame = Some(frame);
        if !matches!(state.status, PinLiveStatus::Paused) {
            state.status = PinLiveStatus::Live;
        }
        drop(state);
        self.notify_child();
        true
    }

    fn current_frame(&self) -> Option<PinLiveFrameLease> {
        let state = self.state.lock().ok()?;
        // An Activity cancellation freezes the last published frame for the
        // still-open pin. Closing the pin still revokes the frame normally.
        (!state.cancelled || state.retain_cancelled_frame)
            .then(|| state.frame.clone())
            .flatten()
    }

    fn status(&self) -> PinLiveStatus {
        self.state
            .lock()
            .map(|state| state.status.clone())
            .unwrap_or_else(|_| PinLiveStatus::Error("live pin state is unavailable".into()))
    }

    fn set_status(&self, generation: PinCaptureGeneration, status: PinLiveStatus) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if generation != self.generation || state.cancelled {
            return false;
        }
        if is_terminal_status(&state.status) {
            return state.status == status;
        }
        if matches!(status, PinLiveStatus::Paused) != matches!(state.status, PinLiveStatus::Paused)
            || is_terminal_status(&status)
        {
            let Some(next_epoch) = state.publication_epoch.checked_add(1) else {
                state.status =
                    PinLiveStatus::Error("live frame publication epoch exhausted".into());
                return false;
            };
            state.publication_epoch = next_epoch;
        }
        let changed = state.status != status;
        state.status = status;
        drop(state);
        if changed {
            self.notify_child();
        }
        true
    }

    #[cfg(all(windows, feature = "dev-smoke-binaries"))]
    fn set_status_if_publication_epoch(
        &self,
        generation: PinCaptureGeneration,
        publication_epoch: u64,
        status: PinLiveStatus,
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if generation != self.generation
            || state.cancelled
            || state.publication_epoch != publication_epoch
            || matches!(state.status, PinLiveStatus::Paused)
            || is_terminal_status(&state.status)
            || is_terminal_status(&status)
        {
            return false;
        }
        let changed = state.status != status;
        state.status = status;
        drop(state);
        if changed {
            self.notify_child();
        }
        true
    }

    fn set_child_wake_notifier(&self, notifier: Option<PinLiveChildWake>) {
        if let Ok(mut child_wake) = self.child_wake.lock() {
            *child_wake = notifier;
        }
    }

    fn notify_child(&self) {
        let notifier = self
            .child_wake
            .lock()
            .ok()
            .and_then(|notifier| notifier.clone());
        if let Some(notifier) = notifier {
            notifier();
        }
    }

    fn publication_epoch(&self) -> u64 {
        self.state
            .lock()
            .map(|state| state.publication_epoch)
            .unwrap_or(u64::MAX)
    }

    fn cancel(&self, generation: PinCaptureGeneration) {
        if generation == self.generation
            && let Ok(mut state) = self.state.lock()
        {
            state.cancelled = true;
            state.retain_cancelled_frame = false;
        }
    }

    fn cancel_from_activity(&self, generation: PinCaptureGeneration) {
        let Ok(mut state) = self.state.lock() else { return; };
        if generation != self.generation || state.cancelled {
            return;
        }
        state.cancelled = true;
        state.retain_cancelled_frame = true;
        state.status = PinLiveStatus::Cancelled;
        drop(state);
        self.notify_child();
    }

    fn has_frame(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.frame.is_some() && !state.cancelled)
    }
}

fn is_terminal_status(status: &PinLiveStatus) -> bool {
    matches!(
        status,
        PinLiveStatus::SourceClosed | PinLiveStatus::Cancelled | PinLiveStatus::Error(_)
    )
}

#[derive(Default)]
struct WorkerFlags {
    cancelled: bool,
    paused: bool,
    activated: bool,
    frame_arrived: bool,
    source_closed: bool,
}

struct WorkerSignal {
    flags: Mutex<WorkerFlags>,
    frame_changed: Condvar,
    control_changed: Condvar,
}

impl WorkerSignal {
    fn new() -> Self {
        Self {
            flags: Mutex::new(WorkerFlags::default()),
            frame_changed: Condvar::new(),
            control_changed: Condvar::new(),
        }
    }

    fn notify_frame(&self) {
        if let Ok(mut flags) = self.flags.lock() {
            flags.frame_arrived = true;
            self.frame_changed.notify_one();
        }
    }

    fn notify_source_closed(&self) {
        if let Ok(mut flags) = self.flags.lock() {
            flags.source_closed = true;
            self.frame_changed.notify_all();
            self.control_changed.notify_all();
        }
    }

    fn cancel(&self) {
        if let Ok(mut flags) = self.flags.lock() {
            flags.cancelled = true;
            self.frame_changed.notify_all();
            self.control_changed.notify_all();
        }
    }

    fn set_paused(&self, paused: bool) -> bool {
        let Ok(mut flags) = self.flags.lock() else {
            return false;
        };
        if flags.cancelled || !flags.activated || flags.paused == paused {
            return false;
        }
        flags.paused = paused;
        self.frame_changed.notify_all();
        self.control_changed.notify_all();
        true
    }

    fn activate(&self) -> bool {
        let Ok(mut flags) = self.flags.lock() else {
            return false;
        };
        if flags.cancelled || flags.activated {
            return false;
        }
        flags.activated = true;
        // The native frame pool may already contain frames that arrived while
        // the pin was waiting for its creation transaction to restore the
        // launcher. Schedule one drain after activation so those buffered
        // frames do not have to produce another FrameArrived event.
        flags.frame_arrived = true;
        self.frame_changed.notify_all();
        self.control_changed.notify_all();
        true
    }

    fn snapshot(&self) -> WorkerFlagsSnapshot {
        self.flags
            .lock()
            .map(|flags| WorkerFlagsSnapshot {
                cancelled: flags.cancelled,
                paused: flags.paused,
                activated: flags.activated,
                frame_arrived: flags.frame_arrived,
                source_closed: flags.source_closed,
            })
            .unwrap_or(WorkerFlagsSnapshot {
                cancelled: true,
                paused: false,
                activated: false,
                frame_arrived: false,
                source_closed: false,
            })
    }

    fn wait_until_activated(&self) -> WorkerFlagsSnapshot {
        let Ok(flags) = self.flags.lock() else {
            return self.snapshot();
        };
        let result = self.control_changed.wait_while(flags, |flags| {
            !flags.cancelled && !flags.activated && !flags.source_closed
        });
        match result {
            Ok(flags) => WorkerFlagsSnapshot::from(&*flags),
            Err(_) => self.snapshot(),
        }
    }

    fn wait_while_paused(&self) -> WorkerFlagsSnapshot {
        let Ok(flags) = self.flags.lock() else {
            return self.snapshot();
        };
        let result = self.control_changed.wait_while(flags, |flags| {
            !flags.cancelled && flags.paused && !flags.source_closed
        });
        match result {
            Ok(flags) => WorkerFlagsSnapshot::from(&*flags),
            Err(_) => self.snapshot(),
        }
    }

    fn wait_for_frame_or_control(&self, timeout: Duration) -> WorkerFlagsSnapshot {
        let Ok(flags) = self.flags.lock() else {
            return self.snapshot();
        };
        let result = self
            .frame_changed
            .wait_timeout_while(flags, timeout, |flags| {
                !flags.cancelled && !flags.paused && !flags.frame_arrived && !flags.source_closed
            });
        match result {
            Ok((mut flags, _)) => {
                let snapshot = WorkerFlagsSnapshot::from(&*flags);
                flags.frame_arrived = false;
                snapshot
            }
            Err(_) => self.snapshot(),
        }
    }
}

#[derive(Clone, Copy)]
struct WorkerFlagsSnapshot {
    cancelled: bool,
    paused: bool,
    activated: bool,
    frame_arrived: bool,
    source_closed: bool,
}

impl From<&WorkerFlags> for WorkerFlagsSnapshot {
    fn from(flags: &WorkerFlags) -> Self {
        Self {
            cancelled: flags.cancelled,
            paused: flags.paused,
            activated: flags.activated,
            frame_arrived: flags.frame_arrived,
            source_closed: flags.source_closed,
        }
    }
}

/// Cloneable, generation-scoped access to a live pin's single frame slot and
/// controls. The capture session remains the sole worker owner; UI consumers
/// never retain an initial seed image or a second frame source.
#[derive(Clone)]
pub struct PinLiveFrameSource {
    generation: PinCaptureGeneration,
    slot: Arc<PinLiveFrameSlot>,
    signal: Arc<WorkerSignal>,
    worker_running: Arc<AtomicBool>,
}

impl PinLiveFrameSource {
    pub fn current_frame(&self) -> Option<PinLiveFrameLease> {
        self.slot.current_frame()
    }

    pub fn status(&self) -> PinLiveStatus {
        self.slot.status()
    }

    pub fn set_child_wake_notifier(&self, notifier: Option<PinLiveChildWake>) {
        self.slot.set_child_wake_notifier(notifier);
    }

    pub(crate) fn pause(&self) -> bool {
        if !self.worker_running.load(Ordering::Acquire)
            || is_terminal_status(&self.status())
            || !self.slot.has_frame()
        {
            return false;
        }
        let changed = self.signal.set_paused(true);
        changed && self.slot.set_status(self.generation, PinLiveStatus::Paused)
    }

    pub(crate) fn resume(&self) -> bool {
        if !self.worker_running.load(Ordering::Acquire)
            || is_terminal_status(&self.status())
            || !self.slot.has_frame()
        {
            return false;
        }
        let changed = self.signal.set_paused(false);
        changed && self.slot.set_status(self.generation, PinLiveStatus::Live)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.signal.snapshot().cancelled
    }
}

type LiveWorker = Box<
    dyn FnOnce(
            PinSourceBinding,
            PinCaptureGeneration,
            ImageBudgetReservation,
            Arc<SharedGpuBudget>,
            Arc<WorkerSignal>,
            Arc<PinLiveFrameSlot>,
            SyncSender<Result<(), String>>,
        ) -> Result<(), String>
        + Send,
>;

/// One source-bound live capture lifetime. The worker owns native objects and
/// stops publishing as soon as this session is cancelled or its pin closes.
pub(crate) struct PinLiveCaptureSession {
    binding: PinSourceBinding,
    source: PinLiveFrameSource,
    first_frame: Receiver<Result<(), String>>,
    first_frame_reported: bool,
    worker: Option<JoinHandle<()>>,
    activity: Option<ActivityTask>,
    join_retained: Arc<AtomicBool>,
}

impl fmt::Debug for PinLiveCaptureSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinLiveCaptureSession")
            .field("generation", &self.source.generation.get())
            .field("binding", &self.binding)
            .field("status", &self.source.status())
            .finish_non_exhaustive()
    }
}

impl PinLiveCaptureSession {
    fn spawn(
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
        activity_center: Option<ActivityCenter>,
        worker: LiveWorker,
    ) -> Result<Self, String> {
        let slot = Arc::new(PinLiveFrameSlot::new(generation));
        let signal = Arc::new(WorkerSignal::new());
        let worker_running = Arc::new(AtomicBool::new(true));
        let (first_frame_tx, first_frame) = mpsc::sync_channel(1);
        let activity = activity_center.and_then(|center| {
            center.start(
                ActivityOwner::LivePin,
                ActivitySlot::LiveCapture,
                ActivityIncarnation::new(generation.get()),
                ActivityOperation::CaptureLivePin,
            )
        });
        if let Some(activity) = &activity {
            let cancel_signal = Arc::downgrade(&signal);
            let cancel_slot = Arc::downgrade(&slot);
            activity.set_cancel_handler(move || {
                if let Some(signal) = cancel_signal.upgrade() {
                    signal.cancel();
                }
                if let Some(slot) = cancel_slot.upgrade() {
                    slot.cancel_from_activity(generation);
                }
            });
        }
        let thread_binding = binding;
        let thread_slot = Arc::clone(&slot);
        let thread_signal = Arc::clone(&signal);
        let thread_worker_running = Arc::clone(&worker_running);
        let thread_activity = activity.clone();
        let thread_join_retained = Arc::new(AtomicBool::new(true));
        let worker_join_retained = Arc::clone(&thread_join_retained);
        let join = thread::Builder::new()
            .name(format!("pin-live-{}", generation.get()))
            .spawn(move || {
                if let Some(activity) = &thread_activity {
                    activity.mark_running();
                }
                let mut panic_payload = None;
                let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker(
                        thread_binding,
                        generation,
                        reservation,
                        gpu_budget,
                        Arc::clone(&thread_signal),
                        Arc::clone(&thread_slot),
                        first_frame_tx.clone(),
                    )
                })) {
                    Ok(result) => result,
                    Err(payload) => {
                        panic_payload = Some(payload);
                        Err("window capture worker terminated unexpectedly".to_owned())
                    }
                };
                let worker_failed = result.is_err();
                if let Err(error) = result {
                    thread_slot.set_status(generation, PinLiveStatus::Error(error.clone()));
                    let _ = first_frame_tx.try_send(Err(error));
                } else if !thread_slot.has_frame() {
                    let error = "window capture stopped before its first frame".to_owned();
                    thread_slot.set_status(generation, PinLiveStatus::Error(error.clone()));
                    let _ = first_frame_tx.try_send(Err(error));
                } else if !thread_signal.snapshot().cancelled
                    && !is_terminal_status(&thread_slot.status())
                {
                    thread_slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable("live capture worker stopped".into()),
                    );
                }
                if let Some(activity) = &thread_activity {
                    let status = thread_slot.status();
                    let outcome = if thread_signal.snapshot().cancelled {
                        ActivityOutcome::Cancelled
                    } else if worker_failed
                        || matches!(status, PinLiveStatus::Error(_))
                        || !is_terminal_status(&status)
                    {
                        ActivityOutcome::Failed
                    } else {
                        ActivityOutcome::Completed
                    };
                    let diagnostic = (outcome == ActivityOutcome::Failed)
                        .then_some(ActivityDiagnostic::WorkerFailed);
                    let retirement = if worker_join_retained.load(Ordering::Acquire) {
                        ActivityRetirement::Pending
                    } else {
                        ActivityRetirement::Unavailable
                    };
                    activity.finish(outcome, diagnostic, retirement);
                }
                thread_worker_running.store(false, Ordering::Release);
                if let Some(payload) = panic_payload {
                    std::panic::resume_unwind(payload);
                }
            })
            .map_err(|error| {
                if let Some(activity) = &activity {
                    activity.finish(
                        ActivityOutcome::Failed,
                        Some(ActivityDiagnostic::WorkerUnavailable),
                        ActivityRetirement::Confirmed,
                    );
                }
                format!("could not start the live capture worker: {error}")
            })?;
        Ok(Self {
            binding,
            source: PinLiveFrameSource {
                generation,
                slot,
                signal,
                worker_running,
            },
            first_frame,
            first_frame_reported: false,
            worker: Some(join),
            activity,
            join_retained: thread_join_retained,
        })
    }

    pub(crate) fn binding(&self) -> PinSourceBinding {
        self.binding
    }

    pub(crate) fn current_frame(&self) -> Option<PinLiveFrameLease> {
        self.source.current_frame()
    }

    pub(crate) fn status(&self) -> PinLiveStatus {
        self.source.status()
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.source.is_cancelled()
    }

    pub(crate) fn owns_worker(&self) -> bool {
        self.worker.is_some()
    }

    pub(crate) fn set_child_wake_notifier(&self, notifier: Option<PinLiveChildWake>) {
        self.source.set_child_wake_notifier(notifier);
    }

    pub(crate) fn frame_source(&self) -> PinLiveFrameSource {
        self.source.clone()
    }

    pub(crate) fn has_first_frame(&self) -> bool {
        self.source.slot.has_frame()
    }

    pub(crate) fn try_first_frame_result(&mut self) -> Option<Result<(), String>> {
        if self.first_frame_reported {
            return None;
        }
        match self.first_frame.try_recv() {
            Ok(result) => {
                self.first_frame_reported = true;
                Some(result)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.first_frame_reported = true;
                Some(Err(
                    "window capture worker stopped before its first frame".into()
                ))
            }
        }
    }

    #[cfg(test)]
    fn wait_first_frame_result(&mut self, timeout: Duration) -> Option<Result<(), String>> {
        if self.first_frame_reported {
            return None;
        }
        let result = match self.first_frame.recv_timeout(timeout) {
            Ok(result) => Some(result),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Err(
                "window capture worker stopped before its first frame".into(),
            )),
        };
        if result.is_some() {
            self.first_frame_reported = true;
        }
        result
    }

    pub(crate) fn activate(&self) -> bool {
        if !self.has_first_frame()
            || !self.source.worker_running.load(Ordering::Acquire)
            || is_terminal_status(&self.status())
        {
            return false;
        }
        self.source.signal.activate()
    }

    pub(crate) fn pause(&self) -> bool {
        self.source.pause()
    }

    pub(crate) fn resume(&self) -> bool {
        self.source.resume()
    }

    pub(crate) fn cancel(&self) {
        self.source.signal.cancel();
        self.source.slot.cancel(self.source.generation);
    }

    pub(crate) fn cancel_and_join(&mut self) -> Result<(), String> {
        if let Some(worker) = self.cancel_and_take_worker() {
            worker
                .join()
                .map_err(|_| "window capture worker terminated unexpectedly".to_owned())?;
        }
        Ok(())
    }

    pub(crate) fn cancel_and_take_worker(&mut self) -> Option<RetiredLiveWorker> {
        self.cancel();
        self.take_worker()
    }

    /// Move the cancelled worker to its joining owner while retaining the
    /// frozen frame and source status in the open pin.
    pub(crate) fn take_cancelled_worker(&mut self) -> Option<RetiredLiveWorker> {
        if self.status() != PinLiveStatus::Cancelled {
            return None;
        }
        self.take_worker()
    }

    fn take_worker(&mut self) -> Option<RetiredLiveWorker> {
        self.worker.take().map(|worker| RetiredLiveWorker::new(worker, self.activity.take()))
    }

    /// Creates a real bounded live-session owner for the generated native
    /// opacity smoke. Pixel frames are synthetic and are never read from the
    /// desktop; publication, frame leases, pause/cancel, and pinboard budgeting
    /// still use the production live-session path.
    #[cfg(all(windows, feature = "dev-smoke-binaries"))]
    pub(crate) fn spawn_generated_smoke(
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
        initial_image: RgbaImage,
    ) -> Result<(Self, SyncSender<RgbaImage>), String> {
        let (frames_tx, frames_rx) = mpsc::sync_channel::<RgbaImage>(1);
        let worker = Box::new(
            move |binding: PinSourceBinding,
                  generation: PinCaptureGeneration,
                  reservation: ImageBudgetReservation,
                  _gpu_budget: Arc<SharedGpuBudget>,
                  signal: Arc<WorkerSignal>,
                  slot: Arc<PinLiveFrameSlot>,
                  first_tx: SyncSender<Result<(), String>>| {
                let cpu_budget = reservation.shared_budget();
                let content_size = (
                    binding.captured_bounds.width,
                    binding.captured_bounds.height,
                );
                let publication_epoch = slot.publication_epoch();
                publish_first_frame(
                    binding,
                    generation,
                    1,
                    content_size,
                    initial_image,
                    reservation,
                    publication_epoch,
                    &slot,
                    &first_tx,
                )?;

                let activated = signal.wait_until_activated();
                if activated.cancelled {
                    return Ok(());
                }
                let mut sequence = 1_u64;
                while !signal.snapshot().cancelled {
                    let flags = signal.snapshot();
                    if flags.paused {
                        let resumed = signal.wait_while_paused();
                        if resumed.cancelled {
                            break;
                        }
                        continue;
                    }
                    let image = match frames_rx.recv_timeout(GENERATED_SMOKE_IDLE_POLL_INTERVAL) {
                        Ok(image) => image,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    let publication_epoch = slot.publication_epoch();
                    if signal.snapshot().paused {
                        continue;
                    }
                    let bytes = image.as_raw().len();
                    let frame_reservation = match cpu_budget.reserve(bytes) {
                        Ok(reservation) => reservation,
                        Err(error) => {
                            slot.set_status_if_publication_epoch(
                                generation,
                                publication_epoch,
                                PinLiveStatus::TemporarilyUnavailable(error.to_string()),
                            );
                            continue;
                        }
                    };
                    sequence = sequence
                        .checked_add(1)
                        .ok_or_else(|| "generated live frame sequence exhausted".to_owned())?;
                    if !publish_next_frame(
                        binding,
                        generation,
                        sequence,
                        content_size,
                        image,
                        frame_reservation,
                        publication_epoch,
                        &slot,
                    )? {
                        continue;
                    }
                }
                Ok(())
            },
        );
        let session = Self::spawn(binding, generation, reservation, gpu_budget, None, worker)?;
        Ok((session, frames_tx))
    }
}

impl Drop for PinLiveCaptureSession {
    fn drop(&mut self) {
        self.cancel();
        // Closing one child must not block the root UI on native teardown. The
        // worker owns its resources and exits after the cancellation signal.
        if self.worker.take().is_some() {
            self.join_retained.store(false, Ordering::Release);
            if let Some(activity) = &self.activity {
                activity.retirement_unavailable();
            }
        }
    }
}

/// The board and an optional background waiter share ownership of one join.
/// Keeping the receipt on the board preserves shutdown and worker-budget checks.
#[derive(Clone)]
#[must_use = "join the live capture worker to confirm retirement"]
pub struct RetiredLiveWorker {
    inner: Arc<RetiredLiveWorkerInner>,
}

struct RetiredLiveWorkerInner {
    state: Mutex<RetiredLiveWorkerState>,
    changed: Condvar,
    join_scheduled: AtomicBool,
}

enum RetiredLiveWorkerState {
    Pending(JoinHandle<()>, Option<ActivityTask>),
    Joining,
    Joined(bool),
}

impl RetiredLiveWorker {
    fn new(worker: JoinHandle<()>, activity: Option<ActivityTask>) -> Self {
        Self {
            inner: Arc::new(RetiredLiveWorkerInner {
                state: Mutex::new(RetiredLiveWorkerState::Pending(worker, activity)),
                changed: Condvar::new(),
                join_scheduled: AtomicBool::new(false),
            }),
        }
    }

    pub(crate) fn is_finished(&self) -> bool {
        let state = self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*state {
            RetiredLiveWorkerState::Pending(worker, _) => {
                !self.inner.join_scheduled.load(Ordering::Acquire) && worker.is_finished()
            }
            RetiredLiveWorkerState::Joining => false,
            RetiredLiveWorkerState::Joined(_) => true,
        }
    }

    pub(crate) fn claim_background_join(&self) -> bool {
        !self.inner.join_scheduled.swap(true, Ordering::AcqRel)
    }

    pub fn release_background_join(&self) {
        self.inner.join_scheduled.store(false, Ordering::Release);
    }

    /// May block until the native capture worker exits. Call off the UI thread.
    pub fn join(&self) -> Result<(), String> {
        let (worker, activity) = {
            let mut state = self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                match &*state {
                    RetiredLiveWorkerState::Pending(..) => {
                        let RetiredLiveWorkerState::Pending(worker, activity) =
                            std::mem::replace(&mut *state, RetiredLiveWorkerState::Joining)
                        else { unreachable!() };
                        break (worker, activity);
                    }
                    RetiredLiveWorkerState::Joining => {
                        state = self.inner.changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    RetiredLiveWorkerState::Joined(ok) => {
                        return if *ok { Ok(()) } else { Err("window capture worker terminated unexpectedly".into()) };
                    }
                }
            }
        };
        let result = worker.join();
        if let Some(activity) = activity {
            if result.is_ok() {
                activity.retirement_confirmed();
            } else {
                activity.retirement_unavailable();
            }
        }
        *self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            RetiredLiveWorkerState::Joined(result.is_ok());
        self.inner.changed.notify_all();
        result.map_err(|_| "window capture worker terminated unexpectedly".to_owned())
    }
}

pub(crate) trait PinLiveCaptureBackend: Send + Sync {
    fn start(
        &self,
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
    ) -> Result<PinLiveCaptureSession, String>;

    fn start_with_activity(
        &self,
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
        _activity_center: ActivityCenter,
    ) -> Result<PinLiveCaptureSession, String> {
        self.start(binding, generation, reservation, gpu_budget)
    }
}

#[derive(Default)]
pub(crate) struct NativePinLiveCaptureBackend;

impl PinLiveCaptureBackend for NativePinLiveCaptureBackend {
    fn start(
        &self,
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
    ) -> Result<PinLiveCaptureSession, String> {
        PinLiveCaptureSession::spawn(
            binding,
            generation,
            reservation,
            gpu_budget,
            None,
            Box::new(run_native_capture),
        )
    }

    fn start_with_activity(
        &self,
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
        activity_center: ActivityCenter,
    ) -> Result<PinLiveCaptureSession, String> {
        PinLiveCaptureSession::spawn(
            binding,
            generation,
            reservation,
            gpu_budget,
            Some(activity_center),
            Box::new(run_native_capture),
        )
    }
}

/// GPU frame-pool and crop staging textures have their own fixed budget. CPU
/// image leases are accounted separately by `SharedImageBudget`.
pub(crate) struct SharedGpuBudget {
    limit: usize,
    used: std::sync::atomic::AtomicUsize,
}

impl Default for SharedGpuBudget {
    fn default() -> Self {
        Self {
            limit: MAX_GPU_BYTES,
            used: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl SharedGpuBudget {
    fn reserve(self: &Arc<Self>, bytes: usize) -> Result<GpuBudgetReservation, String> {
        self.used
            .try_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |used| used.checked_add(bytes).filter(|total| *total <= self.limit),
            )
            .map(|_| GpuBudgetReservation {
                budget: Arc::clone(self),
                bytes,
            })
            .map_err(|used| {
                format!(
                    "live window capture needs {bytes} GPU bytes; {} remain",
                    self.limit.saturating_sub(used)
                )
            })
    }
}

struct GpuBudgetReservation {
    budget: Arc<SharedGpuBudget>,
    bytes: usize,
}

impl GpuBudgetReservation {
    fn resize(&mut self, bytes: usize) -> Result<(), String> {
        if bytes > self.bytes {
            let additional = bytes - self.bytes;
            self.budget
                .used
                .try_update(
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                    |used| {
                        used.checked_add(additional)
                            .filter(|total| *total <= self.budget.limit)
                    },
                )
                .map_err(|used| {
                    format!(
                        "resized window needs {bytes} GPU bytes; {} remain",
                        self.budget.limit.saturating_sub(used)
                    )
                })?;
        } else if bytes < self.bytes {
            self.release(self.bytes - bytes);
        }
        self.bytes = bytes;
        Ok(())
    }

    fn release(&self, bytes: usize) {
        let result = self.budget.used.try_update(
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
            |used| used.checked_sub(bytes),
        );
        debug_assert!(result.is_ok(), "GPU budget released exactly once");
    }
}

impl Drop for GpuBudgetReservation {
    fn drop(&mut self) {
        self.release(self.bytes);
    }
}

#[derive(Default)]
struct FrameCadence {
    last_completed: Option<Duration>,
}

impl FrameCadence {
    fn wait_remaining(&self, now: Duration, interval: Duration) -> Option<Duration> {
        let last = self.last_completed?;
        let elapsed = now.saturating_sub(last);
        (elapsed < interval).then(|| interval - elapsed)
    }

    fn record_completed(&mut self, now: Duration) {
        self.last_completed = Some(now);
    }
}

fn validate_source_frame_geometry(
    binding: PinSourceBinding,
    content_size: (u32, u32),
    expected_initial: bool,
) -> Result<(), String> {
    if content_size.0 == 0 || content_size.1 == 0 {
        return Err("the source window has no capturable content".into());
    }
    let crop = binding.crop;
    let right = u64::from(crop.x) + u64::from(crop.width);
    let bottom = u64::from(crop.y) + u64::from(crop.height);
    if right > u64::from(content_size.0) || bottom > u64::from(content_size.1) {
        return Err("the selected crop is outside the resized source window".into());
    }
    if expected_initial
        && content_size
            != (
                binding.captured_bounds.width,
                binding.captured_bounds.height,
            )
    {
        return Err(format!(
            "source frame is {}×{} but the selected window frame was {}×{}; live crop origin cannot be verified",
            content_size.0,
            content_size.1,
            binding.captured_bounds.width,
            binding.captured_bounds.height
        ));
    }
    Ok(())
}

fn estimate_gpu_bytes(source_size: (u32, u32), crop: PinSourceCrop) -> Result<usize, String> {
    let full = usize::try_from(source_size.0)
        .ok()
        .and_then(|width| {
            usize::try_from(source_size.1)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "source window dimensions overflow GPU accounting".to_owned())?;
    let crop = usize::try_from(crop.width)
        .ok()
        .and_then(|width| {
            usize::try_from(crop.height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "selected crop dimensions overflow GPU accounting".to_owned())?;
    full.checked_mul(FRAME_POOL_BUFFERS)
        .and_then(|pool| pool.checked_add(crop))
        .ok_or_else(|| "live capture GPU allocation size overflowed".to_owned())
}

fn publish_first_frame(
    binding: PinSourceBinding,
    generation: PinCaptureGeneration,
    sequence: u64,
    content_size: (u32, u32),
    image: RgbaImage,
    reservation: ImageBudgetReservation,
    publication_epoch: u64,
    slot: &PinLiveFrameSlot,
    sender: &SyncSender<Result<(), String>>,
) -> Result<(), String> {
    validate_source_frame_geometry(binding, content_size, true)?;
    if image.dimensions() != (binding.crop.width, binding.crop.height) {
        return Err("window capture returned an invalid first crop size".into());
    }
    let image = reservation
        .into_image(image)
        .map_err(|error| error.to_string())?;
    if !slot.publish(
        generation,
        publication_epoch,
        PinLiveFrameLease {
            sequence,
            image,
            source_content_size: content_size,
        },
    ) {
        return Err("first live frame was rejected as stale or cancelled".into());
    }
    sender
        .try_send(Ok(()))
        .map_err(|_| "pinboard stopped waiting for the first source frame".to_owned())
}

fn publish_next_frame(
    binding: PinSourceBinding,
    generation: PinCaptureGeneration,
    sequence: u64,
    content_size: (u32, u32),
    image: RgbaImage,
    reservation: ImageBudgetReservation,
    publication_epoch: u64,
    slot: &PinLiveFrameSlot,
) -> Result<bool, String> {
    validate_source_frame_geometry(binding, content_size, false)?;
    if image.dimensions() != (binding.crop.width, binding.crop.height) {
        return Err("window capture returned an invalid crop size".into());
    }
    if reservation.bytes() != image.as_raw().len() {
        return Err("live source frame does not match its reserved crop size".into());
    }
    let image = reservation
        .into_image(image)
        .map_err(|error| error.to_string())?;
    Ok(slot.publish(
        generation,
        publication_epoch,
        PinLiveFrameLease {
            sequence,
            image,
            source_content_size: content_size,
        },
    ))
}

fn run_native_capture(
    binding: PinSourceBinding,
    generation: PinCaptureGeneration,
    reservation: ImageBudgetReservation,
    gpu_budget: Arc<SharedGpuBudget>,
    signal: Arc<WorkerSignal>,
    slot: Arc<PinLiveFrameSlot>,
    first_frame_sender: SyncSender<Result<(), String>>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        native::run(
            binding,
            generation,
            reservation,
            gpu_budget,
            signal,
            slot,
            first_frame_sender,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (binding, generation, reservation, gpu_budget, signal, slot);
        let _ = first_frame_sender.try_send(Err(
            "live window capture is supported only on Windows 10 1903 and later".into(),
        ));
        Err("live window capture is supported only on Windows 10 1903 and later".into())
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::pinboard::source::PinSourceWindowIdentity;
    use std::time::Duration;
    use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
    use windows::Graphics::Capture::{
        Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
        GraphicsCaptureSession,
    };
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Graphics::SizeInt32;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Direct3D11::D3D11_BOX;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    };
    use windows::core::{Interface, factory};

    struct RoApartment;

    impl RoApartment {
        fn initialize() -> Result<Self, String> {
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|error| {
                format!("could not initialize capture worker COM apartment: {error}")
            })?;
            Ok(Self)
        }
    }

    impl Drop for RoApartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }

    struct NativeCaptureResources {
        item: GraphicsCaptureItem,
        winrt_device: IDirect3DDevice,
        source_size: SizeInt32,
        frame_signal: Arc<WorkerSignal>,
        frame_pool: Option<Direct3D11CaptureFramePool>,
        frame_token: Option<EventRegistrationToken>,
        closed_token: Option<EventRegistrationToken>,
        capture_session: Option<GraphicsCaptureSession>,
    }

    impl NativeCaptureResources {
        fn new(
            item: GraphicsCaptureItem,
            winrt_device: IDirect3DDevice,
            source_size: SizeInt32,
            frame_signal: Arc<WorkerSignal>,
            generation: PinCaptureGeneration,
            slot: Arc<PinLiveFrameSlot>,
        ) -> Result<Self, String> {
            let closed_signal = Arc::clone(&frame_signal);
            let closed_slot = Arc::clone(&slot);
            let closed_token = item
                .Closed(&TypedEventHandler::<
                    GraphicsCaptureItem,
                    windows::core::IInspectable,
                >::new(move |_, _| {
                    closed_slot.set_status(generation, PinLiveStatus::SourceClosed);
                    closed_signal.notify_source_closed();
                    Ok(())
                }))
                .map_err(|error| {
                    format!("could not subscribe to source-window closure: {error}")
                })?;
            Ok(Self {
                item,
                winrt_device,
                source_size,
                frame_signal,
                frame_pool: None,
                frame_token: None,
                closed_token: Some(closed_token),
                capture_session: None,
            })
        }

        fn start_capture(
            &mut self,
            binding: PinSourceBinding,
            gpu_reservation: &mut GpuBudgetReservation,
        ) -> Result<(), String> {
            if self.capture_session.is_some() || self.frame_pool.is_some() {
                return Err("source-window capture resources were already started".into());
            }

            // Capture sessions are tied to the frame pool that created them.
            // Pause closes both; resume creates a new pool for the same exact
            // GraphicsCaptureItem rather than reusing a closed session's pool.
            self.source_size = self
                .item
                .Size()
                .map_err(|error| format!("could not query source window capture size: {error}"))?;
            let source_dimensions = valid_dimensions(self.source_size)?;
            validate_source_frame_geometry(binding, source_dimensions, false)?;
            gpu_reservation.resize(estimate_gpu_bytes(source_dimensions, binding.crop)?)?;

            let frame_pool = crate::platform::windows_capture::create_free_threaded_frame_pool(
                &self.winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                FRAME_POOL_BUFFERS as i32,
                self.source_size,
            )
            .map_err(|error| format!("could not create a window frame pool: {error}"))?;
            let frame_signal = Arc::clone(&self.frame_signal);
            let frame_token = match frame_pool.FrameArrived(&TypedEventHandler::<
                Direct3D11CaptureFramePool,
                windows::core::IInspectable,
            >::new(move |_, _| {
                frame_signal.notify_frame();
                Ok(())
            })) {
                Ok(token) => token,
                Err(error) => {
                    let _ = frame_pool.Close();
                    return Err(format!(
                        "could not subscribe to source-window frames: {error}"
                    ));
                }
            };
            let capture_session = match frame_pool.CreateCaptureSession(&self.item) {
                Ok(session) => session,
                Err(error) => {
                    let _ = frame_pool.RemoveFrameArrived(frame_token);
                    let _ = frame_pool.Close();
                    return Err(format!(
                        "could not create a source-window capture session: {error}"
                    ));
                }
            };
            self.frame_pool = Some(frame_pool);
            self.frame_token = Some(frame_token);
            self.capture_session = Some(capture_session);
            self.capture_session
                .as_ref()
                .ok_or_else(|| "source-window capture session was not created".to_owned())?
                .StartCapture()
                .map_err(|error| format!("could not start source-window capture: {error}"))
        }

        fn stop_capture(&mut self) {
            if let Some(session) = self.capture_session.take() {
                let _ = session.Close();
            }
            if let Some(frame_pool) = self.frame_pool.take() {
                if let Some(token) = self.frame_token.take() {
                    let _ = frame_pool.RemoveFrameArrived(token);
                }
                Self::drain_pool(&frame_pool);
                let _ = frame_pool.Close();
            }
        }

        fn drain_frames(&self) {
            if let Some(frame_pool) = self.frame_pool.as_ref() {
                Self::drain_pool(frame_pool);
            }
        }

        fn drain_pool(frame_pool: &Direct3D11CaptureFramePool) {
            for _ in 0..FRAME_POOL_BUFFERS {
                let Ok(frame) = frame_pool.TryGetNextFrame() else {
                    break;
                };
                drop(frame);
            }
        }

        fn try_get_next_frame(&self) -> Option<Direct3D11CaptureFrame> {
            self.frame_pool.as_ref()?.TryGetNextFrame().ok()
        }

        fn recreate_frame_pool(&mut self, source_size: SizeInt32) -> Result<(), String> {
            let frame_pool = self
                .frame_pool
                .as_ref()
                .ok_or_else(|| "source-window frame pool was not created".to_owned())?;
            frame_pool
                .Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    FRAME_POOL_BUFFERS as i32,
                    source_size,
                )
                .map_err(|error| format!("could not resize source-window frame pool: {error}"))?;
            self.source_size = source_size;
            Ok(())
        }
    }

    impl Drop for NativeCaptureResources {
        fn drop(&mut self) {
            self.stop_capture();
            if let Some(token) = self.closed_token.take() {
                let _ = self.item.RemoveClosed(token);
            }
            // Keep the exact capture item alive until its subscriptions and
            // replaceable frame pool are closed; never reopen a recycled HWND.
        }
    }

    pub(super) fn run(
        binding: PinSourceBinding,
        generation: PinCaptureGeneration,
        reservation: ImageBudgetReservation,
        gpu_budget: Arc<SharedGpuBudget>,
        signal: Arc<WorkerSignal>,
        slot: Arc<PinLiveFrameSlot>,
        first_frame_sender: SyncSender<Result<(), String>>,
    ) -> Result<(), String> {
        let _apartment = RoApartment::initialize()?;
        if !crate::platform::windows_capture::graphics_capture_is_supported()
            .map_err(|error| format!("Windows Graphics Capture support check failed: {error}"))?
        {
            return Err("Windows Graphics Capture is not supported on this Windows version".into());
        }
        let identity = binding.window;
        let (d3d_device, context) = crate::platform::windows_capture::create_device()?;
        let winrt_device = crate::platform::windows_capture::create_winrt_device(&d3d_device)?;
        let item = create_window_item(identity)?;
        let initial_size = item
            .Size()
            .map_err(|error| format!("could not query source window capture size: {error}"))?;
        let initial_dimensions = valid_dimensions(initial_size)?;
        validate_source_frame_geometry(binding, initial_dimensions, true)?;
        let mut gpu_reservation =
            gpu_budget.reserve(estimate_gpu_bytes(initial_dimensions, binding.crop)?)?;
        let mut resources = NativeCaptureResources::new(
            item,
            winrt_device.clone(),
            initial_size,
            Arc::clone(&signal),
            generation,
            Arc::clone(&slot),
        )?;
        resources.start_capture(binding, &mut gpu_reservation)?;

        let cpu_budget = reservation.shared_budget();
        let mut first_reservation = Some(reservation);
        let mut sequence = 1_u64;
        let mut staging = None;
        let startup_deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
        let mut next_health_check = Instant::now();
        let clock_origin = Instant::now();
        let mut cadence = FrameCadence::default();
        let mut capture_running = true;
        'capture: loop {
            let flags = signal.snapshot();
            if flags.cancelled {
                break;
            }
            if flags.source_closed {
                if first_reservation.is_some() {
                    let message =
                        "the selected source window closed before a frame arrived".to_owned();
                    let _ = first_frame_sender.try_send(Err(message.clone()));
                    return Err(message);
                }
                slot.set_status(generation, PinLiveStatus::SourceClosed);
                break;
            }
            if flags.paused {
                if capture_running {
                    resources.stop_capture();
                    capture_running = false;
                }
                staging = None;
                gpu_reservation.resize(0)?;
                slot.set_status(generation, PinLiveStatus::Paused);
                let resumed = signal.wait_while_paused();
                if resumed.cancelled {
                    break;
                }
                if resumed.source_closed {
                    continue;
                }
                match validate_native_window(identity) {
                    NativeWindowState::Closed => {
                        signal.notify_source_closed();
                        continue;
                    }
                    NativeWindowState::Unavailable(reason) => {
                        slot.set_status(
                            generation,
                            PinLiveStatus::TemporarilyUnavailable(reason.into()),
                        );
                        continue;
                    }
                    NativeWindowState::Available => {
                        resources.start_capture(binding, &mut gpu_reservation)?;
                        capture_running = true;
                    }
                }
                continue;
            }
            if Instant::now() >= next_health_check {
                next_health_check = Instant::now() + Duration::from_millis(750);
                match validate_native_window(identity) {
                    NativeWindowState::Closed => {
                        signal.notify_source_closed();
                        continue;
                    }
                    NativeWindowState::Unavailable(reason) => {
                        if first_reservation.is_some() {
                            if Instant::now() >= startup_deadline {
                                let message = format!("{reason}; restore the window and try again");
                                let _ = first_frame_sender.try_send(Err(message.clone()));
                                return Err(message);
                            }
                        } else if !flags.paused {
                            slot.set_status(
                                generation,
                                PinLiveStatus::TemporarilyUnavailable(reason.into()),
                            );
                        }
                        if capture_running {
                            resources.stop_capture();
                            capture_running = false;
                            staging = None;
                            gpu_reservation.resize(0)?;
                        }
                    }
                    NativeWindowState::Available => {
                        if !capture_running {
                            resources.start_capture(binding, &mut gpu_reservation)?;
                            capture_running = true;
                        }
                    }
                }
            }
            if first_reservation.is_some() && Instant::now() >= startup_deadline {
                let message = "no capturable source frame arrived; the window may be protected or unavailable".to_owned();
                let _ = first_frame_sender.try_send(Err(message.clone()));
                return Err(message);
            }
            let wait = if first_reservation.is_some() {
                Duration::from_millis(200)
            } else {
                Duration::from_millis(750)
            };
            let flags = signal.wait_for_frame_or_control(wait);
            if flags.cancelled {
                break;
            }
            if flags.source_closed {
                continue;
            }
            if !flags.frame_arrived {
                continue;
            }
            if !capture_running || flags.paused || !flags.activated && first_reservation.is_none() {
                continue;
            }
            if first_reservation.is_none() {
                while let Some(remaining) =
                    cadence.wait_remaining(clock_origin.elapsed(), FRAME_INTERVAL)
                {
                    let throttled = signal.wait_for_frame_or_control(remaining);
                    if throttled.cancelled {
                        break 'capture;
                    }
                    if throttled.paused || throttled.source_closed {
                        continue 'capture;
                    }
                }
            }
            // Coalesce any queued frames to the latest one. The frame pool is
            // fixed-size, so this never creates an unbounded image backlog.
            let mut latest_frame = None;
            for _ in 0..FRAME_POOL_BUFFERS {
                let Some(next) = resources.try_get_next_frame() else {
                    break;
                };
                latest_frame = Some(next);
            }
            let Some(frame) = latest_frame else {
                continue;
            };
            // A pause/resume during any subsequent processing invalidates this
            // lease, so a stale in-flight conversion cannot replace the frozen
            // frame after the control transition.
            let publication_epoch = slot.publication_epoch();
            let content_size = match frame.ContentSize().map(valid_dimensions) {
                Ok(Ok(size)) => size,
                Ok(Err(message)) => {
                    slot.set_status(generation, PinLiveStatus::TemporarilyUnavailable(message));
                    continue;
                }
                Err(error) => {
                    slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable(format!(
                            "source frame has no content size: {error}"
                        )),
                    );
                    continue;
                }
            };
            if let Err(error) =
                validate_source_frame_geometry(binding, content_size, first_reservation.is_some())
            {
                slot.set_status(generation, PinLiveStatus::TemporarilyUnavailable(error));
                if first_reservation.is_some() {
                    continue;
                }
                continue;
            }
            let surface = match frame.Surface() {
                Ok(surface) => surface,
                Err(error) => {
                    slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable(format!(
                            "source content is protected or unavailable: {error}"
                        )),
                    );
                    continue;
                }
            };
            let access: IDirect3DDxgiInterfaceAccess = match surface.cast() {
                Ok(access) => access,
                Err(error) => {
                    slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable(format!(
                            "source frame surface is unsupported: {error}"
                        )),
                    );
                    continue;
                }
            };
            let source_texture: ID3D11Texture2D = match unsafe { access.GetInterface() } {
                Ok(texture) => texture,
                Err(error) => {
                    slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable(format!(
                            "source frame texture is inaccessible: {error}"
                        )),
                    );
                    continue;
                }
            };
            let mut source_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { source_texture.GetDesc(&mut source_desc) };
            if source_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                || source_desc.Width < content_size.0
                || source_desc.Height < content_size.1
                || source_desc.SampleDesc.Count != 1
            {
                if first_reservation.is_some() {
                    let message =
                        "source frame pixels do not match the selected window geometry".to_owned();
                    let _ = first_frame_sender.try_send(Err(message.clone()));
                    return Err(message);
                }
                let estimate = estimate_gpu_bytes(content_size, binding.crop)?;
                let previous_dimensions = valid_dimensions(resources.source_size)?;
                let previous_estimate = estimate_gpu_bytes(previous_dimensions, binding.crop)?;
                if estimate > previous_estimate {
                    gpu_reservation.resize(estimate)?;
                }
                if let Err(error) = resources.recreate_frame_pool(SizeInt32 {
                    Width: content_size.0 as i32,
                    Height: content_size.1 as i32,
                }) {
                    gpu_reservation.resize(previous_estimate)?;
                    slot.set_status(
                        generation,
                        PinLiveStatus::TemporarilyUnavailable(format!(
                            "source resize is not capturable: {error}"
                        )),
                    );
                } else {
                    gpu_reservation.resize(estimate)?;
                }
                continue;
            }
            if staging
                .as_ref()
                .is_none_or(|(dimensions, _): &((u32, u32), ID3D11Texture2D)| {
                    *dimensions != (binding.crop.width, binding.crop.height)
                })
            {
                staging = Some((
                    (binding.crop.width, binding.crop.height),
                    crate::platform::windows_capture::create_staging_texture(
                        &d3d_device,
                        binding.crop.width,
                        binding.crop.height,
                        source_desc.Format,
                    )?,
                ));
            }
            let Some((_, staging_texture)) = staging.as_ref() else {
                continue;
            };
            let crop_box = D3D11_BOX {
                left: binding.crop.x,
                top: binding.crop.y,
                front: 0,
                right: binding.crop.x + binding.crop.width,
                bottom: binding.crop.y + binding.crop.height,
                back: 1,
            };
            if !source_can_publish_frame(identity, generation, &signal, &slot) {
                continue;
            }
            unsafe {
                context.CopySubresourceRegion(
                    staging_texture,
                    0,
                    0,
                    0,
                    0,
                    &source_texture,
                    0,
                    Some(&crop_box),
                );
            }
            let image_bytes = usize::try_from(binding.crop.width)
                .ok()
                .and_then(|width| {
                    usize::try_from(binding.crop.height)
                        .ok()
                        .and_then(|height| width.checked_mul(height))
                })
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| "selected crop allocation size overflowed".to_owned())?;
            // Reserve CPU bytes before allocating the converted crop. The first
            // lease was reserved by the selection transaction; later frames
            // compete atomically with all other pin and clipboard leases.
            let initial_frame_candidate = first_reservation.is_some();
            let frame_reservation = if let Some(reservation) = first_reservation.take() {
                if reservation.bytes() != image_bytes {
                    return Err("first source frame does not match its reserved crop size".into());
                }
                reservation
            } else {
                match cpu_budget.reserve(image_bytes) {
                    Ok(reservation) => reservation,
                    Err(error) => {
                        slot.set_status(
                            generation,
                            PinLiveStatus::TemporarilyUnavailable(error.to_string()),
                        );
                        continue;
                    }
                }
            };
            let image = read_staging_rgba(&context, staging_texture, binding.crop)?;
            if !source_can_publish_frame(identity, generation, &signal, &slot) {
                if initial_frame_candidate {
                    first_reservation = Some(frame_reservation);
                }
                continue;
            }
            cadence.record_completed(clock_origin.elapsed());
            if slot.has_frame() {
                sequence = sequence
                    .checked_add(1)
                    .ok_or_else(|| "live frame sequence exhausted".to_owned())?;
                if publish_next_frame(
                    binding,
                    generation,
                    sequence,
                    content_size,
                    image,
                    frame_reservation,
                    publication_epoch,
                    &slot,
                )? {
                    slot.set_status(generation, PinLiveStatus::Live);
                }
            } else {
                publish_first_frame(
                    binding,
                    generation,
                    sequence,
                    content_size,
                    image,
                    frame_reservation,
                    publication_epoch,
                    &slot,
                    &first_frame_sender,
                )?;
            }
            drop(frame);
            // Keep a stable association to this exact native item for the
            // complete session; an HWND replacement is never reopened.
        }
        if signal.snapshot().source_closed && !signal.snapshot().cancelled {
            slot.set_status(generation, PinLiveStatus::SourceClosed);
        }
        Ok(())
    }

    fn create_window_item(
        identity: PinSourceWindowIdentity,
    ) -> Result<GraphicsCaptureItem, String> {
        let hwnd = HWND(identity.hwnd as *mut core::ffi::c_void);
        if !unsafe { IsWindow(hwnd).as_bool() } {
            return Err("the selected source window no longer exists".into());
        }
        if native_identity(hwnd) != Some(identity) {
            return Err("the selected source window identity changed before capture".into());
        }
        let interop: IGraphicsCaptureItemInterop =
            factory::<GraphicsCaptureItem, _>().map_err(|error| {
                format!("Windows Graphics Capture window interop is unavailable: {error}")
            })?;
        unsafe { interop.CreateForWindow::<_, GraphicsCaptureItem>(hwnd) }.map_err(|error| {
            format!("could not bind capture to the selected source window: {error}")
        })
    }

    fn native_identity(hwnd: HWND) -> Option<PinSourceWindowIdentity> {
        let mut process_id = 0;
        let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
        (thread_id != 0 && process_id != 0).then_some(PinSourceWindowIdentity {
            hwnd: hwnd.0 as usize,
            process_id,
            thread_id,
        })
    }

    enum NativeWindowState {
        Available,
        Unavailable(&'static str),
        Closed,
    }

    fn validate_native_window(identity: PinSourceWindowIdentity) -> NativeWindowState {
        let hwnd = HWND(identity.hwnd as *mut core::ffi::c_void);
        if !unsafe { IsWindow(hwnd).as_bool() } || native_identity(hwnd) != Some(identity) {
            return NativeWindowState::Closed;
        }
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return NativeWindowState::Unavailable("source window is hidden");
        }
        if unsafe { IsIconic(hwnd).as_bool() } {
            return NativeWindowState::Unavailable("source window is minimized");
        }
        let mut cloaked = 0_u32;
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of_val(&cloaked) as u32,
            )
        }
        .is_err()
        {
            return NativeWindowState::Unavailable(
                "source window visibility could not be verified",
            );
        }
        if cloaked != 0 {
            NativeWindowState::Unavailable("source window is cloaked")
        } else {
            NativeWindowState::Available
        }
    }

    fn source_can_publish_frame(
        identity: PinSourceWindowIdentity,
        generation: PinCaptureGeneration,
        signal: &WorkerSignal,
        slot: &PinLiveFrameSlot,
    ) -> bool {
        let flags = signal.snapshot();
        if flags.cancelled || flags.paused {
            return false;
        }
        if flags.source_closed {
            slot.set_status(generation, PinLiveStatus::SourceClosed);
            return false;
        }
        match validate_native_window(identity) {
            NativeWindowState::Available => true,
            NativeWindowState::Unavailable(reason) => {
                slot.set_status(
                    generation,
                    PinLiveStatus::TemporarilyUnavailable(reason.into()),
                );
                false
            }
            NativeWindowState::Closed => {
                slot.set_status(generation, PinLiveStatus::SourceClosed);
                signal.notify_source_closed();
                false
            }
        }
    }

    fn valid_dimensions(size: SizeInt32) -> Result<(u32, u32), String> {
        if size.Width <= 0 || size.Height <= 0 {
            return Err("source window has zero or negative capture dimensions".into());
        }
        Ok((size.Width as u32, size.Height as u32))
    }

    fn read_staging_rgba(
        context: &ID3D11DeviceContext,
        texture: &ID3D11Texture2D,
        crop: PinSourceCrop,
    ) -> Result<RgbaImage, String> {
        let rgba = crate::platform::windows_capture::read_staging_rgba(
            context,
            texture,
            crop.width,
            crop.height,
        )?;
        RgbaImage::from_raw(crop.width, crop.height, rgba)
            .ok_or_else(|| "could not construct RGBA image from captured crop".into())
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) struct FakePinLiveCaptureBackend {
        pub(crate) first_image: RgbaImage,
        pub(crate) first_content_size: (u32, u32),
        pub(crate) stream: Mutex<Option<Receiver<FakeFrame>>>,
        pub(crate) first_frame_gate: Option<Arc<FakeFirstFrameGate>>,
    }

    pub(crate) struct FakeFirstFrameGate {
        pub(crate) started: SyncSender<()>,
        pub(crate) release: Mutex<Receiver<()>>,
    }

    pub(crate) struct FakeFrame {
        pub(crate) generation: PinCaptureGeneration,
        pub(crate) sequence: u64,
        pub(crate) content_size: (u32, u32),
        pub(crate) image: RgbaImage,
        pub(crate) processed: SyncSender<()>,
    }

    impl FakePinLiveCaptureBackend {
        fn start_internal(
            &self,
            binding: PinSourceBinding,
            generation: PinCaptureGeneration,
            reservation: ImageBudgetReservation,
            gpu_budget: Arc<SharedGpuBudget>,
            activity_center: Option<ActivityCenter>,
        ) -> Result<PinLiveCaptureSession, String> {
            let first_image = self.first_image.clone();
            let content_size = self.first_content_size;
            let stream = self.stream.lock().ok().and_then(|mut stream| stream.take());
            let first_frame_gate = self.first_frame_gate.clone();
            PinLiveCaptureSession::spawn(
                binding,
                generation,
                reservation,
                gpu_budget,
                activity_center,
                Box::new(
                    move |binding, generation, reservation, _, signal, slot, first_tx| {
                        let cpu_budget = reservation.shared_budget();
                        if let Some(gate) = first_frame_gate {
                            gate.started.try_send(()).map_err(|error| {
                                format!("fake live worker start signal failed: {error}")
                            })?;
                            let release = gate
                                .release
                                .lock()
                                .map_err(|_| "fake live first-frame gate was poisoned")?;
                            loop {
                                if signal.snapshot().cancelled {
                                    return Ok(());
                                }
                                match release.recv_timeout(Duration::from_millis(10)) {
                                    Ok(()) => break,
                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                                        return Err(
                                            "fake live first-frame gate was disconnected".into()
                                        );
                                    }
                                }
                            }
                        }
                        let publication_epoch = slot.publication_epoch();
                        publish_first_frame(
                            binding,
                            generation,
                            1,
                            content_size,
                            first_image,
                            reservation,
                            publication_epoch,
                            &slot,
                            &first_tx,
                        )?;
                        let flags = signal.wait_until_activated();
                        if flags.cancelled {
                            return Ok(());
                        }
                        let Some(stream) = stream else {
                            while !signal.snapshot().cancelled {
                                signal.wait_for_frame_or_control(Duration::from_millis(25));
                            }
                            return Ok(());
                        };
                        while !signal.snapshot().cancelled {
                            match stream.recv_timeout(Duration::from_millis(10)) {
                                Ok(frame) => {
                                    let publication_epoch = slot.publication_epoch();
                                    let flags = signal.snapshot();
                                    let processed = frame.processed.clone();
                                    if frame.generation != generation || flags.paused {
                                        let _ = processed.try_send(());
                                        continue;
                                    }
                                    let frame_bytes = frame.image.as_raw().len();
                                    let frame_reservation = match cpu_budget.reserve(frame_bytes) {
                                        Ok(reservation) => reservation,
                                        Err(error) => {
                                            slot.set_status(
                                                generation,
                                                PinLiveStatus::TemporarilyUnavailable(
                                                    error.to_string(),
                                                ),
                                            );
                                            let _ = processed.try_send(());
                                            continue;
                                        }
                                    };
                                    if let Err(error) = publish_next_frame(
                                        binding,
                                        frame.generation,
                                        frame.sequence,
                                        frame.content_size,
                                        frame.image,
                                        frame_reservation,
                                        publication_epoch,
                                        &slot,
                                    ) {
                                        slot.set_status(
                                            generation,
                                            PinLiveStatus::TemporarilyUnavailable(error),
                                        );
                                    }
                                    let _ = processed.try_send(());
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => {}
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                        Ok(())
                    },
                ),
            )
        }
    }

    impl PinLiveCaptureBackend for FakePinLiveCaptureBackend {
        fn start(
            &self,
            binding: PinSourceBinding,
            generation: PinCaptureGeneration,
            reservation: ImageBudgetReservation,
            gpu_budget: Arc<SharedGpuBudget>,
        ) -> Result<PinLiveCaptureSession, String> {
            self.start_internal(binding, generation, reservation, gpu_budget, None)
        }

        fn start_with_activity(
            &self,
            binding: PinSourceBinding,
            generation: PinCaptureGeneration,
            reservation: ImageBudgetReservation,
            gpu_budget: Arc<SharedGpuBudget>,
            activity_center: ActivityCenter,
        ) -> Result<PinLiveCaptureSession, String> {
            self.start_internal(
                binding,
                generation,
                reservation,
                gpu_budget,
                Some(activity_center),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{ActivityCancelResult, ActivityLifecycle};
    use crate::mkmacro::ScreenRect;
    use crate::pinboard::source::PinSourceWindowIdentity;
    use crate::pinboard::{PinCaptureGeneration, PinCaptureIdentity, PinCaptureOperationId, Pinboard, SharedImageBudget};
    use std::sync::atomic::Ordering;

    fn binding(crop: PinSourceCrop) -> PinSourceBinding {
        PinSourceBinding {
            window: PinSourceWindowIdentity {
                hwnd: 11,
                process_id: 22,
                thread_id: 33,
            },
            captured_bounds: ScreenRect::new(-20, 15, 12, 10),
            crop,
        }
    }

    fn staged_activity_pin(center: &ActivityCenter) -> (Pinboard, PinCaptureIdentity) {
        let mut board = Pinboard::default();
        let identity = board.reserve_live_capture(PinCaptureOperationId::new(1).unwrap()).unwrap();
        board.reserve_selected_rect(identity, ScreenRect::new(-17, 17, 2, 2)).unwrap();
        let reservation = board.take_live_reservation(identity).unwrap();
        let binding = binding(PinSourceCrop { x: 3, y: 2, width: 2, height: 2 });
        let backend = test_support::FakePinLiveCaptureBackend {
            first_image: RgbaImage::from_pixel(2, 2, image::Rgba([7, 8, 9, 255])),
            first_content_size: (12, 10),
            stream: Mutex::new(None),
            first_frame_gate: None,
        };
        let mut session = backend.start_with_activity(
            binding, identity.generation, reservation, board.gpu_budget(), center.clone(),
        ).unwrap();
        session.wait_first_frame_result(Duration::from_secs(2)).unwrap().unwrap();
        board.stage_live_capture(identity, binding, session).unwrap();
        (board, identity)
    }

    #[test]
    fn activity_cancelled_published_pin_keeps_frame_and_retires_without_closing() {
        let center = ActivityCenter::new();
        let (mut board, identity) = staged_activity_pin(&center);
        let id = board.commit_capture(identity).unwrap();
        let source = board.get(id).unwrap().live_frame_source().unwrap();
        let wake_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wakes = wake_count.clone();
        source.set_child_wake_notifier(Some(Arc::new(move || { wakes.fetch_add(1, Ordering::AcqRel); })));
        let frame = source.current_frame().unwrap();
        let key = center.snapshot().rows[0].key;
        assert_eq!(center.request_cancel(key), ActivityCancelResult::Requested);
        assert!(wake_count.load(Ordering::Acquire) > 0);
        assert_eq!(source.status(), PinLiveStatus::Cancelled);
        assert_eq!(source.current_frame().unwrap().sequence, frame.sequence);
        assert_eq!(board.get(id).unwrap().current_image_handle().unwrap().pixels().get_pixel(0, 0).0, [7, 8, 9, 255]);
        assert!(!board.pause_live(id));
        assert!(!board.resume_live(id));
        assert!(board.begin_cancelled_live_retirement(id));
        assert!(!board.begin_cancelled_live_retirement(id));
        let workers = board.claim_live_retirements();
        assert_eq!(workers.len(), 1);
        assert!(board.claim_live_retirements().is_empty());
        workers[0].join().unwrap();
        assert!(board.retired_live_workers_drained());
        let row = center.snapshot().rows.remove(0);
        assert_eq!(row.lifecycle, ActivityLifecycle::Terminal(ActivityOutcome::Cancelled));
        assert_eq!(row.retirement, ActivityRetirement::Confirmed);
        assert!(board.close(id));
        assert!(source.current_frame().is_none());
    }

    #[test]
    fn activity_cancel_between_staging_and_commit_never_publishes_a_pin() {
        let center = ActivityCenter::new();
        let (mut board, identity) = staged_activity_pin(&center);
        let key = center.snapshot().rows[0].key;
        assert_eq!(center.request_cancel(key), ActivityCancelResult::Requested);
        assert_eq!(board.commit_capture(identity), Err(crate::pinboard::PinboardError::CaptureNotReady));
        assert!(board.is_empty());
        board.shutdown_live_sessions_and_join().unwrap();
        let row = center.snapshot().rows.remove(0);
        assert_eq!(row.lifecycle, ActivityLifecycle::Terminal(ActivityOutcome::Cancelled));
        assert_eq!(row.retirement, ActivityRetirement::Confirmed);
    }

    #[test]
    fn live_pin_activity_cancels_exact_session_and_confirms_join() {
        let center = ActivityCenter::new();
        let budget = Arc::new(SharedImageBudget {
            limit: 32,
            reserved_and_allocated_bytes: std::sync::atomic::AtomicUsize::new(0),
        });
        let generation = PinCaptureGeneration(std::num::NonZeroU64::new(57).unwrap());
        let backend = test_support::FakePinLiveCaptureBackend {
            first_image: RgbaImage::from_pixel(2, 2, image::Rgba([7, 8, 9, 255])),
            first_content_size: (12, 10),
            stream: Mutex::new(None),
            first_frame_gate: None,
        };
        let mut session = backend
            .start_with_activity(
                binding(PinSourceCrop {
                    x: 3,
                    y: 2,
                    width: 2,
                    height: 2,
                }),
                generation,
                budget.reserve(16).unwrap(),
                Arc::new(SharedGpuBudget::default()),
                center.clone(),
            )
            .unwrap();
        session
            .wait_first_frame_result(Duration::from_secs(2))
            .expect("worker reports first frame before its bounded deadline")
            .unwrap();

        let active = center.snapshot();
        assert_eq!(active.rows.len(), 1);
        let key = active.rows[0].key;
        assert_eq!(active.rows[0].lifecycle, ActivityLifecycle::Running);
        assert!(active.rows[0].can_cancel);
        assert_eq!(center.request_cancel(key), ActivityCancelResult::Requested);
        session.cancel_and_join().unwrap();

        let terminal = center.snapshot();
        assert_eq!(terminal.rows.len(), 1);
        assert_eq!(terminal.rows[0].key, key);
        assert_eq!(
            terminal.rows[0].lifecycle,
            ActivityLifecycle::Terminal(ActivityOutcome::Cancelled)
        );
        assert_eq!(terminal.rows[0].retirement, ActivityRetirement::Confirmed);
        assert!(!terminal.rows[0].can_cancel);
    }

    #[test]
    fn live_frame_geometry_requires_exact_initial_origin_size_and_contains_resizes() {
        let binding = binding(PinSourceCrop {
            x: 3,
            y: 2,
            width: 4,
            height: 3,
        });
        assert!(validate_source_frame_geometry(binding, (12, 10), true).is_ok());
        assert!(validate_source_frame_geometry(binding, (13, 10), true).is_err());
        assert!(validate_source_frame_geometry(binding, (15, 10), false).is_ok());
        assert!(validate_source_frame_geometry(binding, (6, 10), false).is_err());
    }

    #[test]
    fn live_gpu_estimate_bounds_two_frame_buffers_and_crop_staging() {
        let bytes = estimate_gpu_bytes(
            (100, 50),
            PinSourceCrop {
                x: 2,
                y: 3,
                width: 10,
                height: 5,
            },
        )
        .unwrap();
        assert_eq!(bytes, 100 * 50 * 4 * 2 + 10 * 5 * 4);
        let budget = Arc::new(SharedGpuBudget {
            limit: bytes,
            used: std::sync::atomic::AtomicUsize::new(0),
        });
        let first = budget.reserve(bytes).unwrap();
        assert!(budget.reserve(1).is_err());
        drop(first);
        assert_eq!(budget.used.load(Ordering::Acquire), 0);
    }

    #[test]
    fn frame_cadence_caps_completed_frames_near_thirty_per_second() {
        const PREVIOUS_INTERVAL: Duration = Duration::from_millis(100);

        let mut cadence = FrameCadence::default();
        assert_eq!(cadence.wait_remaining(Duration::ZERO, FRAME_INTERVAL), None);
        cadence.record_completed(Duration::ZERO);
        assert_eq!(
            cadence.wait_remaining(Duration::from_millis(33), FRAME_INTERVAL),
            Some(Duration::from_millis(1))
        );
        assert_eq!(cadence.wait_remaining(FRAME_INTERVAL, FRAME_INTERVAL), None);
        cadence.record_completed(FRAME_INTERVAL);
        assert_eq!(
            cadence.wait_remaining(FRAME_INTERVAL + Duration::from_millis(33), FRAME_INTERVAL),
            Some(Duration::from_millis(1))
        );
        assert_eq!(
            cadence.wait_remaining(FRAME_INTERVAL * 2, FRAME_INTERVAL),
            None
        );

        let simulated_completions = |interval| {
            let measurement_window = Duration::from_secs(1);
            let mut cadence = FrameCadence::default();
            let source_period = Duration::from_nanos(1_000_000_000 / 30);
            let processing_cost = Duration::from_millis(1);
            let mut now = Duration::ZERO;
            let mut next_source = Duration::ZERO;
            let mut completed = 0;

            while now < measurement_window {
                if next_source > now {
                    now = next_source;
                }
                next_source += source_period;

                while let Some(remaining) = cadence.wait_remaining(now, interval) {
                    let deadline = now + remaining;
                    if next_source <= deadline {
                        now = next_source;
                        next_source += source_period;
                    } else {
                        now = deadline;
                    }
                }

                now += processing_cost;
                if now >= measurement_window {
                    break;
                }
                cadence.record_completed(now);
                completed += 1;
            }
            completed
        };

        let previous_rate = simulated_completions(PREVIOUS_INTERVAL);
        let bounded_rate = simulated_completions(FRAME_INTERVAL);
        assert_eq!(previous_rate, 10, "the former 100 ms cap yields 10 Hz");
        assert_eq!(
            bounded_rate, 29,
            "a 30 Hz source yields about 29 completed frames/s after 1 ms processing"
        );
    }

    #[test]
    fn worker_signal_returns_coalesced_frame_arrival_once() {
        let signal = WorkerSignal::new();
        signal.notify_frame();
        signal.notify_frame();

        assert!(
            signal
                .wait_for_frame_or_control(Duration::ZERO)
                .frame_arrived
        );
        assert!(
            !signal
                .wait_for_frame_or_control(Duration::ZERO)
                .frame_arrived
        );
    }

    #[test]
    fn worker_signal_activation_schedules_a_drain_for_buffered_frames() {
        let signal = WorkerSignal::new();
        signal.notify_frame();
        let inactive = signal.wait_for_frame_or_control(Duration::ZERO);
        assert!(inactive.frame_arrived);
        assert!(!inactive.activated);

        assert!(signal.activate());
        let activated = signal.wait_for_frame_or_control(Duration::ZERO);
        assert!(activated.activated);
        assert!(activated.frame_arrived);
        assert!(
            !signal
                .wait_for_frame_or_control(Duration::ZERO)
                .frame_arrived
        );
    }

    #[test]
    fn latest_frame_slot_rejects_stale_publications_and_charges_retained_leases() {
        let budget = Arc::new(SharedImageBudget {
            limit: 32,
            reserved_and_allocated_bytes: std::sync::atomic::AtomicUsize::new(0),
        });
        let generation = PinCaptureGeneration(std::num::NonZeroU64::new(7).unwrap());
        let other_generation = PinCaptureGeneration(std::num::NonZeroU64::new(8).unwrap());
        let slot = PinLiveFrameSlot::new(generation);
        let child_wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_counter = Arc::clone(&child_wakes);
        slot.set_child_wake_notifier(Some(Arc::new(move || {
            wake_counter.fetch_add(1, Ordering::AcqRel);
        })));
        let make_frame = |sequence| {
            let image = budget
                .reserve(16)
                .unwrap()
                .into_image(RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])))
                .unwrap();
            PinLiveFrameLease {
                sequence,
                image,
                source_content_size: (12, 10),
            }
        };

        assert!(slot.publish(generation, 0, make_frame(1)));
        assert_eq!(child_wakes.load(Ordering::Acquire), 1);
        let retained_old_frame = slot.current_frame().unwrap();
        assert!(!slot.publish(other_generation, 0, make_frame(2)));
        assert!(!slot.publish(generation, 0, make_frame(1)));
        assert_eq!(slot.current_frame().unwrap().sequence, 1);
        assert_eq!(budget.used_bytes(), 16);

        assert!(slot.set_status(generation, PinLiveStatus::Paused));
        assert_eq!(child_wakes.load(Ordering::Acquire), 2);
        assert_eq!(slot.publication_epoch(), 1);
        assert!(!slot.publish(generation, 0, make_frame(2)));
        assert_eq!(child_wakes.load(Ordering::Acquire), 2);
        assert_eq!(slot.current_frame().unwrap().sequence, 1);
        assert!(slot.set_status(generation, PinLiveStatus::Live));
        assert_eq!(child_wakes.load(Ordering::Acquire), 3);
        assert_eq!(slot.publication_epoch(), 2);
        assert!(!slot.publish(generation, 1, make_frame(2)));
        assert!(slot.publish(generation, 2, make_frame(2)));
        assert_eq!(child_wakes.load(Ordering::Acquire), 4);
        assert_eq!(slot.current_frame().unwrap().sequence, 2);
        assert_eq!(budget.used_bytes(), 32);
        drop(retained_old_frame);
        assert_eq!(budget.used_bytes(), 16);

        assert!(slot.set_status(generation, PinLiveStatus::SourceClosed));
        assert_eq!(child_wakes.load(Ordering::Acquire), 5);
        let terminal_epoch = slot.publication_epoch();
        assert!(!slot.set_status(generation, PinLiveStatus::Live));
        assert!(!slot.set_status(generation, PinLiveStatus::Error("late failure".into())));
        assert!(!slot.publish(generation, terminal_epoch, make_frame(3)));
        assert_eq!(budget.used_bytes(), 16);
        let error_slot = PinLiveFrameSlot::new(generation);
        assert!(error_slot.set_status(generation, PinLiveStatus::Error("worker failed".into())));
        assert!(!error_slot.set_status(generation, PinLiveStatus::Live));
        assert!(!error_slot.set_status(generation, PinLiveStatus::SourceClosed));

        slot.cancel(generation);
        assert!(!slot.publish(generation, terminal_epoch, make_frame(3)));
        drop(slot);
        drop(error_slot);
        assert_eq!(budget.used_bytes(), 0);
    }

    #[test]
    fn fake_live_session_keeps_first_frame_and_pause_resume_sequence_fenced() {
        use crate::pinboard::live::test_support::{FakeFrame, FakePinLiveCaptureBackend};

        let budget = Arc::new(SharedImageBudget {
            limit: 32,
            reserved_and_allocated_bytes: std::sync::atomic::AtomicUsize::new(0),
        });
        let generation = PinCaptureGeneration(std::num::NonZeroU64::new(9).unwrap());
        let binding = binding(PinSourceCrop {
            x: 3,
            y: 2,
            width: 2,
            height: 2,
        });
        let (frame_tx, frame_rx) = mpsc::channel();
        let backend = FakePinLiveCaptureBackend {
            first_image: RgbaImage::from_pixel(2, 2, image::Rgba([4, 5, 6, 255])),
            first_content_size: (12, 10),
            stream: Mutex::new(Some(frame_rx)),
            first_frame_gate: None,
        };
        let mut session = backend
            .start(
                binding,
                generation,
                budget.reserve(16).unwrap(),
                Arc::new(SharedGpuBudget::default()),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = session.try_first_frame_result() {
                result.unwrap();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "first live frame was not delivered"
            );
            thread::yield_now();
        }
        assert_eq!(session.current_frame().unwrap().sequence, 1);
        assert!(session.activate());
        assert!(session.pause());
        assert_eq!(session.status(), PinLiveStatus::Paused);
        let (paused_processed_tx, paused_processed_rx) = mpsc::sync_channel(1);
        frame_tx
            .send(FakeFrame {
                generation,
                sequence: 2,
                content_size: (12, 10),
                image: RgbaImage::from_pixel(2, 2, image::Rgba([7, 8, 9, 255])),
                processed: paused_processed_tx,
            })
            .unwrap();
        paused_processed_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("paused frame should be acknowledged without publication");
        assert_eq!(session.current_frame().unwrap().sequence, 1);

        assert!(session.resume());
        let (resumed_processed_tx, resumed_processed_rx) = mpsc::sync_channel(1);
        frame_tx
            .send(FakeFrame {
                generation,
                sequence: 3,
                content_size: (14, 10),
                image: RgbaImage::from_pixel(2, 2, image::Rgba([10, 11, 12, 255])),
                processed: resumed_processed_tx,
            })
            .unwrap();
        resumed_processed_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("resumed frame should be published");
        let retained_completed_frame = session
            .current_frame()
            .expect("the completed sequence-three frame should be current");
        assert_eq!(retained_completed_frame.sequence, 3);
        assert_eq!(budget.used_bytes(), 16);

        session.cancel_and_join().unwrap();
        assert!(session.current_frame().is_none());
        assert_eq!(budget.used_bytes(), 16);
        assert!(!session.pause());
        assert!(!session.resume());
        assert_eq!(retained_completed_frame.sequence, 3);
        assert_eq!(
            *retained_completed_frame.image.pixels().get_pixel(0, 0),
            image::Rgba([10, 11, 12, 255])
        );

        drop(session);
        assert_eq!(budget.used_bytes(), 16);
        assert_eq!(
            *retained_completed_frame.image.pixels().get_pixel(0, 0),
            image::Rgba([10, 11, 12, 255])
        );
        drop(retained_completed_frame);
        assert_eq!(budget.used_bytes(), 0);
    }

    #[cfg(all(windows, feature = "dev-smoke-binaries"))]
    #[test]
    fn generated_smoke_pause_rejects_stale_status_and_resumes_with_next_frame() {
        let budget = Arc::new(SharedImageBudget {
            limit: 32,
            reserved_and_allocated_bytes: std::sync::atomic::AtomicUsize::new(0),
        });
        let generation = PinCaptureGeneration(std::num::NonZeroU64::new(77).unwrap());
        let source_binding = binding(PinSourceCrop {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        });
        let (mut session, frames) = PinLiveCaptureSession::spawn_generated_smoke(
            source_binding,
            generation,
            budget.reserve(16).unwrap(),
            Arc::new(SharedGpuBudget::default()),
            RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255])),
        )
        .unwrap();
        let first_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = session.try_first_frame_result() {
                result.unwrap();
                break;
            }
            assert!(
                Instant::now() < first_deadline,
                "first frame did not arrive"
            );
            thread::yield_now();
        }
        assert_eq!(session.current_frame().unwrap().sequence, 1);
        assert!(session.activate());
        let publication_epoch = session.source.slot.publication_epoch();
        assert!(session.pause());
        assert_eq!(session.status(), PinLiveStatus::Paused);
        assert!(!session.source.slot.set_status_if_publication_epoch(
            generation,
            publication_epoch,
            PinLiveStatus::TemporarilyUnavailable("injected allocation pressure".into()),
        ));
        assert_eq!(session.status(), PinLiveStatus::Paused);
        assert_eq!(session.current_frame().unwrap().sequence, 1);

        assert!(session.resume());
        frames
            .try_send(RgbaImage::from_pixel(2, 2, image::Rgba([40, 50, 60, 255])))
            .unwrap();
        let updated_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(frame) = session.current_frame()
                && frame.sequence == 2
            {
                assert_eq!(
                    *frame.image.pixels().get_pixel(0, 0),
                    image::Rgba([40, 50, 60, 255])
                );
                break;
            }
            assert!(
                Instant::now() < updated_deadline,
                "resumed frame did not arrive"
            );
            thread::yield_now();
        }
        assert_eq!(session.status(), PinLiveStatus::Live);
        session.cancel_and_join().unwrap();
        drop(session);
        assert_eq!(budget.used_bytes(), 0);
    }

    #[cfg(windows)]
    mod native_smoke {
        use super::*;
        use crate::pinboard::source::{NativePinSourceResolver, PinSourceResolver};
        use crate::pinboard::{Pin, PinCaptureOperationId, Pinboard, PinboardLimits};
        use crate::platform::windows_capture_test_support::OwnedSourceFixture;
        use image::Rgba;
        use std::path::PathBuf;
        use std::sync::mpsc::{self, Receiver, SyncSender};
        use std::time::SystemTime;

        const CROP_X: u32 = 43;
        const CROP_Y: u32 = 57;
        const CROP_SIZE: u32 = 64;

        struct LocalLiveSession(Option<PinLiveCaptureSession>);

        impl Drop for LocalLiveSession {
            fn drop(&mut self) {
                if let Some(session) = self.0.as_mut() {
                    let _ = session.cancel_and_join();
                }
            }
        }

        fn fixture_nonce() -> String {
            format!(
                "{:x}",
                SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |duration| duration.as_nanos())
            )
        }

        fn wait_for_first_frame(session: &mut PinLiveCaptureSession) -> Result<(), String> {
            session
                .wait_first_frame_result(Duration::from_secs(10))
                .unwrap_or_else(|| {
                    Err("the native live source produced no first frame in 10 seconds".into())
                })
        }

        fn first_anchor(frame: &PinLiveFrameLease) -> Rgba<u8> {
            *frame.image.pixels().get_pixel(8, 8)
        }

        fn second_anchor(frame: &PinLiveFrameLease) -> Rgba<u8> {
            *frame.image.pixels().get_pixel(43, 32)
        }

        fn phase_colors(phase: char) -> (Rgba<u8>, Rgba<u8>) {
            match phase {
                'A' => (Rgba([250, 210, 25, 255]), Rgba([20, 180, 245, 255])),
                'B' => (Rgba([35, 240, 70, 255]), Rgba([250, 90, 15, 255])),
                'C' => (Rgba([245, 40, 170, 255]), Rgba([25, 210, 230, 255])),
                _ => unreachable!(),
            }
        }

        fn assert_phase(frame: &PinLiveFrameLease, phase: char) {
            let (first, second) = phase_colors(phase);
            assert_eq!(
                first_anchor(frame),
                first,
                "wrong first anchor for phase {phase} at sequence {}",
                frame.sequence
            );
            assert_eq!(
                second_anchor(frame),
                second,
                "wrong second anchor for phase {phase} at sequence {}",
                frame.sequence
            );
        }

        fn wait_for_phase(
            board: &Pinboard,
            pin_id: crate::pinboard::PinId,
            after_sequence: u64,
            phase: char,
            wakes: &Receiver<()>,
            timeout: Duration,
        ) -> Result<PinLiveFrameLease, String> {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = board.get(pin_id).and_then(Pin::live_frame)
                    && frame.sequence > after_sequence
                    && first_anchor(&frame) == phase_colors(phase).0
                {
                    assert_phase(&frame, phase);
                    return Ok(frame);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let status = board.get(pin_id).and_then(Pin::live_status);
                    return Err(format!(
                        "no newer phase {phase} frame arrived after sequence {after_sequence}; status: {status:?}"
                    ));
                }
                match wakes.recv_timeout(remaining) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err("native live frame wake channel disconnected".into());
                    }
                }
            }
        }

        fn drain_wakes(wakes: &Receiver<()>) {
            while wakes.try_recv().is_ok() {}
        }

        #[test]
        #[ignore = "requires an interactive Windows desktop with Windows Graphics Capture support"]
        fn native_live_pin_owned_window_smoke() {
            run_owned_window_smoke(false);
        }

        #[test]
        #[ignore = "requires an interactive Windows desktop with Windows Graphics Capture support"]
        fn activity_baseline_native_live_pin_cancel_and_warm_cycle() {
            use windows::Win32::System::WinRT::{
                RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
            };
            // This repeated-session fixture owns one host apartment lifetime.
            // Workers still initialize, cancel, release resources and join as
            // before. It does not prove standalone last-MTA teardown/restart.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
            struct HostApartment;
            impl Drop for HostApartment {
                fn drop(&mut self) {
                    // SAFETY: balances this test thread's successful initialize,
                    // after both owned capture workers and fixtures have retired.
                    unsafe { RoUninitialize() };
                }
            }
            let _host_apartment = HostApartment;
            eprintln!("native baseline host: one balanced MTA lifetime across two sessions");
            run_owned_window_smoke(true);
            run_owned_window_smoke(true);
        }

        #[test]
        #[ignore = "requires an interactive Windows desktop with Windows Graphics Capture support"]
        fn activity_native_live_pin_cancel_and_warm_cycle_without_host_apartment() {
            run_owned_window_smoke(true);
            run_owned_window_smoke(true);
        }

        fn run_owned_window_smoke(active_cancel_baseline: bool) {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

            const CROP_BYTES: usize = (CROP_SIZE * CROP_SIZE * 4) as usize;
            let nonce = fixture_nonce();
            let mut fixture = OwnedSourceFixture::spawn(&nonce).unwrap_or_else(|error| {
                panic!("could not start the native source fixture: {error}")
            });
            let ready = fixture
                .wait_ready(&nonce)
                .unwrap_or_else(|error| panic!("native source fixture was not ready: {error}"));
            assert_eq!(ready.process_id, fixture.process_id());
            assert_ne!(ready.process_id, std::process::id());
            assert_eq!((ready.bounds.width, ready.bounds.height), (360, 240));
            let hwnd = HWND(ready.hwnd as *mut core::ffi::c_void);
            assert!(
                unsafe { IsWindow(hwnd) }.as_bool(),
                "fixture HWND is not live"
            );
            let mut actual_process_id = 0;
            let actual_thread_id =
                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut actual_process_id)) };
            assert_eq!(actual_process_id, ready.process_id);
            assert_eq!(actual_thread_id, ready.thread_id);

            fixture.command("PAINT A").unwrap();
            let selection = ScreenRect::new(
                ready.bounds.x + CROP_X as i32,
                ready.bounds.y + CROP_Y as i32,
                CROP_SIZE,
                CROP_SIZE,
            );
            let resolver = NativePinSourceResolver;
            let binding = resolver.resolve(selection).unwrap_or_else(|error| {
                panic!("native source resolver rejected owned source: {error}")
            });
            assert_eq!(binding.window.hwnd, ready.hwnd);
            assert_eq!(binding.window.process_id, ready.process_id);
            assert_eq!(binding.window.thread_id, ready.thread_id);
            assert_eq!(binding.captured_bounds, ready.bounds);
            assert_eq!(
                binding.crop,
                PinSourceCrop {
                    x: CROP_X,
                    y: CROP_Y,
                    width: CROP_SIZE,
                    height: CROP_SIZE,
                }
            );

            let mut board = Pinboard::with_limits(PinboardLimits::default()).unwrap();
            let operation_id = PinCaptureOperationId::new(0x5049_4e42_4f41_5244).unwrap();
            let capture = board.reserve_live_capture(operation_id).unwrap();
            board.reserve_selected_rect(capture, selection).unwrap();
            let reservation = board.take_live_reservation(capture).unwrap();
            assert_eq!(reservation.bytes(), CROP_BYTES);
            let gpu_budget = board.gpu_budget();
            let mut local_session = LocalLiveSession(Some(
                NativePinLiveCaptureBackend
                    .start(
                        binding,
                        capture.generation,
                        reservation,
                        Arc::clone(&gpu_budget),
                    )
                    .unwrap_or_else(|error| panic!("native live capture could not start: {error}")),
            ));
            let wake_source = local_session.0.as_ref().unwrap().frame_source();
            let (wake_tx, wakes) = mpsc::sync_channel::<()>(1);
            let wake_sender: SyncSender<()> = wake_tx;
            wake_source.set_child_wake_notifier(Some(Arc::new(move || {
                let _ = wake_sender.try_send(());
            })));
            wait_for_first_frame(local_session.0.as_mut().unwrap()).unwrap_or_else(|error| {
                panic!("native source did not publish its first frame: {error}")
            });

            board
                .stage_live_capture(capture, binding, local_session.0.take().unwrap())
                .unwrap();
            let pin_id = board.commit_capture(capture).unwrap();
            let initial = board.get(pin_id).unwrap().live_frame().unwrap();
            assert_eq!(initial.sequence, 1);
            assert_eq!(initial.source_content_size, (360, 240));
            assert_phase(&initial, 'A');

            let output_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("pinboard-live-smoke")
                .join(&nonce);
            std::fs::create_dir_all(&output_dir).unwrap();
            let initial_path = output_dir.join("initial.png");
            initial.image.pixels().save(&initial_path).unwrap();
            eprintln!(
                "native live smoke initial frame: {}",
                initial_path.display()
            );

            fixture.command("MOVE").unwrap();
            fixture.command("COVER").unwrap();
            fixture.command("PAINT B").unwrap();
            let covered = wait_for_phase(
                &board,
                pin_id,
                initial.sequence,
                'B',
                &wakes,
                Duration::from_secs(5),
            )
            .unwrap_or_else(|error| {
                panic!("moved/covered source did not publish phase B: {error}")
            });
            assert_eq!(covered.source_content_size, (360, 240));
            assert_ne!(first_anchor(&covered), Rgba([255, 0, 255, 255]));
            let covered_path = output_dir.join("covered-updated.png");
            covered.image.pixels().save(&covered_path).unwrap();
            eprintln!(
                "native live smoke moved, covered frame: {}",
                covered_path.display()
            );

            assert!(board.pause_live(pin_id), "live source did not pause");
            assert_eq!(
                board.get(pin_id).unwrap().live_status(),
                Some(PinLiveStatus::Paused)
            );
            let frozen = board.get(pin_id).unwrap().live_frame().unwrap();
            assert!(frozen.sequence >= covered.sequence);
            assert_phase(&frozen, 'B');
            drain_wakes(&wakes);
            fixture.command("PAINT C").unwrap();
            let frozen_until = Instant::now() + Duration::from_millis(350);
            while Instant::now() < frozen_until {
                let current = board.get(pin_id).unwrap().live_frame().unwrap();
                assert_eq!(
                    current.sequence, frozen.sequence,
                    "a paused source published a frame"
                );
                assert_eq!(first_anchor(&current), first_anchor(&frozen));
                assert_eq!(second_anchor(&current), second_anchor(&frozen));
                let remaining = frozen_until.saturating_duration_since(Instant::now());
                let _ = wakes.recv_timeout(remaining.min(Duration::from_millis(25)));
            }
            assert!(board.resume_live(pin_id), "live source did not resume");
            let resumed = wait_for_phase(
                &board,
                pin_id,
                frozen.sequence,
                'C',
                &wakes,
                Duration::from_secs(5),
            )
            .unwrap_or_else(|error| panic!("resumed source did not publish phase C: {error}"));

            if active_cancel_baseline {
                assert!(
                    unsafe { IsWindow(hwnd) }.as_bool(),
                    "source must still be live at cancel"
                );
                let cancel = Instant::now();
                assert!(board.close(pin_id));
                let ack_us = cancel.elapsed().as_micros();
                board.shutdown_live_sessions_and_join().unwrap();
                let join_us = cancel.elapsed().as_micros();
                let retained_bytes = board.image_bytes();
                drop(initial);
                drop(covered);
                drop(frozen);
                drop(resumed);
                drop(wake_source);
                assert_eq!(board.image_bytes(), 0);
                assert_eq!(gpu_budget.used.load(Ordering::Acquire), 0);
                fixture.finish().unwrap();
                eprintln!(
                    "ACTIVITY_BASELINE {}",
                    serde_json::json!({
                        "owner":"native_wgc_live_pin", "operation":format!("{:?}",capture),
                        "source_nonce":nonce,"source_pid":ready.process_id,"source_hwnd":ready.hwnd,
                        "fixture_bounds":[360,240],"crop":[CROP_SIZE,CROP_SIZE],
                        "warm_cycle":"paint/move/pause/resume, repeated owned-source session",
                        "cancel_ack_us":ack_us,"worker_join_us":join_us,
                        "cpu_lease_bytes_after_join":retained_bytes,
                        "cpu_bytes_after_external_lease_drop":0,"gpu_bytes_after_join":0,
                        "ui_frame_latency":"not measured","cleanup":"capture joined, owned source finished",
                        "initial_png":initial_path,"updated_png":covered_path
                    })
                );
                return;
            }

            fixture.command("CLOSE_SOURCE").unwrap();
            let closed_deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if board.get(pin_id).unwrap().live_status() == Some(PinLiveStatus::SourceClosed) {
                    break;
                }
                let remaining = closed_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    panic!(
                        "source HWND closed but capture did not become terminal; status: {:?}",
                        board.get(pin_id).unwrap().live_status()
                    );
                }
                let _ = wakes.recv_timeout(remaining);
            }
            assert!(
                !board.resume_live(pin_id),
                "closed source unexpectedly resumed"
            );
            let closed_frame = board.get(pin_id).unwrap().live_frame().unwrap();
            assert!(closed_frame.sequence >= resumed.sequence);
            assert_phase(&closed_frame, 'C');
            let terminal_sequence = closed_frame.sequence;
            let terminal_until = Instant::now() + Duration::from_millis(200);
            while Instant::now() < terminal_until {
                let current = board.get(pin_id).unwrap().live_frame().unwrap();
                assert_eq!(current.sequence, terminal_sequence);
                assert_eq!(first_anchor(&current), first_anchor(&closed_frame));
                assert_eq!(second_anchor(&current), second_anchor(&closed_frame));
                let remaining = terminal_until.saturating_duration_since(Instant::now());
                let _ = wakes.recv_timeout(remaining.min(Duration::from_millis(25)));
            }

            drop(initial);
            drop(covered);
            drop(frozen);
            drop(resumed);
            drop(closed_frame);
            drop(wake_source);
            assert!(board.close(pin_id));
            board.shutdown_live_sessions_and_join().unwrap();
            assert_eq!(
                board.image_bytes(),
                0,
                "CPU image budget was not released after close"
            );
            assert_eq!(
                gpu_budget.used.load(Ordering::Acquire),
                0,
                "GPU capture reservation was not released after close"
            );
            drop(gpu_budget);
            fixture.finish().unwrap();
        }
    }
}
