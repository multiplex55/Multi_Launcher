//! Checked whole-directory removal for stock `tmp clear`.
#[cfg(windows)]
use anyhow::Context;
#[cfg(any(windows, test))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckedTempClearOutcome {
    Cleared { removed: usize },
    Partial { removed: usize, reason: String },
    EffectUncertain { confirmed_removed: usize, reason: String },
}

/// A reviewed snapshot of the configured direct temporary-file inventory.
/// The held directory handle and recorded chain identities bind its authority
/// between review and effect. Nested directories are never traversed.
pub struct CheckedTempClear {
    #[cfg(windows)]
    configured_path: PathBuf,
    configured_absolute: PathBuf,
    file_count: usize,
    #[cfg(windows)]
    location: TempClearLocation,
    #[cfg(windows)]
    files: Vec<TempClearFile>,
}

impl CheckedTempClear {
    pub fn file_count(&self) -> usize {
        self.file_count
    }

    /// Absolute configured directory captured by the checked inventory.
    pub fn storage_path(&self) -> &Path {
        &self.configured_absolute
    }
}

pub fn prepare_checked_tempfile_clear_if(
    current: impl Fn() -> bool,
) -> anyhow::Result<CheckedTempClear> {
    #[cfg(windows)]
    {
        let configured_now = || crate::plugins::tempfile::storage_dir();
        let configured = configured_now();
        prepare_checked_tempfile_clear_at(&configured, &configured_now, &current)
    }
    #[cfg(not(windows))]
    {
        let _ = current;
        anyhow::bail!("Checked temporary-file clearing requires Windows handle verification")
    }
}

pub fn clear_checked_tempfiles_with_effect(
    receipt: CheckedTempClear,
    current: impl Fn() -> bool,
    before_effect: impl Fn() -> bool,
) -> anyhow::Result<CheckedTempClearOutcome> {
    #[cfg(windows)]
    {
        let configured_now = || crate::plugins::tempfile::storage_dir();
        clear_checked_tempfiles_at(receipt, &configured_now, &current, &before_effect)
    }
    #[cfg(not(windows))]
    {
        let _ = (receipt, current, before_effect);
        anyhow::bail!("Checked temporary-file clearing requires Windows handle verification")
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct TempClearFile {
    leaf: OsString,
    identity: super::FileIdentity,
}

#[cfg(windows)]
struct TempClearDirectory {
    resolved_path: PathBuf,
    identities: Vec<crate::file_operations::NativeFileIdentity>,
    directory: crate::archive::transfer_native::TransferDirectory,
}

#[cfg(windows)]
struct TempClearMissingDirectory {
    parent_path: PathBuf,
    missing_leaf: OsString,
    identities: Vec<crate::file_operations::NativeFileIdentity>,
    parent: crate::archive::transfer_native::TransferDirectory,
}

#[cfg(windows)]
enum TempClearLocation {
    Existing(TempClearDirectory),
    Missing(TempClearMissingDirectory),
}

#[cfg(windows)]
fn prepare_checked_tempfile_clear_at(
    configured: &Path,
    configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<CheckedTempClear> {
    let configured_absolute = std::path::absolute(configured)?;
    let source_current = || configured_current(configured, &configured_absolute, configured_now, current);
    anyhow::ensure!(source_current(), "Temporary-file clear was superseded or its configured path changed");
    anyhow::ensure!(
        crate::actions::exec::ordinary_local_path_is_admissible(&configured_absolute),
        "Temporary-file storage requires an ordinary local path"
    );

    let location = open_temp_clear_location(
        configured,
        &configured_absolute,
        configured_now,
        current,
    )?;
    let files = match &location {
        TempClearLocation::Existing(directory) => {
            scan_temp_clear_inventory(directory, &source_current)?
        }
        TempClearLocation::Missing(_) => Vec::new(),
    };
    anyhow::ensure!(source_current(), "Temporary-file clear was superseded or its configured path changed");
    let file_count = files.len();
    Ok(CheckedTempClear {
        configured_path: configured.to_owned(),
        configured_absolute,
        file_count,
        location,
        files,
    })
}

#[cfg(windows)]
fn clear_checked_tempfiles_at(
    receipt: CheckedTempClear,
    configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool,
    before_effect: &dyn Fn() -> bool,
) -> anyhow::Result<CheckedTempClearOutcome> {
    anyhow::ensure!(
        receipt.file_count == receipt.files.len(),
        "Temporary-file clear receipt has an inconsistent inventory"
    );
    let source_current = || {
        configured_current(
            &receipt.configured_path,
            &receipt.configured_absolute,
            configured_now,
            current,
        )
    };
    anyhow::ensure!(source_current(), "Temporary-file clear was superseded or its configured path changed");

    let original_directory = match &receipt.location {
        TempClearLocation::Existing(directory) => directory,
        TempClearLocation::Missing(original_missing) => {
            anyhow::ensure!(receipt.files.is_empty(), "Missing temporary directory has a nonempty inventory");
            anyhow::ensure!(source_current(), "Temporary-file clear was superseded before completion");
            original_missing
                .parent
                .verify_identity()
                .map_err(|error| anyhow::anyhow!("Temporary-file parent changed: {error:?}"))?;
            let current_location = open_temp_clear_location(
                &receipt.configured_path,
                &receipt.configured_absolute,
                configured_now,
                current,
            )?;
            match current_location {
                TempClearLocation::Missing(current_missing)
                    if current_missing.identities == original_missing.identities
                        && current_missing.parent_path == original_missing.parent_path
                        && current_missing.missing_leaf == original_missing.missing_leaf =>
                {
                    current_missing
                        .parent
                        .verify_identity()
                        .map_err(|error| anyhow::anyhow!("Temporary-file parent changed: {error:?}"))?;
                    original_missing
                        .parent
                        .verify_identity()
                        .map_err(|error| anyhow::anyhow!("Temporary-file parent changed: {error:?}"))?;
                    return Ok(CheckedTempClearOutcome::Cleared { removed: 0 });
                }
                _ => anyhow::bail!("Temporary-file directory appeared or changed after the clear review"),
            }
        }
    };

    original_directory
        .directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("Temporary-file directory changed: {error:?}"))?;
    let directory = match open_temp_clear_location(
        &receipt.configured_path,
        &receipt.configured_absolute,
        configured_now,
        current,
    )? {
        TempClearLocation::Existing(directory) => directory,
        TempClearLocation::Missing(_) => anyhow::bail!("Temporary-file directory disappeared after the clear review"),
    };
    anyhow::ensure!(
        directory.identities == original_directory.identities
            && directory.resolved_path == original_directory.resolved_path,
        "Temporary-file directory changed after the clear review"
    );
    let initial = scan_temp_clear_inventory(&directory, &source_current)?;
    anyhow::ensure!(initial == receipt.files, "Temporary-file inventory changed after the clear review");
    if receipt.files.is_empty() {
        return Ok(settle_temp_clear_inventory(
            &receipt.configured_path,
            &receipt.configured_absolute,
            configured_now,
            current,
            original_directory,
            0,
        ));
    }

    anyhow::ensure!(source_current(), "Temporary-file clear was superseded before deletion");
    anyhow::ensure!(before_effect(), "Temporary-file clear authority was revoked before deletion");
    anyhow::ensure!(source_current(), "Temporary-file clear was superseded before deletion");
    original_directory
        .directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("Temporary-file directory changed before deletion: {error:?}"))?;
    directory
        .directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("Temporary-file directory changed before deletion: {error:?}"))?;
    let final_inventory = scan_temp_clear_inventory(&directory, &source_current)?;
    anyhow::ensure!(final_inventory == receipt.files, "Temporary-file inventory changed before deletion");

    let mut removed = 0usize;
    for expected in &receipt.files {
        if !source_current() {
            return fail_or_partial(removed, "Temporary-file clear authority was revoked");
        }
        if let Err(error) = original_directory.directory.verify_identity() {
            return fail_or_partial(removed, format!("Temporary-file directory changed: {error:?}"));
        }
        if let Err(error) = directory.directory.verify_identity() {
            return fail_or_partial(removed, format!("Temporary-file directory changed: {error:?}"));
        }
        let relocation = match directory.directory.open_move_relocation(
            &expected.leaf,
            expected.identity.0,
            false,
        ) {
            Ok(relocation) => relocation,
            Err(error) => return fail_or_partial(removed, format!("open reviewed temporary file: {error:?}")),
        };
        let actual_path = match crate::file_operations::final_path_for_handle_verbatim(relocation.file()) {
            Ok(path) => path,
            Err(error) => {
                drop(relocation);
                return fail_or_partial(removed, format!("resolve held temporary file: {error:#}"));
            }
        };
        if super::file_identity(relocation.file()) != Some(expected.identity)
            || !temp_clear_file_path_is_exact(&actual_path, &directory.resolved_path, &expected.leaf)
        {
            drop(relocation);
            return fail_or_partial(removed, "A reviewed temporary-file name was replaced");
        }
        if !source_current() {
            drop(relocation);
            return fail_or_partial(removed, "Temporary-file clear authority was revoked");
        }

        let disposition = relocation.mark_delete_pending();
        drop(relocation);
        match disposition {
            Ok(()) => match confirm_temp_clear_absence(&directory.directory, &expected.leaf) {
                Ok(()) => removed += 1,
                Err(error) => {
                    return Ok(CheckedTempClearOutcome::EffectUncertain {
                        confirmed_removed: removed,
                        reason: format!("could not confirm the reviewed name absent: {error:#}"),
                    });
                }
            },
            Err(error) if error.unconfirmed_name_effect() => {
                let observation = confirm_temp_clear_absence(&directory.directory, &expected.leaf);
                let reason = match observation {
                    Ok(()) => format!("native deletion reported an unconfirmed effect ({error:?}); the name is absent but the deleting actor is unknown"),
                    Err(observation) => format!("native deletion reported an unconfirmed effect ({error:?}); name absence could not be proven: {observation:#}"),
                };
                return Ok(CheckedTempClearOutcome::EffectUncertain {
                    confirmed_removed: removed,
                    reason,
                });
            }
            Err(error) => return fail_or_partial(removed, format!("delete reviewed temporary file: {error:?}")),
        }
    }

    Ok(settle_temp_clear_inventory(
        &receipt.configured_path,
        &receipt.configured_absolute,
        configured_now,
        current,
        original_directory,
        removed,
    ))
}

#[cfg(windows)]
fn fail_or_partial(
    removed: usize,
    reason: impl Into<String>,
) -> anyhow::Result<CheckedTempClearOutcome> {
    let reason = reason.into();
    if removed == 0 {
        anyhow::bail!("{reason}")
    }
    Ok(CheckedTempClearOutcome::Partial { removed, reason })
}

#[cfg(windows)]
fn configured_current(
    configured: &Path,
    absolute: &Path,
    configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool,
) -> bool {
    current()
        && configured_now() == configured
        && std::path::absolute(configured_now()).ok().as_deref() == Some(absolute)
}

#[cfg(windows)]
fn open_temp_clear_location(
    configured: &Path,
    absolute: &Path,
    configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<TempClearLocation> {
    use crate::archive::transfer_native::{
        is_missing_relative_leaf, split_local_absolute_path, TransferDirectory,
    };

    anyhow::ensure!(configured_current(configured, absolute, configured_now, current), "Temporary-file directory open was superseded");
    anyhow::ensure!(crate::actions::exec::ordinary_local_path_is_admissible(absolute), "Temporary-file storage requires an ordinary local path");
    let (root_path, parts) = split_local_absolute_path(absolute)
        .map_err(|error| anyhow::anyhow!("invalid temporary-file directory: {error:?}"))?;
    let mut directory = if parts.is_empty() {
        TransferDirectory::open_listable_root(&root_path)
    } else {
        TransferDirectory::open_root(&root_path)
    }
    .map_err(|error| anyhow::anyhow!("open temporary-file volume: {error:?}"))?;
    let mut identities = vec![directory.identity()];
    let mut expected_path = root_path.clone();
    for (index, part) in parts.iter().enumerate() {
        anyhow::ensure!(configured_current(configured, absolute, configured_now, current), "Temporary-file directory open was superseded");
        let opened = if index + 1 == parts.len() {
            directory.open_listable_child(part.as_os_str())
        } else {
            directory.open_child(part.as_os_str())
        };
        directory = match opened {
            Ok(directory) => directory,
            Err(error) if is_missing_relative_leaf(&error) => {
                directory
                    .verify_identity()
                    .map_err(|identity_error| anyhow::anyhow!("verify temporary-file parent: {identity_error:?}"))?;
                match directory.open_relative_metadata(part.as_os_str()) {
                    Err(missing) if is_missing_relative_leaf(&missing) => {}
                    Ok(_entry) => anyhow::bail!("temporary-file directory appeared during missing-path verification"),
                    Err(verify_error) => return Err(anyhow::anyhow!(
                        "could not verify missing temporary-file path component: {verify_error:?}"
                    )),
                }
                let parent_path = crate::file_operations::final_path_for_handle_verbatim(directory.file())
                    .context("resolve verified temporary-file parent")?;
                anyhow::ensure!(
                    temp_clear_directory_path_is_exact(&expected_path, &parent_path),
                    "Temporary-file missing path has a case-distinct parent component"
                );
                anyhow::ensure!(configured_current(configured, absolute, configured_now, current), "Temporary-file directory changed while opening");
                return Ok(TempClearLocation::Missing(TempClearMissingDirectory {
                    parent_path,
                    missing_leaf: part.clone(),
                    identities,
                    parent: directory,
                }));
            }
            Err(error) => return Err(anyhow::anyhow!("open temporary-file directory component: {error:?}")),
        };
        expected_path.push(part);
        identities.push(directory.identity());
    }
    directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("verify temporary-file directory chain: {error:?}"))?;
    let resolved_path = crate::file_operations::final_path_for_handle_verbatim(directory.file())
        .context("resolve verified temporary-file directory")?;
    anyhow::ensure!(
        temp_clear_directory_path_is_exact(absolute, &resolved_path),
        "Temporary-file directory resolves through a case-distinct path component"
    );
    anyhow::ensure!(configured_current(configured, absolute, configured_now, current), "Temporary-file directory changed while opening");
    Ok(TempClearLocation::Existing(TempClearDirectory { resolved_path, identities, directory }))
}

#[cfg(windows)]
fn settle_temp_clear_inventory(
    configured: &Path,
    absolute: &Path,
    configured_now: &dyn Fn() -> PathBuf,
    current: &dyn Fn() -> bool,
    reviewed: &TempClearDirectory,
    removed: usize,
) -> CheckedTempClearOutcome {
    let partial = |reason: String| CheckedTempClearOutcome::Partial { removed, reason };
    if !configured_current(configured, absolute, configured_now, current) {
        return partial("temporary-file clear authority changed before final inventory verification".into());
    }
    let current_directory = match open_temp_clear_location(configured, absolute, configured_now, current) {
        Ok(TempClearLocation::Existing(directory)) => directory,
        Ok(TempClearLocation::Missing(_)) => {
            return partial("temporary-file directory disappeared after the reviewed deletions".into());
        }
        Err(error) => {
            return partial(format!("could not verify the temporary-file directory after deletion: {error:#}"));
        }
    };
    if current_directory.identities != reviewed.identities
        || current_directory.resolved_path != reviewed.resolved_path
    {
        return partial("temporary-file directory changed before final inventory verification".into());
    }

    let source_current = || configured_current(configured, absolute, configured_now, current);
    match scan_temp_clear_inventory(reviewed, &source_current) {
        Ok(remaining) if remaining.is_empty() => CheckedTempClearOutcome::Cleared { removed },
        Ok(remaining) => partial(format!(
            "{} direct temporary file(s) appeared or were replaced after review and were preserved",
            remaining.len()
        )),
        Err(error) => partial(format!(
            "could not verify that all direct temporary files were cleared; remaining entries were preserved: {error:#}"
        )),
    }
}

#[cfg(windows)]
fn scan_temp_clear_inventory(
    directory: &TempClearDirectory,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<Vec<TempClearFile>> {
    let names = held_temp_clear_file_names(directory, current)?;
    let mut files = Vec::with_capacity(names.len());
    for leaf in names {
        anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
        let read = directory
            .directory
            .open_read(&leaf)
            .map_err(|error| anyhow::anyhow!("open temporary-file inventory entry: {error:?}"))?;
        let path = crate::file_operations::final_path_for_handle_verbatim(read.file())?;
        let identity = super::file_identity(read.file())
            .ok_or_else(|| anyhow::anyhow!("could not identify temporary-file inventory entry"))?;
        anyhow::ensure!(
            temp_clear_file_path_is_exact(&path, &directory.resolved_path, &leaf),
            "Temporary-file inventory entry resolves through a different name"
        );
        drop(read);
        let relocation = directory
            .directory
            .open_move_relocation(&leaf, identity.0, false)
            .map_err(|error| anyhow::anyhow!("validate removable temporary-file entry: {error:?}"))?;
        let current_identity = super::file_identity(relocation.file());
        let current_path = crate::file_operations::final_path_for_handle_verbatim(relocation.file())?;
        anyhow::ensure!(
            current_identity == Some(identity)
                && temp_clear_file_path_is_exact(
                    &current_path,
                    &directory.resolved_path,
                    &leaf,
                ),
            "Temporary-file inventory changed while verifying an entry"
        );
        drop(relocation);
        files.push(TempClearFile { leaf, identity });
    }
    files.sort_by(|left, right| left.leaf.cmp(&right.leaf));
    anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
    directory
        .directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("temporary-file directory changed during inventory scan: {error:?}"))?;
    Ok(files)
}

#[cfg(windows)]
fn held_temp_clear_file_names(
    directory: &TempClearDirectory,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<Vec<OsString>> {
    use crate::file_operations::{TransferDirectoryEntryKind, enumerate_transfer_directory};

    let entries = enumerate_transfer_directory(
        directory.directory.file(),
        &directory.resolved_path,
        usize::MAX,
        usize::MAX,
        || !current(),
    )
    .map_err(|error| anyhow::anyhow!("enumerate held temporary-file directory: {error:?}"))?;
    let mut names = Vec::new();
    for entry in entries {
        anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
        if entry.is_directory
            || entry.is_reparse_point
            || matches!(entry.kind, TransferDirectoryEntryKind::ReparsePoint)
        {
            continue;
        }
        names.push(entry.name);
    }
    names.sort();
    anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
    directory
        .directory
        .verify_identity()
        .map_err(|error| anyhow::anyhow!("temporary-file directory changed during enumeration: {error:?}"))?;
    Ok(names)
}

#[cfg(test)]
fn direct_clear_file_names(
    directory: &Path,
    current: &dyn Fn() -> bool,
) -> anyhow::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
        let entry = entry?;
        let leaf = entry.file_name();
        let path = directory.join(&leaf);
        let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
            anyhow::anyhow!("temporary-file inventory changed while reading an entry: {error}")
        })?;
        if metadata.file_type().is_file() && !super::is_reparse(&metadata) {
            names.push(leaf);
        }
    }
    names.sort();
    anyhow::ensure!(current(), "Temporary-file inventory scan was superseded");
    Ok(names)
}

#[cfg(windows)]
fn temp_clear_directory_path_is_exact(configured: &Path, resolved: &Path) -> bool {
    use std::path::{Component, Prefix};

    fn disk(component: Option<Component<'_>>) -> Option<u8> {
        match component {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive.to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        }
    }

    let mut configured = configured.components();
    let mut resolved = resolved.components();
    let Some(configured_drive) = disk(configured.next()) else { return false; };
    let Some(resolved_drive) = disk(resolved.next()) else { return false; };
    if configured_drive != resolved_drive
        || !matches!(configured.next(), Some(Component::RootDir))
        || !matches!(resolved.next(), Some(Component::RootDir))
    {
        return false;
    }
    loop {
        match (configured.next(), resolved.next()) {
            (Some(Component::Normal(left)), Some(Component::Normal(right))) if left == right => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(windows)]
fn temp_clear_file_path_is_exact(path: &Path, parent: &Path, leaf: &std::ffi::OsStr) -> bool {
    path.parent() == Some(parent) && path.file_name() == Some(leaf)
}

#[cfg(windows)]
fn confirm_temp_clear_absence(
    directory: &crate::archive::transfer_native::TransferDirectory,
    leaf: &std::ffi::OsStr,
) -> anyhow::Result<()> {
    match directory.open_relative_metadata(leaf) {
        Ok(_file) => anyhow::bail!("the reviewed temporary-file name remains present or a case-insensitive sibling prevents absence proof"),
        Err(error) if crate::archive::transfer_native::is_missing_relative_leaf(&error) => Ok(()),
        Err(error) => Err(anyhow::anyhow!("could not confirm temporary-file name absence: {error:?}")),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[test]
    fn direct_clear_inventory_includes_all_direct_files_and_skips_nested_and_reparse_entries() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("extensionless"), b"plain").unwrap();
        std::fs::write(root.path().join("Café.data"), b"unicode").unwrap();
        std::fs::write(root.path().join("readme.md"), b"markdown").unwrap();
        std::fs::create_dir(root.path().join("nested")).unwrap();
        std::fs::write(root.path().join("nested/inside.txt"), b"nested").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path().join("readme.md"), root.path().join("link.md"))
            .unwrap();

        let names = super::direct_clear_file_names(root.path(), &|| true).unwrap();
        let actual = names.into_iter().collect::<BTreeSet<_>>();
        let expected = ["extensionless", "Café.data", "readme.md"]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected);
        assert!(super::direct_clear_file_names(root.path(), &|| false).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn checked_clear_directory_path_accepts_verbatim_prefix_but_rejects_case_distinct_parent() {
        assert!(super::temp_clear_directory_path_is_exact(
            std::path::Path::new(r"C:\Users\Jay\Temp"),
            std::path::Path::new(r"\\?\C:\Users\Jay\Temp"),
        ));
        assert!(super::temp_clear_directory_path_is_exact(
            std::path::Path::new(r"c:\Users\Jay\Temp"),
            std::path::Path::new(r"\\?\C:\Users\Jay\Temp"),
        ));
        assert!(!super::temp_clear_directory_path_is_exact(
            std::path::Path::new(r"C:\Users\Jay\Temp"),
            std::path::Path::new(r"\\?\C:\users\Jay\Temp"),
        ));
        assert!(!super::temp_clear_directory_path_is_exact(
            std::path::Path::new(r"\\server\share\Temp"),
            std::path::Path::new(r"\\server\share\Temp"),
        ));
    }

    #[cfg(windows)]
    mod windows_tests {
        use super::super::*;
        use std::cell::Cell;

        #[test]
        fn missing_directory_is_a_zero_file_clear_without_creation() {
            let root = tempfile::tempdir().unwrap();
            let missing = root.path().join("not-created");
            let configured_now = || missing.clone();
            let receipt = prepare_checked_tempfile_clear_at(&missing, &configured_now, &|| true).unwrap();
            assert_eq!(receipt.file_count(), 0);
            let result = clear_checked_tempfiles_at(receipt, &configured_now, &|| true, &|| {
                panic!("a zero-file clear has no effect to claim")
            }).unwrap();
            assert_eq!(result, CheckedTempClearOutcome::Cleared { removed: 0 });
            assert!(!missing.exists());
        }

        #[test]
        fn nonlocal_missing_storage_path_is_rejected() {
            let configured = std::path::PathBuf::from(r"\\server\share\missing\temp");
            let configured_now = || configured.clone();
            assert!(prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).is_err());
        }

        #[test]
        fn checked_clear_removes_only_reviewed_direct_files() {
            let root = tempfile::tempdir().unwrap();
            let configured = root.path().join("storage");
            std::fs::create_dir(&configured).unwrap();
            let extensionless = configured.join("extensionless");
            let unicode = configured.join("Café.data");
            let nested = configured.join("nested");
            let nested_file = nested.join("keep.txt");
            std::fs::write(&extensionless, b"plain").unwrap();
            std::fs::write(&unicode, b"unicode").unwrap();
            std::fs::create_dir(&nested).unwrap();
            std::fs::write(&nested_file, b"keep").unwrap();

            let configured_now = || configured.clone();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            assert_eq!(receipt.file_count(), 2);
            let result = clear_checked_tempfiles_at(receipt, &configured_now, &|| true, &|| true).unwrap();

            assert_eq!(result, CheckedTempClearOutcome::Cleared { removed: 2 });
            assert!(!extensionless.exists());
            assert!(!unicode.exists());
            assert_eq!(std::fs::read(&nested_file).unwrap(), b"keep");
        }

        #[test]
        fn late_direct_file_is_preserved_and_reported_as_partial() {
            let root = tempfile::tempdir().unwrap();
            let configured = root.path().to_owned();
            let configured_now = || configured.clone();
            let first = configured.join("a");
            let second = configured.join("b");
            let late = configured.join("late");
            std::fs::write(&first, b"first").unwrap();
            std::fs::write(&second, b"second").unwrap();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            let added = Cell::new(false);
            let current = || {
                if !first.exists() && !second.exists() && !added.replace(true) {
                    std::fs::write(&late, b"late").unwrap();
                }
                true
            };

            let result = clear_checked_tempfiles_at(receipt, &configured_now, &current, &|| true).unwrap();

            assert!(matches!(result, CheckedTempClearOutcome::Partial { removed: 2, .. }));
            assert!(!first.exists() && !second.exists());
            assert_eq!(std::fs::read(&late).unwrap(), b"late");
        }

        #[test]
        fn changed_inventory_and_replacement_fail_before_any_deletion() {
            let root = tempfile::tempdir().unwrap();
            let configured = root.path().to_owned();
            let configured_now = || configured.clone();
            let first = configured.join("a");
            let second = configured.join("b.txt");
            std::fs::write(&first, b"first").unwrap();
            std::fs::write(&second, b"second").unwrap();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            std::fs::write(configured.join("late.bin"), b"late").unwrap();
            let claims = Cell::new(0);
            assert!(clear_checked_tempfiles_at(receipt, &configured_now, &|| true, &|| {
                claims.set(claims.get() + 1);
                true
            }).is_err());
            assert_eq!(claims.get(), 0);
            assert!(first.exists() && second.exists());

            std::fs::remove_file(configured.join("late.bin")).unwrap();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            let late = configured.join("claimed-late.bin");
            assert!(clear_checked_tempfiles_at(receipt, &configured_now, &|| true, &|| {
                std::fs::write(&late, b"late").unwrap();
                true
            }).is_err());
            assert!(first.exists() && second.exists() && late.exists());

            std::fs::remove_file(&late).unwrap();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            let replacement = root.path().join("replacement");
            std::fs::write(&replacement, b"replacement").unwrap();
            std::fs::remove_file(&first).unwrap();
            std::fs::rename(&replacement, &first).unwrap();
            assert!(clear_checked_tempfiles_at(receipt, &configured_now, &|| true, &|| {
                panic!("replacement must be rejected before the effect claim")
            }).is_err());
            assert_eq!(std::fs::read(&first).unwrap(), b"replacement");
            assert_eq!(std::fs::read(&second).unwrap(), b"second");
        }

        #[test]
        fn revocation_after_first_delete_returns_partial_and_preserves_later_file() {
            let root = tempfile::tempdir().unwrap();
            let configured = root.path().to_owned();
            let configured_now = || configured.clone();
            let first = configured.join("a");
            let second = configured.join("b");
            std::fs::write(&first, b"first").unwrap();
            std::fs::write(&second, b"second").unwrap();
            let receipt = prepare_checked_tempfile_clear_at(&configured, &configured_now, &|| true).unwrap();
            let result = clear_checked_tempfiles_at(receipt, &configured_now, &|| first.exists(), &|| true).unwrap();
            assert!(matches!(result, CheckedTempClearOutcome::Partial { removed: 1, .. }));
            assert!(!first.exists());
            assert_eq!(std::fs::read(&second).unwrap(), b"second");
        }
    }
}
