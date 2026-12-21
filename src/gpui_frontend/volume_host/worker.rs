//! The UI commits Set while it still owns the checked panel and provider.
//! Only the worker waits. Native endpoint resolution follows that decision.
use super::*;
use external_launch::EffectGate;
use std::{
    sync::mpsc::{SyncSender, sync_channel},
    thread::{self, JoinHandle},
};

pub(super) enum Outcome {
    Read(Result<MasterSnapshot, VolumeError>),
    Set(Result<MasterAck, VolumeError>),
    Sessions(Result<multi_launcher::actions::system::session_volume::SessionScan, String>),
    Session(Result<multi_launcher::actions::system::session_volume::SessionSnapshot, String>),
}

pub(super) struct Approval {
    gate: Arc<EffectGate>,
    requested: Arc<AtomicBool>,
    answer: std::sync::mpsc::Receiver<()>,
    wake: Arc<HashWakeSignal>,
}

impl Approval {
    pub(super) fn await_admission(self) -> bool {
        self.request();
        self.admitted()
    }

    fn request(&self) {
        self.requested.store(true, Ordering::Release);
        self.wake.notify();
    }

    fn admitted(self) -> bool {
        if self.answer.recv_timeout(Duration::from_secs(5)).is_err() {
            self.gate.revoke_pending();
            return false;
        }
        self.gate.is_entered()
    }
}

pub(super) struct Decision {
    pub(super) event: VolumePanelEvent,
    gate: Arc<EffectGate>,
    answer: SyncSender<()>,
}

impl Decision {
    /// Called synchronously in the same UI callback that validated the exact
    /// pending event. After this claim, close can only drain the operation.
    pub(super) fn settle(self, admission: &RestartAdmission, current: bool) {
        let entered = current
            && admission
                .claim_if_unfenced(|| self.gate.claim(|| receipt(&self.event).mount.is_current()))
                .unwrap_or(false);
        if !entered {
            self.gate.revoke_pending();
        }
        // This merely wakes the worker. The gate owns the one-shot decision.
        let _ = self.answer.try_send(());
    }
}

pub(super) struct Job<T = Outcome> {
    pub(super) event: VolumePanelEvent,
    pub(super) gate: Arc<EffectGate>,
    requested: Arc<AtomicBool>,
    answer: SyncSender<()>,
    worker: JoinHandle<T>,
    terminal: Arc<AtomicBool>,
    _permit: EffectPermit,
}

struct WakeOnExit(Arc<HashWakeSignal>, Arc<AtomicBool>);
impl Drop for WakeOnExit {
    fn drop(&mut self) {
        self.1.store(true, Ordering::Release);
        self.0.notify();
    }
}

impl<T: Send + 'static> Job<T> {
    fn start(
        slot: &mut Option<Self>,
        event: VolumePanelEvent,
        permit: EffectPermit,
        wake: Arc<HashWakeSignal>,
        work: impl FnOnce(Approval) -> T + Send + 'static,
    ) -> Result<Arc<EffectGate>, String> {
        if slot.is_some() || !receipt(&event).mount.is_current() {
            return Err("Another volume request is still closing.".into());
        }
        let gate = Arc::new(EffectGate::default());
        let requested = Arc::new(AtomicBool::new(false));
        let (answer, rx) = sync_channel(1);
        let approval = Approval {
            gate: gate.clone(),
            requested: requested.clone(),
            answer: rx,
            wake: wake.clone(),
        };
        let terminal = Arc::new(AtomicBool::new(false));
        let done = terminal.clone();
        let worker = thread::Builder::new()
            .name("master-volume".into())
            .spawn(move || {
                let _done = WakeOnExit(wake, done);
                work(approval)
            })
            .map_err(|error| format!("Could not start the volume worker. {error}"))?;
        *slot = Some(Self {
            event,
            gate: gate.clone(),
            requested,
            answer,
            worker,
            terminal,
            _permit: permit,
        });
        Ok(gate)
    }

    fn cancel(&self) {
        self.gate.revoke_pending();
        let _ = self.answer.try_send(());
    }

    fn approval(&self) -> Option<Decision> {
        self.requested
            .swap(false, Ordering::AcqRel)
            .then(|| Decision {
                event: self.event.clone(),
                gate: self.gate.clone(),
                answer: self.answer.clone(),
            })
    }
}

impl Job {
    pub(super) fn join(self) -> (VolumePanelEvent, Outcome, EffectPermit) {
        let result = self.worker.join().unwrap_or_else(|_| {
            let message = "The volume worker stopped unexpectedly.".to_owned();
            match &self.event {
                VolumePanelEvent::SetMaster { .. } if self.gate.is_entered() => {
                    Outcome::Set(Err(VolumeError::ReadbackUnknown(message)))
                }
                VolumePanelEvent::SetMaster { .. } => {
                    Outcome::Set(Err(VolumeError::Unavailable(message)))
                }
                VolumePanelEvent::ReadSessions { .. } => Outcome::Sessions(Err(message)),
                VolumePanelEvent::Session { .. } => Outcome::Session(Err(message)),
                _ => Outcome::Read(Err(VolumeError::Unavailable(message))),
            }
        });
        (self.event, result, self._permit)
    }
}

/// Cloned before RootWindow creation, so app quit can still revoke and drain
/// the exact worker after root removal. Never join a live worker in a UI pass.
#[derive(Clone, Default)]
pub(in crate::gpui_frontend) struct Lifetime {
    slot: Rc<RefCell<Option<Job>>>,
    pub(super) wake: Arc<HashWakeSignal>,
}

impl Lifetime {
    pub(super) fn start(
        &self,
        event: VolumePanelEvent,
        permit: EffectPermit,
        work: impl FnOnce(Approval) -> Outcome + Send + 'static,
    ) -> Result<Arc<EffectGate>, String> {
        Job::start(
            &mut self.slot.borrow_mut(),
            event,
            permit,
            self.wake.clone(),
            work,
        )
    }
    pub(super) fn active(&self) -> bool {
        self.slot.borrow().is_some()
    }

    pub(super) fn approval(&self) -> Option<Decision> {
        self.slot.borrow().as_ref()?.approval()
    }

    pub(super) fn terminal(&self) -> bool {
        self.slot
            .borrow()
            .as_ref()
            .is_some_and(|job| job.terminal.load(Ordering::Acquire))
    }
    pub(super) fn take_finished(&self) -> Option<Job> {
        self.slot
            .borrow_mut()
            .take_if(|job| job.worker.is_finished())
    }

    pub(in crate::gpui_frontend) fn request_shutdown(&self) {
        if let Some(job) = self.slot.borrow().as_ref() {
            job.cancel();
        }
    }
    pub(in crate::gpui_frontend) fn finish(&self) {
        self.wake.close();
        if let Some(job) = self.slot.borrow_mut().take() {
            job.cancel();
            let (_, result, _permit) = job.join();
            if let Outcome::Set(result) = result {
                match result {
                    Ok(ack) => tracing::info!(
                        percent = ack.observed.percent(),
                        "Volume Set completed during shutdown"
                    ),
                    Err(VolumeError::Cancelled) => {}
                    Err(error) => tracing::warn!(%error,"Volume Set retired during shutdown"),
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::{
        HashWakeSignal, MountOwner, RestartAdmission, VolumeActionReceipt, VolumePanelEvent,
        allowed_set,
    };
    use super::Job;
    use std::sync::{Arc, mpsc::channel};

    fn ticket(owner: &MountOwner) -> VolumeActionReceipt {
        VolumeActionReceipt {
            mount: owner.attach(),
            host: gpui_kit::WindowId::from(1),
            revision: 7,
            endpoint_revision: Some(42),
        }
    }
    fn event(receipt: &VolumeActionReceipt) -> VolumePanelEvent {
        VolumePanelEvent::SetMaster {
            receipt: receipt.clone(),
            percent: 40,
            draft_at_submit: 40,
        }
    }

    #[test]
    fn set_requires_current_mount_endpoint_and_exact_draft() {
        let owner = MountOwner::default();
        let receipt = ticket(&owner);
        assert!(allowed_set(&receipt, 42, 40, 40));
        assert!(!allowed_set(&receipt, 43, 40, 40));
        assert!(!allowed_set(&receipt, 42, 39, 40));
        assert!(!allowed_set(&receipt, 42, 101, 101));
        let _replacement = owner.attach();
        assert!(!allowed_set(&receipt, 42, 40, 40));
    }

    #[test]
    fn cancel_before_entry_and_lost_foreground_prevent_fake_write() {
        for (cancel, ui_current, foreground) in [
            (true, true, true),
            (false, false, true),
            (false, true, false),
        ] {
            let owner = MountOwner::default();
            let receipt = ticket(&owner);
            let admission = Arc::new(RestartAdmission::default());
            let (ready, pending) = channel();
            let mut slot = None;
            let gate = Job::start(
                &mut slot,
                event(&receipt),
                admission.admit().unwrap(),
                Arc::new(HashWakeSignal::default()),
                move |approval| {
                    approval.request();
                    ready.send(()).unwrap();
                    approval.admitted() && foreground
                },
            )
            .unwrap();
            let job = slot.take().unwrap();
            pending.recv().unwrap();
            let decision = job.approval().unwrap();
            assert!(job.approval().is_none());
            if cancel {
                job.cancel();
            }
            decision.settle(&admission, ui_current);
            assert!(!job.worker.join().unwrap());
            assert_eq!(gate.is_entered(), !cancel && ui_current);
            drop(job._permit);
            assert_eq!(admission.pending_effects(), 0);
        }
    }

    #[test]
    fn entered_set_drains_one_fake_ack_even_after_cancel_and_rejects_duplicate() {
        let owner = MountOwner::default();
        let receipt = ticket(&owner);
        let request = event(&receipt);
        let admission = Arc::new(RestartAdmission::default());
        let wake = Arc::new(HashWakeSignal::default());
        let (ready, pending) = channel();
        let (finish, wait) = channel();
        let mut slot = None;
        Job::start(
            &mut slot,
            request.clone(),
            admission.admit().unwrap(),
            wake.clone(),
            move |approval| {
                approval.request();
                ready.send(()).unwrap();
                // Hold the worker before it receives the UI decision.
                wait.recv().unwrap();
                assert!(approval.admitted());
                41u8
            },
        )
        .unwrap();
        pending.recv().unwrap();
        slot.as_ref()
            .unwrap()
            .approval()
            .unwrap()
            .settle(&admission, true);
        assert!(Job::start(&mut slot, request, admission.admit().unwrap(), wake, |_| 0).is_err());
        let job = slot.take().unwrap();
        job.cancel();
        owner.retire();
        assert!(job.gate.is_entered());
        assert_eq!(admission.pending_effects(), 1);
        finish.send(()).unwrap();
        assert_eq!(job.worker.join().unwrap(), 41);
        drop(job._permit);
        assert_eq!(admission.pending_effects(), 0);
    }
}
