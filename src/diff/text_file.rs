//! Encoding-aware text loading, editing, and lossless-policy saving.
//!
//! The engine deliberately contains no UI types. UTF-8 (with or without a
//! BOM) and BOM-marked UTF-16 are editable; other undecodable data is retained
//! as a binary digest/length, rather than being reported as an I/O failure.

use crate::common::atomic_file::{save_atomic, save_atomic_inspected};
use crate::diff::text_compare::{IgnoredLineRange, normalize_ignored_ranges};
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

static NEXT_TEXT_SOURCE_ID: AtomicU64 = AtomicU64::new(1);

fn next_text_source_id() -> u64 {
    NEXT_TEXT_SOURCE_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    None,
    Lf,
    CrLf,
    Cr,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIdentity {
    pub size: u64,
    pub modified: Option<SystemTime>,
    #[cfg(unix)]
    pub device: u64,
    #[cfg(unix)]
    pub inode: u64,
}

/// Save arbitration also needs the native file ID on Windows, where the
/// lightweight watch identity contains only length and modification time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveIdentity {
    pub file: FileIdentity,
    native: Option<super::folder_compare::EntryIdentity>,
}

impl SaveIdentity {
    pub fn read(path: &Path) -> io::Result<Self> {
        let source = super::source::CheckedSource::open(path)?;
        let file = identity(source.metadata());
        let native = source.folder_metadata().identity;
        Ok(Self { file, native })
    }

    /// A dangling link isn't a vacant destination. Do not replace a link
    /// when the user reviewed the contents of the file it points at.
    pub fn destination(path: &Path) -> io::Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() && !super::folder_scan::is_reparse_point(&metadata) => {
                Self::read(path).map(Some)
            }
            Ok(_) => Err(io::Error::other("Expected a regular file as the save destination.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadedContent {
    Text(String),
    /// Binary bytes are not retained. Equality remains available via length
    /// and a deterministic content digest.
    Binary {
        digest: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedTextFile {
    pub display_path: PathBuf,
    pub operation_path: PathBuf,
    pub content: LoadedContent,
    pub encoding: Option<TextEncoding>,
    pub has_bom: bool,
    pub line_ending: LineEnding,
    pub trailing_newline: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub read_only: bool,
    pub identity: FileIdentity,
}

impl LoadedTextFile {
    pub fn text(&self) -> Option<&str> {
        match &self.content {
            LoadedContent::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn is_binary(&self) -> bool {
        matches!(self.content, LoadedContent::Binary { .. })
    }
    pub fn binary_equal(&self, other: &Self) -> Option<bool> {
        match (&self.content, &other.content) {
            (LoadedContent::Binary { digest: a }, LoadedContent::Binary { digest: b }) => {
                Some(self.size == other.size && a == b)
            }
            _ => None,
        }
    }
    pub fn is_stale_against(&self, metadata: &fs::Metadata) -> bool {
        self.identity != identity(metadata)
    }
}

pub fn load_text_file(path: impl AsRef<Path>) -> io::Result<LoadedTextFile> {
    load_text_file_as(path.as_ref(), path.as_ref())
}

pub fn load_text_file_as(display: &Path, operation: &Path) -> io::Result<LoadedTextFile> {
    let bytes = fs::read(operation)?;
    let metadata = fs::metadata(operation)?;
    Ok(decode_file(display, operation, &bytes, &metadata))
}

fn decode_file(
    display: &Path,
    operation: &Path,
    bytes: &[u8],
    metadata: &fs::Metadata,
) -> LoadedTextFile {
    let (content, encoding, bom) = decode(bytes);
    let (ending, trailing) = content_text_policy(&content);
    LoadedTextFile {
        display_path: display.to_owned(),
        operation_path: operation.to_owned(),
        content,
        encoding,
        has_bom: bom,
        line_ending: ending,
        trailing_newline: trailing,
        size: metadata.len(),
        modified: metadata.modified().ok(),
        read_only: metadata.permissions().readonly(),
        identity: identity(metadata),
    }
}

pub(super) fn read_checked_text(
    source: &mut super::source::CheckedSource,
    token: &super::worker::CancellationToken,
) -> io::Result<LoadedTextFile> {
    let bytes = super::worker::read_cancellable(source.file_mut(), token, None)?;
    let path = source.path();
    Ok(decode_file(path, path, &bytes, source.metadata()))
}

fn identity(m: &fs::Metadata) -> FileIdentity {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    FileIdentity {
        size: m.len(),
        modified: m.modified().ok(),
        #[cfg(unix)]
        device: m.dev(),
        #[cfg(unix)]
        inode: m.ino(),
    }
}
fn digest(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn decode(bytes: &[u8]) -> (LoadedContent, Option<TextEncoding>, bool) {
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return match std::str::from_utf8(rest) {
            Ok(s) => (
                LoadedContent::Text(s.into()),
                Some(TextEncoding::Utf8),
                true,
            ),
            Err(_) => (
                LoadedContent::Binary {
                    digest: digest(bytes),
                },
                None,
                true,
            ),
        };
    }
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let le = bytes.starts_with(&[0xff, 0xfe]);
        let rest = &bytes[2..];
        if !rest.len().is_multiple_of(2) {
            return (
                LoadedContent::Binary {
                    digest: digest(bytes),
                },
                None,
                true,
            );
        }
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                if le {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        return match String::from_utf16(&units) {
            Ok(s) => (
                LoadedContent::Text(s),
                Some(if le {
                    TextEncoding::Utf16Le
                } else {
                    TextEncoding::Utf16Be
                }),
                true,
            ),
            Err(_) => (
                LoadedContent::Binary {
                    digest: digest(bytes),
                },
                None,
                true,
            ),
        };
    }
    match std::str::from_utf8(bytes) {
        Ok(s) if !looks_binary(bytes) => (
            LoadedContent::Text(s.into()),
            Some(TextEncoding::Utf8),
            false,
        ),
        _ => (
            LoadedContent::Binary {
                digest: digest(bytes),
            },
            None,
            false,
        ),
    }
}
fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let bad = bytes
        .iter()
        .filter(|&&b| b == 0 || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0c)))
        .count();
    bytes.contains(&0) || bad * 20 > bytes.len()
}
fn content_text_policy(c: &LoadedContent) -> (LineEnding, bool) {
    let LoadedContent::Text(s) = c else {
        return (LineEnding::None, false);
    };
    let mut lf = 0;
    let mut crlf = 0;
    let mut cr = 0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\r' {
            if b.get(i + 1) == Some(&b'\n') {
                crlf += 1;
                i += 1
            } else {
                cr += 1
            }
        } else if b[i] == b'\n' {
            lf += 1
        }
        i += 1;
    }
    let kinds = (lf > 0) as u8 + (crlf > 0) as u8 + (cr > 0) as u8;
    let e = if kinds > 1 {
        LineEnding::Mixed
    } else if crlf > 0 {
        LineEnding::CrLf
    } else if lf > 0 {
        LineEnding::Lf
    } else if cr > 0 {
        LineEnding::Cr
    } else {
        LineEnding::None
    };
    (e, s.ends_with('\n') || s.ends_with('\r'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub start: usize,
    pub delete_count: usize,
    pub replacement: Vec<String>,
}
#[derive(Debug, Clone)]
struct UndoRecord {
    before: Arc<String>,
    after: Arc<String>,
    ignored_before: Vec<IgnoredLineRange>,
    ignored_after: Vec<IgnoredLineRange>,
    bookmarks_before: Vec<usize>,
    bookmarks_after: Vec<usize>,
}

#[derive(Clone)]
pub struct TextDocument {
    source_id: u64,
    source: Arc<String>,
    pub revision: u64,
    pub saved_revision: u64,
    pub read_only: bool,
    encoding: TextEncoding,
    has_bom: bool,
    line_ending: LineEnding,
    trailing_newline: bool,
    preserve_source_line_endings: bool,
    undo: Arc<Vec<UndoRecord>>,
    redo: Arc<Vec<UndoRecord>>,
    ignored_line_ranges: Vec<IgnoredLineRange>,
    ignored_range_invalidation: bool,
    bookmarks: Vec<usize>,
    bookmark_invalidation: bool,
}

/// Identifies the exact document revision that an edit or effect reviewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSourceRevision {
    source_id: u64,
    revision: u64,
}

impl TextSourceRevision {
    pub fn capture(document: &TextDocument) -> Self {
        Self {
            source_id: document.source_id(),
            revision: document.revision,
        }
    }
}

impl fmt::Debug for TextDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextDocument")
            .field("source", &"<redacted>")
            .field("source_id", &self.source_id)
            .field("revision", &self.revision)
            .field("saved_revision", &self.saved_revision)
            .field("read_only", &self.read_only)
            .field("encoding", &self.encoding)
            .field("has_bom", &self.has_bom)
            .field("line_ending", &self.line_ending)
            .field("trailing_newline", &self.trailing_newline)
            .field(
                "preserve_source_line_endings",
                &self.preserve_source_line_endings,
            )
            .field("undo_depth", &self.undo.len())
            .field("redo_depth", &self.redo.len())
            .field("ignored_range_count", &self.ignored_line_ranges.len())
            .field("bookmark_count", &self.bookmarks.len())
            .finish()
    }
}

impl TextDocument {
    /// Creates an editable, UTF-8 document for a side which does not exist yet.
    pub fn empty() -> Self {
        Self {
            source_id: next_text_source_id(),
            source: Arc::default(),
            revision: 0,
            saved_revision: 0,
            read_only: false,
            encoding: TextEncoding::Utf8,
            has_bom: false,
            line_ending: LineEnding::Lf,
            trailing_newline: false,
            preserve_source_line_endings: false,
            undo: Arc::default(),
            redo: Arc::default(),
            ignored_line_ranges: vec![],
            ignored_range_invalidation: false,
            bookmarks: vec![],
            bookmark_invalidation: false,
        }
    }

    /// Creates an editable UTF-8 document from explicit memory input without
    /// normalizing line endings, trailing blank lines, or Unicode content.
    pub fn from_memory_source(source: String) -> Self {
        let (line_ending, trailing_newline) =
            content_text_policy(&LoadedContent::Text(source.clone()));
        Self {
            source_id: next_text_source_id(),
            source: Arc::new(source),
            revision: 0,
            saved_revision: 0,
            read_only: false,
            encoding: TextEncoding::Utf8,
            has_bom: false,
            line_ending,
            trailing_newline,
            preserve_source_line_endings: true,
            undo: Arc::default(),
            redo: Arc::default(),
            ignored_line_ranges: vec![],
            ignored_range_invalidation: false,
            bookmarks: vec![],
            bookmark_invalidation: false,
        }
    }
    #[cfg(test)]
    pub(crate) fn from_test_text(source: impl Into<String>) -> Self {
        let mut document = Self::empty();
        document.source = Arc::new(source.into());
        document
    }
    pub fn from_loaded(file: &LoadedTextFile) -> Option<Self> {
        Some(Self {
            source_id: next_text_source_id(),
            source: Arc::new(file.text()?.into()),
            revision: 0,
            saved_revision: 0,
            read_only: file.read_only,
            encoding: file.encoding?,
            has_bom: file.has_bom,
            line_ending: file.line_ending,
            trailing_newline: file.trailing_newline,
            preserve_source_line_endings: false,
            undo: Arc::default(),
            redo: Arc::default(),
            ignored_line_ranges: vec![],
            ignored_range_invalidation: false,
            bookmarks: vec![],
            bookmark_invalidation: false,
        })
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn source_id(&self) -> u64 {
        self.source_id
    }
    pub fn ignored_line_ranges(&self) -> &[IgnoredLineRange] {
        &self.ignored_line_ranges
    }
    pub fn bookmarks(&self) -> &[usize] {
        &self.bookmarks
    }
    pub fn is_bookmarked(&self, source_line: usize) -> bool {
        self.bookmarks.binary_search(&source_line).is_ok()
    }
    pub fn toggle_bookmark(&mut self, source_line: usize) -> bool {
        match self.bookmarks.binary_search(&source_line) {
            Ok(index) => {
                self.bookmarks.remove(index);
                false
            }
            Err(index) => {
                self.bookmarks.insert(index, source_line);
                true
            }
        }
    }
    pub fn take_bookmark_invalidation(&mut self) -> bool {
        std::mem::take(&mut self.bookmark_invalidation)
    }
    /// Returns the exact source bytes for a half-open source-line interval,
    /// including each selected line's original delimiter.
    pub fn raw_line_range(&self, start: usize, end: usize) -> Option<&str> {
        if start >= end {
            return None;
        }
        let mut byte_offset = 0;
        let mut start_byte = None;
        for (line, part) in self.source.split_inclusive('\n').enumerate() {
            if line == start {
                start_byte = Some(byte_offset);
            }
            byte_offset += part.len();
            if line + 1 == end {
                let start_byte = start_byte?;
                return Some(&self.source[start_byte..byte_offset]);
            }
        }
        None
    }
    pub(crate) fn set_ignored_line_ranges(
        &mut self,
        ranges: Vec<IgnoredLineRange>,
    ) -> Result<bool, String> {
        let normalized = normalize_ignored_ranges(&ranges, usize::MAX)?;
        if self.ignored_line_ranges == normalized {
            return Ok(false);
        }
        self.ignored_line_ranges = normalized;
        self.ignored_range_invalidation = false;
        Ok(true)
    }
    pub(crate) fn take_ignored_range_invalidation(&mut self) -> bool {
        std::mem::take(&mut self.ignored_range_invalidation)
    }
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }
    /// Replaces the source as one undo action. UI typing may call this after an
    /// egui edit; structural merge operations deliberately call it only once.
    pub fn replace_source(&mut self, source: String) -> Result<bool, String> {
        if self.read_only {
            return Err("document is read-only".into());
        }
        if *self.source == source {
            return Ok(false);
        }
        let before = std::mem::replace(&mut self.source, Arc::new(source));
        let ignored_before = std::mem::take(&mut self.ignored_line_ranges);
        let bookmarks_before = std::mem::take(&mut self.bookmarks);
        self.ignored_range_invalidation = false;
        self.bookmark_invalidation = !bookmarks_before.is_empty();
        self.revision += 1;
        Arc::make_mut(&mut self.undo).push(UndoRecord {
            before,
            after: self.source.clone(),
            ignored_before,
            ignored_after: self.ignored_line_ranges.clone(),
            bookmarks_before,
            bookmarks_after: self.bookmarks.clone(),
        });
        self.redo = Arc::default();
        Ok(true)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn apply_edits(&mut self, edits: &[LineEdit]) -> Result<(), String> {
        if self.read_only {
            return Err("document is read-only".into());
        }
        let before = self.source.clone();
        let ignored_before = self.ignored_line_ranges.clone();
        let bookmarks_before = self.bookmarks.clone();
        let (mapped_ignored, invalidated) = map_ignored_ranges(&self.ignored_line_ranges, edits)?;
        let bookmark_ranges = self
            .bookmarks
            .iter()
            .map(|line| {
                line.checked_add(1)
                    .map(|end| IgnoredLineRange { start: *line, end })
                    .ok_or_else(|| "bookmark line is out of bounds".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (mapped_bookmark_ranges, bookmark_invalidated) =
            map_ignored_ranges(&bookmark_ranges, edits)?;
        let source = if self.preserve_source_line_endings {
            apply_memory_line_edits(&self.source, edits)?
        } else {
            let mut lines = source_lines(&self.source);
            let mut ordered = edits.to_vec();
            ordered.sort_by_key(|e| std::cmp::Reverse(e.start));
            for e in ordered {
                if e.start > lines.len() || e.start + e.delete_count > lines.len() {
                    return Err("line edit is out of bounds".into());
                }
                lines.splice(e.start..e.start + e.delete_count, e.replacement);
            }
            lines.join("\n")
        };
        if source == *before {
            return Ok(());
        }
        self.source = Arc::new(source);
        self.ignored_line_ranges = mapped_ignored;
        self.ignored_range_invalidation = invalidated;
        self.bookmarks = mapped_bookmark_ranges
            .into_iter()
            .map(|range| range.start)
            .collect();
        self.bookmark_invalidation = bookmark_invalidated;
        self.revision += 1;
        Arc::make_mut(&mut self.undo).push(UndoRecord {
            before,
            after: self.source.clone(),
            ignored_before,
            ignored_after: self.ignored_line_ranges.clone(),
            bookmarks_before,
            bookmarks_after: self.bookmarks.clone(),
        });
        self.redo = Arc::default();
        Ok(())
    }
    pub fn undo(&mut self) -> bool {
        let Some(r) = Arc::make_mut(&mut self.undo).pop() else {
            return false;
        };
        self.source = r.before.clone();
        self.ignored_line_ranges = r.ignored_before.clone();
        self.bookmarks = r.bookmarks_before.clone();
        self.ignored_range_invalidation = false;
        self.bookmark_invalidation = false;
        self.revision += 1;
        Arc::make_mut(&mut self.redo).push(r);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(r) = Arc::make_mut(&mut self.redo).pop() else {
            return false;
        };
        self.source = r.after.clone();
        self.ignored_line_ranges = r.ignored_after.clone();
        self.bookmarks = r.bookmarks_after.clone();
        self.ignored_range_invalidation = false;
        self.bookmark_invalidation = false;
        self.revision += 1;
        Arc::make_mut(&mut self.undo).push(r);
        true
    }
    pub fn save(&mut self, path: &Path) -> anyhow::Result<()> {
        let bytes = self.encoded()?;
        save_atomic(path, &bytes)?;
        self.saved_revision = self.revision;
        Ok(())
    }

    /// Saves the current in-memory source as exact UTF-8 bytes. Unlike file
    /// save, this intentionally does not apply the document's newline policy.
    pub fn save_as_exact_utf8(&mut self, path: &Path) -> anyhow::Result<()> {
        if self.read_only {
            anyhow::bail!("document is read-only");
        }
        save_atomic(path, self.source.as_bytes())?;
        self.saved_revision = self.revision;
        Ok(())
    }

    pub(super) fn save_checked(
        &mut self,
        path: &Path,
        exact_utf8: bool,
        expected: Option<&SaveIdentity>,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<SaveIdentity> {
        anyhow::ensure!(!self.read_only, "document is read-only");
        anyhow::ensure!(current(), "the save is no longer active");
        let encoded;
        let bytes = if exact_utf8 {
            self.source.as_bytes()
        } else {
            encoded = self.encoded()?;
            &encoded[..]
        };
        let produced = save_atomic_inspected(
            path,
            bytes,
            expected.is_some(),
            |staged| Ok(SaveIdentity::read(staged)?),
            |staged, produced| {
                SaveIdentity::read(staged).is_ok_and(|found| &found == produced)
                    && current()
                    && SaveIdentity::destination(path).is_ok_and(|found| found.as_ref() == expected)
            },
        )?;
        self.saved_revision = self.revision;
        Ok(produced)
    }
    fn encoded(&self) -> anyhow::Result<Vec<u8>> {
        let newline = match self.line_ending {
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
            _ => "\n",
        };
        let mut normalized = source_lines(&self.source).join(newline);
        while normalized.ends_with(['\r', '\n']) {
            normalized.pop();
        }
        if self.trailing_newline {
            normalized.push_str(newline);
        }
        let mut out = vec![];
        match self.encoding {
            TextEncoding::Utf8 => {
                if self.has_bom {
                    out.extend([0xef, 0xbb, 0xbf])
                }
                out.extend(normalized.as_bytes())
            }
            TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
                if self.has_bom {
                    out.extend(if self.encoding == TextEncoding::Utf16Le {
                        [0xff, 0xfe]
                    } else {
                        [0xfe, 0xff]
                    })
                }
                for u in normalized.encode_utf16() {
                    out.extend(if self.encoding == TextEncoding::Utf16Le {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    })
                }
            }
        };
        Ok(out)
    }
}

#[derive(Clone)]
struct MemoryLine {
    content: String,
    ending: String,
}

fn memory_lines(source: &str) -> Vec<MemoryLine> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let content_end = if index > start && bytes[index - 1] == b'\r' {
            index - 1
        } else {
            index
        };
        lines.push(MemoryLine {
            content: source[start..content_end].to_owned(),
            ending: source[content_end..=index].to_owned(),
        });
        start = index + 1;
    }
    if start < source.len() {
        lines.push(MemoryLine {
            content: source[start..].to_owned(),
            ending: String::new(),
        });
    }
    lines
}

/// Applies line-based merges without rewriting any untouched memory-source
/// delimiters. Newly inserted boundaries use a nearby destination delimiter.
fn apply_memory_line_edits(source: &str, edits: &[LineEdit]) -> Result<String, String> {
    let preserve_terminal_newline = source.ends_with('\n');
    let mut lines = memory_lines(source);
    let mut ordered = edits.to_vec();
    ordered.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    for edit in ordered {
        let end = edit
            .start
            .checked_add(edit.delete_count)
            .ok_or_else(|| "line edit is out of bounds".to_string())?;
        if edit.start > lines.len() || end > lines.len() {
            return Err("line edit is out of bounds".into());
        }
        let deleted = &lines[edit.start..end];
        let delimiter = deleted
            .iter()
            .find(|line| !line.ending.is_empty())
            .or_else(|| {
                lines[..edit.start]
                    .iter()
                    .rev()
                    .find(|line| !line.ending.is_empty())
            })
            .or_else(|| lines[end..].iter().find(|line| !line.ending.is_empty()))
            .map_or_else(|| "\n".to_string(), |line| line.ending.clone());
        let final_ending = deleted
            .last()
            .map(|line| line.ending.clone())
            .unwrap_or_else(|| delimiter.clone());
        let replacement_count = edit.replacement.len();
        let replacement = edit
            .replacement
            .into_iter()
            .enumerate()
            .map(|(index, content)| MemoryLine {
                content,
                ending: if index + 1 == replacement_count {
                    final_ending.clone()
                } else {
                    delimiter.clone()
                },
            })
            .collect::<Vec<_>>();
        lines.splice(edit.start..end, replacement);
    }
    let fallback_delimiter = lines
        .iter()
        .find(|line| !line.ending.is_empty())
        .map_or_else(|| "\n".to_string(), |line| line.ending.clone());
    let last_index = lines.len().saturating_sub(1);
    for line in lines.iter_mut().take(last_index) {
        if line.ending.is_empty() {
            line.ending = fallback_delimiter.clone();
        }
    }
    if let Some(last) = lines.last_mut() {
        if preserve_terminal_newline {
            if last.ending.is_empty() {
                last.ending = fallback_delimiter;
            }
        } else {
            last.ending.clear();
        }
    }
    let mut output = String::new();
    for line in lines {
        output.push_str(&line.content);
        output.push_str(&line.ending);
    }
    Ok(output)
}

fn map_ignored_ranges(
    ranges: &[IgnoredLineRange],
    edits: &[LineEdit],
) -> Result<(Vec<IgnoredLineRange>, bool), String> {
    let mut ordered = edits.to_vec();
    ordered.sort_by_key(|edit| edit.start);
    let mut mapped = Vec::with_capacity(ranges.len());
    let mut invalidated = false;
    for range in ranges {
        let mut shift: isize = 0;
        let mut intersects = false;
        for edit in &ordered {
            let edit_end = edit
                .start
                .checked_add(edit.delete_count)
                .ok_or_else(|| "line edit is out of bounds".to_string())?;
            if edit.start == edit_end {
                if edit.start > range.start && edit.start < range.end {
                    intersects = true;
                    break;
                }
                if edit.start <= range.start {
                    shift += edit.replacement.len() as isize;
                }
                continue;
            }
            if edit.start < range.end && edit_end > range.start {
                intersects = true;
                break;
            }
            if edit_end <= range.start {
                shift += edit.replacement.len() as isize - edit.delete_count as isize;
            }
        }
        if intersects {
            invalidated = true;
            continue;
        }
        let start = (range.start as isize + shift)
            .try_into()
            .map_err(|_| "line edit moved an ignored range out of bounds".to_string())?;
        let end = (range.end as isize + shift)
            .try_into()
            .map_err(|_| "line edit moved an ignored range out of bounds".to_string())?;
        mapped.push(IgnoredLineRange { start, end });
    }
    Ok((mapped, invalidated))
}

fn source_lines(s: &str) -> Vec<String> {
    // `str::lines` treats CRLF as one delimiter (splitting on either byte
    // independently would manufacture a blank line between CR and LF).
    let mut v: Vec<_> = s.lines().map(str::to_owned).collect();
    if s.is_empty() {
        v.clear()
    }
    v
}

#[derive(Debug)]
pub struct SaveOutcome {
    pub path: PathBuf,
    pub result: anyhow::Result<()>,
}
pub fn save_all_modified(
    left: (&mut TextDocument, &Path),
    right: (&mut TextDocument, &Path),
) -> [SaveOutcome; 2] {
    fn one(d: &mut TextDocument, p: &Path) -> SaveOutcome {
        let result = if d.is_dirty() { d.save(p) } else { Ok(()) };
        SaveOutcome {
            path: p.into(),
            result,
        }
    }
    [one(left.0, left.1), one(right.0, right.1)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policies() {
        assert_eq!(
            content_text_policy(&LoadedContent::Text("a\r\nb\r\n".into())),
            (LineEnding::CrLf, true)
        );
        assert_eq!(
            content_text_policy(&LoadedContent::Text("a\nb\r\n".into())).0,
            LineEnding::Mixed
        )
    }
    #[test]
    fn grouped_revision() {
        let mut d = TextDocument {
            source_id: next_text_source_id(),
            source: Arc::new("a\nb".into()),
            revision: 0,
            saved_revision: 0,
            read_only: false,
            encoding: TextEncoding::Utf8,
            has_bom: false,
            line_ending: LineEnding::Lf,
            trailing_newline: false,
            preserve_source_line_endings: false,
            undo: Arc::default(),
            redo: Arc::default(),
            ignored_line_ranges: vec![],
            ignored_range_invalidation: false,
            bookmarks: vec![],
            bookmark_invalidation: false,
        };
        d.apply_edits(&[
            LineEdit {
                start: 0,
                delete_count: 1,
                replacement: vec!["x".into()],
            },
            LineEdit {
                start: 1,
                delete_count: 1,
                replacement: vec!["y".into()],
            },
        ])
        .unwrap();
        assert_eq!(d.revision, 1);
        assert_eq!(d.source(), "x\ny");
        assert!(d.undo());
        assert_eq!(d.source(), "a\nb")
    }

    #[test]
    fn raw_line_range_preserves_delimiters_and_terminal_newline() {
        let source = "α\r\nignored\r\nz\r\n\nend\n";
        let document = TextDocument::from_memory_source(source.into());
        assert_eq!(document.raw_line_range(1, 3), Some("ignored\r\nz\r\n"));
        assert_eq!(document.raw_line_range(3, 4), Some("\n"));
        assert_eq!(document.raw_line_range(4, 5), Some("end\n"));
        assert_eq!(document.raw_line_range(5, 6), None);
        assert_eq!(document.raw_line_range(2, 2), None);
    }

    #[test]
    fn bookmarks_map_and_restore_inside_the_existing_undo_records() {
        let mut document = TextDocument::from_memory_source("zero\none\ntwo\nthree".into());
        assert!(document.toggle_bookmark(1));
        assert!(document.toggle_bookmark(3));
        assert!(!document.toggle_bookmark(1));
        assert!(document.toggle_bookmark(1));
        assert_eq!(document.bookmarks(), &[1, 3]);

        document
            .apply_edits(&[LineEdit {
                start: 0,
                delete_count: 0,
                replacement: vec!["inserted".into()],
            }])
            .unwrap();
        assert_eq!(document.bookmarks(), &[2, 4]);
        assert!(!document.take_bookmark_invalidation());
        assert!(document.undo());
        assert_eq!(document.bookmarks(), &[1, 3]);
        assert!(document.redo());
        assert_eq!(document.bookmarks(), &[2, 4]);

        document
            .apply_edits(&[LineEdit {
                start: 2,
                delete_count: 1,
                replacement: vec!["replaced".into()],
            }])
            .unwrap();
        assert_eq!(document.bookmarks(), &[4]);
        assert!(document.take_bookmark_invalidation());
        assert!(document.undo());
        assert_eq!(document.bookmarks(), &[2, 4]);
        assert!(document.redo());
        assert_eq!(document.bookmarks(), &[4]);

        document.replace_source("replacement".into()).unwrap();
        assert!(document.bookmarks().is_empty());
        assert!(document.take_bookmark_invalidation());
        assert!(document.undo());
        assert_eq!(document.bookmarks(), &[4]);
        assert!(document.redo());
        assert!(document.bookmarks().is_empty());
    }

    #[test]
    fn ignored_lines_shift_or_invalidate_inside_the_existing_undo_record() {
        let mut document = TextDocument::from_memory_source("a\nb\nc\nd".into());
        document
            .set_ignored_line_ranges(vec![IgnoredLineRange { start: 2, end: 3 }])
            .unwrap();
        document
            .apply_edits(&[LineEdit {
                start: 0,
                delete_count: 0,
                replacement: vec!["before".into()],
            }])
            .unwrap();
        assert_eq!(
            document.ignored_line_ranges(),
            &[IgnoredLineRange { start: 3, end: 4 }]
        );
        assert!(!document.take_ignored_range_invalidation());
        assert!(document.undo());
        assert_eq!(
            document.ignored_line_ranges(),
            &[IgnoredLineRange { start: 2, end: 3 }]
        );
        assert!(document.redo());
        assert_eq!(
            document.ignored_line_ranges(),
            &[IgnoredLineRange { start: 3, end: 4 }]
        );

        let mut document = TextDocument::from_memory_source("a\nb\nc\nd".into());
        document
            .set_ignored_line_ranges(vec![IgnoredLineRange { start: 1, end: 3 }])
            .unwrap();
        document
            .apply_edits(&[LineEdit {
                start: 2,
                delete_count: 1,
                replacement: vec!["changed".into()],
            }])
            .unwrap();
        assert!(document.ignored_line_ranges().is_empty());
        assert!(document.take_ignored_range_invalidation());
        assert!(document.undo());
        assert_eq!(
            document.ignored_line_ranges(),
            &[IgnoredLineRange { start: 1, end: 3 }]
        );
    }

    #[test]
    fn memory_text_document_preserves_exact_unicode_newlines_and_redacts_debug() {
        let sentinel = "MEMORY_BODY_SECRET_SENTINEL_83fd5e";
        let source = format!("{sentinel}α\0\u{200b}\r\nline\rsecond\n\n");
        let document = TextDocument::from_memory_source(source.clone());
        assert_eq!(document.source(), source);
        assert!(!document.is_dirty());
        let debug = format!("{document:?}");
        assert!(!debug.contains(sentinel));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn checked_save_revalidates_at_publication_and_returns_the_staged_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.txt");
        fs::write(&path, "reviewed").unwrap();
        let expected = SaveIdentity::read(&path).unwrap();
        let mut doc = TextDocument::from_memory_source("first".into());
        doc.replace_source("changed".into()).unwrap();
        let first = std::cell::Cell::new(true);
        let result = doc.save_checked(&path, true, Some(&expected), || first.replace(false));
        assert!(result.is_err() && doc.is_dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "reviewed");

        let first = std::cell::Cell::new(true);
        let result = doc.save_checked(&path, true, Some(&expected), || {
            if !first.replace(false) {
                fs::write(&path, "external writer").unwrap();
            }
            true
        });
        assert!(result.is_err() && doc.is_dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "external writer");

        let reviewed = SaveIdentity::read(&path).unwrap();
        let produced = doc.save_checked(&path, true, Some(&reviewed), || true).unwrap();
        assert_eq!(produced, SaveIdentity::read(&path).unwrap());
        assert!(!doc.is_dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn memory_text_save_as_writes_exact_source_and_acknowledges_only_success() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("exact output.txt");
        let mut document = TextDocument::from_memory_source("a\r\nb\r\n\nλ".into());
        document.replace_source("a\r\nb\r\n\nλ\r".into()).unwrap();
        let expected = document.source().as_bytes().to_vec();
        document.save_as_exact_utf8(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        assert!(!document.is_dirty());

        document.replace_source("unsaved".into()).unwrap();
        let saved_revision = document.saved_revision;
        let parent_file = directory.path().join("not a directory");
        std::fs::write(&parent_file, b"block").unwrap();
        assert!(
            document
                .save_as_exact_utf8(&parent_file.join("output.txt"))
                .is_err()
        );
        assert!(document.is_dirty());
        assert_eq!(document.saved_revision, saved_revision);
        assert_eq!(document.source(), "unsaved");
    }
}
