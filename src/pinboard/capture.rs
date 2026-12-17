//! Shared static screenshot pin readback. The frontend retains the selector
//! and native exclusion until it receives the join receipt.

use super::{PinCaptureIdentity, Pinboard, PinboardError};
use crate::activity::{
    ActivityCenter, ActivityDiagnostic, ActivityIncarnation, ActivityOperation, ActivityOutcome,
    ActivityOwner, ActivityRetirement, ActivitySlot, ActivityTask,
};
use crate::mkmacro::{ExecutionDiagnostic, ScreenCaptureBackend, ScreenRect};
use image::RgbaImage;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

impl Pinboard {
    /// Dispatch exactly once against the signed selection already charged to
    /// this board. The backend cannot be given a larger or replacement rect.
    pub fn start_static_capture(
        &mut self,
        identity: PinCaptureIdentity,
        backend: Arc<dyn ScreenCaptureBackend>,
        activity_center: ActivityCenter,
    ) -> Result<CaptureJob, String> {
        let pending = self
            .pending
            .as_mut()
            .filter(|pending| pending.identity == identity)
            .ok_or_else(|| PinboardError::StaleCapture.to_string())?;
        if pending.live_actor_reserved
            || pending.readback_joined.is_some()
            || pending.reservation.is_none()
        {
            return Err(PinboardError::CaptureNotReady.to_string());
        }
        let rect = pending
            .selected_rect
            .ok_or_else(|| PinboardError::CaptureNotReady.to_string())?;
        let job = spawn_capture_job(backend, identity, rect, activity_center)?;
        pending.readback_joined = Some(Arc::clone(&job.joined));
        Ok(job)
    }

    /// A finished thread still owes a join and an Activity Center retirement.
    pub fn static_readback_pending(&self, identity: PinCaptureIdentity) -> bool {
        self.pending
            .as_ref()
            .filter(|pending| pending.identity == identity)
            .and_then(|pending| pending.readback_joined.as_ref())
            .is_some_and(|joined| !joined.load(Ordering::Acquire))
    }
}

/// Operation-local cancellation for hosts awaiting the join off the UI thread.
#[derive(Clone)]
pub struct CaptureCancellation(Arc<AtomicBool>);

impl CaptureCancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[must_use = "cancel and join the capture before restoring excluded windows"]
pub struct CaptureJob {
    joined: Arc<AtomicBool>,
    identity: PinCaptureIdentity,
    rect: ScreenRect,
    cancelled: Arc<AtomicBool>,
    join: JoinHandle<Result<RgbaImage, String>>,
    activity: ActivityTask,
}

impl CaptureJob {
    pub fn cancellation(&self) -> CaptureCancellation {
        CaptureCancellation(Arc::clone(&self.cancelled))
    }

    pub fn cancel(&self) {
        self.cancellation().cancel();
    }

    /// Blocks until the real readback has drained. On a UI thread, check
    /// is_finished first. A background waiter can instead wake the frontend
    /// with this receipt while the frontend retains the cancellation handle.
    pub fn join_result(self) -> (PinCaptureIdentity, ScreenRect, Result<RgbaImage, String>) {
        let activity = self.activity.clone();
        let result = self
            .join
            .join()
            .map_err(|_| "screen capture worker terminated unexpectedly".to_owned())
            .and_then(|result| result);
        activity.retirement_confirmed();
        self.joined.store(true, Ordering::Release);
        let result = if self.cancelled.load(Ordering::Acquire) {
            Err("screen capture was cancelled".to_owned())
        } else {
            result
        };
        (self.identity, self.rect, result)
    }

    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }
}

fn spawn_capture_job(
    backend: Arc<dyn ScreenCaptureBackend>,
    identity: PinCaptureIdentity,
    rect: ScreenRect,
    activity_center: ActivityCenter,
) -> Result<CaptureJob, String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = Arc::clone(&cancelled);
    let activity = activity_center
        .start(
            ActivityOwner::Screenshot,
            ActivitySlot::Export,
            ActivityIncarnation::new(identity.generation.get()),
            ActivityOperation::CaptureScreenshot,
        )
        .ok_or_else(|| "could not allocate screenshot activity identity".to_owned())?;
    let cancel_for_activity = Arc::clone(&cancelled);
    activity.set_cancel_handler(move || cancel_for_activity.store(true, Ordering::Release));
    let worker_activity = activity.clone();
    let join = thread::Builder::new()
        .name(format!("pin-capture-{}", identity.generation.get()))
        .spawn(move || {
            worker_activity.mark_running();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                backend
                    .capture_rect(rect, &|| worker_cancelled.load(Ordering::Acquire))
                    .map_err(|error: ExecutionDiagnostic| error.to_string())
            }))
            .unwrap_or_else(|_| Err("screen capture worker terminated unexpectedly".into()));
            if worker_cancelled.load(Ordering::Acquire) {
                worker_activity.finish(
                    ActivityOutcome::Cancelled,
                    None,
                    ActivityRetirement::Pending,
                );
                Err("screen capture was cancelled".to_owned())
            } else {
                let outcome = if result.is_ok() {
                    ActivityOutcome::Completed
                } else {
                    ActivityOutcome::Failed
                };
                worker_activity.finish(
                    outcome,
                    (outcome == ActivityOutcome::Failed)
                        .then_some(ActivityDiagnostic::WorkerFailed),
                    ActivityRetirement::Pending,
                );
                result
            }
        })
        .map_err(|error| {
            activity.finish(
                ActivityOutcome::Failed,
                Some(ActivityDiagnostic::WorkerUnavailable),
                ActivityRetirement::Confirmed,
            );
            format!("could not start screen capture worker: {error}")
        })?;
    Ok(CaptureJob {
        joined: Arc::new(AtomicBool::new(false)),
        identity,
        rect,
        cancelled,
        join,
        activity,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{ActivityCancelResult, ActivityLifecycle};
    use crate::mkmacro::{ExecResult, SearchRegion};
    use crate::pinboard::PinCaptureOperationId;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    struct GatedReadback {
        started: mpsc::Sender<ScreenRect>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl ScreenCaptureBackend for GatedReadback {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            Ok(ScreenRect::new(-1920, -240, 3840, 1320))
        }

        fn region_bounds(&self, _: &SearchRegion) -> ExecResult<ScreenRect> {
            self.virtual_desktop()
        }

        fn capture_rect(&self, rect: ScreenRect, _: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
            self.started.send(rect).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            // A blocked native read may still return pixels after cancellation.
            Ok(RgbaImage::new(rect.width, rect.height))
        }
    }

    #[test]
    fn static_readback_retains_signed_reservation_until_cancelled_worker_joins() {
        let mut board = Pinboard::default();
        let center = ActivityCenter::new();
        let (started, entered) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let backend: Arc<dyn ScreenCaptureBackend> = Arc::new(GatedReadback {
            started,
            release: Mutex::new(gate),
        });
        let identity = board
            .reserve_capture(PinCaptureOperationId::new(19).unwrap())
            .unwrap();
        let rect = ScreenRect::new(-900, -100, 5, 3);
        assert!(
            board
                .start_static_capture(identity, backend.clone(), center.clone())
                .is_err()
        );
        board.reserve_selected_rect(identity, rect).unwrap();
        let stale = PinCaptureIdentity {
            operation_id: PinCaptureOperationId::new(20).unwrap(),
            ..identity
        };
        assert!(
            board
                .start_static_capture(stale, backend.clone(), center.clone())
                .is_err()
        );
        let job = board
            .start_static_capture(identity, backend.clone(), center.clone())
            .unwrap();
        assert_eq!(entered.recv_timeout(Duration::from_secs(5)).unwrap(), rect);
        assert!(
            board
                .start_static_capture(identity, backend, center.clone())
                .is_err()
        );
        assert!(
            board
                .reserve_selected_rect(identity, ScreenRect::new(0, 0, 1, 1))
                .is_err()
        );
        assert_eq!(
            center.request_cancel(job.activity.key()),
            ActivityCancelResult::Requested
        );
        assert!(!job.is_finished());
        assert!(board.static_readback_pending(identity));
        assert!(!board.cancel_capture(identity));
        assert!(
            board
                .stage_capture(identity, rect, RgbaImage::new(5, 3))
                .is_err()
        );
        assert_eq!(board.pending_bytes(), 60);
        release.send(()).unwrap();
        let (actual, selected, result) = job.join_result();
        assert_eq!((actual, selected), (identity, rect));
        assert!(result.is_err());
        assert!(!board.static_readback_pending(identity));
        let snapshot = center.snapshot();
        assert_eq!(snapshot.rows.len(), 1);
        assert_eq!(
            snapshot.rows[0].lifecycle,
            ActivityLifecycle::Terminal(ActivityOutcome::Cancelled)
        );
        assert_eq!(snapshot.rows[0].retirement, ActivityRetirement::Confirmed);
        assert!(board.cancel_capture(identity));
        assert_eq!(board.image_bytes(), 0);
        assert!(board.is_empty());
    }
}
