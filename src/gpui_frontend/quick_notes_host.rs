//! Window-bound editor transfer receipts for the retained Quick Notes view.
use super::*;
use multi_launcher::plugins::note::Note;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FocusTarget {
    Filter,
    DraftBody,
}

/// The exact attached presentation and Quick Notes editor focus that caused a
/// remembered cold Pop Out. A refresh may complete much later, so it must not
/// reuse the old intent after the launcher mount or editor focus has changed.
#[derive(Clone)]
pub(super) struct PreferredPopoutOrigin {
    pub mount: utility_mount::MountReceipt,
    pub host: AnyWindowHandle,
    pub native: Option<NativeWindow>,
    pub visibility_revision: u64,
    pub query: String,
    pub focus: FocusHandle,
    pub target: FocusTarget,
    pub lease: Arc<AtomicBool>,
}

/// Exact native Quick Notes row authority carried while its Note Editor opens.
/// The row projection and source host are both part of the receipt so a later
/// refresh, focus change, or replacement popup cannot reuse an earlier click.
#[derive(Clone)]
pub(super) struct NativeNoteOpenReceipt {
    pub view: gpui::EntityId,
    pub mount: utility_mount::MountReceipt,
    pub host: HostReceipt,
    pub window: AnyWindowHandle,
    pub native: NativeWindow,
    pub focus: FocusHandle,
    pub focus_lease: Arc<AtomicBool>,
    pub projection_generation: Arc<AtomicU64>,
    pub issued_projection_generation: u64,
    pub open_attempt: u64,
    pub note: Note,
    pub version: u64,
    pub filter: String,
}

pub(super) fn native_note_open_generations_current(
    issued_attempt: u64,
    current_attempt: u64,
    issued_projection: u64,
    current_projection: u64,
) -> bool {
    issued_attempt != 0
        && issued_attempt == current_attempt
        && issued_projection == current_projection
}

#[cfg(test)]
mod native_note_open_tests {
    use super::native_note_open_generations_current;

    #[test]
    fn native_note_open_requires_current_click_and_projection_generations() {
        assert!(native_note_open_generations_current(7, 7, 12, 12));
        assert!(!native_note_open_generations_current(6, 7, 12, 12));
        assert!(!native_note_open_generations_current(0, 0, 12, 12));
        assert!(!native_note_open_generations_current(7, 7, 11, 12));
    }
}

impl PreferredPopoutOrigin {
    pub fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.host.window_id() == other.host.window_id()
            && self.native == other.native
            && self.visibility_revision == other.visibility_revision
            && self.query == other.query
            && Arc::ptr_eq(&self.lease, &other.lease)
    }
}

pub(super) struct TransferTicket {
    pub transition: u64,
    pub presentation: u64,
    pub source: utility_mount::MountReceipt,
    pub source_window: WindowId,
    pub source_popout: bool,
    pub source_native: Option<NativeWindow>,
    pub source_host: Option<HostReceipt>,
    pub source_visibility_revision: u64,
    pub recovering_lost_host: bool,
    pub focus: FocusTarget,
}

pub(super) struct PreparedEditors {
    pub transition: u64,
    pub source: utility_mount::MountReceipt,
    pub destination: utility_mount::MountReceipt,
    pub destination_window: AnyWindowHandle,
    pub target_popout: bool,
    pub filter: Entity<InputState>,
    pub filter_receipt: Option<InputTransferReceipt>,
    pub body: Entity<TextareaState>,
    pub body_receipt: Option<TextareaTransferReceipt>,
    pub scroll: gpui_kit::UniformListScrollHandle,
    pub transfer_state: bool,
    pub subscriptions: Vec<Subscription>,
}

#[derive(Clone)]
pub(super) struct HostReceipt {
    pub mount: utility_mount::MountReceipt,
    pub transition: u64,
    pub presentation: u64,
    pub window: WindowId,
}

impl HostReceipt {
    pub fn matches(&self, other: &Self) -> bool {
        self.mount.matches(&other.mount)
            && self.transition == other.transition
            && self.presentation == other.presentation
            && self.window == other.window
    }
}

#[derive(Default)]
pub(super) struct HostAuthority {
    current: Mutex<Option<(HostReceipt, Arc<AtomicBool>)>>,
}

impl HostAuthority {
    pub fn install(&self, receipt: HostReceipt, live: Arc<AtomicBool>) {
        let mut current = self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if current.as_ref().is_some_and(|(old, old_live)| {
            old.matches(&receipt) && Arc::ptr_eq(old_live, &live)
        }) {
            return;
        }
        if let Some((_, old_live)) = current.replace((receipt, live)) {
            old_live.store(false, Ordering::Release);
        }
    }

    pub fn current(&self, receipt: &HostReceipt, window: WindowId) -> bool {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(live, liveness)| {
                live.matches(receipt)
                    && live.window == window
                    && liveness.load(Ordering::Acquire)
            })
    }

    pub fn retire(&self, receipt: &HostReceipt) -> bool {
        let mut current = self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !current.as_ref().is_some_and(|(live, _)| live.matches(receipt)) {
            return false;
        }
        if let Some((_, liveness)) = current.take() {
            liveness.store(false, Ordering::Release);
        }
        true
    }

    pub fn clear(&self) {
        let mut current = self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, liveness)) = current.take() {
            liveness.store(false, Ordering::Release);
        }
    }
}

pub(super) fn transfer_source_matches(
    ticket: &TransferTicket,
    transition: u64,
    presentation: u64,
    source: &utility_mount::MountReceipt,
    source_window: WindowId,
    source_popout: bool,
) -> bool {
    ticket.transition == transition
        && ticket.presentation == presentation
        && ticket.source.matches(source)
        && ticket.source_window == source_window
        && ticket.source_popout == source_popout
}

pub(super) fn prepared_destination_matches(
    ticket: &TransferTicket,
    prepared_transition: u64,
    prepared_source: &utility_mount::MountReceipt,
    prepared_destination: &utility_mount::MountReceipt,
    prepared_window: WindowId,
    prepared_popout: bool,
    transition: u64,
    source: &utility_mount::MountReceipt,
    destination: &utility_mount::MountReceipt,
    destination_window: WindowId,
    target_popout: bool,
) -> bool {
    ticket.transition == transition
        && prepared_transition == transition
        && ticket.source.matches(source)
        && prepared_source.matches(source)
        && prepared_destination.matches(destination)
        && destination.is_current()
        && prepared_window == destination_window
        && target_popout == prepared_popout
}

pub(super) fn lost_host_recovery_ready(
    open: bool,
    popout: bool,
    transition_pending: bool,
    loading: bool,
    save_pending: bool,
    admission_open: bool,
    exact_lost_host: bool,
) -> bool {
    open
        && popout
        && !transition_pending
        && !loading
        && !save_pending
        && admission_open
        && exact_lost_host
}

#[cfg(test)]
mod tests {
    use super::{
        FocusTarget, HostAuthority, HostReceipt, TransferTicket, lost_host_recovery_ready,
        prepared_destination_matches, transfer_source_matches,
    };
    use crate::gpui_frontend::utility_mount::MountOwner;
    use gpui_kit::WindowId;
    use std::sync::atomic::Ordering;

    #[test]
    fn quick_notes_transfer_receipt_requires_exact_source_and_target() {
        let source_owner = MountOwner::default();
        let source = source_owner.attach();
        let destination_owner = MountOwner::default();
        let destination = destination_owner.attach();
        let source_window = WindowId::from(11);
        let destination_window = WindowId::from(12);
        let ticket = TransferTicket {
            transition: 3,
            presentation: 4,
            source: source.clone(),
            source_window,
            source_popout: false,
            source_native: None,
            source_host: None,
            source_visibility_revision: 0,
            recovering_lost_host: false,
            focus: FocusTarget::Filter,
        };
        assert!(transfer_source_matches(
            &ticket, 3, 4, &source, source_window, false
        ));
        assert!(!transfer_source_matches(
            &ticket, 3, 5, &source, source_window, false
        ));
        assert!(!transfer_source_matches(
            &ticket, 3, 4, &source, destination_window, false
        ));
        assert!(!transfer_source_matches(
            &ticket, 3, 4, &source, source_window, true
        ));

        assert!(prepared_destination_matches(
            &ticket,
            3,
            &source,
            &destination,
            destination_window,
            true,
            3,
            &source,
            &destination,
            destination_window,
            true,
        ));
        assert!(!prepared_destination_matches(
            &ticket,
            3,
            &source,
            &destination,
            destination_window,
            true,
            4,
            &source,
            &destination,
            destination_window,
            true,
        ));
        assert!(!prepared_destination_matches(
            &ticket,
            3,
            &source,
            &destination,
            destination_window,
            true,
            3,
            &source,
            &destination,
            source_window,
            true,
        ));
        assert!(!prepared_destination_matches(
            &ticket,
            3,
            &source,
            &destination,
            destination_window,
            true,
            3,
            &source,
            &destination,
            destination_window,
            false,
        ));
        let dock_ticket = TransferTicket { source_popout: true, ..ticket };
        assert!(transfer_source_matches(
            &dock_ticket, 3, 4, &source, source_window, true
        ));
        assert!(prepared_destination_matches(
            &dock_ticket,
            3,
            &source,
            &destination,
            destination_window,
            false,
            3,
            &source,
            &destination,
            destination_window,
            false,
        ));
        destination_owner.retire();
        assert!(!prepared_destination_matches(
            &dock_ticket,
            3,
            &source,
            &destination,
            destination_window,
            false,
            3,
            &source,
            &destination,
            destination_window,
            false,
        ));
    }

    #[test]
    fn quick_notes_lost_host_recovery_waits_for_save_refresh_and_transition() {
        assert!(lost_host_recovery_ready(true, true, false, false, false, true, true));
        assert!(!lost_host_recovery_ready(true, true, true, false, false, true, true));
        assert!(!lost_host_recovery_ready(true, true, false, true, false, true, true));
        assert!(!lost_host_recovery_ready(true, true, false, false, true, true, true));
        assert!(!lost_host_recovery_ready(true, true, false, false, false, false, true));
        assert!(!lost_host_recovery_ready(true, true, false, false, false, true, false));
    }

    #[test]
    fn quick_notes_host_authority_retires_only_its_exact_receipt() {
        use std::sync::{Arc, atomic::AtomicBool};
        let owner = MountOwner::default();
        let mount = owner.attach();
        let receipt = HostReceipt {
            mount: mount.clone(),
            transition: 5,
            presentation: 6,
            window: WindowId::from(7),
        };
        let authority = HostAuthority::default();
        let live = Arc::new(AtomicBool::new(true));
        authority.install(receipt.clone(), live.clone());
        assert!(authority.current(&receipt, receipt.window));
        let stale = HostReceipt { transition: 4, ..receipt.clone() };
        assert!(!authority.current(&stale, receipt.window));
        assert!(!authority.retire(&stale));
        assert!(authority.current(&receipt, receipt.window));
        let _replacement_mount = owner.attach();
        assert!(!receipt.mount.is_current());
        assert!(authority.current(&receipt, receipt.window));
        let same_lease = live.clone();
        authority.install(receipt.clone(), same_lease);
        assert!(live.load(Ordering::Acquire));
        assert!(authority.current(&receipt, receipt.window));
        assert!(authority.retire(&receipt));
        assert!(!authority.current(&receipt, receipt.window));
        assert!(!live.load(Ordering::Acquire));
    }

}
