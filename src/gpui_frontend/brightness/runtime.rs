//! One lazy helper owner. Its receiver remains live when the pane or root is hidden.
use super::*;
use multi_launcher::brightness_service::{
    BrightnessCompletion, BrightnessRequestTicket, BrightnessService, BrightnessSetDisposition,
    BrightnessShutdownReport,
};

trait Service {
    type Ticket;
    fn submit(&self, request: &PendingRequest) -> Result<Self::Ticket, BrightnessFailure>;
    fn receive(ticket: &Self::Ticket) -> Option<BrightnessCompletion>;
    fn request_shutdown(&self);
    fn try_join(&mut self) -> Result<Option<BrightnessShutdownReport>, BrightnessFailure>;
    fn terminal(&self) -> bool;
}

impl Service for BrightnessService {
    type Ticket = BrightnessRequestTicket;
    fn submit(&self, request: &PendingRequest) -> Result<Self::Ticket, BrightnessFailure> {
        match request {
            PendingRequest::Refresh(_) => self.refresh(),
            PendingRequest::Set {
                target, percent, ..
            } => self.set(target, *percent),
        }
    }
    fn receive(ticket: &Self::Ticket) -> Option<BrightnessCompletion> {
        ticket.try_recv()
    }
    fn request_shutdown(&self) {
        BrightnessService::request_shutdown(self);
    }
    fn try_join(&mut self) -> Result<Option<BrightnessShutdownReport>, BrightnessFailure> {
        self.try_join_shutdown()
    }
    fn terminal(&self) -> bool {
        self.shutdown_terminal_published()
    }
}

struct Pending<T> {
    request: PendingRequest,
    ticket: T,
    _permit: EffectPermit,
}

pub(super) enum Delivery {
    Waiting,
    JoinAgain,
    Completed(PendingRequest, BrightnessCompletion, EffectPermit),
    Retired(Option<String>),
}

struct Run<S: Service> {
    service: S,
    pending: Option<Pending<S::Ticket>>,
    retiring: bool,
}

impl<S: Service> Run<S> {
    fn new(service: S) -> Self {
        Self {
            service,
            pending: None,
            retiring: false,
        }
    }

    fn submit(&mut self, request: PendingRequest, permit: EffectPermit) -> Result<(), String> {
        if self.retiring || self.pending.is_some() || !request.is_current() {
            return Err("The monitor request is no longer current.".into());
        }
        let ticket = self
            .service
            .submit(&request)
            .map_err(|failure| failure_message(&failure))?;
        self.pending = Some(Pending {
            request,
            ticket,
            _permit: permit,
        });
        Ok(())
    }

    fn close(&mut self) {
        if !self.retiring {
            self.retiring = true;
            self.service.request_shutdown();
        }
    }

    fn poll(&mut self) -> Delivery {
        if self.retiring {
            return match self.service.try_join() {
                Ok(None) if self.service.terminal() => Delivery::JoinAgain,
                Ok(None) => Delivery::Waiting,
                result => Delivery::Retired(self.notice(result.err())),
            };
        }
        let Some(completion) = self.pending.as_ref().and_then(|p| S::receive(&p.ticket)) else {
            return Delivery::Waiting;
        };
        let Some(pending) = self.pending.take() else {
            return Delivery::Waiting;
        };
        Delivery::Completed(pending.request, completion, pending._permit)
    }

    // Cancel revokes the mount, not the fact that a native Set may already
    // have happened. Drain its own receiver only after the helper has exited.
    fn notice(&mut self, failure: Option<BrightnessFailure>) -> Option<String> {
        let mut messages = Vec::new();
        if let Some(pending) = self.pending.take() {
            match S::receive(&pending.ticket) {
                Some(BrightnessCompletion::Set(Err(error)))
                    if error.set_disposition == Some(BrightnessSetDisposition::Unknown) =>
                {
                    messages.push(unknown_set_failure_message(&error))
                }
                Some(BrightnessCompletion::Set(Ok(ack))) => messages.push(format!(
                    "Previous Set completed. Monitor reported {}%.",
                    ack.readback_percent
                )),
                Some(
                    BrightnessCompletion::Set(Err(error))
                    | BrightnessCompletion::Refreshed(Err(error)),
                ) if matches!(
                    error.kind,
                    BrightnessFailureKind::HandleCleanupFailure
                        | BrightnessFailureKind::HelperCleanupFailure
                ) =>
                {
                    messages.push(failure_message(&error))
                }
                None if matches!(pending.request, PendingRequest::Set { .. }) => messages.push(
                    "The previous Set outcome is unknown. Check the current monitor level.".into(),
                ),
                _ => {}
            }
        }
        if let Some(failure) = failure {
            let mut message = format!(
                "Previous monitor session cleanup failed: {}",
                failure_message(&failure)
            );
            if let Some(cleanup) = failure.process_cleanup {
                message.push_str(&format!(" Cleanup status: {}.", cleanup_label(cleanup)));
            }
            if let Some(code) = failure.native_code {
                message.push_str(&format!(" Native code {code}."));
            }
            messages.push(message);
        }
        (!messages.is_empty()).then(|| messages.join(" "))
    }
}

// The application retains this slot past root removal. It cannot lose the
// helper or drop its blocking JoinHandle during a GPUI render/update.
#[derive(Clone, Default)]
pub(in crate::gpui_frontend) struct Lifetime {
    slot: Rc<RefCell<Option<Run<BrightnessService>>>>,
    pub(super) wake: Arc<HashWakeSignal>,
}

impl Lifetime {
    pub(super) fn active(&self) -> bool {
        self.slot.borrow().is_some()
    }
    pub(super) fn start(&self) -> bool {
        let mut slot = self.slot.borrow_mut();
        if slot.is_some() {
            return false;
        }
        let wake = self.wake.clone();
        *slot = Some(Run::new(BrightnessService::new_with_wake_callback(
            Arc::new(move || wake.notify()),
        )));
        true
    }

    pub(super) fn submit(
        &self,
        request: PendingRequest,
        permit: EffectPermit,
    ) -> Result<(), String> {
        self.slot
            .borrow_mut()
            .as_mut()
            .ok_or("The monitor service is not ready.")?
            .submit(request, permit)
    }

    pub(in crate::gpui_frontend) fn request_shutdown(&self) {
        if let Some(run) = self.slot.borrow_mut().as_mut() {
            run.close();
            self.wake.notify();
        }
    }

    pub(super) fn poll(&self) -> Delivery {
        let mut slot = self.slot.borrow_mut();
        let Some(run) = slot.as_mut() else {
            return Delivery::Waiting;
        };
        let result = run.poll();
        if matches!(result, Delivery::Retired(_)) {
            *slot = None;
        }
        result
    }

    /// Only after GPUI's native event loop has returned.
    pub(in crate::gpui_frontend) fn finish(&self) -> Result<(), String> {
        self.wake.close();
        if let Some(mut run) = self.slot.borrow_mut().take() {
            run.close();
            let failure = run.service.shutdown().err();
            let cleanup_failed = failure.is_some();
            if let Some(notice) = run.notice(failure) {
                if cleanup_failed {
                    return Err(notice);
                }
                tracing::warn!(%notice,"Brightness retired during shutdown");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        BrightnessActionReceipt, BrightnessDraftState, BrightnessPanelEvent, InventoryStamp,
        MountOwner, PendingRequest,
    };
    use super::{Delivery, Run, Service};
    use crate::gpui_restart::RestartAdmission;
    use multi_launcher::brightness_service::{
        BrightnessCompletion, BrightnessFailure, BrightnessFailureKind,
        BrightnessSetAcknowledgement, BrightnessSetDisposition, BrightnessShutdownReport,
        MonitorTarget, NativeBrightnessRange,
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        sync::Arc,
    };

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<Option<(MonitorTarget, u8)>>>,
        reply: Rc<RefCell<Option<BrightnessCompletion>>>,
        stops: Cell<usize>,
        terminal: bool,
        joined: bool,
    }

    impl Service for Fake {
        type Ticket = Rc<RefCell<Option<BrightnessCompletion>>>;
        fn submit(&self, request: &PendingRequest) -> Result<Self::Ticket, BrightnessFailure> {
            self.calls.borrow_mut().push(match request {
                PendingRequest::Refresh(_) => None,
                PendingRequest::Set {
                    target, percent, ..
                } => Some((target.clone(), *percent)),
            });
            Ok(self.reply.clone())
        }
        fn receive(ticket: &Self::Ticket) -> Option<BrightnessCompletion> {
            ticket.borrow_mut().take()
        }
        fn request_shutdown(&self) {
            self.stops.set(self.stops.get() + 1);
        }
        fn terminal(&self) -> bool {
            self.terminal
        }
        fn try_join(&mut self) -> Result<Option<BrightnessShutdownReport>, BrightnessFailure> {
            Ok(self.joined.then_some(BrightnessShutdownReport {
                helper_cleanup: None,
            }))
        }
    }

    fn fixture(owner: &MountOwner) -> (BrightnessActionReceipt, MonitorTarget) {
        let target:MonitorTarget=serde_json::from_value(serde_json::json!({
            "session":13,"generation":5,"id":3,
            "identity":{"logical_device":"fake","logical_index":0,"physical_index":2,"description":"Display"}
        })).unwrap();
        let receipt = BrightnessActionReceipt {
            mount: owner.attach(),
            host: gpui_kit::WindowId::from(1),
            revision: 7,
            inventory: Some(InventoryStamp {
                session: target.session,
                generation: target.generation,
            }),
        };
        (receipt, target)
    }
    fn set(receipt: &BrightnessActionReceipt, target: &MonitorTarget) -> PendingRequest {
        PendingRequest::Set {
            receipt: receipt.clone(),
            target: target.clone(),
            percent: 40,
            draft_at_submit: 40,
        }
    }

    #[test]
    fn stale_target_and_duplicate_set_cannot_reach_the_helper() {
        let owner = MountOwner::default();
        let admission = Arc::new(RestartAdmission::default());
        let (receipt, target) = fixture(&owner);
        let mut run = Run::new(Fake::default());
        let mut changed = target.clone();
        changed.generation += 1;
        assert!(
            run.submit(set(&receipt, &changed), admission.admit().unwrap())
                .is_err()
        );
        let request = set(&receipt, &target);
        let mut event = BrightnessPanelEvent::SetLevel {
            receipt: receipt.clone(),
            target: target.clone(),
            percent: 40,
            draft_at_submit: 40,
        };
        assert!(request.matches_event(&event));
        if let BrightnessPanelEvent::SetLevel { percent, .. } = &mut event {
            *percent = 80;
        }
        assert!(!request.matches_event(&event));
        run.submit(request, admission.admit().unwrap()).unwrap();
        assert!(
            run.submit(set(&receipt, &target), admission.admit().unwrap())
                .is_err()
        );
        assert_eq!(
            *run.service.calls.borrow(),
            vec![Some((target.clone(), 40))]
        );
        let range = NativeBrightnessRange {
            minimum: 0,
            current: 41,
            maximum: 100,
        };
        run.service.reply.replace(Some(BrightnessCompletion::Set(Ok(
            BrightnessSetAcknowledgement {
                target: target.clone(),
                requested_percent: 40,
                native_range_before: range,
                applied_native: 40,
                readback: range,
                readback_percent: 41,
            },
        ))));
        let Delivery::Completed(request, BrightnessCompletion::Set(Ok(ack)), permit) = run.poll()
        else {
            panic!("missing exact reply")
        };
        assert!(request.receipt().matches(&receipt));
        assert_eq!(ack.target, target);
        let mut draft = BrightnessDraftState::default();
        draft.levels.insert(target.identity.clone(), 40);
        draft.acknowledge(&target, 40, ack.readback_percent);
        assert_eq!(draft.levels[&target.identity], 41);
        draft.levels.insert(target.identity.clone(), 72);
        draft.acknowledge(&target, 40, ack.readback_percent);
        assert_eq!(draft.levels[&target.identity], 72);
        drop(permit);
        owner.retire();
        assert!(
            run.submit(set(&receipt, &target), admission.admit().unwrap())
                .is_err()
        );
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn cancel_drains_an_entered_set_and_keeps_the_unknown_outcome() {
        let owner = MountOwner::default();
        let (receipt, target) = fixture(&owner);
        let admission = Arc::new(RestartAdmission::default());
        let mut run = Run::new(Fake::default());
        run.submit(set(&receipt, &target), admission.admit().unwrap())
            .unwrap();
        owner.retire();
        run.close();
        run.close();
        assert_eq!(run.service.stops.get(), 1);
        assert!(matches!(run.poll(), Delivery::Waiting));
        run.service
            .reply
            .replace(Some(BrightnessCompletion::Set(Err(BrightnessFailure {
                kind: BrightnessFailureKind::Cancelled,
                operation: None,
                native_code: None,
                process_cleanup: None,
                set_disposition: Some(BrightnessSetDisposition::Unknown),
                set_cause: None,
            }))));
        run.service.terminal = true;
        assert!(matches!(run.poll(), Delivery::JoinAgain));
        assert_eq!(admission.pending_effects(), 1);
        run.service.joined = true;
        let Delivery::Retired(Some(notice)) = run.poll() else {
            panic!("unacknowledged retirement")
        };
        assert!(notice.contains("Set outcome is unknown"));
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn cancel_during_refresh_rejects_more_work_until_retirement() {
        let owner = MountOwner::default();
        let (receipt, target) = fixture(&owner);
        let admission = Arc::new(RestartAdmission::default());
        let mut run = Run::new(Fake::default());
        run.submit(
            PendingRequest::Refresh(receipt.clone()),
            admission.admit().unwrap(),
        )
        .unwrap();
        assert!(matches!(run.poll(), Delivery::Waiting));
        run.close();
        assert!(
            run.submit(set(&receipt, &target), admission.admit().unwrap())
                .is_err()
        );
        run.service
            .reply
            .replace(Some(BrightnessCompletion::Cancelled));
        run.service.joined = true;
        assert!(matches!(run.poll(), Delivery::Retired(None)));
        assert_eq!(*run.service.calls.borrow(), vec![None]);
        assert_eq!(admission.pending_effects(), 0);
    }
}
