//! Explicit playback for a frontend-owned application session.
use super::admission::{ObservedPastePolicy, PasteAdmissionBridge, PhysicalPasteAdmission, SessionCapabilities, physical_paste_bridge};
use super::playback::{
    NativeSequencePlaybackPlatform, PinnedFirstStart, PinnedNextGuard, SequencePlaybackController, SequencePlaybackError,
    SequencePlaybackPlatform, SequencePlaybackStatus, SequenceStartError, SessionInputLease,
};
use super::{PlaybackMode, PreparedSequenceRun};
use super::reference_preview::SavedReadyBinding;
use crate::hotkey::launcher_invocation::exclusive_owners;
use crate::hotkey::launcher_invocation::playback_shortcuts::SavedStartClaim;
use crate::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcut, PlaybackShortcutBridge, PlaybackShortcutGeneration, PlaybackShortcutNotice,
};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The exact output of a completed preflight. Starting playback consumes it.
pub struct ExplicitPlaybackReady(PreparedSequenceRun, Option<SavedReadyBinding>);

impl ExplicitPlaybackReady {
    pub(super) fn from_prepared(run: PreparedSequenceRun) -> Self {
        Self(run, None)
    }

    pub(super) fn bind_saved_claim(&mut self, binding: SavedReadyBinding) { self.1 = Some(binding); }

    pub(super) fn bound_to_saved_claim(&self, claim: SavedStartClaim) -> bool {
        self.1.is_some_and(|binding| binding.matches(claim)) && self.0.sequence_id() == Some(claim.id())
    }

    pub fn mode(&self) -> PlaybackMode {
        self.0.mode()
    }
}

/// Identity of one admitted run. Its cleanup retains the same receipt.
#[derive(Clone)]
pub struct ExplicitRunReceipt(Arc<()>, Option<SessionInputLease>, bool, Option<u64>);

impl std::fmt::Debug for ExplicitRunReceipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("ExplicitRunReceipt").finish_non_exhaustive()
    }
}

impl ExplicitRunReceipt {
    /// Use this generation when publishing the active run's observer scope.
    pub fn shortcut_run(&self) -> Option<u64> { self.3 }

    pub fn owns_physical_notice(&self, owner: u64, generation: u64) -> bool {
        self.2 && self.owns_input_notice(owner, generation)
    }

    pub fn owns_input_notice(&self, owner: u64, generation: u64) -> bool {
        self.1.as_ref().is_some_and(|lease| lease.owner == owner && lease.generation == generation)
    }

    pub fn revoke_input(&self) {
        if let Some(lease) = &self.1 {
            lease.bridge.retire_session_exact(lease.owner, lease.generation);
        }
    }

    pub fn input_lease_current(&self) -> bool {
        self.1.as_ref().is_none_or(|lease| if self.2 {
            lease.bridge.observed_paste_session_current(lease.owner, lease.generation)
        } else {
            lease.bridge.session_execution_valid(lease.owner, lease.generation)
        })
    }

    pub fn update_escape(&self, enabled: bool) -> bool {
        self.1.as_ref().is_some_and(|lease| lease.bridge.update_session_escape(lease.owner, lease.generation, enabled))
    }
}

impl PartialEq for ExplicitRunReceipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ExplicitRunReceipt {}

pub enum ExplicitStart {
    /// The controller admitted the run. Its receipt can still own cleanup
    /// when the first effect failed. An accepted saved shortcut can still
    /// report `snapshot().pinned_start` while waiting without effects.
    Accepted {
        receipt: ExplicitRunReceipt,
        first_effect: Result<(), &'static str>,
    },
    /// Admission failed before effects. The exact prepared run is reusable.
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
    AwaitPaste,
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
    pub pinned_next: bool,
    /// Accepted Start waiting on the original foreground and chord release.
    pub pinned_start: bool,
}

/// One facade belongs to the application session. The caller serializes
/// operations and schedules the wake returned by the shared controller.
pub struct ExplicitPlayback {
    controller: SequencePlaybackController,
    receipt: Option<ExplicitRunReceipt>,
    owner: u64,
}

impl Default for ExplicitPlayback {
    fn default() -> Self {
        // Separate from the stock event-sink ID domain. One facade owns its run
        // lifetime, independently of the GPUI editor or any window mount.
        static NEXT_EXPLICIT_OWNER: AtomicU64 = AtomicU64::new(1 << 63);
        Self { controller: SequencePlaybackController::default(), receipt: None, owner: NEXT_EXPLICIT_OWNER.fetch_add(1, Ordering::Relaxed) }
    }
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
            Status::AwaitPaste => ExplicitPlaybackStatus::AwaitPaste,
        };
        ExplicitPlaybackSnapshot {
            status,
            step: self.controller.current_step_number(),
            pending: self.controller.has_pending_cleanup(),
            pinned_next: self.controller.pinned_next_pending(),
            pinned_start: self.controller.pinned_start_pending(),
        }
    }

    /// The HWND is used only for clipboard ownership. The controller selects
    /// and validates the eligible foreground destination for each step.
    pub fn start(
        &mut self,
        ready: ExplicitPlaybackReady,
        clipboard_owner: NonZeroUsize,
        escape: bool,
    ) -> ExplicitStart {
        self.start_with_policy_admission(
            ready,
            &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
            Some(physical_paste_bridge()), None, escape, PasteAdmissionBridge::configure_observed_paste_session,
        )
    }

    #[cfg(test)]
    fn start_using(
        &mut self,
        ready: ExplicitPlaybackReady,
        platform: &mut impl SequencePlaybackPlatform,
    ) -> ExplicitStart {
        self.start_using_policy(ready, platform, None)
    }

    pub fn start_observed_paste(
        &mut self, ready: ExplicitPlaybackReady, clipboard_owner: NonZeroUsize,
        proof: ObservedPastePolicy, escape: bool,
    ) -> ExplicitStart {
        self.start_with_policy_admission(ready, &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())), Some(physical_paste_bridge()), Some(proof), escape, PasteAdmissionBridge::configure_observed_paste_session)
    }

    /// Start a freshly prepared saved run from the checked native edge. The
    /// clipboard owner is the launcher HWND, never the captured destination.
    pub fn start_from_saved_shortcut(
        &mut self, ready: ExplicitPlaybackReady, claim: SavedStartClaim,
        shortcut_bridge: Arc<PlaybackShortcutBridge>, deadline: Instant,
        clipboard_owner: NonZeroUsize, policy: Option<ObservedPastePolicy>, escape: bool,
        current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> ExplicitStart {
        if !ready.bound_to_saved_claim(claim) {
            return ExplicitStart::Rejected { ready, message: "The prepared sequence does not match the saved shortcut." };
        }
        let physical_bridge = physical_paste_bridge();
        let authority = PinnedFirstStart::new(claim.focus(), deadline, move || {
            exclusive_owners() == 0 && current()
                && physical_bridge.live_observer_epoch() == Some(claim.generation().observer)
                && shortcut_bridge.installation().is_some_and(|installation| {
                    installation.generation == claim.generation() && installation.routes.iter().any(|route| {
                        route.shortcut == PlaybackShortcut::Start(claim.id()) && route.hotkey == claim.hotkey()
                    })
                })
        });
        let authority = match authority {
            Ok(authority) => authority,
            Err(error) => return ExplicitStart::Rejected { ready, message: error.message() },
        };
        self.start_with_pinned_policy(ready, &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
            Some(physical_bridge), policy, escape, Some(authority), PasteAdmissionBridge::configure_observed_paste_session)
    }

    #[cfg(test)]
    fn start_using_policy(
        &mut self, ready: ExplicitPlaybackReady, platform: &mut impl SequencePlaybackPlatform,
        policy: Option<(ObservedPastePolicy, &Arc<PasteAdmissionBridge>)>,
    ) -> ExplicitStart {
        self.start_with_policy_admission(ready, platform, policy.map(|(_, bridge)| bridge), policy.map(|(proof, _)| proof), false, PasteAdmissionBridge::configure_observed_paste_session)
    }

    fn start_with_policy_admission(
        &mut self, ready: ExplicitPlaybackReady, platform: &mut impl SequencePlaybackPlatform,
        bridge: Option<&Arc<PasteAdmissionBridge>>,
        policy: Option<ObservedPastePolicy>,
        escape: bool,
        configure: impl FnOnce(&PasteAdmissionBridge, u64, u64, ObservedPastePolicy, bool) -> Result<SessionCapabilities, &'static str>,
    ) -> ExplicitStart {
        self.start_with_pinned_policy(ready, platform, bridge, policy, escape, None, configure)
    }

    fn start_with_pinned_policy(
        &mut self, ready: ExplicitPlaybackReady, platform: &mut impl SequencePlaybackPlatform,
        bridge: Option<&Arc<PasteAdmissionBridge>>, policy: Option<ObservedPastePolicy>, escape: bool,
        pinned: Option<PinnedFirstStart>,
        configure: impl FnOnce(&PasteAdmissionBridge, u64, u64, ObservedPastePolicy, bool) -> Result<SessionCapabilities, &'static str>,
    ) -> ExplicitStart {
        if ready.1.is_some() && pinned.is_none() {
            return ExplicitStart::Rejected { ready, message: "This prepared sequence requires its checked saved shortcut." };
        }
        let physical = ready.mode() == PlaybackMode::PasteToAdvance;
        if physical && !policy.zip(bridge).is_some_and(|(proof, bridge)| bridge.check_observed_paste_policy(proof)) {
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
        let claim = ready.1;
        if let Err(error) = self.controller.set_ready(ready.0) {
            self.controller.preparation_failed();
            return ExplicitStart::Failed(error.message());
        }

        let owner = self.owner;
        let mut input_session = None;
        let admit = |run: super::playback::StartedSequence| {
            if physical {
                let (proof, bridge) = policy.zip(bridge).ok_or(SequencePlaybackError::ObserverUnavailable)?;
                configure(bridge, owner, run.generation, proof, escape)
                    .map_err(|_| SequencePlaybackError::ObserverUnavailable)?;
                let lease = SessionInputLease { owner, generation: run.generation, bridge: Arc::clone(bridge) };
                input_session = Some(lease.clone());
                Ok(Some(lease))
            } else {
                let Some(bridge) = bridge.filter(|bridge| bridge.live_observer_epoch().is_some()) else { return Ok(None); };
                let requested = SessionCapabilities { paste: false, escape };
                if bridge.configure_session(owner, run.generation, requested).is_err() {
                    bridge.retire_session_exact(owner, run.generation);
                    return Ok(None);
                }
                let lease = SessionInputLease { owner, generation: run.generation, bridge: Arc::clone(bridge) };
                input_session = Some(lease.clone());
                Ok(Some(lease))
            }
        };
        let started = if let Some(authority) = pinned {
            self.controller.start_pinned_with_admission(platform, authority, admit)
        } else if physical {
            self.controller.start_with_recoverable_admission(platform, admit)
        } else {
            self.controller.start_with_admission(platform, admit).map_err(SequenceStartError::Playback)
        };
        let first_effect = match started {
            Ok(()) => Ok(()),
            Err(SequenceStartError::Playback(error)) => Err(error.message()),
            Err(SequenceStartError::AdmissionRejected { error, ready }) => return ExplicitStart::Rejected {
                ready: ExplicitPlaybackReady(ready, claim),
                message: error.message(),
            },
        };
        let shortcut_run = self.controller.started_run().map(|run| run.generation);
        let receipt = ExplicitRunReceipt(Arc::new(()), input_session, physical, shortcut_run);
        self.receipt = Some(receipt.clone());
        ExplicitStart::Accepted {
            receipt,
            first_effect,
        }
    }

    pub fn physical_paste(
        &mut self, receipt: &ExplicitRunReceipt, admission: PhysicalPasteAdmission,
        clipboard_owner: NonZeroUsize,
    ) -> Result<(), &'static str> {
        self.physical_paste_using(receipt, admission, &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())))
    }

    fn physical_paste_using(
        &mut self, receipt: &ExplicitRunReceipt, admission: PhysicalPasteAdmission,
        platform: &mut impl SequencePlaybackPlatform,
    ) -> Result<(), &'static str> {
        if !self.owns(receipt) || !receipt.owns_physical_notice(admission.owner, admission.generation) {
            return Err("This physical paste session is no longer current.");
        }
        let lease = receipt.1.as_ref().ok_or("This physical paste session is no longer current.")?;
        self.controller.physical_paste(admission, Arc::clone(&lease.bridge), platform)
            .map_err(|error| error.message())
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

    /// The root HWND owns the clipboard. The hook receipt owns the destination.
    pub fn next_from_shortcut(
        &mut self, receipt: &ExplicitRunReceipt, notice: PlaybackShortcutNotice,
        bridge: Arc<PlaybackShortcutBridge>, clipboard_owner: NonZeroUsize,
    ) -> Result<(), &'static str> {
        if notice.shortcut != PlaybackShortcut::Next {
            return Err("This shortcut does not advance playback.");
        }
        if !self.owns(receipt) || !notice.scope.run().is_some_and(|run| receipt.shortcut_run() == Some(run)) {
            bridge.refuse(notice);
            return Err("This playback session is no longer current.");
        }
        self.controller.next_pinned(
            notice.focus, PinnedNextGuard::Shortcut { notice, bridge },
            &mut NativeSequencePlaybackPlatform::new(Some(clipboard_owner.get())),
        ).map_err(|error| error.message())
    }

    /// Bind only the already-admitted run. Startup and the first effect keep
    /// their normal semantics until the application publishes this run scope.
    pub fn bind_shortcut_cancel(
        &mut self, receipt: &ExplicitRunReceipt, generation: PlaybackShortcutGeneration,
        bridge: Arc<PlaybackShortcutBridge>,
    ) {
        if self.owns(receipt) && let Some(run) = receipt.shortcut_run() {
            self.controller.bind_shortcut_cancel(run, generation, bridge);
        }
    }

    pub fn take_pinned_next_refusal(&mut self, receipt: &ExplicitRunReceipt) -> Option<&'static str> {
        if self.receipt.as_ref() != Some(receipt) { return None; }
        self.controller.take_pinned_next_refusal().map(SequencePlaybackError::message)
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

        fn observe_target(&mut self, expected: &SequenceTarget) -> TargetObservation {
            if !self.target.as_ref().is_some_and(|target| {
                (target.hwnd(), target.process_id(), target.thread_id())
                    == (expected.hwnd(), expected.process_id(), expected.thread_id())
            }) {
                return TargetObservation::Other;
            }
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
    fn explicit_playback_escape_only_survives_ctrl_v_policy_revocation_and_cannot_resurrect() {
        use crate::hotkey::launcher_invocation::{InputProvenance, KeyEvent, KeyTransition};
        use crate::paste_sequence::admission::{PasteAdmissionBridge, PasteFocus, PhysicalPasteNotice, PhysicalPasteReducer};
        use std::sync::{Arc, mpsc};

        for mode in [PlaybackMode::Automatic, PlaybackMode::ManualAdvance] {
            let bridge = Arc::new(PasteAdmissionBridge::default());
            let (wake, _wake_receiver) = mpsc::channel();
            bridge.install_wake(wake);
            bridge.observer_live(true);
            let mut playback = ExplicitPlayback::default();
            let mut platform = FakePlatform::new();
            let receipt = accepted(playback.start_with_policy_admission(
                ready(mode, &["first", "second"]), &mut platform, Some(&bridge), None, false,
                PasteAdmissionBridge::configure_observed_paste_session,
            ));
            let lease = receipt.1.as_ref().unwrap();
            assert!(receipt.owns_input_notice(lease.owner, lease.generation));
            assert!(!receipt.owns_physical_notice(lease.owner, lease.generation));
            assert!(!bridge.escape_available(lease.owner, lease.generation));
            assert!(receipt.update_escape(true));
            bridge.invalidate_route_policy();
            assert!(bridge.escape_available(lease.owner, lease.generation));
            assert!(receipt.input_lease_current());
            assert!(bridge.take_failure().is_none());

            let mut reducer = PhysicalPasteReducer::new([false; 9]);
            let mut escape = |transition| reducer.process(KeyEvent {
                vk: 0x1B, transition, provenance: InputProvenance::Physical, at: 0,
            }, Some(PasteFocus { hwnd: 10, process_id: 20, thread_id: 30 }), std::process::id(), true, &bridge);
            assert!(escape(KeyTransition::Down));
            assert!(!receipt.update_escape(true));
            assert!(!receipt.input_lease_current());
            assert!(matches!(bridge.take_notice(), Some(PhysicalPasteNotice::Cancel { owner, generation }) if receipt.owns_input_notice(owner, generation)));
            assert!(playback.cancel(&receipt, platform.now));
            assert!(escape(KeyTransition::Up));
            assert!(!escape(KeyTransition::Down));
            assert_eq!(platform.published, ["first"]);
            assert_eq!(platform.pastes, 1);
        }
    }

    #[test]
    fn explicit_physical_start_waits_without_io_and_fences_pending_paste_by_policy() {
        use crate::hotkey::launcher_invocation::{InputProvenance, KeyEvent, KeyTransition};
        use crate::paste_sequence::admission::{
            PasteAdmissionBridge, PasteFocus, PhysicalPasteAvailability, PhysicalPasteNotice,
            PhysicalPastePolicy, PhysicalPasteReducer,
        };
        use std::sync::{Arc, mpsc};

        let bridge = Arc::new(PasteAdmissionBridge::default());
        let (wake, wake_receiver) = mpsc::channel();
        bridge.install_wake(wake);
        bridge.observer_live(true);
        let revision = bridge.route_revision();
        let observer = bridge.live_observer_epoch().unwrap();
        let policy = PhysicalPastePolicy { revision, availability: PhysicalPasteAvailability::Available };
        assert!(bridge.acknowledge_observed_route_policy(&policy, observer));
        let proof = bridge.observed_paste_policy(revision, observer).unwrap();

        let mut playback = ExplicitPlayback::default();
        let mut platform = FakePlatform::new();
        let receipt = accepted(playback.start_using_policy(
            ready(PlaybackMode::PasteToAdvance, &["first", "second"]),
            &mut platform,
            Some((proof, &bridge)),
        ));
        assert_eq!(playback.snapshot().status, ExplicitPlaybackStatus::AwaitPaste);
        assert!(receipt.input_lease_current());
        assert!(playback.next_using(&receipt, &mut platform).is_err());
        assert!(platform.published.is_empty());
        assert_eq!(platform.pastes, 0);

        let mut reducer = PhysicalPasteReducer::new([false; 9]);
        let focus = PasteFocus { hwnd: 10, process_id: 20, thread_id: 30 };
        let mut key = |vk, transition| reducer.process(
            KeyEvent { vk, transition, provenance: InputProvenance::Physical, at: 0 },
            Some(focus), std::process::id(), true, &bridge,
        );
        assert!(!key(0xA2, KeyTransition::Down));
        assert!(key(0x56, KeyTransition::Down));
        let PhysicalPasteNotice::Paste(first) = bridge.take_notice().unwrap() else { panic!("expected checked input"); };
        assert!(receipt.owns_physical_notice(first.owner, first.generation));
        playback.physical_paste_using(&receipt, first, &mut platform).unwrap();
        assert_eq!(platform.published, ["first"]);
        assert_eq!(platform.pastes, 1);
        platform.now += playback.next_wake_after(&receipt, platform.now).unwrap();
        playback.tick_using(&receipt, &mut platform);
        assert_eq!(playback.snapshot().status, ExplicitPlaybackStatus::AwaitPaste);

        assert!(key(0x56, KeyTransition::Up));
        assert!(key(0x56, KeyTransition::Down));
        let PhysicalPasteNotice::Paste(second) = bridge.take_notice().unwrap() else { panic!("expected second input"); };
        while wake_receiver.try_recv().is_ok() {}
        bridge.invalidate_route_policy();
        assert!(!receipt.input_lease_current());
        assert!(wake_receiver.try_recv().is_ok());
        assert!(playback.physical_paste_using(&receipt, second, &mut platform).is_err());
        assert_eq!(platform.published, ["first"]);
        assert_eq!(platform.pastes, 1);
        assert!(playback.cancel(&receipt, platform.now));
        assert!(matches!(
            playback.start_using_policy(ready(PlaybackMode::PasteToAdvance, &["stale"]), &mut platform, Some((proof, &bridge))),
            ExplicitStart::Rejected { .. }
        ));
    }

    #[test]
    fn explicit_physical_configure_race_preserves_exact_ready_and_never_hides() {
        use crate::paste_sequence::admission::{PasteAdmissionBridge, PhysicalPasteAvailability, PhysicalPastePolicy};
        use std::sync::{Arc, mpsc};

        let bridge = Arc::new(PasteAdmissionBridge::default());
        let (wake, _wake_receiver) = mpsc::channel();
        bridge.install_wake(wake);
        bridge.observer_live(true);
        let policy = || {
            let observer = bridge.live_observer_epoch().unwrap();
            let revision = bridge.route_revision();
            let policy = PhysicalPastePolicy { revision, availability: PhysicalPasteAvailability::Available };
            assert!(bridge.acknowledge_observed_route_policy(&policy, observer));
            bridge.observed_paste_policy(revision, observer).unwrap()
        };
        let first = policy();
        let mut playback = ExplicitPlayback::default();
        let mut platform = FakePlatform::new();
        let rejected = playback.start_with_policy_admission(
            ready(PlaybackMode::PasteToAdvance, &["exact frozen step"]),
            &mut platform,
            Some(&bridge), Some(first), false,
            |bridge, owner, generation, proof, escape| {
                bridge.invalidate_route_policy();
                bridge.configure_observed_paste_session(owner, generation, proof, escape)
            },
        );
        let ExplicitStart::Rejected { ready, .. } = rejected else { panic!("expected reusable Ready"); };
        assert_eq!(ready.0.step_text(0), Some("exact frozen step"));
        assert_eq!(playback.snapshot().status, ExplicitPlaybackStatus::Idle);
        assert!(!playback.snapshot().pending);
        assert!(platform.published.is_empty());
        assert_eq!(platform.pastes, 0);

        let receipt = accepted(playback.start_using_policy(ready, &mut platform, Some((policy(), &bridge))));
        assert!(receipt.input_lease_current());
        receipt.revoke_input();
        assert!(!receipt.input_lease_current());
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
    fn explicit_manual_run_rebinds_cancel_to_the_acknowledged_generation() {
        use crate::hotkey::launcher_invocation::playback_shortcuts::{
            PlaybackShortcutBridge, PlaybackShortcutGeneration, PlaybackShortcutScope, RunEditFence,
        };
        use crate::paste_sequence::admission::PasteFocus;
        use std::sync::{Arc, mpsc};

        let (wake, _receiver) = mpsc::channel();
        let bridge = Arc::new(PlaybackShortcutBridge::new(wake));
        let prior = PlaybackShortcutGeneration { observer: 1, routes: 1 };
        let installed = PlaybackShortcutGeneration { observer: 1, routes: 2 };
        let focus = PasteFocus { hwnd: 10, process_id: 20, thread_id: 30 };
        let mut platform = FakePlatform::new();
        let mut playback = ExplicitPlayback::default();
        let receipt = accepted(playback.start_using(
            ready(PlaybackMode::ManualAdvance, &["first", "must not publish"]), &mut platform,
        ));
        let run = receipt.shortcut_run().unwrap();
        let advance = playback.snapshot().step.unwrap().0 as u64;
        let scope = PlaybackShortcutScope::Run { run, advance: Some(advance) };
        let wake_after = playback.next_wake_after(&receipt, platform.now).unwrap();

        bridge.acknowledge(prior);
        playback.bind_shortcut_cancel(&receipt, prior, bridge.clone());
        bridge.publish_scope(prior, Some(scope));
        assert_eq!(bridge.fence_run_for_edit(prior, run, advance), RunEditFence::Fenced);
        assert!(!bridge.admit_test_cancel(prior, focus));

        bridge.acknowledge(installed);
        playback.bind_shortcut_cancel(&receipt, installed, bridge.clone());
        bridge.publish_scope(installed, Some(scope));
        assert!(!bridge.admit_test_cancel(prior, focus));
        assert!(bridge.admit_test_cancel(installed, focus));
        platform.now += wake_after;
        assert!(playback.next_using(&receipt, &mut platform).is_err());
        assert_eq!(playback.snapshot().status, ExplicitPlaybackStatus::Cancelled);
        assert_eq!(platform.published, ["first"]);
        assert_eq!(platform.pastes, 1);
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
