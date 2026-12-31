//! Publication authority for one explicitly admitted editor run.
use multi_launcher::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkMacroDocument,
    runtime::{EditorScreenshotFiles, PreparedExplicitRun},
};
use std::sync::Arc;

pub(super) fn prepare(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<Arc<dyn EditorScreenshotFiles>> {
    // Includes validate_editor_screenshot_payload for every admitted screenshot.
    PreparedExplicitRun::check_editor_screenshot_draft(document, id)?;
    #[cfg(windows)]
    {
        windows_files::prepare_files(document, id)
    }
    #[cfg(not(windows))]
    Err(ExecutionDiagnostic::new(
        DiagnosticKind::UnsupportedOperation,
        "Checked screenshot output requires Windows.",
    ))
}

#[cfg(windows)]
mod windows_files {
    use super::*;
    use multi_launcher::{
        file_operations::ScanCancellation,
        file_transfer::{
            AdmissionError, EntryKind, ParentSnapshot, TargetOccupancy, TransferLeaf,
            inspect_parent, inspect_target, publish_new_bytes,
        },
        mkmacro::{MkAction, MkFileCollisionPolicy as Policy},
    };
    use std::path::{Path, PathBuf};

    fn cancelled() -> ExecutionDiagnostic {
        ExecutionDiagnostic::new(
            DiagnosticKind::Cancelled,
            "Screenshot output was cancelled.",
        )
    }

    fn error(message: &str) -> ExecutionDiagnostic {
        ExecutionDiagnostic::new(DiagnosticKind::Backend, message)
            .context("field", "capture_screenshot.path")
    }

    struct Files(Vec<Target>);
    struct Target {
        path: PathBuf,
        collision: Policy,
        parent: ParentSnapshot,
    }

    pub(super) fn prepare_files(
        document: &MkMacroDocument,
        id: u64,
    ) -> ExecResult<Arc<dyn EditorScreenshotFiles>> {
        let root = document
            .macros
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| error("The selected screenshot macro is missing."))?;
        let mut targets = Vec::new();
        for step in &root.steps {
            if let MkAction::CaptureScreenshot(payload) = &step.action {
                let path = payload
                    .path
                    .as_deref()
                    .ok_or_else(|| error("Missing screenshot path."))?;
                targets.push(
                    Target::pin(Path::new(path), payload.collision)
                        .map_err(|e| e.context("step_id", step.id.to_string()))?,
                );
            }
        }
        Ok(Arc::new(Files(targets)))
    }

    impl EditorScreenshotFiles for Files {
        fn write_transactional(
            &self,
            path: &Path,
            bytes: &[u8],
            collision: Policy,
            current: &dyn Fn() -> bool,
        ) -> ExecResult<PathBuf> {
            if !current() {
                return Err(cancelled());
            }
            // Canonical saving can remap step IDs. Only the exact checked literal
            // and collision policy carry authority across that boundary.
            let target = self
                .0
                .iter()
                .find(|target| {
                    target.path.as_os_str() == path.as_os_str() && target.collision == collision
                })
                .ok_or_else(|| error("Unapproved screenshot destination or collision policy."))?;
            target.publish(bytes, current)
        }
    }

    impl Target {
        fn pin(path: &Path, collision: Policy) -> ExecResult<Self> {
            if !matches!(collision, Policy::Error | Policy::Unique) {
                return Err(error("Screenshot replacement is unavailable."));
            }
            let directory = path
                .parent()
                .ok_or_else(|| error("Missing screenshot folder."))?;
            let parent = inspect_parent(directory, &ScanCancellation::new()).map_err(|_| {
                error("Choose an existing local screenshot folder without aliases or links.")
            })?;
            let target = Self {
                path: path.to_owned(),
                collision,
                parent,
            };
            target.candidate(path)?;
            Ok(target)
        }

        fn candidate(&self, path: &Path) -> ExecResult<Option<TransferLeaf>> {
            let leaf = TransferLeaf::new(
                path.file_name()
                    .ok_or_else(|| error("Missing screenshot name."))?,
            )
            .map_err(|_| error("Invalid screenshot file name."))?;
            let checked = inspect_target(&self.parent, &leaf, &ScanCancellation::new())
                .map_err(|_| error("Screenshot folder changed or destination is unsafe."))?;
            match checked.occupancy() {
                TargetOccupancy::Vacant => Ok(Some(leaf)),
                TargetOccupancy::Occupied(entry)
                    if self.collision == Policy::Unique
                        && entry.metadata().kind == EntryKind::File =>
                {
                    Ok(None)
                }
                _ => Err(error(
                    "Screenshot destination already exists or is not a regular file.",
                )),
            }
        }

        fn publish(&self, bytes: &[u8], current: &dyn Fn() -> bool) -> ExecResult<PathBuf> {
            let stem = self
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| error("Invalid screenshot name."))?;
            let ext = self
                .path
                .extension()
                .and_then(|s| s.to_str())
                .ok_or_else(|| error("Missing screenshot extension."))?;
            for index in 0..=128 {
                if !current() {
                    return Err(cancelled());
                }
                let output = if index == 0 {
                    self.path.clone()
                } else {
                    self.path.with_file_name(format!("{stem}_{index}.{ext}"))
                };
                if let Some(leaf) = self.candidate(&output)? {
                    // Only a known occupied name permits trying another suffix.
                    // An error after publication begins may have an uncertain outcome.
                    publish_new_bytes(&self.parent, &leaf, bytes, current).map_err(
                        |err| match err {
                            AdmissionError::Cancelled => cancelled(),
                            _ => error(&format!("Could not publish the screenshot. {err}")),
                        },
                    )?;
                    return Ok(output);
                }
                if self.collision != Policy::Unique {
                    return Err(error("Screenshot destination appeared during publication."));
                }
            }
            Err(error("No free screenshot name within 128 suffixes."))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[::core::prelude::v1::test]
        fn exact_path_and_policy_survive_only_non_destructive_publication() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("shot.png");
            let files = Files(vec![Target::pin(&path, Policy::Unique).unwrap()]);
            assert!(
                files
                    .write_transactional(
                        &dir.path().join("other.png"),
                        b"x",
                        Policy::Unique,
                        &|| true
                    )
                    .is_err()
            );
            assert!(
                files
                    .write_transactional(&path, b"x", Policy::Overwrite, &|| true)
                    .is_err()
            );
            assert!(
                files
                    .write_transactional(&path, b"x", Policy::Error, &|| true)
                    .is_err()
            );
            assert_eq!(
                files
                    .write_transactional(&path, b"one", Policy::Unique, &|| true)
                    .unwrap(),
                path
            );
            let second = files
                .write_transactional(&path, b"two", Policy::Unique, &|| true)
                .unwrap();
            assert_eq!(second, dir.path().join("shot_1.png"));
            assert_eq!(fs::read(&path).unwrap(), b"one");
            assert_eq!(fs::read(second).unwrap(), b"two");
            assert!(Target::pin(&path, Policy::Error).is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }

        #[::core::prelude::v1::test]
        fn race_after_candidate_selection_never_retries_publication() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("shot.png");
            let target = Target::pin(&path, Policy::Unique).unwrap();
            let checked = std::cell::Cell::new(false);
            let current = || {
                // First check selects the free candidate. Introduce a competing
                // file when the shared publisher checks its authority.
                if checked.replace(true) && !path.exists() {
                    fs::write(&path, b"competitor").unwrap();
                }
                true
            };
            assert!(target.publish(b"x", &current).is_err());
            assert_eq!(fs::read(path).unwrap(), b"competitor");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }

        #[::core::prelude::v1::test]
        fn cancellation_during_unique_search_stops_before_publication() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("shot.png");
            fs::write(&path, b"keep").unwrap();
            let target = Target::pin(&path, Policy::Unique).unwrap();
            let live = std::cell::Cell::new(true);
            let result = target.publish(b"x", &|| live.replace(false));
            assert_eq!(result.unwrap_err().kind, DiagnosticKind::Cancelled);
            assert_eq!(fs::read(path).unwrap(), b"keep");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }

        #[::core::prelude::v1::test]
        fn missing_and_replaced_folders_are_never_written() {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("output");
            let path = folder.join("shot.png");
            assert!(Target::pin(&path, Policy::Unique).is_err());
            fs::create_dir(&folder).unwrap();
            let target = Target::pin(&path, Policy::Unique).unwrap();
            let old = dir.path().join("original");
            fs::rename(&folder, &old).unwrap();
            fs::create_dir(&folder).unwrap();
            assert!(target.publish(b"x", &|| true).is_err());
            for location in [folder, old] {
                assert_eq!(fs::read_dir(location).unwrap().count(), 0);
            }
        }
    }
}
