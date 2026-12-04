//! Filesystem policy for Studio-local raster assets used by preview, export and print.
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Component, Path},
};

const MAX_LOCAL_ASSET_COUNT: usize = 128;
const MAX_LOCAL_ASSET_AGGREGATE_BYTES: usize =
    crate::notes_markdown::MAX_LOCAL_RASTER_AGGREGATE_BYTES;

struct OwnedAsset {
    destination: String,
    bytes: Vec<u8>,
    format: crate::notes_markdown::LocalRasterFormat,
}

pub struct StudioLocalAssets(Vec<OwnedAsset>);

#[derive(Clone, Copy)]
enum LoadPolicy {
    LegacyPreview,
    Preview,
    Print,
}

impl StudioLocalAssets {
    pub fn new(base: Option<&Path>, source: &str) -> Self {
        Self::load_cancellable(base, source, LoadPolicy::LegacyPreview, || false)
    }
    pub fn load_for_print(base: Option<&Path>, source: &str, cancel: impl FnMut() -> bool) -> Self {
        Self::load_cancellable(base, source, LoadPolicy::Print, cancel)
    }

    /// Resolve the document-relative assets for a checked Studio HTML export.
    pub fn load_for_export(base: Option<&Path>, source: &str, cancel: impl FnMut() -> bool) -> Self {
        Self::load_cancellable(base, source, LoadPolicy::Preview, cancel)
    }
    /// Predecode the bounded local preview set before handing pixels to a UI.
    pub fn decode_preview(
        base: Option<&Path>,
        source: &str,
        mut cancel: impl FnMut() -> bool,
    ) -> Vec<(String, crate::notes_markdown::print_layout::PrintRaster)> {
        use crate::notes_markdown::print_layout::decode_local_raster;

        let local = Self::load_for_export(base, source, &mut cancel);
        let mut charged = 0;
        let mut rasters = Vec::new();
        for asset in local.0 {
            if cancel() {
                return Vec::new();
            }
            if let Ok(raster) =
                decode_local_raster(asset.format, &asset.bytes, &mut charged, &mut cancel)
            {
                rasters.push((asset.destination, raster));
            }
        }
        rasters
    }

    fn load_cancellable(
        base: Option<&Path>,
        source: &str,
        policy: LoadPolicy,
        mut cancel: impl FnMut() -> bool,
    ) -> Self {
        let Some(base) = base else {
            return Self(Vec::new());
        };
        let strict = matches!(policy, LoadPolicy::Print);
        let preview = matches!(policy, LoadPolicy::Preview);
        let source_order = strict || preview;
        let mut destinations = Vec::new();
        let mut seen = HashSet::new();
        for (event, _) in Parser::new_ext(source, Options::ENABLE_TABLES).into_offset_iter() {
            if cancel() {
                return Self(Vec::new());
            }
            if let Event::Start(Tag::Image { dest_url, .. }) = event
                && seen.len() < MAX_LOCAL_ASSET_COUNT
                && seen.insert(dest_url.to_string())
                && source_order
            {
                destinations.push(dest_url.to_string());
            }
        }
        if !source_order {
            destinations = seen.into_iter().collect();
        }
        let base = if strict {
            base.to_owned()
        } else {
            let Ok(base) = fs::canonicalize(base) else {
                return Self(Vec::new());
            };
            base
        };
        // GPUI uses a held no-follow root on Windows. Resolve in-root aliases
        // first, then reopen the canonical relative name under that handle.
        let held_root = if strict || (cfg!(windows) && preview) {
            match crate::notes_markdown::publication::PrintAssetRoot::open(&base) {
                Ok(root) => Some(root),
                Err(_) => return Self(Vec::new()),
            }
        } else {
            None
        };
        let mut total = 0usize;
        let mut assets = Vec::new();
        for destination in destinations {
            if cancel() {
                return Self(Vec::new());
            }
            if preview && !crate::notes_markdown::html::is_local_relative_destination(&destination)
            {
                continue;
            }
            if destination.contains(':') || destination.starts_with(['/', '\\']) {
                continue;
            }
            let relative = Path::new(&destination);
            if relative
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
            {
                continue;
            }
            let candidate = base.join(relative);
            let path = if strict {
                candidate
            } else {
                let Ok(path) = fs::canonicalize(candidate) else {
                    continue;
                };
                path
            };
            let Ok(within_root) = path.strip_prefix(&base) else {
                continue;
            };
            if !strict {
                let Ok(metadata) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !metadata.file_type().is_file()
                    || metadata.len() > crate::notes_markdown::MAX_LOCAL_RASTER_BYTES as u64
                {
                    continue;
                }
            }
            let remaining = MAX_LOCAL_ASSET_AGGREGATE_BYTES.saturating_sub(total);
            if remaining == 0 {
                continue;
            }
            let limit = crate::notes_markdown::MAX_LOCAL_RASTER_BYTES.min(remaining) + 1;
            let (bytes, attempted, complete) = if let Some(root) = &held_root {
                let read = root.read(within_root, limit, &mut cancel);
                (read.bytes, read.attempted, read.complete)
            } else {
                let Ok(file) = fs::File::open(&path) else {
                    continue;
                };
                let mut bytes = Vec::new();
                let result = file.take(limit as u64).read_to_end(&mut bytes);
                let len = bytes.len();
                (bytes, len, result.is_ok())
            };
            if strict {
                total = total.saturating_add(attempted.min(remaining));
            }
            if !complete
                || bytes.is_empty()
                || bytes.len() > remaining
                || bytes.len() > crate::notes_markdown::MAX_LOCAL_RASTER_BYTES
            {
                continue;
            }
            let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                crate::notes_markdown::LocalRasterFormat::Png
            } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                crate::notes_markdown::LocalRasterFormat::Jpeg
            } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                crate::notes_markdown::LocalRasterFormat::Gif
            } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
                crate::notes_markdown::LocalRasterFormat::WebP
            } else {
                continue;
            };
            if !strict {
                total = total.saturating_add(bytes.len());
            }
            assets.push(OwnedAsset {
                destination,
                bytes,
                format,
            });
        }
        Self(assets)
    }
}

impl crate::notes_markdown::LocalRasterResolver for StudioLocalAssets {
    fn resolve<'a>(
        &'a self,
        relative_destination: &str,
    ) -> Option<crate::notes_markdown::LocalRasterAsset<'a>> {
        self.0
            .iter()
            .find(|asset| asset.destination == relative_destination)
            .map(|asset| crate::notes_markdown::LocalRasterAsset {
                format: asset.format,
                bytes: &asset.bytes,
            })
    }
}
