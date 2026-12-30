//! Read-only transfer and retained-artifact evidence.
use super::*;
use multi_launcher::file_transfer::{
    CopyError, CopyRecoveryArtifact, CopyVerification, ExecutionState, TransferJobResult,
};

pub(super) const RESULT_PAGE_ROWS: usize = 50;

pub(super) fn details(job: &TransferJobInfo, selected: bool, all_sources: bool) -> AnyElement {
    let id = job.id.get();
    let mut content = div().flex().flex_col().gap_1().child(
        Label::new(format!(
            "{}#{} · {:?} · {:?}",
            if selected { "▶ " } else { "" },
            id,
            job.draft.action,
            job.status
        ))
        .id(format!("transfer-{id}-status")),
    );
    for (index, path) in job
        .roots
        .iter()
        .take(if all_sources { usize::MAX } else { 1 })
        .enumerate()
    {
        content = content.child(
            Label::new(format!("Source: {}", path.display()))
                .id(format!("transfer-{id}-source-{index}"))
                .whitespace_normal(),
        );
    }
    let destination = match &job.draft.action {
        TransferAction::CopyTo(path) | TransferAction::MoveTo(path) => path.display().to_string(),
        TransferAction::Duplicate => "alongside source".into(),
    };
    content = content.child(
        Label::new(format!("Destination: {destination}"))
            .id(format!("transfer-{id}-destination"))
            .whitespace_normal(),
    );
    if let Some(path) = &job.current_path {
        content = content.child(
            Label::new(format!("Current: {}", path.display()))
                .id(format!("transfer-{id}-current"))
                .whitespace_normal(),
        );
    }
    let bytes = job
        .progress
        .total_bytes
        .map_or_else(|| "unknown".into(), |n| n.to_string());
    content = content.child(
        Label::new(format!(
            "{:?} · files {} / {} · bytes {} / {} · verification {}",
            job.progress.phase,
            job.progress.completed_files,
            job.progress.total_files,
            job.progress.completed_bytes,
            bytes,
            if job.draft.verify {
                "requested"
            } else {
                "not requested"
            },
        ))
        .id(format!("transfer-{id}-progress"))
        .whitespace_normal(),
    );
    if let Some(elapsed) = job.elapsed {
        content = content.child(
            Label::new(format!("Elapsed: {:.1}s", elapsed.as_secs_f64()))
                .id(format!("transfer-{id}-elapsed")),
        );
    }
    content.into_any_element()
}

fn error_lines(error: &CopyError) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(artifact) = &error.artifact {
        match artifact {
            CopyRecoveryArtifact::Owned(file) => {
                lines.push(format!("Retained file: {}", file.path.display()))
            }
            CopyRecoveryArtifact::Relocation(effect) => lines.push(format!(
                "Move location: {:?} · {} → {}",
                effect.location,
                effect.source.display(),
                effect.destination.display()
            )),
            CopyRecoveryArtifact::StagedMove(effect) => {
                lines.push(format!(
                    "Published output: {}",
                    effect.output.path.display()
                ));
                lines.push(format!(
                    "Original source: {} · {:?}",
                    effect.source.display(),
                    effect.source_state
                ));
                if let Some(path) = &effect.recovery {
                    lines.push(format!("Source recovery name: {}", path.display()));
                }
            }
            CopyRecoveryArtifact::UncertainPublication { stage, target, .. } => {
                lines.push(format!(
                    "Uncertain publication: {} or {}",
                    stage.display(),
                    target.display()
                ))
            }
            CopyRecoveryArtifact::UnprovenStage { path, .. }
            | CopyRecoveryArtifact::UnprovenDirectory { path, .. } => {
                lines.push(format!("Unconfirmed artifact: {}", path.display()));
            }
        }
    }
    if let Some(backup) = &error.replacement {
        lines.push(format!(
            "Original backup: {} ({:?})",
            backup.backup.display(),
            backup.state
        ));
    }
    if let Some(error) = &error.recovery_error {
        lines.push(format!("Recovery error: {error}"));
    }
    lines
}

fn result_lines(state: &ExecutionState) -> Vec<String> {
    match state {
        ExecutionState::Copied(copy) => {
            let verified = match copy.verification {
                CopyVerification::NotRequested => "not verified",
                CopyVerification::Verified { .. } => "verified",
            };
            let mut lines = vec![format!(
                "Copied: {} · {} bytes · {verified}",
                copy.output.path.display(),
                copy.bytes
            )];
            if let Some(backup) = &copy.replacement {
                lines.push(format!(
                    "Original backup: {} ({:?})",
                    backup.backup.display(),
                    backup.state
                ));
            }
            lines
        }
        ExecutionState::Moved(moved) => vec![format!(
            "Moved: {} → {} · {} bytes · {:?}",
            moved.effect.source.display(),
            moved.effect.destination.display(),
            moved.bytes,
            moved.effect.verification
        )],
        ExecutionState::MovedByCopy(moved) => {
            let mut lines = vec![format!(
                "Moved by verified copy: {} → {} · {} bytes",
                moved.effect.source.display(),
                moved.effect.output.path.display(),
                moved.bytes
            )];
            if let Some(path) = &moved.effect.recovery {
                lines.push(format!(
                    "Source recovery name: {} · {:?}",
                    path.display(),
                    moved.effect.source_state
                ));
            }
            if let Some(backup) = &moved.effect.replacement {
                lines.push(format!(
                    "Original backup: {} ({:?})",
                    backup.backup.display(),
                    backup.state
                ));
            }
            lines
        }
        ExecutionState::Failed(error) => {
            let mut lines = vec![format!("Failed: {error}")];
            lines.extend(error_lines(error));
            lines
        }
        ExecutionState::Cancelled(error) => {
            let mut lines = vec!["Cancelled".into()];
            if let Some(error) = error {
                lines.extend(error_lines(error));
            }
            lines
        }
        ExecutionState::Skipped => vec!["Skipped".into()],
        ExecutionState::MovedDirectory(_) => vec!["Directory move result recorded".into()],
        ExecutionState::CreatedDirectory(dir) => {
            vec![format!("Directory created: {}", dir.output.path.display())]
        }
        ExecutionState::MergedDirectory(_) => vec!["Directory merged".into()],
        ExecutionState::BlockedByParent(_) => vec!["Blocked by parent".into()],
        ExecutionState::BlockedByReceipt => vec!["Blocked by receipt recording".into()],
    }
}

pub(super) fn report(
    result: &TransferJobResult,
) -> (
    Vec<String>,
    Option<&multi_launcher::file_transfer::CopyExecution>,
) {
    match result {
        TransferJobResult::Finished(report) => (Vec::new(), Some(report)),
        TransferJobResult::ReceiptFailed {
            report, failure, ..
        } => (
            vec![format!("Receipt recording failed: {failure:?}")],
            report.as_ref(),
        ),
        TransferJobResult::Rejected(error) => (vec![format!("Transfer rejected: {error}")], None),
        TransferJobResult::CancelledBeforeStart => (vec!["Cancelled before start".into()], None),
        TransferJobResult::WorkerPanicked => {
            (vec!["Transfer worker stopped unexpectedly".into()], None)
        }
    }
}

pub(super) fn row_lines(state: &ExecutionState) -> Vec<String> {
    result_lines(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::file_transfer::{
        CopyFailure, ReplacementBackup, ReplacementState, TransferReceiptFailure,
    };

    #[::core::prelude::v1::test]
    fn terminal_errors_show_retained_and_uncertain_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"source").unwrap();
        let snapshot =
            multi_launcher::file_transfer::inspect_source(&source, &ScanCancellation::new())
                .unwrap();
        let stage = dir.path().join("stage");
        let backup = dir.path().join("backup");
        let error = CopyError {
            failure: CopyFailure::Cancelled,
            artifact: Some(CopyRecoveryArtifact::UnprovenStage {
                path: stage.clone(),
                parent: snapshot.parent().identity(),
            }),
            recovery_error: Some("restoration failed".into()),
            replacement: Some(ReplacementBackup {
                original: source.clone(),
                backup: backup.clone(),
                parent: snapshot.parent().identity(),
                identity: snapshot.identity(),
                state: ReplacementState::Uncertain,
            }),
        };
        let lines = row_lines(&ExecutionState::Cancelled(Some(error))).join("\n");
        assert!(lines.contains("Cancelled"));
        assert!(lines.contains(&stage.display().to_string()));
        assert!(lines.contains(&backup.display().to_string()));
        assert!(lines.contains("Uncertain"));
        assert!(lines.contains("restoration failed"));
        assert!(source.exists());
    }

    #[::core::prelude::v1::test]
    fn receipt_failure_and_prestart_outcomes_remain_visible() {
        let result = TransferJobResult::ReceiptFailed {
            report: None,
            receipt_id: None,
            failure: TransferReceiptFailure::Unavailable,
        };
        let (lines, report) = report(&result);
        assert!(report.is_none());
        assert!(lines[0].contains("Receipt recording failed"));
        assert_eq!(
            super::report(&TransferJobResult::CancelledBeforeStart).0,
            ["Cancelled before start"]
        );
        assert_eq!(
            super::report(&TransferJobResult::WorkerPanicked).0,
            ["Transfer worker stopped unexpectedly"]
        );
    }
}
