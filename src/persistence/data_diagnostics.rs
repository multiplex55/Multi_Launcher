//! Startup metadata for Data & Recovery. Never read stores or format source
//! errors here: parsers and recovery descriptors can include persisted values.
use super::{RecoveryStartupDiagnostic, RecoveryStartupResult, StagedRecoveryAction};
use crate::common::persistence::PersistenceError;
use crate::platform::app_data::AppDataRoot;
use crate::startup::SettingsStartupDiagnostic;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeStartupDiagnostic {
    pub label: String,
    pub path: Option<PathBuf>,
    pub summary: String,
}

pub fn diagnostics_header(root: &AppDataRoot) -> [String; 2] {
    [
        format!("Multi Launcher {}", env!("CARGO_PKG_VERSION")),
        format!("Data root: {}", root.path().display()),
    ]
}

fn store_notice(label: &str, error: &PersistenceError) -> SafeStartupDiagnostic {
    let operation = error.operation();
    let summary = match error {
        PersistenceError::Read { source, .. } => {
            format!("{operation} failed ({})", source.kind())
        }
        PersistenceError::MalformedJson { source, .. } if source.line() > 0 => format!(
            "{operation} failed at line {}, column {}",
            source.line(),
            source.column()
        ),
        PersistenceError::MalformedJson { .. }
        | PersistenceError::SerializeJson { .. }
        | PersistenceError::AtomicWrite { .. } => format!("{operation} failed"),
    };
    SafeStartupDiagnostic {
        label: label.into(),
        path: Some(error.path().to_owned()),
        summary,
    }
}

/// Project only the already-loaded startup results, in stock display order.
pub fn startup_diagnostics(
    settings: Option<&SettingsStartupDiagnostic>,
    actions: Option<&PersistenceError>,
    recovery: &RecoveryStartupResult,
) -> Vec<SafeStartupDiagnostic> {
    let mut notices = Vec::new();
    if let Some(diagnostic) = settings {
        notices.push(store_notice("Settings startup", diagnostic.error()));
    }
    if let Some(error) = actions {
        notices.push(store_notice("Actions startup", error));
    }
    if let Some(diagnostic) = &recovery.diagnostic {
        let summary = match diagnostic {
            RecoveryStartupDiagnostic::InvalidPending { .. } => "invalid pending recovery".into(),
            RecoveryStartupDiagnostic::ApplyFailed { action, .. } => format!(
                "pending recovery for {:?} failed",
                action.as_ref().map(StagedRecoveryAction::target)
            ),
        };
        notices.push(SafeStartupDiagnostic {
            label: "Startup recovery".into(),
            path: None,
            summary,
        });
    } else if let Some(action) = &recovery.applied {
        let applied = match action {
            StagedRecoveryAction::Reset { store_id } => {
                format!("Reset {{ store_id: {store_id:?} }}")
            }
            StagedRecoveryAction::Restore { target, .. } => {
                format!("Restore {{ target: {target:?} }}")
            }
        };
        notices.push(SafeStartupDiagnostic {
            label: "Startup recovery applied".into(),
            path: None,
            summary: format!("Applied {applied} before persistent stores loaded"),
        });
    }
    notices
}

/// The host owns one-shot delivery. Reading this text never consumes details.
pub fn startup_notice(notices: &[SafeStartupDiagnostic]) -> Option<String> {
    let count = notices.len();
    (count != 0).then(|| {
        let suffix = if count == 1 { "" } else { "s" };
        format!("Multi Launcher started with {count} persistence diagnostic{suffix}. Open Data & Recovery for details.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{PersistentStoreId, RecoveryGroupId, RecoveryTarget};

    const SECRET: &str = "PRIVATE-SOURCE-SENTINEL";

    fn restore() -> StagedRecoveryAction {
        StagedRecoveryAction::Restore {
            target: RecoveryTarget::Group(RecoveryGroupId::MkMacro),
            snapshot_id: SECRET.into(),
        }
    }

    #[test]
    fn data_diagnostics_preserve_stock_order_paths_and_notice_without_source_text() {
        let root = AppDataRoot::from_path("owned-profile");
        assert_eq!(
            diagnostics_header(&root),
            [
                format!("Multi Launcher {}", env!("CARGO_PKG_VERSION")),
                "Data root: owned-profile".to_owned(),
            ]
        );
        let source = serde_json::from_str::<u32>(&format!("\"{SECRET}\"")).unwrap_err();
        assert!(source.to_string().contains(SECRET));
        let settings = SettingsStartupDiagnostic::LoadFailed(PersistenceError::MalformedJson {
            path: "settings.json".into(),
            source,
        });
        let actions = PersistenceError::Read {
            path: "actions.json".into(),
            source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, SECRET),
        };
        let recovery = RecoveryStartupResult {
            diagnostic: Some(RecoveryStartupDiagnostic::ApplyFailed {
                action: Some(restore()),
                message: SECRET.into(),
            }),
            ..Default::default()
        };
        let notices = startup_diagnostics(Some(&settings), Some(&actions), &recovery);
        assert_eq!(
            notices
                .iter()
                .map(|notice| notice.label.as_str())
                .collect::<Vec<_>>(),
            ["Settings startup", "Actions startup", "Startup recovery"]
        );
        assert_eq!(notices[0].path, Some("settings.json".into()));
        assert_eq!(notices[1].path, Some("actions.json".into()));
        assert!(notices[2].path.is_none());
        assert!(
            notices[0]
                .summary
                .starts_with("parse JSON failed at line 1, column ")
        );
        assert!(notices[1].summary.starts_with("read failed"));
        assert_eq!(
            notices[2].summary,
            "pending recovery for Some(Group(MkMacro)) failed"
        );
        assert!(!format!("{notices:?}").contains(SECRET));
        assert_eq!(
            startup_notice(&notices).as_deref(),
            Some(
                "Multi Launcher started with 3 persistence diagnostics. Open Data & Recovery for details."
            )
        );
    }

    #[test]
    fn data_diagnostics_distinguish_pending_failure_and_applied_recovery_without_snapshot_ids() {
        let mut recovery = RecoveryStartupResult::default();
        assert!(startup_notice(&startup_diagnostics(None, None, &recovery)).is_none());
        recovery.applied = Some(restore());
        let applied = startup_diagnostics(None, None, &recovery);
        assert_eq!(applied[0].label, "Startup recovery applied");
        assert!(applied[0].summary.contains("Group(MkMacro)"));
        assert!(!format!("{applied:?}").contains(SECRET));
        assert_eq!(
            startup_notice(&applied).as_deref(),
            Some(
                "Multi Launcher started with 1 persistence diagnostic. Open Data & Recovery for details."
            )
        );
        recovery.applied = Some(StagedRecoveryAction::Reset {
            store_id: PersistentStoreId::Bookmarks,
        });
        assert_eq!(
            startup_diagnostics(None, None, &recovery)[0].summary,
            "Applied Reset { store_id: Bookmarks } before persistent stores loaded"
        );
        recovery.diagnostic = Some(RecoveryStartupDiagnostic::InvalidPending {
            message: SECRET.into(),
        });
        let invalid = startup_diagnostics(None, None, &recovery);
        assert_eq!(invalid.len(), 1);
        assert_eq!(invalid[0].summary, "invalid pending recovery");
        recovery.diagnostic = Some(RecoveryStartupDiagnostic::ApplyFailed {
            action: None,
            message: SECRET.into(),
        });
        assert_eq!(
            startup_diagnostics(None, None, &recovery)[0].summary,
            "pending recovery for None failed"
        );
    }

    #[test]
    fn data_diagnostics_migration_and_serialization_failures_retain_only_the_operation() {
        let settings =
            SettingsStartupDiagnostic::MigrationSaveFailed(PersistenceError::AtomicWrite {
                path: "settings.json".into(),
                source: anyhow::anyhow!(SECRET),
            });
        let actions = PersistenceError::SerializeJson {
            path: "actions.json".into(),
            source: serde::ser::Error::custom(SECRET),
        };
        let notices = startup_diagnostics(
            Some(&settings),
            Some(&actions),
            &RecoveryStartupResult::default(),
        );
        assert_eq!(notices[0].summary, "atomically save JSON failed");
        assert_eq!(notices[1].summary, "serialize JSON failed");
        assert!(!format!("{notices:?}").contains(SECRET));
    }
}
