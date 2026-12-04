//! Shared filesystem publication safeguards for explicit Markdown exports.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::notes_markdown::{
    LocalRasterAsset, LocalRasterFormat, LocalRasterResolver, MAX_LOCAL_RASTER_AGGREGATE_BYTES,
    MAX_LOCAL_RASTER_BYTES, MAX_MARKDOWN_HTML_IMAGES, MarkdownExportArtifact, MarkdownExportFormat,
    MarkdownPreview, export_html,
};
use pulldown_cmark::{Event, Options, Parser, Tag};

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedNoteImageTarget {
    pub rel: String,
    pub full: PathBuf,
    pub width: Option<f32>,
}

/// Shared with the Note preview so `assets/...|width` keeps the same authored
/// spelling while export applies a stricter root-only file policy.
pub fn parse_note_image_target(target: &str, assets_root: &Path) -> ParsedNoteImageTarget {
    let (rel, width) = split_note_image_target(target);
    let full = if let Some(stripped) = rel.strip_prefix("assets/") {
        assets_root.join(stripped)
    } else {
        PathBuf::from(rel)
    };
    ParsedNoteImageTarget {
        rel: rel.to_owned(),
        full,
        width,
    }
}

/// Reads the authored path and optional width without resolving the file.
pub fn split_note_image_target(target: &str) -> (&str, Option<f32>) {
    if let Some((path, width)) = target.split_once('|') {
        (path.trim(), width.trim().parse().ok())
    } else {
        (target.trim(), None)
    }
}

pub fn export_note_html(
    source: &str,
    assets_root: &Path,
) -> Result<MarkdownExportArtifact, String> {
    // Analyze and enforce all source/line/fence bounds before touching local
    // assets. The accepted HTML encoder then reuses this exact preview.
    let preview = MarkdownPreview::analyze(source).map_err(|error| error.to_string())?;
    let assets = NoteRasterAssets::load(source, assets_root);
    export_html(&preview, Some(&assets)).map_err(|error| error.to_string())
}

/// Prepare the current note draft and its local assets for the print preview.
pub fn prepare_note_print_layout(
    source: &str,
    assets_root: &Path,
    settings: &super::print_layout::PrintSettings,
    date: &str,
    mut cancelled: impl FnMut() -> bool,
) -> Result<super::print_layout::PaginatedDocument, super::print_layout::PrintError> {
    use super::print_layout::{MAX_TEXT_BYTES, PrintError, paginate_with_assets};
    if source.len() > MAX_TEXT_BYTES {
        return Err(PrintError::Limit("Markdown exceeds print limits"));
    }
    settings.geometry().map_err(|error| PrintError::InvalidSettings(error.into()))?;
    let assets = NoteRasterAssets::load_for_print(source, assets_root, &mut cancelled);
    if cancelled() {
        return Err(PrintError::Cancelled);
    }
    paginate_with_assets(source, settings, date, Some(&assets), cancelled)
}

struct OwnedRaster {
    bytes: Vec<u8>,
    format: LocalRasterFormat,
}

#[derive(Default)]
pub(crate) struct NoteRasterAssets {
    by_destination: HashMap<String, usize>,
    width_by_destination: HashMap<String, Option<f32>>,
    files: Vec<OwnedRaster>,
}

impl NoteRasterAssets {
    fn load(source: &str, assets_root: &Path) -> Self {
        Self::load_with_limits(
            source,
            assets_root,
            MAX_LOCAL_RASTER_BYTES,
            MAX_LOCAL_RASTER_AGGREGATE_BYTES,
        )
    }

    fn load_with_limits(
        source: &str,
        assets_root: &Path,
        per_image_read_limit: usize,
        aggregate_read_limit: usize,
    ) -> Self {
        Self::load_cancellable(
            source,
            assets_root,
            per_image_read_limit,
            aggregate_read_limit,
            false,
            || false,
        )
    }
    pub(crate) fn load_for_print(
        source: &str,
        assets_root: &Path,
        cancel: impl FnMut() -> bool,
    ) -> Self {
        Self::load_cancellable(
            source,
            assets_root,
            MAX_LOCAL_RASTER_BYTES,
            MAX_LOCAL_RASTER_AGGREGATE_BYTES,
            true,
            cancel,
        )
    }
    fn load_cancellable(
        source: &str,
        assets_root: &Path,
        per_image_read_limit: usize,
        aggregate_read_limit: usize,
        strict: bool,
        mut cancel: impl FnMut() -> bool,
    ) -> Self {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_FOOTNOTES;
        let mut destinations = Vec::new();
        let mut seen = HashSet::new();
        let mut image_count = 0usize;
        for (event, _) in Parser::new_ext(source, options).into_offset_iter() {
            if cancel() {
                return Self::default();
            }
            if let Event::Start(Tag::Image { dest_url, .. }) = event {
                image_count = image_count.saturating_add(1);
                if image_count > MAX_MARKDOWN_HTML_IMAGES {
                    break;
                }
                let destination = dest_url.to_string();
                if seen.insert(destination.clone()) {
                    destinations.push(destination);
                }
            }
        }
        if destinations.is_empty() {
            return Self::default();
        }
        let strict_root = if strict {
            match PrintAssetRoot::open(assets_root) {
                Ok(root) => Some(root),
                Err(_) => return Self::default(),
            }
        } else {
            None
        };
        let root = if strict {
            assets_root.to_owned()
        } else {
            let Ok(root) = fs::canonicalize(assets_root) else {
                return Self::default();
            };
            if !root.is_dir() {
                return Self::default();
            }
            root
        };

        let mut result = Self::default();
        let mut paths = HashMap::<PathBuf, usize>::new();
        let mut rejected_paths = HashSet::<PathBuf>::new();
        let mut aggregate_read_bytes = 0usize;
        for destination in destinations {
            if cancel() {
                return Self::default();
            }
            let parsed = parse_note_image_target(&destination, assets_root);
            result
                .width_by_destination
                .insert(destination.clone(), parsed.width);
            let Some(relative) = destination_path_under_assets(&parsed.rel) else {
                continue;
            };
            let candidate = root.join(relative);
            let path = if strict {
                candidate
            } else {
                let Ok(path) = fs::canonicalize(candidate) else {
                    continue;
                };
                path
            };
            if !path.starts_with(&root) {
                continue;
            }
            if let Some(index) = paths.get(&path).copied() {
                result.by_destination.insert(destination, index);
                continue;
            }
            if rejected_paths.contains(&path) {
                continue;
            }
            if !strict {
                let Ok(metadata) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !metadata.file_type().is_file() {
                    continue;
                }
            }
            let remaining = aggregate_read_limit.saturating_sub(aggregate_read_bytes);
            let read_limit = per_image_read_limit.saturating_add(1).min(remaining);
            if read_limit == 0 {
                rejected_paths.insert(path);
                continue;
            }
            let (bytes, attempted, complete) = if let Some(root) = &strict_root {
                let read = root.read(relative, read_limit, &mut cancel);
                (read.bytes, read.attempted, read.complete)
            } else {
                let Ok(file) = File::open(&path) else {
                    continue;
                };
                let mut bytes = Vec::new();
                let result = file.take(read_limit as u64).read_to_end(&mut bytes);
                let len = bytes.len();
                (bytes, len, result.is_ok())
            };
            aggregate_read_bytes = aggregate_read_bytes.saturating_add(attempted);
            if !complete
                || bytes.is_empty()
                || bytes.len() > per_image_read_limit
                // Reaching the per-image or remaining aggregate cap leaves
                // EOF unproven, so do not accept a possibly truncated image.
                || bytes.len() == read_limit
            {
                rejected_paths.insert(path);
                continue;
            }
            let Some(format) = raster_format(&bytes) else {
                rejected_paths.insert(path);
                continue;
            };
            let index = result.files.len();
            result.files.push(OwnedRaster { bytes, format });
            paths.insert(path, index);
            result.by_destination.insert(destination, index);
        }
        result
    }
}

impl LocalRasterResolver for NoteRasterAssets {
    fn resolve<'a>(&'a self, relative_destination: &str) -> Option<LocalRasterAsset<'a>> {
        let index = *self.by_destination.get(relative_destination)?;
        let file = self.files.get(index)?;
        Some(LocalRasterAsset {
            format: file.format,
            bytes: &file.bytes,
        })
    }

    fn width_hint_px(&self, relative_destination: &str) -> Option<f32> {
        self.width_by_destination
            .get(relative_destination)
            .copied()
            .flatten()
    }
}

fn destination_path_under_assets(relative: &str) -> Option<&Path> {
    let path = relative.strip_prefix("assets/")?;
    if path.is_empty()
        || path.len() > 8_192
        || path.contains(':')
        || path.contains('\\')
        || path.starts_with('/')
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let path = Path::new(path);
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(path)
}

fn raster_format(bytes: &[u8]) -> Option<LocalRasterFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(LocalRasterFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(LocalRasterFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(LocalRasterFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(LocalRasterFormat::WebP)
    } else {
        None
    }
}

pub(crate) fn publish_export(
    artifact: &MarkdownExportArtifact,
    destination: &Path,
    active_path: Option<&Path>,
) -> Result<(), String> {
    publish_export_if(artifact, destination, active_path, || true)
}

/// Publish a complete artifact only to a vacant destination while the initiating request is current.
pub fn publish_export_if(
    artifact: &MarkdownExportArtifact,
    destination: &Path,
    active_path: Option<&Path>,
    is_current: impl Fn() -> bool,
) -> Result<(), String> {
    if !is_current() {
        return Err("The Markdown export request changed.".into());
    }
    if let Some(active) = active_path
        && paths_equal(active, destination).map_err(|error| error.to_string())?
    {
        return Err("Export cannot overwrite the active Markdown document.".into());
    }
    match fs::symlink_metadata(destination) {
        Ok(_) => {
            return Err(format!(
                "Refusing to overwrite occupied export destination {}.",
                destination.display()
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "Could not inspect export destination {}: {error}",
                destination.display()
            ));
        }
    }
    let write = || -> io::Result<()> {
        let directory = destination.parent().filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        temporary.write_all(artifact.bytes())?;
        temporary.as_file().sync_all()?;
        if !is_current() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "the export request changed"));
        }
        temporary.persist_noclobber(destination).map_err(|error| error.error)?;
        Ok(())
    };
    write()
        .map_err(|error| format!("Could not write export {}: {error}", destination.display()))
}

pub(crate) fn paths_equal(left: &Path, right: &Path) -> io::Result<bool> {
    let left = resolved_path(left)?;
    let right = resolved_path(right)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
        let left = left.as_os_str().encode_wide().collect::<Vec<_>>();
        let right = right.as_os_str().encode_wide().collect::<Vec<_>>();
        if left.len() > i32::MAX as usize || right.len() > i32::MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is too long",
            ));
        }
        let result = unsafe { CompareStringOrdinal(&left, &right, BOOL(1)) };
        if result.0 == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(result == CSTR_EQUAL)
    }
    #[cfg(not(windows))]
    {
        Ok(left == right)
    }
}

pub(crate) fn resolved_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut current = absolute;
    let mut missing = Vec::new();
    loop {
        match fs::canonicalize(&current) {
            Ok(mut resolved) => {
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Err(error);
                };
                missing.push(name.to_os_string());
                let Some(parent) = current.parent() else {
                    return Err(error);
                };
                current = parent.to_path_buf();
            }
            Err(error) => return Err(error),
        }
    }
}

pub fn ensure_extension(mut path: PathBuf, extension: &str) -> PathBuf {
    if !path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    {
        path.set_extension(extension);
    }
    path
}

/// Holds the authorized local root and opens assets relative to its handle.
#[cfg(windows)]
pub(crate) struct PrintAssetRoot {
    held: crate::archive::print_publication::Directory,
}
#[cfg(windows)]
impl PrintAssetRoot {
    pub fn open(root: &std::path::Path) -> std::io::Result<Self> {
        let root = std::path::absolute(root)?;
        let held = crate::archive::print_publication::Directory::open(&root, false)?;
        Ok(Self { held })
    }
    pub fn read(
        &self,
        relative: &std::path::Path,
        limit: usize,
        cancel: &mut impl FnMut() -> bool,
    ) -> PrintRead {
        use std::io::Read;
        let fail = || PrintRead {
            bytes: Vec::new(),
            attempted: 0,
            complete: false,
        };
        if cancel() {
            return fail();
        }
        let Ok(mut file) = self.held.read_relative_file(relative) else {
            return fail();
        };
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut complete = false;
        while bytes.len() < limit {
            if cancel() {
                break;
            }
            let count = (limit - bytes.len()).min(buffer.len());
            match file.read(&mut buffer[..count]) {
                Ok(0) => {
                    complete = true;
                    break;
                }
                Ok(n) => bytes.extend_from_slice(&buffer[..n]),
                Err(_) => break,
            }
        }
        let attempted = bytes.len();
        PrintRead {
            bytes,
            attempted,
            complete,
        }
    }
}
#[cfg(not(windows))]
pub(crate) struct PrintAssetRoot;
#[cfg(not(windows))]
impl PrintAssetRoot {
    pub fn open(_: &std::path::Path) -> std::io::Result<Self> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Local print assets require a native no-follow handle.",
        ))
    }
    pub fn read(&self, _: &std::path::Path, _: usize, _: &mut impl FnMut() -> bool) -> PrintRead {
        PrintRead {
            bytes: Vec::new(),
            attempted: 0,
            complete: false,
        }
    }
}
pub(crate) struct PrintRead {
    pub bytes: Vec<u8>,
    pub attempted: usize,
    pub complete: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = image_025::DynamicImage::ImageRgba8(image_025::ImageBuffer::from_pixel(
            width,
            height,
            image_025::Rgba([40, 80, 120, 255]),
        ));
        let mut encoded = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut encoded, image_025::ImageFormat::Png)
            .expect("PNG fixture should encode");
        encoded.into_inner()
    }

    #[test]
    fn note_html_export_reads_bounded_assets_and_preserves_width_and_warnings() {
        let directory = tempfile::tempdir().unwrap();
        let assets = directory.path().join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("local.png"), png_bytes(2, 2)).unwrap();
        fs::write(directory.path().join("outside.png"), png_bytes(1, 1)).unwrap();
        let source = concat!(
            "![local alt](assets/local.png|140)\n\n",
            "![escape](assets/../outside.png)\n\n",
            "![remote](https://example.com/remote.png)\n\n",
            "```mermaid\nflowchart TD\nA -->\n```\n",
        );
        let artifact = export_note_html(source, &assets).unwrap();
        let html = std::str::from_utf8(artifact.bytes()).unwrap();
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains("alt=\"local alt\" width=\"140px\""));
        assert!(html.contains("escape"));
        assert!(html.contains("remote"));
        assert!(html.contains("Mermaid preview unavailable"));
        assert_eq!(artifact.warnings().unavailable_images(), 1);
        assert_eq!(artifact.warnings().blocked_remote_images(), 1);
        assert_eq!(artifact.warnings().unavailable_mermaid_previews(), 1);
    }

    #[test]
    fn note_html_export_budgets_bytes_read_even_for_rejected_assets() {
        let directory = tempfile::tempdir().unwrap();
        let assets = directory.path().join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("bad-one.bin"), vec![b'x'; 129]).unwrap();
        fs::write(assets.join("bad-two.bin"), vec![b'y'; 129]).unwrap();
        fs::write(assets.join("valid.png"), png_bytes(1, 1)).unwrap();
        let source = concat!(
            "![first](assets/bad-one.bin)\n\n",
            "![second](assets/bad-two.bin)\n\n",
            "![valid](assets/valid.png)\n",
        );

        let resolver = NoteRasterAssets::load_with_limits(source, &assets, 128, 256);
        let preview = MarkdownPreview::analyze(source).unwrap();
        let artifact = export_html(&preview, Some(&resolver)).unwrap();
        let html = std::str::from_utf8(artifact.bytes()).unwrap();

        assert!(!html.contains("data:image/png;base64,"));
        assert!(html.contains("valid"));
        assert_eq!(artifact.warnings().unavailable_images(), 3);
    }

    #[test]
    fn export_publication_refuses_active_deleted_and_occupied_paths() {
        let directory = tempfile::tempdir().unwrap();
        let artifact = crate::notes_markdown::export_markdown("# exact\r\n").unwrap();
        let deleted_active = directory.path().join("deleted.md");
        let same_deleted_destination = directory.path().join(".").join("deleted.md");
        assert!(!deleted_active.exists());
        let error = publish_export(&artifact, &same_deleted_destination, Some(&deleted_active))
            .unwrap_err();
        assert!(error.contains("active Markdown"));
        assert!(!deleted_active.exists());

        let occupied = directory.path().join("occupied.html");
        fs::write(&occupied, b"keep me").unwrap();
        let error = publish_export(&artifact, &occupied, None).unwrap_err();
        assert!(error.contains("occupied export destination"));
        assert_eq!(fs::read(&occupied).unwrap(), b"keep me");

        let failed_parent = directory.path().join("not-a-directory");
        fs::write(&failed_parent, b"keep me too").unwrap();
        let failed_write = failed_parent.join("failed.md");
        let error = publish_export(&artifact, &failed_write, None).unwrap_err();
        assert!(
            error.contains("Could not write export")
                || error.contains("Could not inspect export destination")
        );
        assert_eq!(fs::read(&failed_parent).unwrap(), b"keep me too");
        assert!(!failed_write.exists());

        #[cfg(windows)]
        {
            let mixed_case = directory.path().join("Deleted.MD");
            assert!(paths_equal(&deleted_active, &mixed_case).unwrap());
            assert!(publish_export(&artifact, &mixed_case, Some(&deleted_active)).is_err());
        }
    }
}
