//! Open exactly the occurrence named by a live Inbox record. Calendar loading
//! uses the usual pending-open lease, without the search route's state write.
use super::*;
use crate::gpui_frontend::notification_inbox::related::Origin;
use multi_launcher::platform::app_data::AppDataRoot;

#[derive(Clone)]
pub(super) struct Request {
    origin: Origin,
    profile: AppDataRoot,
    slot: OwnerSlot,
    // None only when the Calendar owner has not published its initial result.
    snapshot: Option<Arc<CheckedCalendarSnapshot>>,
}

fn source_current<T>(issued: Option<&Arc<T>>, live: Option<&Arc<T>>) -> bool {
    issued.is_none_or(|expected| live.is_some_and(|actual| Arc::ptr_eq(expected, actual)))
}

// Distinguish a pending first load from a failed or contended owner.
fn published_snapshot(slot: &OwnerSlot) -> Result<Option<Arc<CheckedCalendarSnapshot>>, ()> {
    let slot = slot.try_lock().map_err(|_| ())?;
    slot.as_ref()
        .map(|result| {
            result
                .as_ref()
                .map(|owner| owner.snapshot())
                .map_err(|_| ())
        })
        .transpose()
}

impl Request {
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        if root.restart_admission.is_fenced()
            || root.plugin_membership_uncertain
            || !root.calendar_membership_enabled()
            || root.app_data_root.path() != self.profile.path()
            || !Arc::ptr_eq(&root.calendar_owner, &self.slot)
            || !self.origin.current(root, cx)
            || !root
                .calendar_child_host
                .can_admit(cx, child::Kind::Details, false)
        {
            return false;
        }
        published_snapshot(&self.slot)
            .is_ok_and(|snapshot| source_current(self.snapshot.as_ref(), snapshot.as_ref()))
    }
    fn occurrence(&self, snapshot: &CheckedCalendarSnapshot) -> Option<EventInstance> {
        if !snapshot.actionable {
            return None;
        }
        let instance = self
            .origin
            .fact()
            .calendar_occurrence(&self.profile, &snapshot.events)?;
        unique_event(snapshot, &instance)?;
        Some(instance)
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn open_inbox_calendar(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.root_window != Some(window.window_handle())
            || self.native_window.is_none_or(|native| {
                checked_native_window(window).ok().flatten() != Some(native)
                    || current_foreground_identity() != Some(native.identity)
            })
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.calendar_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.blocks_root_close()
                    || view.details_lease.is_some()
                    || (view.open && !view.transfer_ready())
            })
        {
            return false;
        }
        let Ok(snapshot) = published_snapshot(&self.calendar_owner) else {
            return false;
        };
        let request = Request {
            origin,
            profile: self.app_data_root.clone(),
            slot: self.calendar_owner.clone(),
            snapshot,
        };
        if !request.current(self, cx)
            || request
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| request.occurrence(snapshot).is_none())
        {
            return false;
        }
        let query = self.query.read(cx).value().to_string();
        self.mount_calendar_view(query, OpenRoute::Inbox(request), None, window, cx);
        true
    }
}

impl CalendarView {
    pub(super) fn inbox_receipt_current(
        &self,
        request: &Request,
        receipt: &AgendaReceipt,
        cx: &App,
    ) -> bool {
        self.root
            .upgrade()
            .is_some_and(|root| request.current(root.read(cx), cx))
            && request
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| Arc::ptr_eq(snapshot, &receipt.snapshot))
            && request
                .occurrence(&receipt.snapshot)
                .is_some_and(|live| same_occurrence(&live, &receipt.instance))
    }

    pub(super) fn open_inbox_occurrence(
        &mut self,
        mut request: Request,
        snapshot: Arc<CheckedCalendarSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restore_popout = false;
        self.revoke_open();
        if !source_current(request.snapshot.as_ref(), Some(&snapshot))
            || !self.transfer_ready()
            || self.details_lease.is_some()
        {
            return;
        }
        request.snapshot = Some(snapshot.clone());
        let Some(instance) = request.occurrence(&snapshot) else {
            return;
        };
        let selected_day = instance.start.date();
        let mode = self.mode;
        let Some((range_start, range_end)) = agenda_range(selected_day, mode) else {
            return;
        };
        let receipt = AgendaReceipt {
            snapshot,
            selected_day,
            mode,
            range_start,
            range_end,
            instance,
        };
        if !self.inbox_receipt_current(&request, &receipt, cx)
            || !agenda_receipt_is_current(&receipt.snapshot, selected_day, mode, &receipt)
        {
            return;
        }
        self.day = selected_day;
        self.select_checked(receipt, Some(request), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn calendar_inbox_pending_owner_is_distinct_from_failed_or_contended_load() {
        let slot: OwnerSlot = Arc::new(Mutex::new(None));
        assert!(matches!(published_snapshot(&slot), Ok(None)));
        {
            let mut pending = slot.lock().unwrap();
            assert!(published_snapshot(&slot).is_err());
            *pending = Some(Err("load failed".to_string()));
        }
        assert!(published_snapshot(&slot).is_err());
    }

    #[::core::prelude::v1::test]
    fn calendar_inbox_loading_binds_first_publication_then_rejects_replacement() {
        let first = Arc::new(4);
        assert!(source_current::<u64>(None, None));
        assert!(source_current(None, Some(&first)));
        assert!(source_current(Some(&first), Some(&first.clone())));
        assert!(!source_current(Some(&first), None));
        assert!(!source_current(Some(&first), Some(&Arc::new(4))));
    }
}
