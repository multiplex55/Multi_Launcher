//! Current target proofs shared by both Duplicate Finder frontends.

use super::model::{DiscoverySnapshot, VerifiedKnownFile};
use crate::file_operations::{
    DuplicateDiscoveryContentRequest, DuplicateDiscoveryRootIdentity, NativeFileIdentity,
    RenameScanGeneration, ScanCancellation, open_duplicate_discovery_content_file,
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_COPY_PATHS: usize = 256;
const MAX_COPY_TEXT_BYTES: usize = 1024 * 1024;

/// The exact alias verified by the scanner, with its root and file identity.
#[derive(Clone)]
pub struct DuplicateCandidateProof {
    root: DuplicateDiscoveryRootIdentity,
    generation: u64,
    path: PathBuf,
    identity: NativeFileIdentity,
    length: u64,
    modified: SystemTime,
}

impl DuplicateCandidateProof {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn revalidate(&self) -> Result<(), String> {
        let cancellation = ScanCancellation::new();
        let request = DuplicateDiscoveryContentRequest {
            root: self.root.clone(),
            generation: RenameScanGeneration(self.generation),
            path: self.path.clone(),
            identity: self.identity,
            length: self.length,
            modified: self.modified,
        };
        let file = open_duplicate_discovery_content_file(request, &cancellation)
            .map_err(|error| format!("The scanned file is no longer current: {error}"))?;
        file.revalidate(&cancellation)
            .map_err(|error| format!("The scanned file changed before the action: {error}"))?;
        Ok(())
    }

    #[cfg(any(test, feature = "dev-smoke-binaries"))]
    pub(crate) fn fixture_generation(&self) -> u64 {
        self.generation
    }

    #[cfg(any(test, feature = "dev-smoke-binaries"))]
    pub(crate) fn fixture_path(&self) -> &Path {
        self.path()
    }

    #[cfg(any(test, feature = "dev-smoke-binaries"))]
    pub(crate) fn fixture_identity(&self) -> &NativeFileIdentity {
        &self.identity
    }

    #[cfg(test)]
    pub(crate) fn fixture_root_identity(&self) -> &NativeFileIdentity {
        &self.root.identity
    }
}

pub struct VerifiedGroupPaths {
    proofs: Vec<DuplicateCandidateProof>,
    text: String,
}

impl VerifiedGroupPaths {
    /// Publishable only after every alias passes the supplied revalidation.
    pub fn revalidated_text(
        &self,
        mut revalidate: impl FnMut(&DuplicateCandidateProof) -> Result<(), String>,
    ) -> Result<&str, String> {
        for proof in &self.proofs {
            revalidate(proof)?;
        }
        Ok(&self.text)
    }
}

pub(crate) fn prepare_verified_group_paths(
    snapshot: &DiscoverySnapshot,
    index: usize,
) -> Result<VerifiedGroupPaths, String> {
    let group = snapshot.verified_duplicate_groups.get(index)
        .ok_or_else(|| "The duplicate group is no longer available.".to_owned())?;
    if group.known_files.len() > MAX_COPY_PATHS {
        return Err(format!("This group has more than {MAX_COPY_PATHS} paths; copy paths one group at a time after narrowing the scan."));
    }
    let mut proofs = Vec::with_capacity(group.known_files.len());
    let mut text = String::new();
    for member in &group.known_files {
        let proof = proof_for_known_alias(snapshot, group.size_group_index, member)?;
        let path = proof.path().to_str()
            .ok_or_else(|| "A group path cannot be represented safely as text.".to_owned())?;
        let new_len = text.len().checked_add(path.len()).and_then(|bytes| bytes.checked_add(1))
            .ok_or_else(|| "The path list is too large to copy safely.".to_owned())?;
        if new_len > MAX_COPY_TEXT_BYTES {
            return Err("The path list exceeds the 1 MiB clipboard limit.".to_owned());
        }
        text.push_str(path);
        text.push('\n');
        proofs.push(proof);
    }
    Ok(VerifiedGroupPaths { proofs, text })
}

pub(crate) fn proof_for_known_alias(
    snapshot: &DiscoverySnapshot,
    size_group_index: usize,
    member: &VerifiedKnownFile,
) -> Result<DuplicateCandidateProof, String> {
    let size_group = snapshot.size_groups.get(size_group_index)
        .ok_or_else(|| "The result's size group is no longer available.".to_owned())?;
    let known = size_group.known_files.get(member.known_file_index)
        .ok_or_else(|| "The verified file is no longer available.".to_owned())?;
    let alias = known.aliases.get(member.alias_index)
        .ok_or_else(|| "The verified alias is no longer available.".to_owned())?;
    let root = snapshot.roots.get(alias.root_index)
        .ok_or_else(|| "The scanned root is no longer available.".to_owned())?;
    let canonical_root = root.canonical_root.clone()
        .ok_or_else(|| "The selected root was not admitted for scanning.".to_owned())?;
    let root_identity = root.identity
        .ok_or_else(|| "The selected root identity is no longer available.".to_owned())?;
    let modified = known.modified.ok_or_else(|| {
        "The file's modification time was not recorded; the action is disabled.".to_owned()
    })?;
    Ok(DuplicateCandidateProof {
        root: DuplicateDiscoveryRootIdentity {
            canonical_root,
            identity: NativeFileIdentity::from_parts(
                root_identity.volume_serial_number,
                root_identity.file_id,
            ),
        },
        generation: snapshot.generation,
        path: alias.path.clone(),
        identity: NativeFileIdentity::from_parts(
            known.identity.volume_serial_number,
            known.identity.file_id,
        ),
        length: known.size_bytes,
        modified,
    })
}
