//! Checked UI boundary for the Windows ZIP extraction session.

use super::{
    ArchiveCatalog, ArchiveEntryId, ArchiveLimits, ArchiveRevision, ArchiveSelection, ArchiveSession,
    ArchiveWritePhase, ArchiveWriteStatus, CapturedOutputPolicy, EntryKind, PlanReport, PlannedOutput,
    PreviewToken, SelectionAddError, SelectionTarget,
};
use crate::platform::app_data::AppDataRoot;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExtractRevision {
    source: Option<ArchiveRevision>,
    destination: u64,
    selection: u64,
}

/// Identity of one exact prepared plan, including repeated previews of the same draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExtractPreviewId(PreviewToken);

/// A caller's explicit review of one still-current preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExtractAcknowledgement(PreviewToken);

impl ExtractAcknowledgement {
    pub fn matches(self, preview: ExtractPreviewId) -> bool {
        self.0 == preview.0
    }
}

pub struct ExtractPreview {
    pub id: ExtractPreviewId,
    pub destination_path: PathBuf,
    pub outputs: Arc<[PlannedOutput]>,
    pub file_count: usize,
    pub directory_count: usize,
    pub declared_output_bytes: u64,
    pub captured_policy: CapturedOutputPolicy,
    pub requires_destination_confirmation: bool,
}

pub struct ExtractProgress {
    pub phase: &'static str,
    pub current_entry: Option<ArchiveEntryId>,
    pub published_count: usize,
    pub actual_bytes_written: u64,
}

pub struct ExtractReport {
    pub status: &'static str,
    pub published_count: usize,
    pub unstarted_count: usize,
    pub actual_bytes_written: u64,
    pub created_destination_root: bool,
    pub failure: Option<&'static str>,
    pub provenance_warning: bool,
    pub cleanup_failed: bool,
}

pub struct ExtractSnapshot {
    pub revision: ExtractRevision,
    pub catalog: Option<Arc<ArchiveCatalog>>,
    pub selection: Arc<[SelectionTarget]>,
    pub has_destination: bool,
    pub preview: Option<ExtractPreview>,
    pub plan_issues: Option<Arc<PlanReport>>,
    pub phase: &'static str,
    pub failure: Option<&'static str>,
    pub progress: Option<ExtractProgress>,
    pub report: Option<ExtractReport>,
}

/// Retains the engine's draft and preview authority. The live writer accepts
/// only the token carried by an acknowledgement of a still-current preview.
pub struct ArchiveExtractSession {
    session: ArchiveSession,
}

impl ArchiveExtractSession {
    pub fn new(profile: AppDataRoot) -> Self {
        Self { session: ArchiveSession::with_data_root(ArchiveLimits::default(), profile) }
    }

    pub fn open(&mut self, path: PathBuf) -> Result<(), &'static str> {
        self.session.request_open(path).map_err(request_error_label)
    }

    /// Catalog the observed file only if its admitted identity and metadata
    /// still match. The underlying session never falls back to a path reopen.
    pub fn open_exact(&mut self, expected: crate::file_transfer::EntrySnapshot) -> Result<(), &'static str> {
        self.session.request_open_exact(expected).map_err(request_error_label)
    }

    pub fn set_destination(&mut self, path: Option<PathBuf>) -> Result<(), &'static str> {
        self.session.select_destination(path.unwrap_or_default()).map_err(request_error_label)
    }

    pub fn select_all(&mut self, revision: ExtractRevision) -> Result<(), &'static str> {
        self.check_revision(revision)?;
        self.session.select_all().map_err(request_error_label)
    }

    pub fn clear_selection(&mut self, revision: ExtractRevision) -> Result<(), &'static str> {
        self.check_revision(revision)?;
        self.session.clear_selection().map_err(request_error_label)
    }

    pub fn set_selected(
        &mut self,
        revision: ExtractRevision,
        target: SelectionTarget,
        selected: bool,
    ) -> Result<(), &'static str> {
        let current = self.check_revision(revision)?;
        let catalog = current.catalog.ok_or("Load an archive before selecting entries.")?;
        let id = match target {
            SelectionTarget::Entry(id) | SelectionTarget::FolderSubtree(id) => id,
        };
        let entry = catalog.entry(id).ok_or("The selected physical entry no longer exists.")?;
        if matches!(target, SelectionTarget::FolderSubtree(_)) && entry.kind() != EntryKind::Directory {
            return Err("A folder selection must name a directory.");
        }
        let mut next = ArchiveSelection::new();
        let targets = current.selection.iter().copied().filter(|item| *item != target)
            .chain(selected.then_some(target));
        for item in targets {
            next.add(item, catalog.limits()).map_err(|error| match error {
                SelectionAddError::LimitExceeded => "The selection reached the configured entry limit.",
                SelectionAddError::Allocation => "The selection could not be updated because memory is unavailable.",
            })?;
        }
        self.session.set_selection(next).map_err(request_error_label)
    }

    pub fn preview(&mut self, revision: ExtractRevision) -> Result<(), &'static str> {
        self.check_revision(revision)?;
        self.session.request_preview().map_err(request_error_label)
    }

    /// Record the review gesture without starting a write.
    pub fn acknowledge(&self, preview: ExtractPreviewId) -> Result<ExtractAcknowledgement, &'static str> {
        if self.busy() || !self.session.snapshot().preview.is_some_and(|current| current.token == preview.0) {
            return Err("The preview changed. Build and review a new preview.");
        }
        Ok(ExtractAcknowledgement(preview.0))
    }

    pub fn confirm(&mut self, acknowledgement: ExtractAcknowledgement) -> Result<(), &'static str> {
        self.session.confirm(acknowledgement.0).map_err(request_error_label)
    }

    pub fn busy(&self) -> bool { self.session.has_active_worker() }

    pub fn poll(&mut self) -> bool { self.session.poll() }

    pub fn cancel(&mut self) { self.session.cancel(); }

    pub fn close(&mut self) { self.session.close(); }

    pub fn snapshot(&self) -> ExtractSnapshot {
        let current = self.session.snapshot();
        ExtractSnapshot {
            revision: revision_of(&current),
            catalog: current.catalog,
            selection: current.selection,
            has_destination: current.has_destination,
            preview: current.preview.map(|preview| ExtractPreview {
                id: ExtractPreviewId(preview.token),
                destination_path: preview.destination_path,
                outputs: preview.outputs,
                file_count: preview.file_count,
                directory_count: preview.directory_count,
                declared_output_bytes: preview.declared_output_bytes,
                captured_policy: preview.captured_policy,
                requires_destination_confirmation: preview.requires_destination_confirmation,
            }),
            plan_issues: current.plan_issues,
            phase: session_phase_label(current.phase),
            failure: current.failure.map(session_failure_label),
            progress: current.write_progress.map(|progress| ExtractProgress {
                phase: write_phase_label(progress.phase),
                current_entry: progress.current_entry,
                published_count: progress.published_count,
                actual_bytes_written: progress.actual_bytes_written,
            }),
            report: current.write_report.map(|report| ExtractReport {
                status: write_status_label(report.status),
                published_count: report.published_entries.len(),
                unstarted_count: report.unstarted_entries.len(),
                actual_bytes_written: report.actual_bytes_written,
                created_destination_root: report.created_destination_root,
                failure: report.failure.map(|(kind, _)| write_failure_label(kind)),
                provenance_warning: report.provenance_warning.is_some(),
                cleanup_failed: report.cleanup_failed,
            }),
        }
    }

    fn check_revision(&self, revision: ExtractRevision) -> Result<super::ArchiveSessionSnapshot, &'static str> {
        let current = self.session.snapshot();
        if revision != revision_of(&current) {
            return Err("The archive selection changed. Review the current catalog and destination.");
        }
        Ok(current)
    }
}

fn write_phase_label(phase: ArchiveWritePhase) -> &'static str {
    match phase {
        ArchiveWritePhase::Queued => "Preparing extraction",
        ArchiveWritePhase::Validating => "Validating entry",
        ArchiveWritePhase::Reading => "Reading archive",
        ArchiveWritePhase::Writing => "Writing entry",
        ArchiveWritePhase::Flushing => "Flushing output",
        ArchiveWritePhase::Publishing => "Publishing output",
        ArchiveWritePhase::Cancelling => "Cancelling extraction",
        ArchiveWritePhase::Retired => "Finishing extraction",
    }
}

pub(crate) fn write_status_label(status: ArchiveWriteStatus) -> &'static str {
    match status {
        ArchiveWriteStatus::Completed => "Extraction completed",
        ArchiveWriteStatus::Cancelled => "Extraction cancelled",
        ArchiveWriteStatus::Partial => "Extraction partially completed",
        ArchiveWriteStatus::Failed => "Extraction failed",
    }
}

fn revision_of(snapshot: &super::ArchiveSessionSnapshot) -> ExtractRevision {
    ExtractRevision {
        source: snapshot.source_revision,
        destination: snapshot.destination_revision,
        selection: snapshot.selection_revision,
    }
}

pub fn suggested_extract_destination(path: &std::path::Path) -> Result<PathBuf, &'static str> {
    if !path.extension().and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
    {
        return Err("Choose a file with a .zip extension.");
    }
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("The archive must have a parent folder.")?;
    let stem = path.file_stem().and_then(|stem| stem.to_str())
        .ok_or("The archive name cannot be used as a destination folder.")?;
    let safe = crate::archive::SafeRelativePath::validate(
        stem, crate::archive::EntryKind::File, &crate::archive::ArchiveLimits::default(),
    ).map_err(|_| "The archive name cannot be used as a destination folder.")?;
    if safe.component_count() != 1 {
        return Err("The archive name cannot be used as a destination folder.");
    }
    Ok(parent.join(stem))
}

pub(crate) fn request_error_label(error: crate::archive::ArchiveSessionRequestError) -> &'static str {
    match error {
        crate::archive::ArchiveSessionRequestError::Busy => {
            "An archive operation is still retiring. Wait, then try again."
        }
        crate::archive::ArchiveSessionRequestError::NoCatalog => {
            "Load an archive before continuing."
        }
        crate::archive::ArchiveSessionRequestError::NoDestination => {
            "Choose a destination folder before previewing."
        }
        crate::archive::ArchiveSessionRequestError::NoPreview => {
            "Preview the current selection before confirming extraction."
        }
        crate::archive::ArchiveSessionRequestError::StalePreview => {
            "The preview changed. Build and review a new preview."
        }
        crate::archive::ArchiveSessionRequestError::GenerationExhausted => {
            "This archive session cannot accept more changes. Close and reopen it."
        }
        crate::archive::ArchiveSessionRequestError::SpawnFailed => {
            "The archive operation could not be started."
        }
        crate::archive::ArchiveSessionRequestError::SelectionLimit => {
            "The archive has more entries than the selection limit."
        }
        crate::archive::ArchiveSessionRequestError::SelectionAllocation => {
            "Could not allocate the archive selection."
        }
    }
}

pub(crate) fn session_phase_label(phase: crate::archive::ArchiveSessionPhase) -> &'static str {
    use crate::archive::ArchiveSessionPhase as Phase;
    match phase {
        Phase::Closed | Phase::Empty => "Choose a ZIP archive to begin.",
        Phase::Opening => "Opening and cataloging the selected archive…",
        Phase::Ready => "Archive catalog is ready.",
        Phase::PreparingPreview => "Checking the selected entries and destination…",
        Phase::PreviewReady => "Review the preview before extraction.",
        Phase::PreviewRejected => "The current selection has preview issues.",
        Phase::Extracting => "Extraction is in progress.",
        Phase::Finished => "The extraction run has retired.",
        Phase::Failed => "The archive operation failed.",
        Phase::Closing => "Cancelling and retiring the archive operation…",
    }
}

pub(crate) fn session_failure_label(failure: crate::archive::ArchiveSessionFailure) -> &'static str {
    use crate::archive::ArchiveSessionFailure as Failure;
    match failure {
        Failure::Cancelled => "Cancellation was requested; waiting for safe retirement.",
        Failure::SourceAdmission => {
            "The selected file could not be admitted as a safe archive source."
        }
        Failure::CatalogRead => "The archive catalog could not be read safely.",
        Failure::SourceChanged => {
            "The archive changed during this session. Reload it before continuing."
        }
        Failure::DestinationAdmission => "The destination folder could not be admitted safely.",
        Failure::PlanAllocation => {
            "The preview could not be allocated within the available memory."
        }
        Failure::PlanLimit => "The preview exceeded a configured safety limit.",
        Failure::Layout(kind) => write_failure_label(kind),
        Failure::PreparationStart => "The archive preparation operation could not start.",
        Failure::WorkerPanicked => "The archive worker stopped unexpectedly.",
        Failure::WriterStart => "The extraction worker could not start.",
    }
}

pub(crate) fn write_failure_label(kind: crate::archive::ArchiveWriteFailureKind) -> &'static str {
    use crate::archive::ArchiveWriteFailureKind as Failure;
    match kind {
        Failure::Cancelled => "The current file was cancelled before publication.",
        Failure::InvalidPlan => "The extraction plan was no longer valid.",
        Failure::SourceChanged => "The archive source changed or failed validation.",
        Failure::UnsupportedZipLayout => "An entry uses an unsupported ZIP layout.",
        Failure::TruncatedPayload => "An entry ended before its declared data was complete.",
        Failure::IntegrityMismatch => "An entry failed its integrity check.",
        Failure::QuotaExceeded => "Actual output exceeded a configured safety limit.",
        Failure::NativeIo => "A native file operation failed.",
        Failure::Allocation => "The extraction could not allocate bounded working memory.",
        Failure::WorkerPanicked => "The extraction worker stopped unexpectedly.",
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn entry_support_label(entry: &crate::archive::ArchiveEntry) -> String {
    use crate::archive::{
        EntryCompression, NameEncodingProblem, UnsafeEntryReason, UnsafePathReason,
    };
    let mut details = match entry.compression() {
        EntryCompression::Stored => "Stored".to_owned(),
        EntryCompression::Deflated => "Deflated · preview only".to_owned(),
        EntryCompression::Unsupported(code) => format!("Unsupported method {code}"),
    };
    let problems = entry.problems();
    if problems.encrypted {
        details.push_str(" · encrypted");
    }
    if problems.unsupported_flags != 0 {
        details.push_str(" · unsupported flags");
    }
    if problems.inconsistent_stored_size {
        details.push_str(" · inconsistent Stored sizes");
    }
    if let Some(reason) = problems.name_encoding {
        details.push_str(match reason {
            NameEncodingProblem::InvalidUtf8 => " · invalid UTF-8 name",
            NameEncodingProblem::UnsupportedLegacyEncoding => " · unsupported name encoding",
        });
    }
    if let Some(reason) = problems.unsafe_path {
        details.push_str(" · ");
        details.push_str(match reason {
            UnsafePathReason::Empty => "empty path",
            UnsafePathReason::Rooted => "rooted path",
            UnsafePathReason::EmptyComponent => "empty path component",
            UnsafePathReason::CurrentDirectoryComponent => "current-directory component",
            UnsafePathReason::ParentDirectoryComponent => "parent-directory component",
            UnsafePathReason::ForbiddenCharacter => "forbidden path character",
            UnsafePathReason::ControlCharacter => "control character in path",
            UnsafePathReason::TrailingDotOrSpace => "trailing dot or space",
            UnsafePathReason::ReservedDeviceName => "reserved device name",
            UnsafePathReason::ComponentTooLong => "path component too long",
            UnsafePathReason::TooDeep => "path too deep",
            UnsafePathReason::RelativePathTooLong => "relative path too long",
        });
    }
    if let Some(reason) = problems.unsafe_kind {
        details.push_str(" · ");
        details.push_str(match reason {
            UnsafeEntryReason::SymbolicLink => "symbolic link",
            UnsafeEntryReason::ReparsePoint => "reparse point",
            UnsafeEntryReason::DeviceOrSpecialFile => "device or special file",
            UnsafeEntryReason::UnsupportedFileKind => "unsupported file kind",
        });
    }
    if entry.kind() == crate::archive::EntryKind::Directory {
        details.push_str(" · folder subtree");
    }
    details
}

pub fn plan_issue_label(reason: crate::archive::PlanIssueReason) -> &'static str {
    use crate::archive::PlanIssueReason as Issue;
    match reason {
        Issue::EmptySelection => "No entries were selected.",
        Issue::StaleRevision => "The selection belongs to an older archive revision.",
        Issue::UnknownEntryOrdinal => "The selected physical entry no longer exists.",
        Issue::FolderSelectionRequiresDirectory => "A folder selection did not name a directory.",
        Issue::InvalidNameEncoding(_) => "The entry name encoding is unsupported.",
        Issue::UnsafePath(_) => "The entry path is unsafe.",
        Issue::UnsafeEntryKind(_) => "The entry type is unsupported.",
        Issue::EncryptedEntry => "Encrypted entries cannot be extracted.",
        Issue::UnsupportedFlags(_) => "The entry uses unsupported ZIP flags.",
        Issue::UnsupportedCompression(_) => "Only Stored and Deflated entries can be extracted.",
        Issue::InconsistentStoredSize => "The Stored entry has inconsistent sizes.",
        Issue::DirectoryHasPayload => "A directory entry contains unexpected data.",
        Issue::EntryDeclaredOutputTooLarge => "The entry exceeds its declared output limit.",
        Issue::ExpansionRatioExceeded => "The entry exceeds its expansion-ratio limit.",
        Issue::TotalDeclaredOutputTooLarge => "The selection exceeds its declared output limit.",
        Issue::DuplicateFileOutputPath => "Selected entries collide at the same output path.",
        Issue::FileDirectoryOutputCollision => "A file and directory share an output path.",
        Issue::FileIsOutputAncestor => "A file would be an ancestor of another output.",
        Issue::ExistingFileAtOutput => "A file already exists at an output path.",
        Issue::ExistingDirectoryAtFileOutput => "A directory already exists at a file output.",
        Issue::ExistingFileAncestor => "A file blocks a required parent directory.",
        Issue::ExistingUnsupportedObject => "An unsupported object exists at an output path.",
        Issue::ExistingReparsePoint => "A reparse point exists in the destination path.",
        Issue::OccupancyProbeFailed(_) => "The destination could not be checked safely.",
    }
}
