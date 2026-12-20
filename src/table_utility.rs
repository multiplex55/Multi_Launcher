//! Public application module for the pure table engine.
//!
//! The implementation and its unit tests live in the independently testable
//! `multi_launcher_table_core` package. Re-exporting the core keeps existing
//! application imports and public type identities stable.

pub use multi_launcher_table_core::*;

/// Shared JSON destination validation and publication for both table frontends.
pub mod publication {
    use crate::common::atomic_file;
    use std::{fs, io::Write, path::{Path, PathBuf}};

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum SaveOutcome {
        Saved,
        OverwriteRequired,
    }
    pub fn resolve_target(path: &Path) -> Result<PathBuf, String> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| "Choose a destination folder.".to_owned())?;
        let parent = fs::canonicalize(parent)
            .map_err(|error| format!("Could not resolve the destination folder: {error}"))?;
        let name = path
            .file_name()
            .ok_or_else(|| "Choose a destination file name.".to_owned())?;
        let target = parent.join(name);
        if target.exists() {
            fs::canonicalize(&target)
                .map_err(|error| format!("Could not resolve the destination file: {error}"))
        } else {
            Ok(target)
        }
    }

    fn same_resolved_path(source: Option<&Path>, target: &Path) -> bool {
        let Some(source) = source else {
            return false;
        };
        let target = resolve_target(target).unwrap_or_else(|_| target.to_path_buf());
        #[cfg(windows)]
        {
            source
                .to_string_lossy()
                .eq_ignore_ascii_case(&target.to_string_lossy())
        }
        #[cfg(not(windows))]
        {
            source == target
        }
    }

    pub fn ensure_destination_is_not_source(source: Option<&Path>, target: &Path) -> Result<(), String> {
        if same_resolved_path(source, target) {
            Err("Choose a different destination; the opened source file is read-only.".into())
        } else {
            Ok(())
        }
    }

    pub fn save_export_target(
        source: Option<&Path>,
        target: &Path,
        payload: &[u8],
        overwrite_confirmed: bool,
    ) -> Result<SaveOutcome, String> {
        ensure_destination_is_not_source(source, target)?;
        write_json_target(target, payload, overwrite_confirmed)
    }

    fn write_json_target(
        target: &Path,
        payload: &[u8],
        overwrite_confirmed: bool,
    ) -> Result<SaveOutcome, String> {
        let target = resolve_target(target)?;
        let exists = match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.is_file() => true,
            Ok(_) => return Err("The destination must be a regular file.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("Could not inspect the destination: {error}")),
        };
        if exists && !overwrite_confirmed {
            return Ok(SaveOutcome::OverwriteRequired);
        }
        if exists {
            atomic_file::save_atomic(&target, payload)
                .map_err(|error| format!("Could not replace the JSON file: {error:#}"))?;
        } else {
            let parent = target
                .parent()
                .ok_or_else(|| "Choose a destination folder.".to_owned())?;
            let mut temporary = tempfile::NamedTempFile::new_in(parent)
                .map_err(|error| format!("Could not prepare the JSON file: {error}"))?;
            temporary
                .write_all(payload)
                .and_then(|()| temporary.flush())
                .and_then(|()| temporary.as_file().sync_all())
                .map_err(|error| format!("Could not write the JSON file: {error}"))?;
            temporary.persist_noclobber(&target).map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    "The destination appeared while saving; choose Save JSON As again.".to_owned()
                } else {
                    format!("Could not create the JSON file: {}", error.error)
                }
            })?;
        }
        Ok(SaveOutcome::Saved)
    }


}
