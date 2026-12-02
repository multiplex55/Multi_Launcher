//! Explicit Automatic and Manual playback for a frontend-owned application session.
use super::playback::{
    NativeSequencePlaybackPlatform, SequencePlaybackController, SequencePlaybackPlatform,
    SequencePlaybackStatus,
};
use super::{PlaybackMode, PreparedSequenceRun};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The exact output of a completed preflight. Starting playback consumes it.
pub struct ExplicitPlaybackReady(PreparedSequenceRun);

impl ExplicitPlaybackReady {
    pub(super) fn from_prepared(run: PreparedSequenceRun) -> Self {
        Self(run)
    }

    pub fn mode(&self) -> PlaybackMode {
        self.0.mode()
    }
}

/// Identity of one admitted run. Its cleanup retains the same receipt.
#[derive(Clone, Debug)]
pub struct ExplicitRunReceipt(Arc<()>);

impl PartialEq for ExplicitRunReceipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ExplicitRunReceipt {}

pub enum ExplicitStart {
    /// The controller admitted the run. Its receipt can still own cleanup
    /// when the first effect failed. Only success permits launcher hide.
    Accepted {
        receipt: ExplicitRunReceipt,
        first_effect: Result<(), &'static str>,
    },
    /// Admission failed before handing the prepared run to the controller.
    Rejected {
        ready: ExplicitPlaybackReady,
        message: &'static str,
    },
    /// The controller rejected its internal Prepare-to-Ready transition.
    Failed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplicitPlaybackStatus {
    Idle,
    Running,
    AwaitAdvance,
    AwaitTarget,
    Cancelled,
    Completed,
    Failed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplicitPlaybackSnapshot {
    pub status: ExplicitPlaybackStatus,
    pub step: Option<(usize, usize)>,
    /// A terminal run can still own a deadline that must be drained.
    pub pending: bool,
}

/// One facade belongs to the application session. The caller serializes
/// operations and schedules the wake returned by the shared controller.
#[derive(Default)]
pub struct ExplicitPlayback {
    controller: SequencePlaybackController,
    receipt: Option<ExplicitRunReceipt>,
}

impl ExplicitPlayback {
    pub fn snapshot(&self) -> ExplicitPlaybackSnapshot {
        use SequencePlaybackStatus as Status;

        let status = match self.controller.status() {
            Status::Idle | Status::Preparing | Status::Ready => ExplicitPlaybackStatus::Idle,
            Status::Running => ExplicitPlaybackStatus::Running,
            Status::AwaitAdvance => ExplicitPlaybackStatus::AwaitAdvance,
            Status::AwaitTarget => ExplicitPlaybackStatus::AwaitTarget,
            Status::Cancelled => ExplicitPlaybackStatus::Cancelled,
            Status::Completed => ExplicitPlaybackStatus::Completed,
            Status::Failed(error) => ExplicitPlaybackStatus::Failed(error.message()),
            Status::AwaitPaste => ExplicitPlaybackStatus::Failed("Unsupported playback mode."),
        };
        ExplicitPlaybackSnapshot {
            status,
            step: self.controller.current_step_number(),
            pending: self.controller.has_pending_cleanup(),
        }
    }

    /// The HWND is used only for clipboard ownership. The controller selects
    /// and validates the eligible foreground destination for each step.
    pub fn start(
        &mut self,
        ready: ExplicitPlaybackReady,
        clipboard_owner: NonZeroUsize,
    ) -> ExplicitStart {
        self.start_using(
            ready,
            &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
        )
    }

    fn start_using(
        &mut self,
        ready: ExplicitPlaybackReady,
        platform: &mut impl SequencePlaybackPlatform,
    ) -> ExplicitStart {
        if !matches!(
            ready.mode(),
            PlaybackMode::Automatic | PlaybackMode::ManualAdvance
        ) {
            return ExplicitStart::Rejected {
                ready,
                message: "Paste-to-Advance requires the physical paste input route.",
            };
        }
        if let Err(error) = self.controller.begin_preparing() {
            return ExplicitStart::Rejected {
                ready,
                message: error.message(),
            };
        }
        if let Err(error) = self.controller.set_ready(ready.0) {
            self.controller.preparation_failed();
            return ExplicitStart::Failed(error.message());
        }

        let receipt = ExplicitRunReceipt(Arc::new(()));
        self.receipt = Some(receipt.clone());
        let first_effect = self
            .controller
            .start_with_admission(platform, |_| Ok(None))
            .map_err(|error| error.message());
        ExplicitStart::Accepted {
            receipt,
            first_effect,
        }
    }

    pub fn next(
        &mut self,
        receipt: &ExplicitRunReceipt,
        clipboard_owner: NonZeroUsize,
    ) -> Result<(), &'static str> {
        self.next_using(
            receipt,
            &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
        )
    }

    fn next_using(
        &mut self,
        receipt: &ExplicitRunReceipt,
        platform: &mut impl SequencePlaybackPlatform,
    ) -> Result<(), &'static str> {
        if !self.owns(receipt) {
            return Err("This playback session is no longer current.");
        }
        let now = platform.now();
        self.controller
            .next(platform, now)
            .map_err(|error| error.message())
    }

    pub fn cancel(&mut self, receipt: &ExplicitRunReceipt, now: Instant) -> bool {
        if !self.owns(receipt) || self.controller.started_run().is_none() {
            return false;
        }
        self.controller.cancel(now);
        true
    }

    pub fn tick(
        &mut self,
        receipt: &ExplicitRunReceipt,
        clipboard_owner: NonZeroUsize,
    ) -> Option<Duration> {
        self.tick_using(
            receipt,
            &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
        )
    }

    fn tick_using(
        &mut self,
        receipt: &ExplicitRunReceipt,
        platform: &mut impl SequencePlaybackPlatform,
    ) -> Option<Duration> {
        if !self.owns(receipt) {
            return None;
        }
        let now = platform.now();
        self.controller.tick(platform, now)
    }

    pub fn next_wake_after(&self, receipt: &ExplicitRunReceipt, now: Instant) -> Option<Duration> {
        if !self.owns(receipt) {
            return None;
        }
        self.controller.next_wake_after(now)
    }

    fn owns(&self, receipt: &ExplicitRunReceipt) -> bool {
        self.controller.has_pending_cleanup() && self.receipt.as_ref() == Some(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ExplicitPlayback, ExplicitPlaybackReady, ExplicitPlaybackStatus, ExplicitRunReceipt,
        ExplicitStart,
    };
    use crate::active_window::ExternalForegroundWindow;
    use crate::paste_sequence::playback::{
        SequencePlaybackError, SequencePlaybackPlatform, TargetObservation,
    };
    use crate::paste_sequence::{
        PlaybackMode, SequenceDraft, SequenceInvocationContext, SequencePreflight, SequenceTarget,
        Step,
    };
    use std::time::{Duration, Instant};

    struct FakePlatform {
        now: Instant,
        target: Option<SequenceTarget>,
        password_control: bool,
        reject_paste: bool,
        published: Vec<String>,
        pastes: usize,
    }

    impl FakePlatform {
        fn new() -> Self {
            Self {
                now: Instant::now(),
                target: Some(
                    SequenceTarget::from_external_window(
                        ExternalForegroundWindow {
                            hwnd: 10,
                            process_id: 20,
                            thread_id: 30,
                            title: None,
                        },
                        999,
                    )
                    .unwrap(),
                ),
                password_control: false,
                reject_paste: false,
                published: Vec::new(),
                pastes: 0,
            }
        }
    }

    impl SequencePlaybackPlatform for FakePlatform {
        fn now(&mut self) -> Instant {
            self.now
        }

        fn observe_target(&mut self, _: &SequenceTarget) -> TargetObservation {
            TargetObservation::Target {
                password_control: self.password_control,
            }
        }

        fn current_target(&mut self) -> Result<SequenceTarget, SequencePlaybackError> {
            self.target
                .clone()
                .ok_or(SequencePlaybackError::FocusChanged)
        }

        fn publish_text(&mut self, text: &str) -> Result<(), SequencePlaybackError> {
            self.published.push(text.into());
            Ok(())
        }

        fn paste_chord(&mut self) -> Result<(), SequencePlaybackError> {
            self.pastes += 1;
            if self.reject_paste {
                Err(SequencePlaybackError::InputRejected)
            } else {
                Ok(())
            }
        }
    }

    fn ready(mode: PlaybackMode, texts: &[&str]) -> ExplicitPlaybackReady {
        let mut draft = SequenceDraft::new(
            "Playback fixture",
            texts
                .iter()
                .map(|text| Step::LiteralText {
                    text: (*text).into(),
                })
                .collect(),
        );
        draft.mode = mode;
        draft.delay_ms = 250;
        let context = SequenceInvocationContext::new(
            chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05+00:00").unwrap(),
            None,
            None,
        );
        let run = SequencePreflight::begin_draft(draft, &[], &[], context)
            .unwrap()
            .finish(&[], &[])
            .unwrap();
        ExplicitPlaybackReady::from_prepared(run)
    }

    fn accepted(result: ExplicitStart) -> ExplicitRunReceipt {
        match result {
            ExplicitStart::Accepted {
                receipt,
                first_effect: Ok(()),
            } => receipt,
            _ => panic!("expected accepted playback"),
        }
    }

    #[test]
    fn explicit_playback_preserves_ready_on_unsupported_or_busy_admission() {
        let mut device = FakePlatform::new();
        let mut playback = ExplicitPlayback::default();
        let physical = playback.start_using(
            ready(PlaybackMode::PasteToAdvance, &["not published"]),
            &mut device,
        );
        assert!(matches!(
            physical,
            ExplicitStart::Rejected { ready, .. } if ready.mode() == PlaybackMode::PasteToAdvance
        ));
        assert!(device.published.is_empty());

        let first =
            accepted(playback.start_using(ready(PlaybackMode::Automatic, &["first"]), &mut device));
        assert_eq!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::Completed
        );
        assert!(playback.snapshot().pending);
        let busy =
            playback.start_using(ready(PlaybackMode::ManualAdvance, &["second"]), &mut device);
        let ExplicitStart::Rejected { ready, .. } = busy else {
            panic!("cleanup must retain ownership until its deadline");
        };
        assert_eq!(device.published, ["first"]);
        device.now += playback.next_wake_after(&first, device.now).unwrap();
        assert_eq!(playback.tick_using(&first, &mut device), None);
        assert!(!playback.snapshot().pending);
        let second = accepted(playback.start_using(ready, &mut device));
        assert_ne!(first, second);
        assert_eq!(device.published, ["first", "second"]);
    }

    #[test]
    fn explicit_playback_fences_replaced_run_and_preserves_cancel_cleanup() {
        let mut device = FakePlatform::new();
        let mut playback = ExplicitPlayback::default();
        let first = accepted(playback.start_using(
            ready(PlaybackMode::Automatic, &["first", "cancelled"]),
            &mut device,
        ));
        assert!(playback.cancel(&first, device.now));
        assert_eq!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::Cancelled
        );
        device.now += playback.next_wake_after(&first, device.now).unwrap();
        playback.tick_using(&first, &mut device);
        assert!(!playback.snapshot().pending);

        let second = accepted(playback.start_using(
            ready(PlaybackMode::ManualAdvance, &["new first", "new last"]),
            &mut device,
        ));
        assert_eq!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::AwaitAdvance
        );
        assert!(playback.next_using(&second, &mut device).is_err());
        device.now += playback.next_wake_after(&second, device.now).unwrap();
        assert_eq!(playback.tick_using(&first, &mut device), None);
        assert!(!playback.cancel(&first, device.now));
        assert!(playback.next_using(&first, &mut device).is_err());
        assert_eq!(device.published, ["first", "new first"]);
        playback.next_using(&second, &mut device).unwrap();
        assert_eq!(device.published, ["first", "new first", "new last"]);
        assert_eq!(device.pastes, 3);
    }

    #[test]
    fn explicit_playback_wait_timeout_is_the_controller_deadline() {
        let mut device = FakePlatform::new();
        device.target = None;
        let mut playback = ExplicitPlayback::default();
        let receipt = accepted(playback.start_using(
            ready(PlaybackMode::Automatic, &["no eligible target"]),
            &mut device,
        ));
        assert_eq!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::AwaitTarget
        );
        assert!(playback.next_wake_after(&receipt, device.now).is_some());
        device.now += Duration::from_secs(30);
        assert_eq!(playback.tick_using(&receipt, &mut device), None);
        assert!(matches!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::Failed(_)
        ));
        assert!(!playback.snapshot().pending);
        assert!(device.published.is_empty());
        assert_eq!(device.pastes, 0);
    }

    #[test]
    fn explicit_playback_reports_first_effect_failure_and_retains_due_cleanup() {
        let mut device = FakePlatform::new();
        device.password_control = true;
        let mut playback = ExplicitPlayback::default();
        let result = playback.start_using(
            ready(PlaybackMode::Automatic, &["blocked by password check"]),
            &mut device,
        );
        let ExplicitStart::Accepted {
            receipt: password_run,
            first_effect: Err(password_error),
        } = result
        else {
            panic!("password detection must be reported after admission");
        };
        assert_eq!(
            password_error,
            SequencePlaybackError::PasswordField.message()
        );
        assert_eq!(playback.next_wake_after(&password_run, device.now), None);
        assert!(device.published.is_empty());

        device.password_control = false;
        device.reject_paste = true;
        let result = playback.start_using(
            ready(PlaybackMode::Automatic, &["published before input failed"]),
            &mut device,
        );
        let ExplicitStart::Accepted {
            receipt,
            first_effect: Err(input_error),
        } = result
        else {
            panic!("clipboard cleanup must retain the admitted receipt after input failure");
        };
        assert_eq!(input_error, SequencePlaybackError::InputRejected.message());
        assert_eq!(
            playback.snapshot().status,
            ExplicitPlaybackStatus::Failed(input_error)
        );
        assert!(playback.snapshot().pending);
        assert_eq!(playback.next_wake_after(&password_run, device.now), None);
        device.now += playback.next_wake_after(&receipt, device.now).unwrap();
        playback.tick_using(&receipt, &mut device);
        assert!(!playback.snapshot().pending);
        assert_eq!(device.published, ["published before input failed"]);
        assert_eq!(device.pastes, 1);
    }
}
