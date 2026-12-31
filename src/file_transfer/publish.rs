use super::*;
use crate::archive::transfer_native::TransferIo;

/// Publish an in-memory file under the inspected parent without replacing a
/// competing entry. The caller supplies run authority through the final rename.
pub fn publish_new_bytes(
    parent: &ParentSnapshot,
    leaf: &TransferLeaf,
    bytes: &[u8],
    current: &dyn Fn() -> bool,
) -> Result<(), AdmissionError> {
    let check = || current().then_some(()).ok_or(AdmissionError::Cancelled);
    check()?;
    let cancellation = ScanCancellation::new();
    let held =
        HeldParent::open_with_access(parent.path(), &cancellation, DirectoryAccess::CreateFile)?;
    if held.snapshot != *parent {
        return Err(AdmissionError::StaleParent);
    }
    if !matches!(
        held.inspect_leaf(leaf, &cancellation)?,
        TargetOccupancy::Vacant
    ) {
        return Err(AdmissionError::StaleTarget);
    }
    check()?;
    let stage = held
        .directory()
        .create_stage(leaf.as_os_str())
        .map_err(|failure| {
            if let Some(attempt) = failure.unresolved {
                AdmissionError::Io(io::Error::other(format!(
                    "Unresolved staging file {:?} in the output folder. {}",
                    attempt.leaf, failure.error
                )))
            } else {
                failure.error.into()
            }
        })?;
    let fill = || -> Result<(), AdmissionError> {
        let io = TransferIo::new(cancellation.clone());
        let mut offset = 0;
        while offset < bytes.len() {
            check()?;
            let end = bytes.len().min(offset.saturating_add(256 * 1024));
            let written = stage.write(&io, offset as u64, &bytes[offset..end])?;
            if written == 0 || written > end - offset {
                return Err(io::Error::from(io::ErrorKind::WriteZero).into());
            }
            offset += written;
        }
        check()?;
        stage.flush()?;
        held.check_chain(&cancellation)?;
        check()
    };
    if let Err(error) = fill() {
        let name = stage.leaf().to_owned();
        if let Err(cleanup) = stage.abort() {
            return Err(io::Error::other(format!(
                "{error} Cleanup of staged file {name:?} failed. {cleanup}"
            ))
            .into());
        }
        return Err(error);
    }
    let name = stage.leaf().to_owned();
    stage.publish(leaf.as_os_str(), current).map_err(|error| {
        if error.cleanup_failed() || error.unconfirmed_name_effect() {
            AdmissionError::Io(io::Error::other(format!(
                "Check the destination and staging file {name:?} before retrying. {error}"
            )))
        } else if error.kind() == io::ErrorKind::Interrupted {
            AdmissionError::Cancelled
        } else {
            error.into()
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    #[test]
    fn publish_new_bytes_cancellation_after_staging_preserves_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let parent = inspect_parent(dir.path(), &ScanCancellation::new()).unwrap();
        let leaf = TransferLeaf::new(OsStr::new("output.png")).unwrap();
        let saw_stage = Cell::new(false);
        let result = publish_new_bytes(&parent, &leaf, &[1; 256], &|| {
            saw_stage.set(fs::read_dir(dir.path()).unwrap().next().is_some());
            !saw_stage.get()
        });
        assert!(saw_stage.get());
        assert!(matches!(result, Err(AdmissionError::Cancelled)));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn publish_new_bytes_handles_multiple_chunks_and_refuses_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let parent = inspect_parent(dir.path(), &ScanCancellation::new()).unwrap();
        let leaf = TransferLeaf::new(OsStr::new("output.bmp")).unwrap();
        let bytes: Vec<_> = (0..600_001).map(|i| (i % 251) as u8).collect();
        publish_new_bytes(&parent, &leaf, &bytes, &|| true).unwrap();
        assert!(matches!(
            publish_new_bytes(&parent, &leaf, &[0], &|| true),
            Err(AdmissionError::StaleTarget)
        ));
        assert_eq!(fs::read(dir.path().join(leaf.as_os_str())).unwrap(), bytes);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
