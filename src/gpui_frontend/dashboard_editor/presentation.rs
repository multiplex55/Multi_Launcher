//! Ordered publication of the stock Dashboard Editor presentation sidecar.
use super::SlotToken;
use crate::gpui_restart::{EffectPermit, RestartAdmission};
use multi_launcher::dashboard::checked_editor::{DashboardBaselineReceipt, DashboardDraft};
use multi_launcher::dashboard::config::SlotConfig;
use multi_launcher::dashboard::{
    DashboardEditorPresentationReceipt, DashboardEditorPresentationStore,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(super) struct Snapshot {
    pub(super) slots: Vec<(SlotToken, SlotConfig)>,
    baseline: DashboardBaselineReceipt,
}

impl Snapshot {
    pub(super) fn new(draft: &DashboardDraft) -> Self {
        Self {
            slots: draft
                .slots()
                .iter()
                .map(|row| (row.token, row.slot.clone()))
                .collect(),
            baseline: draft.durable_baseline(),
        }
    }
}

pub(super) struct Lane {
    path: PathBuf,
    store: DashboardEditorPresentationStore,
    receipt: Mutex<Option<DashboardEditorPresentationReceipt>>,
    pending: Mutex<Option<Write>>,
    revision: AtomicU64,
    exit_draining: AtomicBool,
}

struct Write {
    revision: u64,
    baseline: DashboardBaselineReceipt,
    records: Vec<(SlotConfig, bool)>,
    admission: Arc<RestartAdmission>,
    _permit: EffectPermit,
}

impl Lane {
    pub(super) fn belongs_to(&self, path: &std::path::Path) -> bool {
        self.path == path
    }

    pub(super) fn new(path: PathBuf, store: DashboardEditorPresentationStore) -> Self {
        Self {
            path,
            store,
            receipt: Mutex::new(None),
            pending: Mutex::new(None),
            revision: AtomicU64::new(0),
            exit_draining: AtomicBool::new(false),
        }
    }

    pub(super) fn offer(
        &self,
        snapshot: &Snapshot,
        collapsed: &HashSet<SlotToken>,
        admission: Arc<RestartAdmission>,
        permit: EffectPermit,
    ) -> Option<u64> {
        if self.exit_draining() {
            return None;
        }
        let revision = self
            .revision
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let records = snapshot
            .slots
            .iter()
            .map(|(token, slot)| (slot.clone(), !collapsed.contains(token)))
            .collect();
        *self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Write {
            revision,
            baseline: snapshot.baseline.clone(),
            records,
            admission,
            _permit: permit,
        });
        Some(revision)
    }

    pub(super) fn flush(&self, revision: u64) -> Option<anyhow::Result<()>> {
        let mut receipt = self
            .receipt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let write = self.take_pending(Some(revision))?;
        Some(self.publish(&mut receipt, write))
    }

    fn take_pending(&self, revision: Option<u64>) -> Option<Write> {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(revision) = revision
            && pending
                .as_ref()
                .is_none_or(|write| write.revision != revision)
        {
            return None;
        }
        pending.take()
    }

    fn publish(
        &self,
        receipt: &mut Option<DashboardEditorPresentationReceipt>,
        write: Write,
    ) -> anyhow::Result<()> {
        let Some(expected) = receipt.as_ref() else {
            return Ok(());
        };
        let current =
            || !write.admission.is_fenced() && write.baseline.is_current().unwrap_or(false);
        *receipt = Some(self.store.save_checked(
            &self.path,
            expected,
            &write.records,
            current,
            || write.admission.claim_if_unfenced(|| ()).is_some(),
        )?);
        Ok(())
    }

    pub(super) fn has_work(&self) -> bool {
        let _receipt = match self.receipt.try_lock() {
            Ok(receipt) => receipt,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return true,
        };
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    pub(super) fn exit_draining(&self) -> bool {
        self.exit_draining.load(Ordering::Acquire)
    }

    pub(super) fn set_exit_draining(&self, draining: bool) {
        self.exit_draining.store(draining, Ordering::Release);
    }

    pub(super) fn drain(&self) -> anyhow::Result<()> {
        let mut receipt = self
            .receipt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(write) = self.take_pending(None) {
            self.publish(&mut receipt, write)?;
        }
        Ok(())
    }

    pub(super) fn load(
        &self,
        snapshot: &Snapshot,
    ) -> (anyhow::Result<HashSet<SlotToken>>, Option<anyhow::Error>) {
        let mut receipt = self
            .receipt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pending_failure = self
            .take_pending(None)
            .and_then(|write| self.publish(&mut receipt, write).err());
        *receipt = None;
        (self.load_checked(snapshot, &mut receipt), pending_failure)
    }

    fn load_checked(
        &self,
        snapshot: &Snapshot,
        receipt: &mut Option<DashboardEditorPresentationReceipt>,
    ) -> anyhow::Result<HashSet<SlotToken>> {
        anyhow::ensure!(
            snapshot.baseline.is_current()?,
            "Dashboard layout changed during disclosure load"
        );
        let slots = snapshot
            .slots
            .iter()
            .map(|(_, slot)| slot.clone())
            .collect::<Vec<_>>();
        let (expanded, checked) = self.store.load_checked(&self.path, &slots)?;
        anyhow::ensure!(
            snapshot.baseline.is_current()?,
            "Dashboard layout changed during disclosure load"
        );
        *receipt = Some(checked);
        Ok(snapshot
            .slots
            .iter()
            .zip(expanded)
            .filter_map(|((token, _), expanded)| (!expanded).then_some(*token))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{DashboardDraft, DashboardEditorPresentationStore, HashSet, Lane, Snapshot};
    use crate::gpui_restart::RestartAdmission;
    use std::{fs, sync::Arc};

    #[test]
    fn dashboard_disclosure_coalesces_and_checks_the_exact_layout() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("dashboard.json");
        let layout = br#"{"slots":[{"widget":"timers","row":0,"col":0}]}"#;
        fs::write(&path, layout).unwrap();
        let store = DashboardEditorPresentationStore::for_profile(profile.path());
        let lane = Lane::new(path.clone(), store.clone());
        let snapshot = Snapshot::new(&DashboardDraft::load(&path).unwrap());
        let token = snapshot.slots[0].0;
        assert!(lane.load(&snapshot).0.unwrap().is_empty());

        let admission = Arc::new(RestartAdmission::default());
        let offer = |folds: &HashSet<_>| {
            lane.offer(
                &snapshot,
                folds,
                admission.clone(),
                admission.admit().unwrap(),
            )
            .unwrap()
        };
        let old = offer(&HashSet::new());
        let folded = HashSet::from([token]);
        let new = offer(&folded);
        assert!(lane.flush(old).is_none());
        assert_eq!(lane.load(&snapshot).0.unwrap(), folded);
        assert!(lane.flush(new).is_none());
        assert_eq!(fs::read(&path).unwrap(), layout);

        let stale = offer(&HashSet::new());
        let mut replaced = layout.to_vec();
        replaced.push(b'\n');
        fs::write(&path, replaced).unwrap();
        assert!(lane.flush(stale).unwrap().is_err());
        let (expanded, _) = store
            .load_checked(&path, std::slice::from_ref(&snapshot.slots[0].1))
            .unwrap();
        assert_eq!(expanded, [false]);

        let superseded = offer(&HashSet::new());
        let fresh = Snapshot::new(&DashboardDraft::load(&path).unwrap());
        let (reloaded, prior_failure) = lane.load(&fresh);
        assert_eq!(reloaded.unwrap(), folded);
        assert!(prior_failure.is_some());
        assert!(lane.flush(superseded).is_none());

        let fresh_offer = lane
            .offer(
                &fresh,
                &HashSet::new(),
                admission.clone(),
                admission.admit().unwrap(),
            )
            .unwrap();
        assert!(lane.has_work());
        lane.set_exit_draining(true);
        assert!(
            lane.offer(
                &fresh,
                &folded,
                admission.clone(),
                admission.admit().unwrap()
            )
            .is_none()
        );
        lane.drain().unwrap();
        assert!(!lane.has_work());
        assert!(lane.flush(fresh_offer).is_none());
        assert_eq!(admission.pending_effects(), 0);
        let (expanded, _) = store
            .load_checked(&path, std::slice::from_ref(&snapshot.slots[0].1))
            .unwrap();
        assert_eq!(expanded, [true]);
    }
}
