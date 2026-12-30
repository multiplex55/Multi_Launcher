//! Typed display-only classification of direct Downloads observations.
mod store;

use crate::file_operations::ScanCancellation;
use crate::archive::{ArchiveCoverage, ArchiveProvenance};
use crate::file_transfer::{
    AdmissionError, DownloadsScan, DownloadsScanCompletion, EntryKind, EntrySnapshot,
    downloads_review_key, scan_downloads_directory,
};
use crate::platform::app_data::AppDataRoot;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub(crate) use store::{DownloadsPreferences, DownloadsStore};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Installer,
    Other,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Unknown,
    WebHost(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractionHistory {
    Full,
    Selection,
}
#[derive(Debug)]
pub struct Row {
    pub(crate) entry: EntrySnapshot,
    pub(crate) review_proof: [u8; 32],
    reviewed: bool,
    extraction: Option<ExtractionHistory>,
    pub(crate) category: Category,
    pub(crate) incomplete: bool,
    pub(crate) large: bool,
    pub(crate) older_installer: bool,
    pub(crate) suspected_same_size: bool,
    pub(crate) origin: Origin,
}
#[derive(Debug)]
pub struct Skipped {
    pub(crate) name: std::ffi::OsString,
    pub(crate) reason: AdmissionError,
}
#[derive(Debug)]
pub struct Scan {
    pub(crate) root: crate::file_transfer::ParentSnapshot,
    pub(crate) rows: Vec<Row>,
    pub(crate) skipped: Vec<Skipped>,
    pub(crate) completion: DownloadsScanCompletion,
    suggested_destination: Option<std::path::PathBuf>,
    history_error: Option<String>,
}

/// Profile locations remain available even when the selected directory cannot be scanned.
pub struct ProfileScan {
    pub proposed_root: Option<PathBuf>,
    pub suggested_destination: Option<PathBuf>,
    pub scan: anyhow::Result<Scan>,
}

/// Extract is offered only for an observed regular ZIP file.
pub fn is_zip(entry: &EntrySnapshot) -> bool {
    entry.metadata().kind == EntryKind::File && Path::new(entry.leaf().as_os_str())
        .extension().is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

impl Row {
    pub fn category(&self) -> Category { self.category }
    pub fn origin(&self) -> &Origin { &self.origin }
    pub fn reviewed(&self) -> bool { self.reviewed }
    pub fn extraction(&self) -> Option<ExtractionHistory> { self.extraction }
    pub fn incomplete(&self) -> bool { self.incomplete }
    pub fn large(&self) -> bool { self.large }
    pub fn older_installer(&self) -> bool { self.older_installer }
    pub fn suspected_same_size(&self) -> bool { self.suspected_same_size }
    /// The exact observed entry, including its held-parent lineage.
    pub fn entry(&self) -> &EntrySnapshot {
        &self.entry
    }
}

impl Skipped {
    pub fn name(&self) -> &std::ffi::OsStr {
        &self.name
    }

    pub fn reason(&self) -> &AdmissionError {
        &self.reason
    }
}

impl Scan {
    pub fn history_error(&self) -> Option<&str> {
        self.history_error.as_deref()
    }

    /// The scanner's held-directory identity and resolved root path.
    pub fn root(&self) -> &crate::file_transfer::ParentSnapshot {
        &self.root
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    pub fn completion(&self) -> &DownloadsScanCompletion {
        &self.completion
    }

    pub fn suggested_destination(&self) -> Option<&Path> {
        self.suggested_destination.as_deref()
    }
}

/// Read the canonical profile and scan on the calling thread. Call this from
/// an owned worker: preferences, Windows root lookup and scanning perform I/O.
/// An explicitly configured missing root is not replaced by the default.
pub fn scan_profile(
    profile: &AppDataRoot,
    cancellation: &ScanCancellation,
    now: SystemTime,
) -> anyhow::Result<Scan> {
    scan_profile_with_locations(profile, cancellation, now)?.scan
}

/// Read the profile once, retaining its locations alongside the scan result.
/// Call this from an owned worker because profile and directory access perform I/O.
pub fn scan_profile_with_locations(
    profile: &AppDataRoot,
    cancellation: &ScanCancellation,
    now: SystemTime,
) -> anyhow::Result<ProfileScan> {
    let store = DownloadsStore::open(profile)?;
    let preferences = store.preferences();
    let (proposed_root, result) = match proposed_root(preferences.root.as_deref()) {
        Ok(root) => {
            let result = (|| -> anyhow::Result<Scan> {
                let mut current = scan(&root, cancellation, now)?;
                let history = ArchiveProvenance::read(profile);
                for row in &mut current.rows {
                    row.reviewed = store.is_reviewed(&row.review_proof);
                    if !cancellation.is_cancelled() && let Ok(history) = &history {
                        row.extraction = history.coverage_for(row.entry()).map(|coverage| match coverage {
                            ArchiveCoverage::Full => ExtractionHistory::Full,
                            ArchiveCoverage::Selection => ExtractionHistory::Selection,
                        });
                    }
                }
                current.history_error = history.err().map(|error| error.to_string());
                current.suggested_destination = preferences.destination.clone();
                Ok(current)
            })();
            (Some(root), result)
        }
        Err(error) => (None, Err(anyhow::anyhow!("Could not resolve Windows Downloads: {error}"))),
    };
    Ok(ProfileScan {
        proposed_root,
        suggested_destination: preferences.destination,
        scan: result,
    })
}

/// Persist review marks for the exact observed entries.
pub fn set_profile_reviewed(
    profile: &AppDataRoot,
    entries: &[EntrySnapshot],
    reviewed: bool,
    cancellation: &ScanCancellation,
) -> anyhow::Result<()> {
    let mut store = DownloadsStore::open(profile)?;
    store.set_reviewed(&entries.iter().collect::<Vec<_>>(), reviewed, cancellation)
}

/// Save a suggested folder without authorizing a transfer or changing the scan root.
pub fn set_profile_destination(
    profile: &AppDataRoot,
    destination: &Path,
    cancellation: &ScanCancellation,
) -> anyhow::Result<()> {
    crate::file_transfer::inspect_parent(destination, cancellation)
        .map_err(|error| anyhow::anyhow!("Invalid Downloads destination: {error:?}"))?;
    let mut store = DownloadsStore::open(profile)?;
    let mut preferences = store.preferences();
    anyhow::ensure!(!cancellation.is_cancelled(), "Downloads destination selection cancelled.");
    preferences.destination = Some(destination.to_path_buf());
    store.set_preferences(&preferences)
}

/// Save a root selection while preserving other profile preferences.
pub fn set_profile_root(profile: &AppDataRoot, root: Option<&Path>) -> anyhow::Result<()> {
    if let Some(path) = root {
        crate::batch_rename::ExplicitDirectoryRoot::new(path.to_path_buf())
            .map_err(|error| anyhow::anyhow!("Invalid Downloads root: {error:?}"))?;
    }
    let mut store = DownloadsStore::open(profile)?;
    let mut preferences = store.preferences();
    preferences.root = root.map(Path::to_path_buf);
    store.set_preferences(&preferences)
}

/// Use the explicit preference even when that location is unavailable.
pub(crate) fn proposed_root(configured: Option<&Path>) -> std::io::Result<std::path::PathBuf> {
    match configured {
        Some(path) => Ok(path.to_path_buf()),
        None => crate::platform::downloads::downloads_known_folder(),
    }
}

pub(crate) fn scan(
    path: &Path,
    cancel: &ScanCancellation,
    now: SystemTime,
) -> Result<Scan, AdmissionError> {
    scan_downloads_directory(path, cancel).map(|raw| classify(raw, now))
}
fn classify(raw: DownloadsScan, now: SystemTime) -> Scan {
    let now_ticks = now
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_secs().checked_add(11_644_473_600))
        .and_then(|n| n.checked_mul(10_000_000))
        .and_then(|n| i64::try_from(n).ok());
    let cutoff = now_ticks.and_then(|ticks| ticks.checked_sub(30 * 24 * 60 * 60 * 10_000_000_i64));
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    for item in raw.rows {
        match item.entry {
            Err(reason) => skipped.push(Skipped {
                name: item.name,
                reason,
            }),
            Ok(entry) => {
                let name = entry.leaf().as_os_str().to_string_lossy();
                let (category, incomplete) = classify_name(&name, entry.metadata().kind);
                let meta = entry.metadata();
                let older_installer = category == Category::Installer
                    && cutoff.is_some_and(|cutoff| meta.modified > 0 && meta.modified <= cutoff);
                let large = meta.kind == EntryKind::File
                    && meta.byte_len.is_some_and(|n| n >= 100 * 1024 * 1024);
                rows.push(Row {
                    review_proof: downloads_review_key(&entry),
                    reviewed: false,
                    extraction: None,
                    entry,
                    category,
                    incomplete,
                    large,
                    older_installer,
                    suspected_same_size: false,
                    origin: item
                        .zone
                        .as_deref()
                        .map(parse_zone)
                        .unwrap_or(Origin::Unknown),
                });
            }
        }
    }
    let mut sizes = HashMap::<u64, usize>::new();
    for row in &rows {
        if row.entry.metadata().kind == EntryKind::File
            && let Some(n) = row.entry.metadata().byte_len
        {
            *sizes.entry(n).or_default() += 1;
        }
    }
    for row in &mut rows {
        row.suspected_same_size = row.entry.metadata().kind == EntryKind::File
            && row
                .entry
                .metadata()
                .byte_len
                .is_some_and(|n| sizes.get(&n).copied().unwrap_or(0) > 1);
    }
    Scan {
        root: raw.root,
        rows,
        skipped,
        completion: raw.completion,
        suggested_destination: None,
        history_error: None,
    }
}
fn classify_name(name: &str, kind: EntryKind) -> (Category, bool) {
    if kind == EntryKind::Directory {
        return (Category::Folder, false);
    }
    let lower = name.to_ascii_lowercase();
    let incomplete = [".crdownload", ".part", ".partial", ".download"]
        .iter()
        .any(|suffix| lower.ends_with(suffix));
    let ext = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
    let category = match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" => Category::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => Category::Video,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" => Category::Audio,
        "pdf" | "doc" | "docx" | "txt" | "md" | "xls" | "xlsx" | "ppt" | "pptx" => {
            Category::Document
        }
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" => Category::Archive,
        "exe" | "msi" | "msix" | "msp" => Category::Installer,
        _ => Category::Other,
    };
    (category, incomplete)
}
/// Only ZoneTransfer's single valid Internet/Restricted ZoneId and an HTTP(S)
/// HostUrl supply a hostname; no URL or referrer is retained in the model.
fn parse_zone(bytes: &[u8]) -> Origin {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Origin::Unknown;
    };
    let mut section = false;
    let mut seen_section = false;
    let mut zone = None;
    let mut host = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') {
                return Origin::Unknown;
            }
            section = line.eq_ignore_ascii_case("[ZoneTransfer]");
            if section {
                if seen_section {
                    return Origin::Unknown;
                }
                seen_section = true;
            }
            continue;
        }
        if !section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Origin::Unknown;
        };
        if key.trim().eq_ignore_ascii_case("ZoneId") {
            if zone.is_some() {
                return Origin::Unknown;
            }
            zone = value.trim().parse::<u8>().ok().filter(|n| *n <= 4);
            if zone.is_none() {
                return Origin::Unknown;
            }
        } else if key.trim().eq_ignore_ascii_case("HostUrl") {
            if host.is_some() {
                return Origin::Unknown;
            }
            let Ok(url) = url::Url::parse(value.trim()) else {
                return Origin::Unknown;
            };
            if !matches!(url.scheme(), "http" | "https") {
                return Origin::Unknown;
            }
            let Some(name) = url.host_str() else {
                return Origin::Unknown;
            };
            host = Some(name.to_owned());
        }
    }
    match (seen_section, zone, host) {
        (true, Some(3 | 4), Some(host)) => Origin::WebHost(host),
        _ => Origin::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn downloads_profile_review_marks_exact_entries_and_rejects_cancelled_updates() {
        let profile_dir = tempfile::tempdir().unwrap();
        let root_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let path = root_dir.path().join("review.txt");
        std::fs::write(&path, b"fixture").unwrap();
        set_profile_root(&profile, Some(root_dir.path())).unwrap();
        let cancel = ScanCancellation::new();
        let scan = scan_profile(&profile, &cancel, SystemTime::now()).unwrap();
        let entry = scan.rows()[0].entry().clone();
        set_profile_reviewed(&profile, std::slice::from_ref(&entry), true, &cancel).unwrap();
        assert!(scan_profile(&profile, &cancel, SystemTime::now()).unwrap().rows()[0].reviewed());
        let cancelled = ScanCancellation::new();
        cancelled.cancel();
        assert!(set_profile_reviewed(&profile, std::slice::from_ref(&entry), false, &cancelled).is_err());
        assert!(scan_profile(&profile, &cancel, SystemTime::now()).unwrap().rows()[0].reviewed());
        std::fs::write(&path, b"changed fixture contents").unwrap();
        assert!(set_profile_reviewed(&profile, std::slice::from_ref(&entry), false, &cancel).is_err());
        let changed = scan_profile(&profile, &cancel, SystemTime::now()).unwrap();
        assert!(!changed.rows()[0].reviewed());
        let entry = changed.rows()[0].entry().clone();
        set_profile_reviewed(&profile, std::slice::from_ref(&entry), true, &cancel).unwrap();
        set_profile_reviewed(&profile, &[entry], false, &cancel).unwrap();
        assert!(!scan_profile(&profile, &cancel, SystemTime::now()).unwrap().rows()[0].reviewed());
        assert_eq!(std::fs::read(path).unwrap(), b"changed fixture contents");
    }
    #[test]
    fn downloads_suggestion_preserves_root_reviews_and_rejects_invalid_or_cancelled_changes() {
        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let file = root.path().join("fixture.zip");
        std::fs::write(&file, b"fixture").unwrap();
        set_profile_root(&profile, Some(root.path())).unwrap();
        let cancel = ScanCancellation::new();
        let scan = scan_profile(&profile, &cancel, SystemTime::now()).unwrap();
        set_profile_reviewed(&profile, &[scan.rows()[0].entry().clone()], true, &cancel).unwrap();
        set_profile_destination(&profile, destination.path(), &cancel).unwrap();
        for invalid in [Path::new("relative"), file.as_path(), root.path().join("missing").as_path()] {
            assert!(set_profile_destination(&profile, invalid, &cancel).is_err());
        }
        let cancelled = ScanCancellation::new();
        cancelled.cancel();
        assert!(set_profile_destination(&profile, root.path(), &cancelled).is_err());
        let restored = scan_profile(&profile, &cancel, SystemTime::now()).unwrap();
        assert_eq!(restored.suggested_destination(), Some(destination.path()));
        assert_eq!(DownloadsStore::open(&profile).unwrap().preferences().root.as_deref(), Some(root.path()));
        assert!(restored.rows()[0].reviewed());
        assert!(std::fs::read_dir(destination.path()).unwrap().next().is_none());
        assert_eq!(std::fs::read(file).unwrap(), b"fixture");
    }

    #[test]
    fn downloads_selected_root_preserves_destination_and_rejects_relative_paths() {
        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let mut store = DownloadsStore::open(&profile).unwrap();
        store.set_preferences(&DownloadsPreferences {
            root: None,
            destination: Some(profile_dir.path().to_path_buf()),
        }).unwrap();
        set_profile_root(&profile, Some(root.path())).unwrap();
        let prefs = DownloadsStore::open(&profile).unwrap().preferences();
        assert_eq!(prefs.root.as_deref(), Some(root.path()));
        assert_eq!(prefs.destination.as_deref(), Some(profile_dir.path()));
        assert!(set_profile_root(&profile, Some(Path::new("relative"))).is_err());
        set_profile_root(&profile, None).unwrap();
        let prefs = DownloadsStore::open(&profile).unwrap().preferences();
        assert!(prefs.root.is_none());
        assert_eq!(prefs.destination.as_deref(), Some(profile_dir.path()));
    }
    #[test]
    fn downloads_read_only_profile_scan_preserves_root_snapshot_and_store() {
        let profile_dir = tempfile::tempdir().unwrap();
        let root_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let path = root_dir.path().join("fixture.zip");
        std::fs::write(&path, b"owned fixture").unwrap();
        let cancel = ScanCancellation::new();
        let mut store = DownloadsStore::open(&profile).unwrap();
        store
            .set_preferences(&DownloadsPreferences {
                root: Some(root_dir.path().to_path_buf()),
                destination: Some(profile_dir.path().to_path_buf()),
            })
            .unwrap();
        let preferences_path = profile_dir.path().join("downloads_triage.json");
        let before = std::fs::read(&preferences_path).unwrap();
        let receipt = scan_profile(&profile, &cancel, SystemTime::now()).unwrap();
        assert_eq!(receipt.completion(), &DownloadsScanCompletion::Complete);
        assert_eq!(
            std::fs::canonicalize(receipt.root().path()).unwrap(),
            std::fs::canonicalize(root_dir.path()).unwrap(),
        );
        assert_eq!(receipt.rows().len(), 1);
        let row = &receipt.rows()[0];
        assert_eq!(
            row.entry().leaf().as_os_str(),
            std::ffi::OsStr::new("fixture.zip"),
        );
        assert_eq!(row.entry().parent(), receipt.root());
        assert_eq!(row.entry().path(), receipt.root().path().join("fixture.zip"));
        assert_eq!(std::fs::read(preferences_path).unwrap(), before);
    }

    #[test]
    fn downloads_triage_history_matches_exact_snapshot_and_fails_independently() {
        let profile_dir = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        set_profile_root(&profile, Some(root.path())).unwrap();
        let path = root.path().join("fixture.zip");
        std::fs::write(&path, b"fixture").unwrap();
        let scan = || scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        let before = scan();
        let entry = before.rows()[0].entry();
        let meta = entry.metadata();
        let history = profile_dir.path().join("archive_extraction_provenance.json");
        for (coverage, expected) in [("Selection", ExtractionHistory::Selection), ("Full", ExtractionHistory::Full)] {
            let document = serde_json::json!({"version": 1, "records": [{
                "volume": entry.identity().volume_serial_number(), "identity": entry.identity().file_id(),
                "length": meta.byte_len, "created": meta.created, "modified": meta.modified,
                "changed": meta.changed, "attributes": meta.attributes,
                "coverage": coverage, "run": 1, "completed_unix": 1
            }]});
            std::fs::write(&history, document.to_string()).unwrap();
            assert_eq!(scan().rows()[0].extraction(), Some(expected));
        }
        std::fs::write(&path, b"changed fixture").unwrap();
        assert_eq!(scan().rows()[0].extraction(), None);
        std::fs::write(&history, b"{broken").unwrap();
        let current = scan();
        assert!(current.history_error().is_some());
        assert_eq!(current.rows()[0].extraction(), None);
        assert_eq!(std::fs::read(&history).unwrap(), b"{broken");
    }

    #[test]
    fn downloads_read_only_scan_fails_for_explicit_missing_or_malformed_profile() {
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let missing = profile_dir.path().join("missing");
        let mut store = DownloadsStore::open(&profile).unwrap();
        store
            .set_preferences(&DownloadsPreferences {
                root: Some(missing),
                destination: None,
            })
            .unwrap();
        assert!(scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).is_err());
        let preferences_path = profile_dir.path().join("downloads_triage.json");
        std::fs::write(&preferences_path, b"{broken").unwrap();
        assert!(scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).is_err());
        assert_eq!(std::fs::read(preferences_path).unwrap(), b"{broken");
    }

    #[test]
    fn profile_locations_survive_scan_failure_and_follow_saved_preferences() {
        let profile_dir = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_path(profile_dir.path());
        let missing = profile_dir.path().join("missing");
        let mut store = DownloadsStore::open(&profile).unwrap();
        store.set_preferences(&DownloadsPreferences {
            root: Some(missing.clone()),
            destination: Some(destination.path().to_path_buf()),
        }).unwrap();
        let preferences_path = profile_dir.path().join("downloads_triage.json");
        let before = std::fs::read(&preferences_path).unwrap();
        let cancel = ScanCancellation::new();
        let result = scan_profile_with_locations(&profile, &cancel, SystemTime::now()).unwrap();
        assert_eq!(result.proposed_root.as_deref(), Some(missing.as_path()));
        assert_eq!(result.suggested_destination.as_deref(), Some(destination.path()));
        assert!(result.scan.is_err());
        assert!(scan_profile(&profile, &cancel, SystemTime::now()).is_err());
        assert_eq!(std::fs::read(&preferences_path).unwrap(), before);
        assert!(!missing.exists());

        store.set_preferences(&DownloadsPreferences {
            root: Some(missing.clone()),
            destination: None,
        }).unwrap();
        let result = scan_profile_with_locations(&profile, &cancel, SystemTime::now()).unwrap();
        assert_eq!(result.proposed_root.as_deref(), Some(missing.as_path()));
        assert!(result.suggested_destination.is_none());
        assert!(result.scan.is_err());
    }

    #[test]
    fn downloads_triage_explicit_missing_root_does_not_fall_back() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        assert_eq!(proposed_root(Some(&missing)).unwrap(), missing);
        assert!(!missing.exists());
    }

    #[test]
    fn downloads_triage_category_and_incomplete() {
        assert_eq!(
            classify_name("SETUP.MSI", EntryKind::File),
            (Category::Installer, false)
        );
        assert_eq!(
            classify_name("image.jpg.crdownload", EntryKind::File),
            (Category::Other, true)
        );
        assert_eq!(
            classify_name("archive.zip", EntryKind::Directory),
            (Category::Folder, false)
        );
    }
    #[test]
    fn downloads_triage_zone_requires_valid_header_zone_and_http_host() {
        assert_eq!(
            parse_zone(
                b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/path?secret=1\r\n"
            ),
            Origin::WebHost("example.com".into())
        );
        for input in [
            b"ZoneId=3\nHostUrl=https://example.com".as_slice(),
            b"[ZoneTransfer]\nZoneId=3\nHostUrl=file:///tmp",
            b"[ZoneTransfer]\nZoneId=3\nZoneId=4\nHostUrl=https://example.com",
            b"[ZoneTransfer]\nZoneId=2\nHostUrl=https://example.com",
            b"\xff",
        ] {
            assert_eq!(parse_zone(input), Origin::Unknown);
        }
    }
}
