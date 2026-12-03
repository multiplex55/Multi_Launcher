//! Checked presentation boundary over the Windows ZIP creation session.
use super::{ArchiveLimits, CreationSession};
pub use super::creation::{CreationIssue, CreationIssueKind, CreationMember, CreationMemberId, CreationPhase, CreationProgress};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CreateRevision {
    draft: u64,
    output: u64,
}

pub struct CreateSnapshot {
    pub revision: CreateRevision,
    pub members: Arc<[CreationMember]>,
    pub issues: Arc<[CreationIssue]>,
    pub validated: bool,
    pub output: Option<PathBuf>,
    pub run_output: Option<PathBuf>,
    pub progress: CreationProgress,
}

pub struct ArchiveCreateSession {
    session: CreationSession,
    output: Option<PathBuf>,
    output_revision: u64,
    run_output: Option<PathBuf>,
}

impl Default for ArchiveCreateSession {
    fn default() -> Self {
        Self {
            session: CreationSession::new(ArchiveLimits::default()),
            output: None,
            output_revision: 0,
            run_output: None,
        }
    }
}

impl ArchiveCreateSession {
    pub fn snapshot(&self) -> CreateSnapshot {
        let snapshot = self.session.snapshot();
        CreateSnapshot {
            revision: self.revision(snapshot.revision),
            members: snapshot.members,
            issues: snapshot.issues,
            validated: snapshot.validated_revision == Some(snapshot.revision),
            output: self.output.clone(),
            run_output: self.run_output.clone(),
            progress: snapshot.progress,
        }
    }

    pub fn busy(&self) -> bool { self.session.has_active_worker() }
    pub fn poll(&mut self) -> bool { self.session.poll() }
    pub fn cancel(&self) { self.session.cancel(); }
    pub fn close(&mut self) { self.session.close(); }

    pub fn add_sources(&mut self, revision: CreateRevision, paths: Vec<PathBuf>) -> Result<(), String> {
        self.check(revision)?;
        self.session.add_sources(revision.draft, paths)
    }

    pub fn set_output(&mut self, revision: CreateRevision, path: PathBuf) -> Result<(), String> {
        self.check(revision)?;
        if path.as_os_str().is_empty() {
            return Err("Choose an output ZIP first.".into());
        }
        self.output_revision = self.output_revision.checked_add(1).ok_or("Output revision exhausted.")?;
        self.output = Some(path);
        Ok(())
    }

    pub fn edit(&mut self, revision: CreateRevision, member: CreationMemberId, path: String) -> Result<(), String> {
        self.check(revision)?;
        self.session.edit(revision.draft, member, path)
    }

    pub fn remove(&mut self, revision: CreateRevision, member: CreationMemberId) -> Result<(), String> {
        self.check(revision)?;
        self.session.remove(revision.draft, member)
    }

    pub fn validate(&mut self, revision: CreateRevision) -> Result<(), String> {
        let snapshot = self.check(revision)?;
        if snapshot.members.is_empty() {
            return Err("Add files or folders before validating the layout.".into());
        }
        self.session.request_validation(revision.draft)
    }

    pub fn start(&mut self, revision: CreateRevision) -> Result<(), String> {
        let snapshot = self.check(revision)?;
        if snapshot.members.is_empty() || snapshot.validated_revision != Some(snapshot.revision) || !snapshot.issues.is_empty() {
            return Err("Validate the current layout before creating a ZIP.".into());
        }
        let output = self.output.clone().ok_or("Choose an output ZIP first.")?;
        self.session.start(revision.draft, output.clone(), ArchiveLimits::default().max_actual_total_output_bytes)?;
        self.run_output = Some(output);
        Ok(())
    }

    fn revision(&self, draft: u64) -> CreateRevision {
        CreateRevision { draft, output: self.output_revision }
    }

    fn check(&self, revision: CreateRevision) -> Result<super::CreationSnapshot, String> {
        let snapshot = self.session.snapshot();
        if self.busy() {
            return Err("A ZIP creation operation is still running.".into());
        }
        if revision != self.revision(snapshot.revision) {
            return Err("The ZIP creation draft changed. Review the current draft and output.".into());
        }
        Ok(snapshot)
    }
}
