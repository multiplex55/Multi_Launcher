//! One launcher-owned recording run. Setup mounts and compact windows can
//! retire independently. Only the root may authorize a start or drive polling.
use super::{EffectPermit, HashWakeSignal};
use multi_launcher::activity::ActivityCenter;
use multi_launcher::recording::{
    RecorderState, RecordingBackend, RecordingController, RecordingControllerOutcome,
    RecordingControllerSnapshot, RecordingRequest, WindowsRecordingBackend,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(super) struct RunOwner {
    controller: RecordingController,
    wake: Arc<HashWakeSignal>,
    active: Option<Active>,
}

struct Active {
    // Discard advances the session generation before the writer retires.
    // Keep the writer's original identity for the terminal receipt.
    generation: u64,
    _permit: EffectPermit,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Finished {
    pub(super) generation: u64,
    pub(super) outcome: RecordingControllerOutcome,
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Stop,
    Discard,
    CountdownEscape,
}

impl Control {
    pub(super) fn enabled(self, snapshot: &RecordingControllerSnapshot) -> bool {
        if snapshot.active_generation != Some(snapshot.session.generation())
            || snapshot.session.finalization_claimed()
            || snapshot.writer_retired
        {
            return false;
        }
        match self {
            Self::Stop => {
                matches!(snapshot.session.state(), RecorderState::Recording { .. })
                    && !snapshot.session.stop_pending()
            }
            Self::Discard => true,
            Self::CountdownEscape => {
                matches!(snapshot.session.state(), RecorderState::Countdown { .. })
            }
        }
    }
}

impl Default for RunOwner {
    fn default() -> Self {
        Self::with_backend(Arc::new(WindowsRecordingBackend))
    }
}

impl RunOwner {
    pub(super) fn attach_stop_hotkey_bridge(&self, bridge: &multi_launcher::recording::RecordingStopHotkeyBridge) {
        self.controller.attach_stop_hotkey_bridge(bridge);
    }

    pub(super) fn with_backend(backend: Arc<dyn RecordingBackend>) -> Self {
        let wake = Arc::new(HashWakeSignal::default());
        let notify = wake.clone();
        Self {
            controller: RecordingController::new(backend, move || notify.notify()),
            wake,
            active: None,
        }
    }

    pub(super) fn can_start(&self) -> bool {
        self.active.is_none() && self.controller.can_start()
    }

    pub(super) fn conflicts_with_capture(&self) -> bool {
        self.controller.conflicts_with_capture()
    }

    pub(super) fn generation(&self) -> Option<u64> {
        self.active.as_ref().map(|active| active.generation)
    }

    /// Transfer the already-checked chooser permit. If writer handoff failed
    /// after installation, even an Err needs a driver while generation() is Some.
    pub(super) fn prepare(
        &mut self,
        request: RecordingRequest,
        destination: PathBuf,
        activity: &ActivityCenter,
        permit: EffectPermit,
    ) -> Result<u64, String> {
        if !self.can_start() {
            return Err("The previous recording is still being retired".into());
        }
        let result = self.controller.prepare(request, destination, activity);
        if let Some(generation) = self.controller.snapshot().active_generation {
            self.active = Some(Active {
                generation,
                _permit: permit,
            });
            self.wake.notify();
        }
        result
    }

    pub(super) fn snapshot(&self) -> RecordingControllerSnapshot {
        self.controller.snapshot()
    }

    /// Exactly one root driver waits on this signal, including while hidden.
    pub(super) fn wake(&self) -> Arc<HashWakeSignal> {
        self.wake.clone()
    }

    pub(super) fn control(&self, generation: u64, control: Control) -> Result<bool, String> {
        if self.generation() != Some(generation) || !control.enabled(&self.snapshot()) {
            return Ok(false);
        }
        match control {
            Control::Stop => self.controller.stop_generation(generation),
            Control::Discard | Control::CountdownEscape => self.controller.discard(generation),
        }
    }

    /// Deliver only the controller's final result after capture and writer
    /// retirement. An intermediate writer outcome is never a publication receipt.
    pub(super) fn poll(&mut self) -> Option<Finished> {
        let generation = self.generation()?;
        self.controller.poll();
        if !self.controller.shutdown_ready() {
            return None;
        }
        let outcome = self.controller.snapshot().result?;
        self.active = None;
        Some(Finished {
            generation,
            outcome,
        })
    }

    pub(super) fn request_shutdown(&mut self) {
        self.controller.request_shutdown();
    }

    pub(super) fn shutdown_ready(&self) -> bool {
        self.active.is_none() && self.controller.shutdown_ready()
    }
}

impl Drop for RunOwner {
    fn drop(&mut self) {
        self.wake.close();
    }
}

/// Countdown advancement depends on polling. Other worker transitions wake
/// the driver directly; elapsed time needs only the stock half-second refresh.
pub(super) fn repoll_after(snapshot: &RecordingControllerSnapshot) -> Option<Duration> {
    snapshot.active_generation?;
    match snapshot.session.state() {
        RecorderState::Countdown { .. } => Some(Duration::from_millis(50)),
        RecorderState::Recording { .. } => Some(Duration::from_millis(500)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActivityCenter, Arc, Control, Duration, Finished, RecorderState, RecordingBackend,
        RecordingControllerOutcome, RecordingRequest, RunOwner, repoll_after,
    };
    use crate::gpui_restart::RestartAdmission;
    use multi_launcher::mkmacro::ScreenRect;
    use multi_launcher::recording::{
        CanvasSize, CapturePoll, CaptureSource, CaptureStopToken, CaptureTarget,
        RecordingEndReason, RecordingFormat, RecordingOptions, RgbaFrame,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    #[derive(Default)]
    struct Fixture(AtomicUsize);

    impl RecordingBackend for Fixture {
        fn create_source(
            &self,
            request: &RecordingRequest,
            generation: u64,
        ) -> Result<Box<dyn CaptureSource>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(OneFrame {
                generation,
                canvas: Some(request.canvas()),
            }))
        }
    }

    struct OneFrame {
        generation: u64,
        canvas: Option<CanvasSize>,
    }

    impl CaptureSource for OneFrame {
        fn poll(&mut self, max_wait: Duration, stop: &CaptureStopToken) -> CapturePoll {
            if let Some(canvas) = self.canvas.take() {
                return CapturePoll::Frame {
                    generation: self.generation,
                    frame: RgbaFrame::new(canvas, vec![255; canvas.rgba_bytes()]).unwrap(),
                };
            }
            if stop.stop_requested() {
                return CapturePoll::Ended(RecordingEndReason::UserStopped);
            }
            std::thread::sleep(max_wait.min(Duration::from_millis(5)));
            CapturePoll::Pending
        }
    }

    fn request() -> RecordingRequest {
        let bounds = ScreenRect::new(-32, 18, 32, 24);
        RecordingRequest::new(
            CaptureTarget::window(100, 200, 300, bounds).unwrap(),
            bounds,
            RecordingOptions::defaults_for(RecordingFormat::Gif),
        )
        .unwrap()
    }

    fn drive<T>(
        owner: &mut RunOwner,
        mut done: impl FnMut(&RunOwner, Option<Finished>) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let finished = owner.poll();
            if let Some(value) = done(owner, finished) {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "recorder did not settle: {:?}",
                owner.snapshot()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn recorder_run_countdown_escape_retires_once_without_acquiring_target() {
        let backend = Arc::new(Fixture::default());
        let admission = Arc::new(RestartAdmission::default());
        let mut owner = RunOwner::with_backend(backend.clone());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cancel.gif");
        assert!(owner.can_start());
        assert!(owner.poll().is_none());
        let generation = owner
            .prepare(
                request(),
                path,
                &ActivityCenter::new(),
                admission.admit().unwrap(),
            )
            .unwrap();
        assert!(owner.conflicts_with_capture());
        drive(&mut owner, |owner, finished| {
            assert!(finished.is_none());
            matches!(
                owner.snapshot().session.state(),
                RecorderState::Countdown { .. }
            )
            .then_some(())
        });
        assert_eq!(
            repoll_after(&owner.snapshot()),
            Some(Duration::from_millis(50))
        );
        assert!(!owner.control(generation, Control::Stop).unwrap());
        assert!(owner.control(generation, Control::CountdownEscape).unwrap());
        assert!(!owner.control(generation, Control::Discard).unwrap());
        assert_eq!(admission.pending_effects(), 1);
        assert!(!owner.shutdown_ready());
        assert_eq!(
            drive(&mut owner, |_, finished| finished),
            Finished {
                generation,
                outcome: RecordingControllerOutcome::Discarded,
            }
        );
        assert!(owner.can_start());
        assert!(!owner.conflicts_with_capture());
        assert!(owner.poll().is_none());
        assert_eq!(admission.pending_effects(), 0);
        assert_eq!(backend.0.load(Ordering::SeqCst), 0);
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn recorder_run_stop_publishes_only_after_retirement_and_rejects_stale_controls() {
        let backend = Arc::new(Fixture::default());
        let admission = Arc::new(RestartAdmission::default());
        let mut owner = RunOwner::with_backend(backend.clone());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.gif");
        let activity = ActivityCenter::new();
        let generation = owner
            .prepare(
                request(),
                path.clone(),
                &activity,
                admission.admit().unwrap(),
            )
            .unwrap();
        drive(&mut owner, |owner, finished| {
            assert!(finished.is_none());
            (owner.snapshot().session.frames_written() > 0).then_some(())
        });
        assert!(!owner.control(generation, Control::CountdownEscape).unwrap());
        assert!(owner.control(generation, Control::Stop).unwrap());
        assert!(!owner.control(generation, Control::Stop).unwrap());
        assert_eq!(admission.pending_effects(), 1);
        assert_eq!(
            drive(&mut owner, |_, finished| finished),
            Finished {
                generation,
                outcome: RecordingControllerOutcome::Saved(path.clone()),
            }
        );
        assert!(owner.poll().is_none());
        assert_eq!(admission.pending_effects(), 0);
        assert!(std::fs::read(&path).unwrap().starts_with(b"GIF"));
        let next = owner
            .prepare(
                request(),
                directory.path().join("next.gif"),
                &activity,
                admission.admit().unwrap(),
            )
            .unwrap();
        assert_ne!(next, generation);
        assert!(!owner.control(generation, Control::Discard).unwrap());
        assert_eq!(owner.generation(), Some(next));
        owner.request_shutdown();
        assert_eq!(
            drive(&mut owner, |_, finished| finished),
            Finished {
                generation: next,
                outcome: RecordingControllerOutcome::Discarded,
            }
        );
        assert!(owner.shutdown_ready());
        assert!(!owner.can_start());
        assert_eq!(admission.pending_effects(), 0);
        assert_eq!(backend.0.load(Ordering::SeqCst), 1);
        assert_eq!(directory.path().read_dir().unwrap().count(), 1);
    }
}
