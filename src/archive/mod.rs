//! Bounded ZIP metadata cataloging and pure extraction-plan construction.
//!
//! The portable catalog and plan remain metadata-only. On Windows, the
//! private native writer separately validates held source and destination
//! authority before streaming supported Stored entries.

mod catalog;
pub(crate) mod crc32;
#[cfg(windows)]
mod creation;
#[cfg(windows)]
pub mod create;
#[cfg(windows)]
pub mod extract;
mod model;
#[cfg(windows)]
mod native;
#[cfg(windows)]
pub(crate) use native::print_publication;
#[cfg(windows)]
pub(crate) use native::transfer_native;
#[cfg(windows)]
mod native_io;
#[cfg(windows)]
mod provenance;
#[cfg(windows)]
pub(crate) use provenance::{ArchiveCoverage, ArchiveProvenance};
mod plan;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod writer;

pub use catalog::read_catalog;
pub use model::{
    ArchiveCatalog, ArchiveEntry, ArchiveEntryId, ArchiveEntryName, ArchiveFormat,
    ArchiveFormatProblem, ArchiveLimits, ArchiveRevision, ArchiveSource, CatalogError,
    CatalogLimit, EntryCompression, EntryKind, EntryProblems, NameEncodingProblem,
    SafeRelativePath, UnsafeEntryReason, UnsafePathReason, ValidatedRelativePath,
};
pub use plan::{
    ArchiveSelection, CapturedOutputPolicy, DestinationOccupancy, ExtractionPlan, PlanBuildError,
    PlanIssue, PlanIssueReason, PlanLimit, PlanReport, PlannedOutput, SelectionAddError,
    SelectionTarget, build_extraction_plan,
};

#[cfg(windows)]
pub(crate) use creation::{
    CreationIssue, CreationIssueKind, CreationMember, CreationMemberId, CreationPhase,
    CreationProgress, CreationSession, CreationSnapshot, CreationSourceId,
};
#[cfg(windows)]
pub(crate) use session::{
    ArchivePreviewSummary, ArchiveSession, ArchiveSessionFailure, ArchiveSessionPhase,
    ArchiveSessionRequestError, ArchiveSessionSnapshot, PreviewToken,
};
#[cfg(windows)]
pub(crate) use writer::{
    ArchiveWriteFailureKind, ArchiveWritePhase, ArchiveWriteProgress, ArchiveWriteReport,
    ArchiveWriteStatus,
};
