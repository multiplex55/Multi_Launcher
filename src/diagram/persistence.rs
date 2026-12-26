//! Bounded, explicit-path persistence for native Diagram Studio documents.

use super::codec::{
    DiagramCodecError, DiagramFileDocument, DiagramFileDocumentRef, MAX_DIAGRAM_SESSION_BYTES,
    decode_document, encode_document,
};
use super::drawio::{DrawioExportResult, MAX_DRAWIO_XML_BYTES};
use super::export::{DiagramExportFormat, same_export_destination};
use super::mermaid::MAX_MERMAID_SOURCE_BYTES;
use super::session::DiagramSession;
use super::visual::VisualDiagramDocument;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const MAX_DIAGRAM_DOCUMENT_BYTES: usize = MAX_DIAGRAM_SESSION_BYTES;

#[derive(Debug)]
pub enum DiagramExportPublicationError {
    WrongExtension {
        path: PathBuf,
        expected: &'static str,
    },
    OccupiedPath(PathBuf),
    Io {
        path: PathBuf,
        source: io::Error,
    },
    AtomicWrite {
        path: PathBuf,
        source: anyhow::Error,
    },
}

impl std::fmt::Display for DiagramExportPublicationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongExtension { path, expected } => write!(
                formatter,
                "Diagram export requires the .{expected} extension: {}",
                path.display()
            ),
            Self::OccupiedPath(path) => write!(
                formatter,
                "refusing to overwrite occupied Diagram export path {}",
                path.display()
            ),
            Self::Io { path, source } => write!(
                formatter,
                "failed to inspect Diagram export destination {}: {source}",
                path.display()
            ),
            Self::AtomicWrite { path, source } => write!(
                formatter,
                "failed to atomically publish Diagram export {}: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for DiagramExportPublicationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::AtomicWrite { source, .. } => Some(source.as_ref()),
            Self::WrongExtension { .. } | Self::OccupiedPath(_) => None,
        }
    }
}

/// A synced same-directory temporary file that can be atomically published
/// later without replacing a destination that became occupied in the meantime.
pub(crate) struct StagedUnoccupiedFile {
    destination: PathBuf,
    display_path: PathBuf,
    verified_parent: Option<(PathBuf, PathBuf)>,
    temporary: tempfile::NamedTempFile,
    digest: [u8; 32],
}

/// A user-selected export path pinned to its current resolved parent before
/// encoding starts. The path is rechecked both when staging and publishing.
pub(crate) struct ResolvedExportDestination {
    display_path: PathBuf,
    destination: PathBuf,
    requested_parent: PathBuf,
    resolved_parent: PathBuf,
    format: DiagramExportFormat,
}

impl StagedUnoccupiedFile {
    pub(crate) fn destination(&self) -> &Path {
        &self.display_path
    }

    #[cfg(test)]
    pub(crate) fn temporary_path_for_test(&self) -> &Path {
        self.temporary.path()
    }

    /// Consume the staged file, publishing it only if the selected destination
    /// is still unoccupied. Dropping an unpublished stage removes its temporary.
    pub(crate) fn publish(self) -> Result<[u8; 32], DiagramPersistenceError> {
        if let Some((requested_parent, expected_parent)) = &self.verified_parent {
            verify_export_parent(&self.display_path, requested_parent, expected_parent)?;
        }
        ensure_unoccupied(&self.destination).map_err(|error| match error {
            DiagramPersistenceError::OccupiedPath(_) => {
                DiagramPersistenceError::OccupiedPath(self.display_path.clone())
            }
            DiagramPersistenceError::Io {
                operation, source, ..
            } => DiagramPersistenceError::Io {
                operation,
                path: self.display_path.clone(),
                source,
            },
            error => error,
        })?;
        self.temporary
            .persist_noclobber(&self.destination)
            .map_err(|error| {
                if error.error.kind() == io::ErrorKind::AlreadyExists {
                    DiagramPersistenceError::OccupiedPath(self.display_path.clone())
                } else {
                    DiagramPersistenceError::AtomicWrite {
                        path: self.display_path.clone(),
                        source: anyhow::anyhow!(error.error),
                    }
                }
            })?;
        Ok(self.digest)
    }
}

/// Stage a format-checked export in a synced temporary adjacent to its final
/// destination. The caller can move this value across a worker boundary and
/// publish it only after its application-level identity checks pass.
pub(crate) fn resolve_export_destination(
    path: &Path,
    format: DiagramExportFormat,
) -> Result<ResolvedExportDestination, DiagramExportPublicationError> {
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(format.extension()))
    {
        return Err(DiagramExportPublicationError::WrongExtension {
            path: path.to_path_buf(),
            expected: format.extension(),
        });
    }
    let destination =
        resolve_export_parent(path).map_err(|error| export_stage_error(path, error))?;
    ensure_unoccupied(&destination.destination).map_err(|error| export_stage_error(path, error))?;
    Ok(ResolvedExportDestination {
        display_path: path.to_path_buf(),
        destination: destination.destination,
        requested_parent: destination.requested_parent,
        resolved_parent: destination.resolved_parent,
        format,
    })
}

pub(crate) fn stage_export_unoccupied(
    destination: ResolvedExportDestination,
    format: DiagramExportFormat,
    bytes: &[u8],
) -> Result<StagedUnoccupiedFile, DiagramExportPublicationError> {
    if destination.format != format {
        return Err(DiagramExportPublicationError::WrongExtension {
            path: destination.display_path,
            expected: format.extension(),
        });
    }
    let display_path = destination.display_path.clone();
    stage_resolved_export_bytes(destination, bytes)
        .map_err(|error| export_stage_error(&display_path, error))
}

struct ResolvedExportParent {
    destination: PathBuf,
    requested_parent: PathBuf,
    resolved_parent: PathBuf,
}

fn resolve_export_parent(path: &Path) -> Result<ResolvedExportParent, DiagramPersistenceError> {
    let display_path = path.to_path_buf();
    let file_name = path
        .file_name()
        .ok_or_else(|| DiagramPersistenceError::UnsafePath(display_path.clone()))?;
    let requested_parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let requested_parent = if requested_parent.is_absolute() {
        requested_parent.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|source| DiagramPersistenceError::Io {
                operation: "resolve export destination",
                path: display_path.clone(),
                source,
            })?
            .join(requested_parent)
    };
    let resolved_parent =
        fs::canonicalize(&requested_parent).map_err(|source| DiagramPersistenceError::Io {
            operation: "resolve export destination",
            path: display_path,
            source,
        })?;
    Ok(ResolvedExportParent {
        destination: resolved_parent.join(file_name),
        requested_parent,
        resolved_parent,
    })
}

pub(super) fn export_stage_error(
    fallback_path: &Path,
    error: DiagramPersistenceError,
) -> DiagramExportPublicationError {
    match error {
        DiagramPersistenceError::OccupiedPath(_) => {
            DiagramExportPublicationError::OccupiedPath(fallback_path.to_path_buf())
        }
        DiagramPersistenceError::Io {
            operation: "inspect",
            path: _,
            source,
        } => DiagramExportPublicationError::Io {
            path: fallback_path.to_path_buf(),
            source,
        },
        DiagramPersistenceError::Io { source, .. } => DiagramExportPublicationError::AtomicWrite {
            path: fallback_path.to_path_buf(),
            source: anyhow::anyhow!(source),
        },
        DiagramPersistenceError::AtomicWrite { source, .. } => {
            DiagramExportPublicationError::AtomicWrite {
                path: fallback_path.to_path_buf(),
                source,
            }
        }
        error => DiagramExportPublicationError::AtomicWrite {
            path: fallback_path.to_path_buf(),
            source: anyhow::anyhow!(error),
        },
    }
}

/// An explicitly selected UTF-8 Mermaid source file with the `.mmd` extension.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MermaidFile(PathBuf);

impl MermaidFile {
    pub fn new(path: impl AsRef<Path>) -> Result<Self, MermaidImportError> {
        let path = path.as_ref();
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mmd"))
        {
            return Err(MermaidImportError::WrongExtension(path.to_path_buf()));
        }
        Ok(Self(path.to_path_buf()))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug)]
pub enum MermaidImportError {
    WrongExtension(PathBuf),
    UnsafePath(PathBuf),
    NotFound(PathBuf),
    Oversized {
        path: PathBuf,
        max_bytes: usize,
    },
    InvalidUtf8(PathBuf),
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl std::fmt::Display for MermaidImportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongExtension(path) => write!(
                formatter,
                "Mermaid import requires a .mmd file: {}",
                path.display()
            ),
            Self::UnsafePath(path) => write!(
                formatter,
                "Mermaid source is not a regular file: {}",
                path.display()
            ),
            Self::NotFound(path) => {
                write!(
                    formatter,
                    "Mermaid source was not found: {}",
                    path.display()
                )
            }
            Self::Oversized { path, max_bytes } => write!(
                formatter,
                "Mermaid source at {} exceeds the {max_bytes}-byte limit",
                path.display()
            ),
            Self::InvalidUtf8(path) => write!(
                formatter,
                "Mermaid source is not valid UTF-8: {}",
                path.display()
            ),
            Self::Io {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "failed to {operation} Mermaid source {}: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for MermaidImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskConflictKind {
    Changed,
    Deleted,
}

#[derive(Debug)]
pub enum DiagramPersistenceError {
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    UnsafePath(PathBuf),
    NotFound(PathBuf),
    OccupiedPath(PathBuf),
    DiskConflict {
        path: PathBuf,
        kind: DiskConflictKind,
    },
    Oversized {
        path: PathBuf,
        max_bytes: usize,
    },
    Codec {
        operation: &'static str,
        path: PathBuf,
        source: DiagramCodecError,
    },
    AtomicWrite {
        path: PathBuf,
        source: anyhow::Error,
    },
}

impl std::fmt::Display for DiagramPersistenceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "failed to {operation} {}: {source}",
                path.display()
            ),
            Self::UnsafePath(path) => {
                write!(
                    formatter,
                    "native diagram path is not a regular file: {}",
                    path.display()
                )
            }
            Self::NotFound(path) => write!(
                formatter,
                "native diagram was not found: {}",
                path.display()
            ),
            Self::OccupiedPath(path) => write!(
                formatter,
                "refusing to overwrite occupied output path {}",
                path.display()
            ),
            Self::DiskConflict { path, kind } => match kind {
                DiskConflictKind::Changed => write!(
                    formatter,
                    "native diagram changed outside this session: {}",
                    path.display()
                ),
                DiskConflictKind::Deleted => write!(
                    formatter,
                    "native diagram was deleted outside this session: {}",
                    path.display()
                ),
            },
            Self::Oversized { path, max_bytes } => write!(
                formatter,
                "native diagram at {} exceeds the {max_bytes}-byte limit",
                path.display()
            ),
            Self::Codec {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "failed to {operation} native diagram at {}: {source}",
                path.display()
            ),
            Self::AtomicWrite { path, source } => write!(
                formatter,
                "failed to atomically save native diagram {}: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for DiagramPersistenceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Codec { source, .. } => Some(source),
            Self::AtomicWrite { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) struct LoadedDiagramDocument {
    pub document: DiagramFileDocument,
    pub disk_digest: [u8; 32],
}

/// Stateless native document IO. Construction and use do not scan directories.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DiagramDocumentStore;

impl DiagramDocumentStore {
    pub(super) fn read_mermaid(&self, file: &MermaidFile) -> Result<String, MermaidImportError> {
        let path = file.path();
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Err(MermaidImportError::NotFound(path.to_path_buf()));
            }
            Err(source) => {
                return Err(MermaidImportError::Io {
                    operation: "inspect",
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        if !metadata.file_type().is_file() {
            return Err(MermaidImportError::UnsafePath(path.to_path_buf()));
        }
        if metadata.len() > MAX_MERMAID_SOURCE_BYTES as u64 {
            return Err(MermaidImportError::Oversized {
                path: path.to_path_buf(),
                max_bytes: MAX_MERMAID_SOURCE_BYTES,
            });
        }

        let file_handle = File::open(path).map_err(|source| MermaidImportError::Io {
            operation: "read",
            path: path.to_path_buf(),
            source,
        })?;
        let opened_metadata = file_handle
            .metadata()
            .map_err(|source| MermaidImportError::Io {
                operation: "inspect opened file",
                path: path.to_path_buf(),
                source,
            })?;
        if !opened_metadata.file_type().is_file() {
            return Err(MermaidImportError::UnsafePath(path.to_path_buf()));
        }

        let mut bytes =
            Vec::with_capacity(metadata.len().min(MAX_MERMAID_SOURCE_BYTES as u64) as usize);
        file_handle
            .take((MAX_MERMAID_SOURCE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|source| MermaidImportError::Io {
                operation: "read",
                path: path.to_path_buf(),
                source,
            })?;
        if bytes.len() > MAX_MERMAID_SOURCE_BYTES {
            return Err(MermaidImportError::Oversized {
                path: path.to_path_buf(),
                max_bytes: MAX_MERMAID_SOURCE_BYTES,
            });
        }
        String::from_utf8(bytes).map_err(|_| MermaidImportError::InvalidUtf8(path.to_path_buf()))
    }

    pub(super) fn open(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<LoadedDiagramDocument, DiagramPersistenceError> {
        self.open_with_expected_digest(path.as_ref(), None)
    }

    pub(super) fn open_with_expected_digest(
        &self,
        path: &Path,
        expected: Option<[u8; 32]>,
    ) -> Result<LoadedDiagramDocument, DiagramPersistenceError> {
        let bytes = read_required(path)?;
        let disk_digest = digest(&bytes);
        if expected.is_some_and(|expected| disk_digest != expected) {
            return Err(DiagramPersistenceError::DiskConflict { path: path.to_path_buf(), kind: DiskConflictKind::Changed });
        }
        let document =
            decode_document(&bytes).map_err(|source| DiagramPersistenceError::Codec {
                operation: "decode",
                path: path.to_path_buf(),
                source,
            })?;
        Ok(LoadedDiagramDocument {
            document,
            disk_digest,
        })
    }

    pub(super) fn save_document_as(
        &self,
        path: &Path,
        document: DiagramFileDocumentRef<'_>,
        after_stage_sync: impl FnOnce(&Path) -> anyhow::Result<()>,
    ) -> Result<[u8; 32], DiagramPersistenceError> {
        let bytes = encode_document_for_path(path, document)?;
        ensure_unoccupied(path)?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|source| DiagramPersistenceError::Io {
            operation: "create Save As parent directory",
            path: path.to_path_buf(),
            source,
        })?;
        publish_unoccupied_bytes_after_stage_sync(path, &bytes, after_stage_sync)
    }

    pub(super) fn save_document_existing_with_writer(
        &self,
        path: &Path,
        expected_digest: [u8; 32],
        document: DiagramFileDocumentRef<'_>,
        writer: impl FnOnce(&Path, &[u8]) -> anyhow::Result<()>,
    ) -> Result<[u8; 32], DiagramPersistenceError> {
        let bytes = encode_document_for_path(path, document)?;
        let current = match read_limited(path)? {
            Some(bytes) => bytes,
            None => {
                return Err(DiagramPersistenceError::DiskConflict {
                    path: path.to_path_buf(),
                    kind: DiskConflictKind::Deleted,
                });
            }
        };
        if digest(&current) != expected_digest {
            return Err(DiagramPersistenceError::DiskConflict {
                path: path.to_path_buf(),
                kind: DiskConflictKind::Changed,
            });
        }
        writer(path, &bytes).map_err(|source| DiagramPersistenceError::AtomicWrite {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(digest(&bytes))
    }

    /// Save As refuses a path that is already occupied and publishes through
    /// the same-directory durable no-clobber staging path.
    #[cfg(test)]
    pub(super) fn save_as(
        &self,
        path: &Path,
        session: &DiagramSession,
    ) -> Result<[u8; 32], DiagramPersistenceError> {
        self.save_document_as(path, DiagramFileDocumentRef::Mermaid(session), |_| Ok(()))
    }

    #[cfg(test)]
    pub(super) fn save_existing_with_writer(
        &self,
        path: &Path,
        expected_digest: [u8; 32],
        session: &DiagramSession,
        writer: impl FnOnce(&Path, &[u8]) -> anyhow::Result<()>,
    ) -> Result<[u8; 32], DiagramPersistenceError> {
        self.save_document_existing_with_writer(
            path,
            expected_digest,
            DiagramFileDocumentRef::Mermaid(session),
            writer,
        )
    }
}

/// Publish a newly converted visual document without replacing any existing
/// destination. The returned digest is for the exact bytes atomically copied.
pub(crate) fn publish_visual_document_copy(
    path: &Path,
    document: &VisualDiagramDocument,
) -> Result<[u8; 32], DiagramPersistenceError> {
    ensure_mld_extension(path)?;
    let bytes = encode_visual_copy(path, document)?;
    publish_unoccupied_bytes(path, &bytes)
}

fn encode_visual_copy(path: &Path, document: &VisualDiagramDocument) -> Result<Vec<u8>, DiagramPersistenceError> {
    encode_document(DiagramFileDocumentRef::Visual(document)).map_err(|source| {
        DiagramPersistenceError::Codec {
            operation: "encode",
            path: path.to_path_buf(),
            source,
        }
    })
}

#[derive(Debug)]
pub(crate) enum DrawioFileError {
    WrongExtension(PathBuf),
    Persistence(DiagramPersistenceError),
}

impl std::fmt::Display for DrawioFileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongExtension(path) => write!(
                formatter,
                "draw.io file must use the .drawio extension: {}",
                path.display()
            ),
            Self::Persistence(error) => match error {
                DiagramPersistenceError::NotFound(path) => {
                    write!(formatter, "draw.io file was not found: {}", path.display())
                }
                DiagramPersistenceError::UnsafePath(path) => {
                    write!(
                        formatter,
                        "draw.io path is not a regular file: {}",
                        path.display()
                    )
                }
                DiagramPersistenceError::Oversized { path, max_bytes } => write!(
                    formatter,
                    "draw.io file at {} exceeds the {max_bytes}-byte limit",
                    path.display()
                ),
                DiagramPersistenceError::OccupiedPath(path) => write!(
                    formatter,
                    "refusing to overwrite occupied draw.io path {}",
                    path.display()
                ),
                DiagramPersistenceError::Io {
                    operation,
                    path,
                    source,
                } => write!(
                    formatter,
                    "failed to {operation} draw.io file {}: {source}",
                    path.display()
                ),
                other => write!(formatter, "draw.io file operation failed: {other}"),
            },
        }
    }
}

impl std::error::Error for DrawioFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Persistence(error) => Some(error),
            _ => None,
        }
    }
}

/// Read a bounded, regular `.drawio` source file without interpreting it on
/// the UI thread. The XML decoder applies its own structural limits to these
/// bytes after the worker receives them.
pub(crate) fn read_drawio_xml_source(path: &Path) -> Result<Vec<u8>, DrawioFileError> {
    if !has_extension(path, "drawio") {
        return Err(DrawioFileError::WrongExtension(path.to_path_buf()));
    }
    read_limited_with_limit(path, MAX_DRAWIO_XML_BYTES)
        .map_err(DrawioFileError::Persistence)?
        .ok_or_else(|| {
            DrawioFileError::Persistence(DiagramPersistenceError::NotFound(path.to_path_buf()))
        })
}

/// Identity of the selected input and what its path resolved to at review.
pub struct DrawioImportSource {
    selected: PathBuf,
    resolved: PathBuf,
}

impl DrawioImportSource {
    pub fn read(path: &Path) -> Result<(Self, Vec<u8>), String> {
        let resolve = || fs::canonicalize(path).map_err(|error| format!("Could not resolve {}: {error}", path.display()));
        let resolved = resolve()?;
        let bytes = read_drawio_xml_source(path).map_err(|error| error.to_string())?;
        if resolve()? != resolved {
            return Err("The selected draw.io source changed while being read.".into());
        }
        Ok((Self { selected: path.to_path_buf(), resolved }, bytes))
    }

    pub fn path(&self) -> &Path { &self.selected }

    pub fn check_copy_destination(&self, path: &Path, native: Option<&Path>) -> Result<(), String> {
        for protected in native.into_iter().chain([self.selected.as_path(), self.resolved.as_path()]) {
            if same_export_destination(protected, path).map_err(|error| error.to_string())? {
                return Err(format!("The copy destination aliases a protected Diagram file: {}", path.display()));
            }
        }
        Ok(())
    }
}

pub struct VisualCopyDestination {
    path: PathBuf,
    parent: ResolvedExportParent,
}

impl VisualCopyDestination {
    pub fn prepare_drawio_copy(path: &Path, source: &DrawioImportSource, native: Option<&Path>) -> Result<Self, String> {
        let mut path = path.to_path_buf();
        if !has_extension(&path, "mld") { path.set_extension("mld"); }
        source.check_copy_destination(&path, native)?;
        Self::resolve(path)
    }

    pub fn prepare_mermaid_copy(path: &Path, native: Option<&Path>) -> Result<Self, String> {
        let mut path = path.to_path_buf();
        if !has_extension(&path, "mld") { path.set_extension("mld"); }
        if let Some(native) = native {
            if same_export_destination(native, &path).map_err(|error| error.to_string())? {
                return Err(format!("The copy destination aliases the active Diagram document: {}", path.display()));
            }
        }
        Self::resolve(path)
    }

    fn resolve(path: PathBuf) -> Result<Self, String> {
        let parent = resolve_export_parent(&path).map_err(|error| error.to_string())?;
        ensure_unoccupied_at(&parent.destination, &path).map_err(|error| error.to_string())?;
        Ok(Self { path, parent })
    }

    pub fn stage_if_current(self, document: &VisualDiagramDocument, current: impl FnOnce() -> bool) -> Result<Option<StagedDrawioExport>, String> {
        let bytes = encode_visual_copy(&self.path, document).map_err(|error| error.to_string())?;
        if !current() { return Ok(None); }
        let parent = self.parent;
        let file = stage_unoccupied_file(parent.destination, self.path, Some((parent.requested_parent, parent.resolved_parent)), &bytes)
            .map_err(|error| error.to_string())?;
        Ok(Some(StagedDrawioExport { file }))
    }
}

/// Publish already-reviewed draw.io bytes without replacing an existing file.
pub(crate) fn publish_drawio_export(
    path: &Path,
    bytes: &[u8],
) -> Result<[u8; 32], DrawioFileError> {
    if !has_extension(path, "drawio") {
        return Err(DrawioFileError::WrongExtension(path.to_path_buf()));
    }
    ensure_drawio_export_size(path, bytes.len())?;
    let destination = DrawioExportDestination::resolve(path)?;
    destination.stage_bytes(bytes)?.file.publish().map_err(DrawioFileError::Persistence)
}

/// Destination pinned to the canonical parent chosen for one draw.io export.
pub struct DrawioExportDestination {
    path: PathBuf,
    parent: ResolvedExportParent,
}

impl DrawioExportDestination {
    pub fn prepare(path: &Path, native: Option<&Path>) -> Result<Self, String> {
        let mut path = path.to_path_buf();
        if !has_extension(&path, "drawio") {
            path.set_extension("drawio");
        }
        if let Some(native) = native {
            if same_export_destination(native, &path).map_err(|error| error.to_string())? {
                return Err(format!("Cannot export over the active native Diagram document: {}", path.display()));
            }
        }
        Self::resolve(&path).map_err(|error| error.to_string())
    }

    fn resolve(path: &Path) -> Result<Self, DrawioFileError> {
        if !has_extension(path, "drawio") {
            return Err(DrawioFileError::WrongExtension(path.to_path_buf()));
        }
        let parent = resolve_export_parent(path).map_err(DrawioFileError::Persistence)?;
        ensure_unoccupied_at(&parent.destination, path).map_err(DrawioFileError::Persistence)?;
        Ok(Self { path: path.to_path_buf(), parent })
    }

    pub fn stage_reviewed(self, candidate: &DrawioExportResult) -> Result<StagedDrawioExport, String> {
        if candidate.report.total_issues != 0 || !candidate.report.issues.is_empty() || candidate.bytes.is_empty() {
            return Err("Only a complete reviewed draw.io export may be published.".into());
        }
        self.stage_bytes(&candidate.bytes).map_err(|error| error.to_string())
    }

    fn stage_bytes(self, bytes: &[u8]) -> Result<StagedDrawioExport, DrawioFileError> {
        ensure_drawio_export_size(&self.path, bytes.len())?;
        let parent = self.parent;
        let file = stage_unoccupied_file(parent.destination, self.path, Some((parent.requested_parent, parent.resolved_parent)), bytes)
            .map_err(DrawioFileError::Persistence)?;
        Ok(StagedDrawioExport { file })
    }
}

fn ensure_drawio_export_size(path: &Path, size: usize) -> Result<(), DrawioFileError> {
    if size > MAX_DRAWIO_XML_BYTES {
        return Err(DrawioFileError::Persistence(DiagramPersistenceError::Oversized {
            path: path.to_path_buf(),
            max_bytes: MAX_DRAWIO_XML_BYTES,
        }));
    }
    Ok(())
}

pub struct StagedDrawioExport {
    file: StagedUnoccupiedFile,
}

/// Path and exact bytes accepted at atomic publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedDrawioFile {
    path: PathBuf,
    digest: [u8; 32],
}

impl PublishedDrawioFile {
    pub fn path(&self) -> &Path { &self.path }

    pub(super) fn digest(&self) -> [u8; 32] { self.digest }
}

impl StagedDrawioExport {
    pub fn path(&self) -> &Path { self.file.destination() }

    pub fn publish(self) -> Result<PublishedDrawioFile, String> {
        let path = self.file.destination().to_path_buf();
        let digest = self.file.publish().map_err(|error| DrawioFileError::Persistence(error).to_string())?;
        Ok(PublishedDrawioFile { path, digest })
    }
}

/// Copy an explicitly chosen saved Diagram file byte-for-byte. Decode first
/// so malformed/future documents cannot be propagated as a duplicate.
pub(crate) fn duplicate_saved_document(
    source: &Path,
    destination: &Path,
) -> Result<[u8; 32], DiagramPersistenceError> {
    stage_saved_diagram_duplicate(source, destination, None)?.publish().map(|(_, digest)| digest)
}

/// A validated saved document staged beside its pinned destination. Dropping it
/// before publication removes the temporary file.
pub struct StagedSavedDiagramDuplicate {
    file: StagedUnoccupiedFile,
    source: PathBuf,
    resolved_source: PathBuf,
}

impl StagedSavedDiagramDuplicate {
    pub fn publish(self) -> Result<(PathBuf, [u8; 32]), DiagramPersistenceError> {
        if resolve_duplicate_source(&self.source)? != self.resolved_source {
            return Err(DiagramPersistenceError::Io {
                operation: "verify copy source",
                path: self.source,
                source: io::Error::other("the selected source changed while preparing the copy"),
            });
        }
        let path = self.file.destination().to_path_buf();
        let digest = self.file.publish()?;
        Ok((path, digest))
    }
}

/// Read the bounded saved file and validate its format before staging its exact
/// bytes. The destination parent is resolved before the read and rechecked at
/// staging and publication.
pub fn stage_saved_diagram_duplicate(
    source: &Path,
    destination: &Path,
    native: Option<&Path>,
) -> Result<StagedSavedDiagramDuplicate, DiagramPersistenceError> {
    ensure_mld_extension(destination)?;
    for protected in native.into_iter().chain(std::iter::once(source)) {
        if same_export_destination(protected, destination).map_err(|source| DiagramPersistenceError::Io {
            operation: "compare copy destination", path: destination.to_path_buf(), source,
        })? {
            return Err(DiagramPersistenceError::OccupiedPath(destination.to_path_buf()));
        }
    }
    let parent = resolve_export_parent(destination)?;
    ensure_unoccupied_at(&parent.destination, destination)?;
    let resolved_source = resolve_duplicate_source(source)?;
    let bytes = read_required(source)?;
    decode_document(&bytes).map_err(|source_error| DiagramPersistenceError::Codec {
        operation: "validate for copy",
        path: source.to_path_buf(),
        source: source_error,
    })?;
    if resolve_duplicate_source(source)? != resolved_source {
        return Err(DiagramPersistenceError::Io {
            operation: "verify copy source", path: source.to_path_buf(),
            source: io::Error::other("the selected source changed while preparing the copy"),
        });
    }
    let file = stage_unoccupied_file(parent.destination, destination.to_path_buf(),
        Some((parent.requested_parent, parent.resolved_parent)), &bytes)?;
    Ok(StagedSavedDiagramDuplicate { file, source: source.to_path_buf(), resolved_source })
}

fn resolve_duplicate_source(path: &Path) -> Result<PathBuf, DiagramPersistenceError> {
    fs::canonicalize(path).map_err(|source| DiagramPersistenceError::Io {
        operation: "resolve copy source", path: path.to_path_buf(), source,
    })
}

fn ensure_mld_extension(path: &Path) -> Result<(), DiagramPersistenceError> {
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mld"))
    {
        Ok(())
    } else {
        Err(DiagramPersistenceError::Codec {
            operation: "publish copy to a path without .mld extension",
            path: path.to_path_buf(),
            source: DiagramCodecError::InvalidState(
                "a native Diagram copy must use the .mld extension".into(),
            ),
        })
    }
}

fn has_extension(path: &Path, expected: &'static str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

fn publish_unoccupied_bytes(
    path: &Path,
    bytes: &[u8],
) -> Result<[u8; 32], DiagramPersistenceError> {
    publish_unoccupied_bytes_after_stage_sync(path, bytes, |_| Ok(()))
}

fn publish_unoccupied_bytes_after_stage_sync(
    path: &Path,
    bytes: &[u8],
    after_stage_sync: impl FnOnce(&Path) -> anyhow::Result<()>,
) -> Result<[u8; 32], DiagramPersistenceError> {
    let stage = stage_unoccupied_file(path.to_path_buf(), path.to_path_buf(), None, bytes)?;
    after_stage_sync(path).map_err(|source| DiagramPersistenceError::AtomicWrite {
        path: path.to_path_buf(),
        source,
    })?;
    stage.publish()
}

fn stage_unoccupied_file(
    destination: PathBuf,
    display_path: PathBuf,
    verified_parent: Option<(PathBuf, PathBuf)>,
    bytes: &[u8],
) -> Result<StagedUnoccupiedFile, DiagramPersistenceError> {
    if let Some((requested, expected)) = &verified_parent {
        verify_export_parent(&display_path, requested, expected)?;
    }
    ensure_unoccupied_at(&destination, &display_path)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::Builder::new()
        .prefix(".diagram-copy-")
        .tempfile_in(parent)
        .map_err(|source| DiagramPersistenceError::Io {
            operation: "create copy temporary file",
            path: display_path.clone(),
            source,
        })?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|source| DiagramPersistenceError::Io {
            operation: "write copy temporary file",
            path: display_path.clone(),
            source,
        })?;
    Ok(StagedUnoccupiedFile {
        destination,
        display_path,
        verified_parent,
        temporary,
        digest: digest(bytes),
    })
}

fn stage_resolved_export_bytes(
    destination: ResolvedExportDestination,
    bytes: &[u8],
) -> Result<StagedUnoccupiedFile, DiagramPersistenceError> {
    stage_unoccupied_file(
        destination.destination,
        destination.display_path,
        Some((destination.requested_parent, destination.resolved_parent)),
        bytes,
    )
}

fn verify_export_parent(
    display_path: &Path,
    requested_parent: &Path,
    expected_parent: &Path,
) -> Result<(), DiagramPersistenceError> {
    let resolved =
        fs::canonicalize(requested_parent).map_err(|source| DiagramPersistenceError::Io {
            operation: "verify export destination",
            path: display_path.to_path_buf(),
            source,
        })?;
    if resolved != expected_parent {
        return Err(DiagramPersistenceError::Io {
            operation: "verify export destination",
            path: display_path.to_path_buf(),
            source: io::Error::other("the selected directory changed after export selection"),
        });
    }
    Ok(())
}

fn encode_document_for_path(
    path: &Path,
    document: DiagramFileDocumentRef<'_>,
) -> Result<Vec<u8>, DiagramPersistenceError> {
    encode_document(document).map_err(|source| DiagramPersistenceError::Codec {
        operation: "encode",
        path: path.to_path_buf(),
        source,
    })
}

fn ensure_unoccupied(path: &Path) -> Result<(), DiagramPersistenceError> {
    ensure_unoccupied_at(path, path)
}

fn ensure_unoccupied_at(path: &Path, display_path: &Path) -> Result<(), DiagramPersistenceError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(DiagramPersistenceError::OccupiedPath(display_path.to_path_buf())),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(DiagramPersistenceError::Io {
            operation: "inspect",
            path: display_path.to_path_buf(),
            source,
        }),
    }
}

fn read_required(path: &Path) -> Result<Vec<u8>, DiagramPersistenceError> {
    read_limited(path)?.ok_or_else(|| DiagramPersistenceError::NotFound(path.to_path_buf()))
}

fn read_limited(path: &Path) -> Result<Option<Vec<u8>>, DiagramPersistenceError> {
    read_limited_with_limit(path, MAX_DIAGRAM_DOCUMENT_BYTES)
}

fn read_limited_with_limit(
    path: &Path,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, DiagramPersistenceError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(DiagramPersistenceError::Io {
                operation: "inspect",
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.file_type().is_file() {
        return Err(DiagramPersistenceError::UnsafePath(path.to_path_buf()));
    }
    if metadata.len() > max_bytes as u64 {
        return Err(DiagramPersistenceError::Oversized {
            path: path.to_path_buf(),
            max_bytes,
        });
    }

    let file = File::open(path).map_err(|source| DiagramPersistenceError::Io {
        operation: "read",
        path: path.to_path_buf(),
        source,
    })?;
    let opened_metadata = file
        .metadata()
        .map_err(|source| DiagramPersistenceError::Io {
            operation: "inspect opened file",
            path: path.to_path_buf(),
            source,
        })?;
    if !opened_metadata.file_type().is_file() {
        return Err(DiagramPersistenceError::UnsafePath(path.to_path_buf()));
    }

    let mut bytes = Vec::with_capacity(metadata.len().min(max_bytes as u64) as usize);
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|source| DiagramPersistenceError::Io {
            operation: "read",
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() > max_bytes {
        return Err(DiagramPersistenceError::Oversized {
            path: path.to_path_buf(),
            max_bytes,
        });
    }
    Ok(Some(bytes))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::{
        DiagramDocumentStore, DiagramPersistenceError, DiskConflictKind, DrawioExportDestination, DrawioFileError,
        MAX_DIAGRAM_DOCUMENT_BYTES, MAX_MERMAID_SOURCE_BYTES, MermaidFile, MermaidImportError,
        duplicate_saved_document, publish_drawio_export, publish_visual_document_copy,
        read_drawio_xml_source,
    };
    use super::{
        DiagramExportPublicationError, resolve_export_destination, stage_export_unoccupied,
    };
    use crate::common::atomic_file::save_atomic;
    use crate::diagram::DiagramExportFormat;
    use crate::diagram::{
        DiagramDocumentController, DiagramSession, MAX_DRAWIO_XML_BYTES, VisualDiagramDocument,
    };
    use std::fs;

    #[test]
    fn reviewed_drawio_import_copy_preserves_source_and_opens_through_dirty_transition() {
        use super::{VisualCopyDestination, DrawioImportSource};
        use crate::diagram::{DiagramAuthoringKind, TransitionDecision, TransitionOutcome, export_drawio_xml, import_drawio_xml};
        let folder = tempfile::tempdir().unwrap();
        let selected = folder.path().join("source.drawio");
        let native = folder.path().join("active.mld");
        let copy = folder.path().join("copy.mld");
        let payload = export_drawio_xml(&VisualDiagramDocument::new()).unwrap().bytes;
        fs::write(&selected, &payload).unwrap();
        fs::write(&native, b"active bytes").unwrap();
        let (source, bytes) = DrawioImportSource::read(&selected).unwrap();
        assert!(source.check_copy_destination(&selected, Some(&native)).is_err());
        assert!(VisualCopyDestination::prepare_drawio_copy(&native, &source, Some(&native)).is_err());
        let candidate = import_drawio_xml(&bytes).unwrap().document;

        let late = folder.path().join("late.mld");
        let staged = VisualCopyDestination::prepare_drawio_copy(&late, &source, Some(&native)).unwrap()
            .stage_if_current(&candidate, || true).unwrap().unwrap();
        fs::write(&late, b"occupied").unwrap();
        assert!(staged.publish().is_err());
        assert_eq!(fs::read(&late).unwrap(), b"occupied");
        let staged = VisualCopyDestination::prepare_drawio_copy(&copy, &source, Some(&native)).unwrap()
            .stage_if_current(&candidate, || true).unwrap().unwrap();
        assert!(!copy.exists());
        let receipt = staged.publish().unwrap();
        assert_eq!(receipt.path(), copy);
        assert_eq!(fs::read(&selected).unwrap(), payload);
        assert_eq!(fs::read(&native).unwrap(), b"active bytes");

        let mut controller = DiagramDocumentController::new();
        let origin = folder.path().join("origin.mld");
        controller.save_as(&origin).unwrap();
        let draft = "flowchart TD\nA --> B\n";
        controller.replace_source(draft).unwrap();
        assert_eq!(controller.request_open_reviewed_copy(receipt.clone()).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(controller.authoring_kind(), Some(DiagramAuthoringKind::Mermaid));
        assert_eq!(controller.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);

        let reviewed_bytes = fs::read(&copy).unwrap();
        assert_eq!(controller.request_open_reviewed_copy(receipt.clone()).unwrap(), TransitionOutcome::DecisionRequired);
        fs::write(&copy, b"replacement after Open").unwrap();
        for decision in [TransitionDecision::Discard, TransitionDecision::Save] {
            assert!(matches!(controller.resolve_pending(decision),
                Err(crate::diagram::DiagramDocumentError::Persistence(DiagramPersistenceError::DiskConflict {
                    kind: DiskConflictKind::Changed, ..
                }))));
            assert_eq!(controller.path(), Some(origin.as_path()));
            assert_eq!(controller.session().unwrap().draft(), draft);
        }
        assert_eq!(controller.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert!(matches!(controller.request_open_reviewed_copy(receipt.clone()),
            Err(crate::diagram::DiagramDocumentError::Persistence(DiagramPersistenceError::DiskConflict {
                kind: DiskConflictKind::Changed, ..
            }))));
        assert_eq!(controller.path(), Some(origin.as_path()));
        fs::write(&copy, reviewed_bytes).unwrap();
        controller.replace_source("flowchart TD\nA --> C\n").unwrap();
        assert_eq!(controller.request_open_reviewed_copy(receipt).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(controller.resolve_pending(TransitionDecision::Discard).unwrap(), TransitionOutcome::Applied);
        assert_eq!(controller.authoring_kind(), Some(DiagramAuthoringKind::Visual));
        assert_eq!(controller.path(), Some(copy.as_path()));
    }

    #[test]
    fn reviewed_drawio_export_rejects_reports_and_late_collision() {
        use crate::diagram::{DrawioExportResult, DrawioReport, export_drawio_xml};
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("review.drawio");
        let refused = DrawioExportResult { bytes: b"partial bytes".to_vec(), report: DrawioReport { total_issues: 1, ..DrawioReport::default() } };
        assert!(DrawioExportDestination::prepare(&path, None).unwrap().stage_reviewed(&refused).is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        let candidate = export_drawio_xml(&VisualDiagramDocument::new()).unwrap();
        let staged = DrawioExportDestination::prepare(&path, None).unwrap().stage_reviewed(&candidate).unwrap();
        assert!(!path.exists());
        fs::write(&path, b"occupied").unwrap();
        assert!(staged.publish().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"occupied");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn diagram_persistence_reads_are_bounded_and_require_regular_files() {
        let directory = tempfile::tempdir().unwrap();
        let store = DiagramDocumentStore;
        let missing = directory.path().join("missing.diagram");
        assert!(matches!(
            store.open(&missing),
            Err(DiagramPersistenceError::NotFound(path)) if path == missing
        ));

        let oversized = directory.path().join("oversized.diagram");
        fs::write(&oversized, vec![b' '; MAX_DIAGRAM_DOCUMENT_BYTES + 1]).unwrap();
        assert!(matches!(
            store.open(&oversized),
            Err(DiagramPersistenceError::Oversized { max_bytes, .. })
                if max_bytes == MAX_DIAGRAM_DOCUMENT_BYTES
        ));

        assert!(matches!(
            store.open(directory.path()),
            Err(DiagramPersistenceError::UnsafePath(_))
        ));
    }

    #[test]
    fn diagram_persistence_detects_changed_deleted_and_occupied_paths() {
        let directory = tempfile::tempdir().unwrap();
        let store = DiagramDocumentStore;
        let path = directory.path().join("native.diagram");
        let session = DiagramSession::new();
        let baseline = store.save_as(&path, &session).unwrap();

        let occupied_bytes = fs::read(&path).unwrap();
        assert!(matches!(
            store.save_as(&path, &session),
            Err(DiagramPersistenceError::OccupiedPath(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), occupied_bytes);

        fs::write(&path, b"external replacement").unwrap();
        assert!(matches!(
            store.save_existing_with_writer(&path, baseline, &session, save_atomic),
            Err(DiagramPersistenceError::DiskConflict {
                kind: DiskConflictKind::Changed,
                ..
            })
        ));

        fs::remove_file(&path).unwrap();
        assert!(matches!(
            store.save_existing_with_writer(&path, baseline, &session, save_atomic),
            Err(DiagramPersistenceError::DiskConflict {
                kind: DiskConflictKind::Deleted,
                ..
            })
        ));
    }

    #[test]
    fn mermaid_visual_copy_persistence_is_atomic_no_clobber_and_preserves_saved_bytes() {
        use super::VisualCopyDestination;
        use crate::diagram::MermaidVisualCopySnapshot;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.mld");
        let duplicate = directory.path().join("duplicate.mld");
        let visual_copy = directory.path().join("visual.mld");

        let mut source_document = DiagramDocumentController::new();
        source_document
            .replace_source("flowchart TD\nA[\"Saved\"]\n")
            .unwrap();
        source_document.save_as(&source).unwrap();
        let original_bytes = fs::read(&source).unwrap();

        duplicate_saved_document(&source, &duplicate).expect("publish exact validated copy");
        assert_eq!(fs::read(&duplicate).unwrap(), original_bytes);
        assert!(matches!(
            duplicate_saved_document(&source, &duplicate),
            Err(DiagramPersistenceError::OccupiedPath(path)) if path == duplicate
        ));

        publish_visual_document_copy(&visual_copy, &VisualDiagramDocument::new())
            .expect("publish a new visual document");
        let loaded = DiagramDocumentStore.open(&visual_copy).unwrap();
        assert!(matches!(
            loaded.document,
            super::super::codec::DiagramFileDocument::Visual(_)
        ));
        assert!(matches!(
            publish_visual_document_copy(&visual_copy, &VisualDiagramDocument::new()),
            Err(DiagramPersistenceError::OccupiedPath(path)) if path == visual_copy
        ));

        let staged_path = directory.path().join("staged.mld");
        let revision = source_document.session().unwrap().revision();
        let converted = MermaidVisualCopySnapshot::capture(source_document.session().unwrap()).unwrap().convert().unwrap();
        assert!(VisualCopyDestination::prepare_mermaid_copy(&source, Some(&source)).is_err());
        assert!(VisualCopyDestination::prepare_mermaid_copy(&staged_path, Some(&source)).unwrap()
            .stage_if_current(&converted, || false).unwrap().is_none());
        assert!(!staged_path.exists());
        let staged = VisualCopyDestination::prepare_mermaid_copy(&staged_path, Some(&source)).unwrap()
            .stage_if_current(&converted, || true).unwrap().unwrap();
        assert!(!staged_path.exists());
        staged.publish().unwrap();
        assert!(matches!(DiagramDocumentStore.open(&staged_path).unwrap().document, super::super::codec::DiagramFileDocument::Visual(_)));
        assert_eq!(source_document.session().unwrap().revision(), revision);
        assert_eq!(source_document.path(), Some(source.as_path()));
        assert_eq!(fs::read(&source).unwrap(), original_bytes);
    }

    #[test]
    fn saved_duplicate_stages_validated_disk_bytes_and_rejects_late_collision() {
        use super::stage_saved_diagram_duplicate;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("saved.mld");
        let destination = directory.path().join("copy.mld");
        let mut active = DiagramDocumentController::new();
        active.replace_source("flowchart TD\nA[\"Saved\"]\n").unwrap();
        active.save_as(&source).unwrap();
        let saved_bytes = fs::read(&source).unwrap();
        active.replace_source("flowchart LR\nB[\"Unsaved\"]\n").unwrap();
        let revision = active.session().unwrap().revision();
        let draft = active.session().unwrap().draft().to_owned();

        let staged = stage_saved_diagram_duplicate(&source, &destination, active.path()).unwrap();
        assert!(!destination.exists());
        fs::write(&destination, b"late occupant").unwrap();
        assert!(matches!(staged.publish(), Err(DiagramPersistenceError::OccupiedPath(path)) if path == destination));
        assert_eq!(fs::read(&destination).unwrap(), b"late occupant");
        fs::remove_file(&destination).unwrap();

        let staged = stage_saved_diagram_duplicate(&source, &destination, active.path()).unwrap();
        let (published, _) = staged.publish().unwrap();
        assert_eq!(published, destination);
        assert_eq!(fs::read(&destination).unwrap(), saved_bytes);
        assert_eq!(fs::read(&source).unwrap(), saved_bytes);
        assert_eq!(active.path(), Some(source.as_path()));
        assert!(active.is_dirty());
        assert_eq!(active.session().unwrap().revision(), revision);
        assert_eq!(active.session().unwrap().draft(), draft);
        assert!(active.pending_transition().is_none());
    }

    #[test]
    fn saved_duplicate_rejects_invalid_source_and_changed_parent_without_publication() {
        use super::stage_saved_diagram_duplicate;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.mld");
        let destination = directory.path().join("copy.mld");
        fs::write(&source, b"not a native diagram").unwrap();
        assert!(stage_saved_diagram_duplicate(&source, &destination, None).is_err());
        assert!(!destination.exists());
        fs::write(&source, vec![b' '; MAX_DIAGRAM_DOCUMENT_BYTES + 1]).unwrap();
        assert!(matches!(stage_saved_diagram_duplicate(&source, &destination, None),
            Err(DiagramPersistenceError::Oversized { .. })));
        assert!(!destination.exists());

        fs::remove_file(&source).unwrap();
        let mut document = DiagramDocumentController::new();
        document.save_as(&source).unwrap();
        let mut staged = stage_saved_diagram_duplicate(&source, &destination, None).unwrap();
        staged.file.verified_parent.as_mut().unwrap().0 = directory.path().join("missing-parent");
        assert!(staged.publish().is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn diagram_drawio_workflow_persistence_is_bounded_and_no_clobber() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("candidate.drawio");
        let output = directory.path().join("export.drawio");
        let bytes = b"<mxfile><diagram/></mxfile>";
        fs::write(&source, bytes).unwrap();
        assert_eq!(read_drawio_xml_source(&source).unwrap(), bytes);
        assert!(matches!(
            read_drawio_xml_source(&directory.path().join("missing.drawio")),
            Err(DrawioFileError::Persistence(
                DiagramPersistenceError::NotFound(_)
            ))
        ));
        assert!(matches!(
            read_drawio_xml_source(&directory.path().join("wrong.xml")),
            Err(DrawioFileError::WrongExtension(_))
        ));
        let directory_with_suffix = directory.path().join("folder.drawio");
        fs::create_dir(&directory_with_suffix).unwrap();
        assert!(matches!(
            read_drawio_xml_source(&directory_with_suffix),
            Err(DrawioFileError::Persistence(
                DiagramPersistenceError::UnsafePath(_)
            ))
        ));

        let too_large = directory.path().join("large.drawio");
        fs::write(&too_large, vec![b' '; MAX_DRAWIO_XML_BYTES + 1]).unwrap();
        assert!(matches!(
            read_drawio_xml_source(&too_large),
            Err(DrawioFileError::Persistence(DiagramPersistenceError::Oversized { max_bytes, .. }))
                if max_bytes == MAX_DRAWIO_XML_BYTES
        ));

        publish_drawio_export(&output, bytes).unwrap();
        let published = fs::read(&output).unwrap();
        assert_eq!(published, bytes);
        assert!(matches!(
            publish_drawio_export(&output, b"replacement"),
            Err(DrawioFileError::Persistence(DiagramPersistenceError::OccupiedPath(path))) if path == output
        ));
        assert_eq!(fs::read(&output).unwrap(), published);
        assert!(matches!(
            publish_drawio_export(&directory.path().join("wrong.svg"), bytes),
            Err(DrawioFileError::WrongExtension(_))
        ));
        let too_large_output = directory.path().join("oversized-output.drawio");
        assert!(matches!(
            publish_drawio_export(&too_large_output, &vec![b' '; MAX_DRAWIO_XML_BYTES + 1]),
            Err(DrawioFileError::Persistence(DiagramPersistenceError::Oversized { max_bytes, .. }))
                if max_bytes == MAX_DRAWIO_XML_BYTES
        ));
        assert!(!too_large_output.exists());
    }

    #[test]
    fn diagram_visual_export_publication_stage_is_destination_bound_and_no_clobber() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("diagram.svg");
        let resolved = resolve_export_destination(&destination, DiagramExportFormat::Svg).unwrap();
        let stage =
            stage_export_unoccupied(resolved, DiagramExportFormat::Svg, b"<svg>staged</svg>")
                .unwrap();
        assert_eq!(stage.destination(), destination);
        let temporary = stage.temporary.path().to_path_buf();
        assert!(temporary.exists());

        let occupied = b"preserve late destination";
        fs::write(&destination, occupied).unwrap();
        assert!(matches!(
            stage.publish(),
            Err(DiagramPersistenceError::OccupiedPath(path)) if path == destination
        ));
        assert_eq!(fs::read(&destination).unwrap(), occupied);
        assert!(
            !temporary.exists(),
            "dropping a rejected stage removes its temp"
        );
    }

    #[test]
    fn diagram_visual_export_publication_rejects_changed_resolved_parent() {
        let directory = tempfile::tempdir().unwrap();
        let original_parent = directory.path().join("original");
        let replacement_parent = directory.path().join("replacement");
        fs::create_dir(&original_parent).unwrap();
        fs::create_dir(&replacement_parent).unwrap();
        let destination = original_parent.join("diagram.png");
        let mut resolved =
            resolve_export_destination(&destination, DiagramExportFormat::Png).unwrap();
        assert_eq!(
            resolved.resolved_parent,
            std::fs::canonicalize(&original_parent).unwrap()
        );
        // Model a selected parent resolving elsewhere before worker staging;
        // this check is deterministic and does not depend on symlink privileges.
        resolved.requested_parent = replacement_parent.clone();

        assert!(matches!(
            stage_export_unoccupied(resolved, DiagramExportFormat::Png, b"png bytes"),
            Err(DiagramExportPublicationError::AtomicWrite { path, .. }) if path == destination
        ));
        assert!(!original_parent.join("diagram.png").exists());
        assert!(!replacement_parent.join("diagram.png").exists());
        let resolved = resolve_export_destination(&destination, DiagramExportFormat::Png).unwrap();
        let mut stage =
            stage_export_unoccupied(resolved, DiagramExportFormat::Png, b"staged png").unwrap();
        let temporary = stage.temporary_path_for_test().to_path_buf();
        stage.verified_parent.as_mut().unwrap().0 = replacement_parent.clone();
        assert!(stage.publish().is_err());
        assert!(!temporary.exists());
        assert!(!original_parent.join("diagram.png").exists());
        assert!(!replacement_parent.join("diagram.png").exists());
    }

    #[test]
    fn diagram_persistence_write_failure_preserves_destination_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let store = DiagramDocumentStore;
        let path = directory.path().join("native.diagram");
        let session = DiagramSession::new();
        let baseline = store.save_as(&path, &session).unwrap();
        let original = fs::read(&path).unwrap();

        let result = store.save_existing_with_writer(&path, baseline, &session, |_path, _bytes| {
            anyhow::bail!("injected write failure")
        });

        assert!(matches!(
            result,
            Err(DiagramPersistenceError::AtomicWrite { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn diagram_mermaid_import_reads_exact_utf8_and_rejects_bad_paths_and_bounds() {
        let directory = tempfile::tempdir().unwrap();
        let store = DiagramDocumentStore;
        let source = "\u{feff}%% preserve BOM and CRLF\r\nflowchart TD\r\nA --> B\r\n";
        let path = directory.path().join("draft.mmd");
        fs::write(&path, source.as_bytes()).unwrap();
        let file = MermaidFile::new(&path).unwrap();
        assert_eq!(store.read_mermaid(&file).unwrap(), source);

        assert!(matches!(
            MermaidFile::new(directory.path().join("draft.txt")),
            Err(MermaidImportError::WrongExtension(_))
        ));

        let invalid_utf8 = directory.path().join("invalid.mmd");
        fs::write(&invalid_utf8, [0x66_u8, 0x6c, 0xff]).unwrap();
        assert!(matches!(
            store.read_mermaid(&MermaidFile::new(&invalid_utf8).unwrap()),
            Err(MermaidImportError::InvalidUtf8(path)) if path == invalid_utf8
        ));

        let oversized = directory.path().join("oversized.mmd");
        fs::write(&oversized, vec![b'x'; MAX_MERMAID_SOURCE_BYTES + 1]).unwrap();
        assert!(matches!(
            store.read_mermaid(&MermaidFile::new(&oversized).unwrap()),
            Err(MermaidImportError::Oversized { max_bytes, .. })
                if max_bytes == MAX_MERMAID_SOURCE_BYTES
        ));

        let directory_path = directory.path().join("folder.mmd");
        fs::create_dir(&directory_path).unwrap();
        assert!(matches!(
            store.read_mermaid(&MermaidFile::new(&directory_path).unwrap()),
            Err(MermaidImportError::UnsafePath(_))
        ));
    }
}
