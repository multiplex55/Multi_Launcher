//! A checked reset retains the exact displaced file as the timestamped backup.
//! Neither publication nor rollback may overwrite a new external occupant.
use crate::archive::transfer_native::{
    TransferDirectory, TransferIo, TransferRelocation, TransferStage, is_missing_relative_leaf,
    split_local_absolute_path,
};
use crate::common::atomic_file::backup_leaf;
use crate::file_operations::{ScanCancellation, final_path_for_handle_verbatim};
use anyhow::{Context, Result};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

fn write_stage(stage: &TransferStage, bytes: &[u8]) -> Result<()> {
    let io = TransferIo::new(ScanCancellation::new());
    let mut offset = 0;
    while offset < bytes.len() {
        let chunk = &bytes[offset..(offset + 64 * 1024).min(bytes.len())];
        let count = stage.write(&io, offset as u64, chunk)?;
        anyhow::ensure!(
            count > 0 && count <= chunk.len(),
            "Incomplete configuration write"
        );
        offset += count;
    }
    stage.flush()?;
    Ok(())
}

fn displace(
    directory: &TransferDirectory,
    held: &TransferRelocation,
    path: &Path,
    current: &dyn Fn() -> bool,
) -> Result<Option<PathBuf>> {
    for index in 0..1000 {
        let name = backup_leaf(path, "factory-reset", index);
        let backup = path.with_file_name(&name);
        if !current() {
            return Ok(None);
        }
        match held.rename_no_replace(directory, OsStr::new(&name)) {
            Ok(()) => return Ok(Some(backup)),
            Err(error)
                if error.kind() == std::io::ErrorKind::AlreadyExists
                    && !error.unconfirmed_name_effect() =>
            {
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "Could not back up {}. Check the original and {}",
                        path.display(),
                        backup.display()
                    )
                });
            }
        }
    }
    anyhow::bail!("Could not reserve a factory reset backup name")
}

/// Returns false if authorization was revoked before the first name change.
/// After that point the reset must finish or roll back independently of focus.
pub(super) fn publish(
    path: &Path,
    bytes: &[u8],
    current: &dyn Fn() -> bool,
    after_displacement: impl FnOnce() -> bool,
) -> Result<bool> {
    let absolute = std::path::absolute(path)?;
    let (root, mut parts) = split_local_absolute_path(&absolute)?;
    let leaf = parts.pop().context("Missing configuration file name")?;
    let mut directory = TransferDirectory::open_root(&root)?;
    for part in parts {
        directory = directory.open_child(&part)?;
    }
    directory.verify_identity()?;
    let incumbent = match directory.open_read(&leaf) {
        Ok(file) => {
            let identity = file.identity();
            drop(file);
            let held = directory.open_relocation(&leaf, identity)?;
            let resolved = final_path_for_handle_verbatim(held.file())?;
            let original = resolved.file_name().context("Missing configuration name")?;
            anyhow::ensure!(
                original.eq_ignore_ascii_case(&leaf),
                "Unexpected configuration name"
            );
            Some((held, original.to_owned()))
        }
        Err(error) if is_missing_relative_leaf(&error) => None,
        Err(error) => return Err(error).context("Open Clipboard Modify configuration"),
    };
    let stage = directory
        .create_stage(&leaf)
        .map_err(|error| anyhow::anyhow!("Stage Clipboard Modify configuration: {error:?}"))?;
    if let Err(error) = write_stage(&stage, bytes) {
        stage
            .abort()
            .context("Clean up failed configuration stage")?;
        return Err(error);
    }
    let Some((held, original)) = incumbent else {
        let mut admitted = None;
        let result = stage.publish(&leaf, || {
            let live = current();
            admitted = Some(live);
            live
        });
        if admitted == Some(false) && result.as_ref().is_err_and(|error| !error.cleanup_failed()) {
            return Ok(false);
        }
        result.context("Publish configuration to empty destination")?;
        return Ok(true);
    };
    let backup = match displace(&directory, &held, &absolute, current) {
        Ok(Some(backup)) => backup,
        outcome => {
            stage
                .abort()
                .context("Clean up cancelled configuration stage")?;
            return outcome.map(|_| false);
        }
    };
    if let Err(error) = stage.publish(&leaf, after_displacement) {
        if let Err(restore) = held.rename_no_replace(&directory, &original) {
            anyhow::bail!(
                "Could not publish defaults ({error}) or restore the original ({restore}). Check the current configuration and recover the original from {}",
                backup.display()
            );
        }
        return Err(error).context("Could not publish defaults. Original configuration restored");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::publish;

    #[test]
    fn checked_factory_reset_rolls_back_or_keeps_both_external_and_original_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clipboard_modifiers.json");
        std::fs::write(&path, b"reviewed").unwrap();
        assert!(!publish(&path, b"defaults", &|| false, || panic!("not authorized")).unwrap());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(publish(&path, b"defaults", &|| true, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"reviewed");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let error = publish(&path, b"defaults", &|| true, || {
            std::fs::write(&path, b"external edit").unwrap();
            true
        })
        .unwrap_err();
        assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
        let backup = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains("factory-reset")
            })
            .unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), b"reviewed");
        assert!(format!("{error:#}").contains(&backup.display().to_string()));
    }

    #[test]
    fn checked_factory_reset_missing_file_admits_only_a_fresh_creation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clipboard_modifiers.json");
        assert!(!publish(&path, b"defaults", &|| false, || unreachable!()).unwrap());
        assert!(!path.exists());
        assert!(
            publish(
                &path,
                b"defaults",
                &|| {
                    std::fs::write(&path, b"external creation").unwrap();
                    true
                },
                || unreachable!()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"external creation");
    }
}
