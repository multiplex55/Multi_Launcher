//! Passive Recovery review over the host's accepted Health and Backup results.
//! The host checks its active tab, source generation and busy state separately.
//! Dropping a pending intent cancels review without authorizing any operation.
use super::{
    PersistentStoreId, RecoveryGroupId, RecoveryTarget, SnapshotRecord, SnapshotStatus,
    StoreHealthReport, StoreOwnership,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingRecoveryIntent {
    Restore {
        target: RecoveryTarget,
        snapshot_id: String,
    },
    Reset {
        store_id: PersistentStoreId,
    },
}

impl PendingRecoveryIntent {
    pub fn confirmation_copy(&self, label: &str) -> (String, String) {
        let action = match self {
            Self::Restore { snapshot_id, .. } => {
                format!("Restore {label} from backup {snapshot_id}?")
            }
            Self::Reset { .. } => format!("Reset {label} to its default state?"),
        };
        (
            action,
            "Current data will be preserved first. The change is staged for the next launch and requires restarting Multi Launcher.".into(),
        )
    }
}

#[derive(Clone, Copy)]
pub struct RecoveryReviewSource<'a> {
    pub health: &'a [StoreHealthReport],
    pub snapshots: &'a [SnapshotRecord],
    pub selected: Option<&'a str>,
}

pub struct RecoveryReviewRow<'a> {
    pub store: &'a StoreHealthReport,
    pub target: RecoveryTarget,
    pub label: &'static str,
    pub restore: Option<PendingRecoveryIntent>,
    pub reset: Option<PendingRecoveryIntent>,
}

impl<'a> RecoveryReviewSource<'a> {
    pub fn rows(self) -> impl Iterator<Item = RecoveryReviewRow<'a>> + 'a {
        self.health.iter().filter_map(move |store| {
            let target = recovery_target_for_row(store.id)?;
            let eligible = target.members().into_iter().all(|member| {
                self.health.iter().any(|report| {
                    report.id == member
                        && report.ownership == StoreOwnership::ApplicationOwned
                        && report.restore_eligible
                })
            });
            let restore = self
                .selected
                .filter(|_| {
                    restore_enabled(
                        target,
                        store.ownership,
                        eligible,
                        self.selected,
                        self.snapshots,
                    )
                })
                .map(|id| PendingRecoveryIntent::Restore {
                    target,
                    snapshot_id: id.into(),
                });
            let reset = (store.ownership == StoreOwnership::ApplicationOwned
                && store.reset_eligible)
                .then_some(PendingRecoveryIntent::Reset { store_id: store.id });
            Some(RecoveryReviewRow {
                store,
                target,
                label: recovery_target_label(target, store.label),
                restore,
                reset,
            })
        })
    }

    pub fn confirmation_is_current(self, intent: &PendingRecoveryIntent) -> bool {
        self.rows()
            .any(|row| row.restore.as_ref() == Some(intent) || row.reset.as_ref() == Some(intent))
    }
}

pub(crate) fn restore_enabled(
    target: RecoveryTarget,
    ownership: StoreOwnership,
    eligible: bool,
    selected: Option<&str>,
    snapshots: &[SnapshotRecord],
) -> bool {
    ownership == StoreOwnership::ApplicationOwned
        && eligible
        && selected.is_some_and(|selected| {
            snapshots.iter().any(|snapshot| {
                snapshot.manifest.snapshot_id == selected
                    && snapshot.manifest.status != SnapshotStatus::Failed
                    && target.members().into_iter().all(|id| {
                        let name = format!("{id:?}");
                        !snapshot
                            .manifest
                            .failed
                            .iter()
                            .any(|entry| entry.store_id == name)
                            && !snapshot
                                .manifest
                                .skipped
                                .iter()
                                .any(|entry| entry.store_id == name)
                            && (snapshot
                                .manifest
                                .included
                                .iter()
                                .any(|entry| entry.store_id == name)
                                || (target == RecoveryTarget::Group(RecoveryGroupId::Radial)
                                    && id == PersistentStoreId::RadialAssets
                                    && snapshot
                                        .manifest
                                        .missing
                                        .iter()
                                        .any(|entry| entry.store_id == name)))
                    })
            })
        })
}

pub(crate) fn recovery_target_for_row(id: PersistentStoreId) -> Option<RecoveryTarget> {
    match id {
        PersistentStoreId::MkMacroDocument => Some(RecoveryTarget::Group(RecoveryGroupId::MkMacro)),
        PersistentStoreId::MkMacroAssets => None,
        PersistentStoreId::RadialDocument => Some(RecoveryTarget::Group(RecoveryGroupId::Radial)),
        PersistentStoreId::RadialAssets => None,
        id => Some(RecoveryTarget::Store(id)),
    }
}

pub(crate) fn recovery_target_label(
    target: RecoveryTarget,
    fallback: &'static str,
) -> &'static str {
    match target {
        RecoveryTarget::Group(group) => group.label(),
        RecoveryTarget::Store(_) => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{
        BackupPolicy, SnapshotEntry, SnapshotManifest, StoreCriticality, StoreHealth, StoreKind,
        StorePrivacy,
    };
    use PersistentStoreId::*;

    fn report(id: PersistentStoreId) -> StoreHealthReport {
        StoreHealthReport {
            id,
            label: "Test store",
            path: format!("profile/{id:?}").into(),
            kind: StoreKind::File,
            parent_exists: true,
            restore_eligible: true,
            reset_eligible: true,
            criticality: StoreCriticality::Critical,
            ownership: StoreOwnership::ApplicationOwned,
            backup_policy: BackupPolicy::Include,
            privacy: StorePrivacy::UserContent,
            externally_configured: false,
            health: StoreHealth::Healthy,
        }
    }

    fn entry(id: PersistentStoreId) -> SnapshotEntry {
        SnapshotEntry {
            store_id: format!("{id:?}"),
            source_path: format!("profile/{id:?}").into(),
            snapshot_path: Some(format!("stores/{id:?}").into()),
            detail: None,
        }
    }

    fn record(ids: &[PersistentStoreId]) -> SnapshotRecord {
        SnapshotRecord {
            path: "backups/one".into(),
            manifest: SnapshotManifest {
                product: "Multi Launcher".into(),
                format_version: 1,
                app_version: "test".into(),
                snapshot_id: "one".into(),
                created_unix_millis: 1,
                source_root: "profile".into(),
                consistency: "per-file".into(),
                status: SnapshotStatus::Complete,
                included: ids.iter().copied().map(entry).collect(),
                missing: vec![],
                skipped: vec![],
                failed: vec![],
                external: vec![],
            },
        }
    }

    fn source<'a>(
        health: &'a [StoreHealthReport],
        snapshot: &'a SnapshotRecord,
    ) -> RecoveryReviewSource<'a> {
        RecoveryReviewSource {
            health,
            snapshots: std::slice::from_ref(snapshot),
            selected: Some("one"),
        }
    }

    #[test]
    fn recovery_review_rechecks_selected_snapshot_status_and_current_ownership() {
        let mut health = [report(Bookmarks)];
        let mut snapshot = record(&[Bookmarks]);
        let row = source(&health, &snapshot).rows().next().unwrap();
        let restore = row.restore.unwrap();
        let reset = row.reset.unwrap();
        assert_eq!(
            restore.confirmation_copy(row.label).0,
            "Restore Test store from backup one?"
        );
        assert_eq!(
            reset.confirmation_copy(row.label).0,
            "Reset Test store to its default state?"
        );
        let current = source(&health, &snapshot);
        assert!(current.confirmation_is_current(&restore));
        let changed = RecoveryReviewSource {
            selected: Some("two"),
            ..current
        };
        assert!(!changed.confirmation_is_current(&restore));
        assert!(changed.confirmation_is_current(&reset));
        snapshot.manifest.status = SnapshotStatus::Failed;
        assert!(!source(&health, &snapshot).confirmation_is_current(&restore));
        snapshot = record(&[Settings]);
        assert!(!source(&health, &snapshot).confirmation_is_current(&restore));
        snapshot = record(&[Bookmarks]);
        health[0].ownership = StoreOwnership::External;
        assert!(!source(&health, &snapshot).confirmation_is_current(&restore));
        assert!(!source(&health, &snapshot).confirmation_is_current(&reset));
    }

    #[test]
    fn recovery_review_groups_once_and_requires_every_owned_member() {
        let mut health = [report(MkMacroDocument), report(MkMacroAssets)];
        let mut snapshot = record(&[MkMacroDocument]);
        snapshot.manifest.missing.push(entry(MkMacroAssets));
        assert!(
            source(&health, &snapshot)
                .rows()
                .next()
                .unwrap()
                .restore
                .is_none()
        );
        snapshot = record(&[MkMacroDocument, MkMacroAssets]);
        let mut rows = source(&health, &snapshot).rows();
        let row = rows.next().unwrap();
        assert!(rows.next().is_none());
        assert_eq!(row.label, "MkMacro document + assets");
        let intent = row.restore.unwrap();
        assert_eq!(
            intent,
            PendingRecoveryIntent::Restore {
                target: RecoveryTarget::Group(RecoveryGroupId::MkMacro),
                snapshot_id: "one".into(),
            }
        );
        drop(rows);
        assert!(!source(&health[..1], &snapshot).confirmation_is_current(&intent));
        health[1].restore_eligible = false;
        assert!(!source(&health, &snapshot).confirmation_is_current(&intent));
        health[1].restore_eligible = true;
        snapshot.manifest.skipped.push(entry(MkMacroAssets));
        assert!(!source(&health, &snapshot).confirmation_is_current(&intent));
    }

    #[test]
    fn recovery_review_radial_allows_only_explicit_missing_assets_without_failure() {
        let health = [report(RadialDocument), report(RadialAssets)];
        let mut snapshot = record(&[RadialDocument]);
        snapshot.manifest.status = SnapshotStatus::Partial;
        assert!(
            source(&health, &snapshot)
                .rows()
                .next()
                .unwrap()
                .restore
                .is_none()
        );
        let mut missing = entry(RadialAssets);
        missing.snapshot_path = None;
        snapshot.manifest.missing.push(missing);
        let row = source(&health, &snapshot).rows().next().unwrap();
        assert_eq!(row.label, "Radial menus + assets");
        let intent = row.restore.unwrap();
        assert!(source(&health, &snapshot).confirmation_is_current(&intent));
        snapshot.manifest.failed.push(entry(RadialAssets));
        assert!(!source(&health, &snapshot).confirmation_is_current(&intent));
    }
}
