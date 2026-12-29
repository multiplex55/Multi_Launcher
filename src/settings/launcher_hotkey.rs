//! Sparse compare-and-swap for the launcher hotkey and its exact raw leaf.
use super::*;
use std::io::Write;

#[path = "main_route.rs"]
mod main_route;
pub use main_route::{MainRouteEdit, MainRouteSnapshot, PreparedMainPlayback};
pub(crate) use main_route::PreparedMainRoute;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LauncherHotkeySnapshot {
    pub value: Option<String>,
    raw: Option<String>,
    positional: bool,
}

enum RawDocument {
    Object(RawSettingsObject),
    Positional(Vec<Box<serde_json::value::RawValue>>),
}

/// Optional process shortcuts edited independently of the launcher trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockShortcut {
    Quit,
    QuickHelp,
    RecordingStop,
}

impl StockShortcut {
    pub fn key(self) -> &'static str {
        match self {
            Self::Quit => "quit_hotkey",
            Self::QuickHelp => "help_hotkey",
            Self::RecordingStop => "recording_stop_hotkey",
        }
    }

    pub fn value(self, settings: &Settings) -> &Option<String> {
        match self {
            Self::Quit => &settings.quit_hotkey,
            Self::QuickHelp => &settings.help_hotkey,
            Self::RecordingStop => &settings.recording_stop_hotkey,
        }
    }

    pub fn apply(self, settings: &mut Settings, value: Option<String>) {
        *match self {
            Self::Quit => &mut settings.quit_hotkey,
            Self::QuickHelp => &mut settings.help_hotkey,
            Self::RecordingStop => &mut settings.recording_stop_hotkey,
        } = value;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockShortcutSnapshot {
    pub shortcut: StockShortcut,
    pub value: Option<String>,
    raw: Option<String>,
    positional_len: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutEditSnapshot {
    Launcher(LauncherHotkeySnapshot),
    Stock(StockShortcutSnapshot),
}

impl ShortcutEditSnapshot {
    /// A checked mixed save may extend a legacy array to reach this shortcut
    /// or another edited field. Keep exact equality for baseline and rollback.
    pub fn matches_written_shortcut(&self, written: &Self) -> bool {
        match (self, written) {
            (Self::Stock(expected), Self::Stock(actual)) => {
                expected.shortcut == actual.shortcut
                    && expected.value == actual.value
                    && expected.raw == actual.raw
                    && match (expected.positional_len, actual.positional_len) {
                        (None, None) => true,
                        (Some(before), Some(after)) => after >= before,
                        _ => false,
                    }
            }
            _ => self == written,
        }
    }

    pub fn value(&self) -> &Option<String> {
        match self {
            Self::Launcher(snapshot) => &snapshot.value,
            Self::Stock(snapshot) => &snapshot.value,
        }
    }
}

impl StockShortcutSnapshot {
    pub fn replacement(&self, value: Option<String>) -> anyhow::Result<Self> {
        let mut next = self.clone();
        if value != self.value {
            next.raw = Some(serde_json::to_string(&value)?);
        }
        next.value = value;
        Ok(next)
    }
}

fn stock_snapshot(settings: &Settings, document: &RawDocument, shortcut: StockShortcut)
    -> anyhow::Result<StockShortcutSnapshot>
{
    let (raw, positional_len) = match document {
        RawDocument::Object(root) => (root.get(shortcut.key()), None),
        RawDocument::Positional(values) => {
            let fields = super::omni_preferences::ordered_fields(settings)?;
            let index = fields.iter().position(|(key, _)| key == shortcut.key())
                .context("missing shortcut position")?;
            (values.get(index), Some(values.len()))
        }
    };
    Ok(StockShortcutSnapshot {
        shortcut, value: shortcut.value(settings).clone(),
        raw: raw.map(|raw| raw.get().to_owned()), positional_len,
    })
}

impl Settings {
    /// Read the launcher, quit, help and recording rows from one document.
    /// Each row retains its own exact leaf for the existing checked save.
    pub fn shortcut_edit_snapshots(path: impl AsRef<Path>) -> anyhow::Result<[ShortcutEditSnapshot; 4]> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        let document = playback_document(bytes.as_deref())?;
        let stock = |shortcut| stock_snapshot(&settings, &document, shortcut).map(ShortcutEditSnapshot::Stock);
        Ok([
            ShortcutEditSnapshot::Launcher(launcher_snapshot(&settings, &document)),
            stock(StockShortcut::Quit)?,
            stock(StockShortcut::QuickHelp)?,
            stock(StockShortcut::RecordingStop)?,
        ])
    }

    pub fn stock_shortcut_snapshot(path: impl AsRef<Path>, shortcut: StockShortcut)
        -> anyhow::Result<StockShortcutSnapshot>
    {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        stock_snapshot(&settings, &playback_document(bytes.as_deref())?, shortcut)
    }

    pub fn with_exact_stock_shortcut<T>(
        path: impl AsRef<Path>, expected: &StockShortcutSnapshot,
        claim: impl FnOnce() -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        anyhow::ensure!(stock_snapshot(&settings, &playback_document(bytes.as_deref())?, expected.shortcut)? == *expected,
            "Saved shortcut changed.");
        claim()
    }

    pub fn compare_exchange_stock_shortcut(
        path: impl AsRef<Path>, expected: &StockShortcutSnapshot, replacement: &StockShortcutSnapshot,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<(StockShortcutSnapshot, Settings)> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        let mut document = playback_document(bytes.as_deref())?;
        anyhow::ensure!(expected.shortcut == replacement.shortcut
            && expected.positional_len.is_some() == replacement.positional_len.is_some()
            && stock_snapshot(&settings, &document, expected.shortcut)? == *expected,
            "Saved shortcut changed.");
        let key = expected.shortcut.key();
        match &mut document {
            RawDocument::Object(root) => {
                if let Some(raw) = &replacement.raw {
                    root.insert(key.into(), serde_json::value::RawValue::from_string(raw.clone())?);
                } else { root.remove(key); }
            }
            RawDocument::Positional(values) => {
                let fields = super::omni_preferences::ordered_fields(&settings)?;
                let index = fields.iter().position(|(name, _)| name == key).context("missing shortcut position")?;
                if let Some(raw) = &replacement.raw {
                    while values.len() <= index { values.push(fields[values.len()].1.clone()); }
                    values[index] = serde_json::value::RawValue::from_string(raw.clone())?;
                }
                if let Some(len) = replacement.positional_len.filter(|len| *len < expected.positional_len.unwrap_or(0)) {
                    let defaults = super::omni_preferences::ordered_fields(&Settings::default())?;
                    for (position, raw) in values.iter().enumerate().skip(len) {
                        if position != index {
                            anyhow::ensure!(raw.get() == defaults[position].1.get(), "Positional Settings changed after save.");
                        }
                    }
                    values.truncate(len);
                }
            }
        }
        let candidate = match &document {
            RawDocument::Object(root) => serde_json::to_vec(root)?,
            RawDocument::Positional(values) => serde_json::to_vec(values)?,
        };
        let settings = parse_effective_settings(path, &candidate)?;
        let committed = stock_snapshot(&settings, &document, expected.shortcut)?;
        anyhow::ensure!(committed.value == replacement.value && committed.raw == replacement.raw,
            "Invalid shortcut replacement.");
        write_if_current(path, &bytes, &candidate, current, "Settings changed or shortcut save was cancelled.")?;
        Ok((committed, settings))
    }
}

const JUMP_KEYS: [&str; 3] = [
    "experimental_jump_mode_enabled",
    "jump_mode_activation_chord",
    "jump_mode_hint_alphabet",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpPreferencesSnapshot {
    pub values: JumpPreferences,
    raw: [Option<String>; 3],
    positional_len: Option<usize>,
}

impl JumpPreferencesSnapshot {
    pub fn replacement(&self, values: JumpPreferences) -> anyhow::Result<Self> {
        let mut next = self.clone();
        if values.enabled != self.values.enabled {
            next.raw[0] = Some(serde_json::to_string(&values.enabled)?);
        }
        if values.chord != self.values.chord {
            next.raw[1] = Some(serde_json::to_string(&values.chord)?);
        }
        if values.alphabet != self.values.alphabet {
            next.raw[2] = Some(serde_json::to_string(&values.alphabet)?);
        }
        next.values = values;
        Ok(next)
    }
}

fn jump_snapshot(settings: &Settings, document: &RawDocument) -> anyhow::Result<JumpPreferencesSnapshot> {
    let (raw, positional_len) = match document {
        RawDocument::Object(members) => (
            JUMP_KEYS.map(|key| members.get(key).map(|raw| raw.get().to_owned())), None,
        ),
        RawDocument::Positional(values) => {
            let fields = super::omni_preferences::ordered_fields(settings)?;
            let mut raw = [None, None, None];
            for (slot, key) in JUMP_KEYS.into_iter().enumerate() {
                let index = fields.iter().position(|(name, _)| name == key)
                    .context("missing Jump preference position")?;
                raw[slot] = values.get(index).map(|raw| raw.get().to_owned());
            }
            (raw, Some(values.len()))
        }
    };
    Ok(JumpPreferencesSnapshot { values: JumpPreferences::from_settings(settings), raw, positional_len })
}

impl Settings {
    pub fn jump_preferences_snapshot(path: impl AsRef<Path>) -> anyhow::Result<JumpPreferencesSnapshot> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        jump_snapshot(&settings, &playback_document(bytes.as_deref())?)
    }

    pub(crate) fn compare_exchange_jump_preferences(
        path: impl AsRef<Path>, expected: &JumpPreferencesSnapshot, replacement: &JumpPreferencesSnapshot,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<(JumpPreferencesSnapshot, Settings)> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        let mut document = playback_document(bytes.as_deref())?;
        anyhow::ensure!(jump_snapshot(&settings, &document)? == *expected, "Jump preferences changed on disk.");
        anyhow::ensure!(expected.positional_len.is_some() == replacement.positional_len.is_some(),
            "Jump Settings representation changed.");
        let candidate = match &mut document {
            RawDocument::Object(members) => {
                for (key, raw) in JUMP_KEYS.into_iter().zip(&replacement.raw) {
                    if let Some(raw) = raw {
                        members.insert(key.into(), serde_json::value::RawValue::from_string(raw.clone())?);
                    } else {
                        members.remove(key);
                    }
                }
                serde_json::to_vec(members)?
            }
            RawDocument::Positional(values) => {
                let fields = super::omni_preferences::ordered_fields(&settings)?;
                for (key, raw) in JUMP_KEYS.into_iter().zip(&replacement.raw) {
                    let index = fields.iter().position(|(name, _)| name == key)
                        .context("missing Jump preference position")?;
                    if let Some(raw) = raw {
                        while values.len() <= index { values.push(fields[values.len()].1.clone()); }
                        values[index] = serde_json::value::RawValue::from_string(raw.clone())?;
                    }
                }
                if let Some(len) = replacement.positional_len.filter(|len| *len < expected.positional_len.unwrap_or(0)) {
                    // Only remove the suffix supplied by this transaction.
                    let defaults = super::omni_preferences::ordered_fields(&Settings::default())?;
                    for (index, raw) in values.iter().enumerate().skip(len) {
                        if !JUMP_KEYS.iter().any(|key| fields[index].0 == *key) {
                            anyhow::ensure!(raw.get() == defaults[index].1.get(), "Positional Settings changed after save.");
                        }
                    }
                    values.truncate(len);
                }
                serde_json::to_vec(values)?
            }
        };
        let settings = parse_effective_settings(path, &candidate)?;
        let committed = jump_snapshot(&settings, &document)?;
        anyhow::ensure!(committed.values == replacement.values, "Invalid Jump preferences replacement.");
        write_if_current(path, &bytes, &candidate, current, "Settings changed or Jump preference save was cancelled.")?;
        Ok((committed, settings))
    }
}

const PLAYBACK_CHORD_KEYS: [&str; 2] = ["next_hotkey", "cancel_hotkey"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackChordSnapshot {
    pub chords: [Option<String>; 2],
    raw: [Option<String>; 2],
    positional: bool,
}

impl PlaybackChordSnapshot {
    pub fn replacement(&self, chords: [Option<String>; 2]) -> anyhow::Result<Self> {
        let mut raw = self.raw.clone();
        for index in 0..raw.len() {
            if chords[index] != self.chords[index] {
                raw[index] = Some(serde_json::to_string(&chords[index])?);
            }
        }
        Ok(Self { chords, raw, positional: self.positional })
    }
}

fn playback_members(parent: Option<&serde_json::value::RawValue>) -> anyhow::Result<RawSettingsObject> {
    parent.map(|raw| super::omni_preferences::unique_object(raw.get())).transpose().map(Option::unwrap_or_default)
}

fn playback_document(bytes: Option<&[u8]>) -> anyhow::Result<RawDocument> {
    match bytes {
        Some(bytes) if bytes.iter().copied().find(|byte| !byte.is_ascii_whitespace()) == Some(b'{') => {
            Ok(RawDocument::Object(super::omni_preferences::unique_object(std::str::from_utf8(bytes)?)?))
        }
        _ => root(bytes),
    }
}

fn playback_snapshot(settings: &Settings, document: &RawDocument) -> anyhow::Result<PlaybackChordSnapshot> {
    let members = match document {
        RawDocument::Object(root) => playback_members(root.get("paste_sequence").map(Box::as_ref))?,
        RawDocument::Positional(values) => {
            let fields = super::omni_preferences::ordered_fields(settings)?;
            let index = fields.iter().position(|(name, _)| name == "paste_sequence")
                .context("missing playback settings position")?;
            playback_members(values.get(index).map(Box::as_ref))?
        }
    };
    Ok(PlaybackChordSnapshot {
        chords: [settings.paste_sequence.next_hotkey.clone(), settings.paste_sequence.cancel_hotkey.clone()],
        raw: PLAYBACK_CHORD_KEYS.map(|key| members.get(key).map(|value| value.get().to_owned())),
        positional: matches!(document, RawDocument::Positional(_)),
    })
}

fn patch_playback_members(mut members: RawSettingsObject, snapshot: &PlaybackChordSnapshot) -> anyhow::Result<RawSettingsObject> {
    for (key, raw) in PLAYBACK_CHORD_KEYS.into_iter().zip(&snapshot.raw) {
        if let Some(raw) = raw {
            members.insert(key.into(), serde_json::value::RawValue::from_string(raw.clone())?);
        } else {
            members.remove(key);
        }
    }
    Ok(members)
}

impl Settings {
    pub fn read_current_with_actions_options(path: impl AsRef<Path>)
        -> anyhow::Result<(Settings, Result<PlaybackChordSnapshot, String>, Option<crate::plugins::note::NoteExternalOpen>)>
    {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let raw = bytes.as_deref().unwrap_or_default();
        let settings = parse_effective_settings(path, raw)?;
        let chords = playback_document(bytes.as_deref())
            .and_then(|document| playback_snapshot(&settings, &document))
            .map_err(|error| error.to_string());
        let external_open = super::scoped_preferences::note_external_open_from_raw(&settings, raw);
        Ok((settings, chords, external_open))
    }

    pub fn read_current_with_playback_chords(path: impl AsRef<Path>)
        -> anyhow::Result<(Settings, Result<PlaybackChordSnapshot, String>)>
    {
        let (settings, chords, _) = Self::read_current_with_actions_options(path)?;
        Ok((settings, chords))
    }

    pub fn playback_chord_snapshot(path: impl AsRef<Path>) -> anyhow::Result<PlaybackChordSnapshot> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        playback_snapshot(&settings, &playback_document(bytes.as_deref())?)
    }

    pub fn with_exact_playback_chords<T>(
        path: impl AsRef<Path>, expected: &PlaybackChordSnapshot,
        claim: impl FnOnce(&Settings) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        anyhow::ensure!(playback_snapshot(&settings, &playback_document(bytes.as_deref())?)? == *expected,
            "Playback shortcuts changed on disk.");
        claim(&settings)
    }

    /// Mutate only the two raw playback chord leaves under the Settings lock.
    /// The caller validates the full typed candidate before the atomic write.
    pub fn compare_exchange_playback_chords(
        path: impl AsRef<Path>, expected: &PlaybackChordSnapshot, replacement: &PlaybackChordSnapshot,
        validate: impl FnOnce(&Settings) -> anyhow::Result<()>, current: impl Fn() -> bool,
    ) -> anyhow::Result<(PlaybackChordSnapshot, Settings)> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let settings = parse_effective_settings(path, bytes.as_deref().unwrap_or_default())?;
        let mut document = playback_document(bytes.as_deref())?;
        anyhow::ensure!(playback_snapshot(&settings, &document)? == *expected, "Playback shortcuts changed on disk.");
        anyhow::ensure!(expected.positional == replacement.positional, "Playback Settings representation changed.");
        patch_playback_document(&settings, &mut document, replacement)?;
        let candidate = document.bytes()?;
        let settings = parse_effective_settings(path, &candidate)?;
        let committed = playback_snapshot(&settings, &document)?;
        anyhow::ensure!(committed == *replacement, "Invalid playback shortcut replacement.");
        validate(&settings)?;
        write_if_current(path, &bytes, &candidate, current, "Settings changed or playback shortcut save was cancelled.")?;
        Ok((committed, settings))
    }
}

impl RawDocument {
    fn bytes(&self) -> serde_json::Result<Vec<u8>> {
        match self {
            Self::Object(root) => serde_json::to_vec(root),
            Self::Positional(values) => serde_json::to_vec(values),
        }
    }
}

fn patch_playback_document(
    settings: &Settings, document: &mut RawDocument, replacement: &PlaybackChordSnapshot,
) -> anyhow::Result<()> {
    match document {
        RawDocument::Object(root) => {
            let members = patch_playback_members(playback_members(root.get("paste_sequence").map(Box::as_ref))?, replacement)?;
            if members.is_empty() { root.remove("paste_sequence"); }
            else { root.insert("paste_sequence".into(), serde_json::value::to_raw_value(&members)?); }
        }
        RawDocument::Positional(values) => {
            let fields = super::omni_preferences::ordered_fields(settings)?;
            let index = fields.iter().position(|(name, _)| name == "paste_sequence")
                .context("missing playback settings position")?;
            let members = patch_playback_members(playback_members(values.get(index).map(Box::as_ref))?, replacement)?;
            while values.len() <= index { values.push(fields[values.len()].1.clone()); }
            values[index] = serde_json::value::to_raw_value(&members)?;
        }
    }
    Ok(())
}

pub(super) fn source(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn root(bytes: Option<&[u8]>) -> anyhow::Result<RawDocument> {
    match bytes {
        None => Ok(RawDocument::Object(RawSettingsObject::new())),
        Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => {
            Ok(RawDocument::Object(RawSettingsObject::new()))
        }
        Some(bytes)
            if bytes
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace())
                == Some(b'[') =>
        {
            Ok(RawDocument::Positional(serde_json::from_slice(bytes)?))
        }
        Some(bytes) => Ok(RawDocument::Object(serde_json::from_slice(bytes)?)),
    }
}

fn snapshot(
    path: &Path,
    bytes: Option<&[u8]>,
    root: &RawDocument,
) -> anyhow::Result<LauncherHotkeySnapshot> {
    let settings = parse_effective_settings(path, bytes.unwrap_or_default())?;
    Ok(launcher_snapshot(&settings, root))
}

fn launcher_snapshot(settings: &Settings, root: &RawDocument) -> LauncherHotkeySnapshot {
    LauncherHotkeySnapshot {
        value: settings.hotkey.clone(),
        raw: match root {
            RawDocument::Object(root) => root.get("hotkey"),
            RawDocument::Positional(root) => root.first(),
        }
        .map(|raw| raw.get().to_owned()),
        positional: matches!(root, RawDocument::Positional(_)),
    }
}

impl Settings {
    pub fn with_exact_launcher_hotkey_snapshot<T>(
        path: impl AsRef<Path>,
        expected: &LauncherHotkeySnapshot,
        claim: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path).map_err(|error| error.to_string())?;
        let root = root(bytes.as_deref()).map_err(|error| error.to_string())?;
        let observed =
            snapshot(path, bytes.as_deref(), &root).map_err(|error| error.to_string())?;
        if observed != *expected {
            return Err("The saved launcher hotkey differs from the known prior value.".into());
        }
        claim()
    }
    pub fn launcher_hotkey_snapshot(
        path: impl AsRef<Path>,
    ) -> anyhow::Result<LauncherHotkeySnapshot> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let root = root(bytes.as_deref())?;
        snapshot(path, bytes.as_deref(), &root)
    }

    /// Writes only `hotkey`, or restores an earlier exact leaf, if its current
    /// value and presence still match the caller's acknowledged snapshot.
    pub fn compare_exchange_launcher_hotkey(
        path: impl AsRef<Path>,
        expected: &LauncherHotkeySnapshot,
        replacement: &LauncherHotkeySnapshot,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<(LauncherHotkeySnapshot, Settings)> {
        let path = path.as_ref();
        let _transaction = transaction_guard();
        let bytes = source(path)?;
        let mut root = root(bytes.as_deref())?;
        anyhow::ensure!(
            snapshot(path, bytes.as_deref(), &root)? == *expected,
            "launcher hotkey changed on disk"
        );
        anyhow::ensure!(
            expected.positional == replacement.positional,
            "launcher settings representation changed"
        );
        match &mut root {
            RawDocument::Object(root) => {
                if let Some(raw) = &replacement.raw {
                    root.insert(
                        "hotkey".into(),
                        serde_json::value::RawValue::from_string(raw.clone())?,
                    );
                } else {
                    root.remove("hotkey");
                }
            }
            RawDocument::Positional(root) => {
                let raw = replacement.raw.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("positional launcher hotkey cannot be missing")
                })?;
                let first = root.first_mut().ok_or_else(|| {
                    anyhow::anyhow!("positional settings are missing the launcher hotkey")
                })?;
                *first = serde_json::value::RawValue::from_string(raw.clone())?;
            }
        }
        let candidate = match &root {
            RawDocument::Object(root) => serde_json::to_vec_pretty(root)?,
            RawDocument::Positional(root) => serde_json::to_vec_pretty(root)?,
        };
        let committed = snapshot(path, Some(&candidate), &root)?;
        anyhow::ensure!(
            committed == *replacement,
            "invalid launcher hotkey replacement"
        );
        let settings = parse_effective_settings(path, &candidate)?;
        write_if_current(path, &bytes, &candidate, current, "settings changed or launcher hotkey save was cancelled")?;
        Ok((committed, settings))
    }
}

fn write_if_current(
    path: &Path, bytes: &Option<Vec<u8>>, candidate: &[u8], current: impl Fn() -> bool, refusal: &str,
) -> anyhow::Result<()> {
    let admissible = || current() && source(path).ok().as_ref() == Some(bytes);
    if bytes.is_some() {
        crate::common::atomic_file::save_atomic_if(path, candidate, admissible)?;
    } else {
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(candidate)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        anyhow::ensure!(admissible(), "{refusal}");
        staged.persist_noclobber(path).map_err(|error| error.error)?;
    }
    Ok(())
}

impl LauncherHotkeySnapshot {
    pub fn replacement(&self, value: Option<String>) -> anyhow::Result<Self> {
        let raw = Some(serde_json::to_string(&value)?);
        Ok(Self {
            value,
            raw,
            positional: self.positional,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_rows_keep_individual_raw_baselines_for_object_and_positional_documents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.hotkey = Some("F2".into());
        settings.quit_hotkey = Some("Ctrl+F9".into());
        settings.help_hotkey = None;
        settings.recording_stop_hotkey = Some("F11".into());
        for bytes in [
            br#"{"hotkey":"\u00462","quit_hotkey":"Ctrl+\u00469","help_hotkey":null,"recording_stop_hotkey":"F11","opaque":true}"#.to_vec(),
            legacy_positional_settings(&settings),
        ] {
            std::fs::write(&path, &bytes).unwrap();
            let rows = Settings::shortcut_edit_snapshots(&path).unwrap();
            assert_eq!(rows[0], ShortcutEditSnapshot::Launcher(Settings::launcher_hotkey_snapshot(&path).unwrap()));
            for (index, shortcut) in [StockShortcut::Quit, StockShortcut::QuickHelp, StockShortcut::RecordingStop].into_iter().enumerate() {
                assert_eq!(rows[index + 1], ShortcutEditSnapshot::Stock(Settings::stock_shortcut_snapshot(&path, shortcut).unwrap()));
            }
            assert_eq!(rows.each_ref().map(|row| row.value().as_deref()), [Some("F2"), Some("Ctrl+F9"), None, Some("F11")]);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn settings_footer_route_stock_receipt_allows_only_positional_growth() {
        let expected = ShortcutEditSnapshot::Stock(StockShortcutSnapshot {
            shortcut: StockShortcut::QuickHelp,
            value: Some("F9".into()),
            raw: Some(r#""F9""#.into()),
            positional_len: Some(3),
        });
        let ShortcutEditSnapshot::Stock(mut row) = expected.clone() else { unreachable!() };
        row.positional_len = Some(50);
        let matches = |row| expected.matches_written_shortcut(&ShortcutEditSnapshot::Stock(row));
        assert!(matches(row.clone()));
        assert!(!matches(StockShortcutSnapshot { positional_len: Some(2), ..row.clone() }));
        assert!(!matches(StockShortcutSnapshot { positional_len: None, ..row.clone() }));
        assert!(!matches(StockShortcutSnapshot { shortcut: StockShortcut::Quit, ..row.clone() }));
        assert!(!matches(StockShortcutSnapshot { value: None, ..row.clone() }));
        assert!(!matches(StockShortcutSnapshot { raw: Some(r#""\u00469""#.into()), ..row }));
    }

    #[test]
    fn stock_shortcut_cas_preserves_raw_siblings_and_refuses_conflicting_rollback() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = r#"{"quit_hotkey":"Ctrl+\u00469","help_hotkey":null,"opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let prior = Settings::stock_shortcut_snapshot(&path, StockShortcut::Quit).unwrap();
        let replacement = prior.replacement(Some("Ctrl+F10".into())).unwrap();
        let (written, _) = Settings::compare_exchange_stock_shortcut(&path, &prior, &replacement, || true).unwrap();
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("123456789012345678901"));
        std::fs::write(&path, contents.replace("Ctrl+F10", "Ctrl+F11")).unwrap();
        assert!(Settings::compare_exchange_stock_shortcut(&path, &written, &prior, || true).is_err());
        assert!(std::fs::read_to_string(&path).unwrap().contains("Ctrl+F11"));
        std::fs::write(&path, contents).unwrap();
        Settings::compare_exchange_stock_shortcut(&path, &written, &prior, || true).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains(r"Ctrl+\u00469"));
    }

    #[test]
    fn stock_shortcut_disable_preserves_missing_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, r#"{"opaque":true}"#).unwrap();
        let prior = Settings::stock_shortcut_snapshot(&path, StockShortcut::QuickHelp).unwrap();
        let disabled = prior.replacement(None).unwrap();
        let (written, settings) = Settings::compare_exchange_stock_shortcut(&path, &prior, &disabled, || true).unwrap();
        assert!(settings.help_hotkey.is_none());
        Settings::compare_exchange_stock_shortcut(&path, &written, &prior, || true).unwrap();
        assert_eq!(Settings::stock_shortcut_snapshot(&path, StockShortcut::QuickHelp).unwrap(), prior);
    }
    #[test]
    fn jump_preferences_cas_preserves_opaque_siblings_and_checks_all_raw_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{"jump_mode_hint_alphabet":"\u0041sdf","opaque":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let before = Settings::jump_preferences_snapshot(&path).unwrap();
        let desired = JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap();
        let replacement = before.replacement(desired.clone()).unwrap();
        std::fs::write(&path, original.replace(r"\u0041sdf", "ASDF")).unwrap();
        assert!(Settings::compare_exchange_jump_preferences(&path, &before, &replacement, || panic!("stale edit committed")).is_err());
        std::fs::write(&path, original.replace("opaque", "new_sibling")).unwrap();
        let (written, _) = Settings::compare_exchange_jump_preferences(&path, &before, &replacement, || true).unwrap();
        assert_eq!(written.values, desired);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains(r#""jump_mode_hint_alphabet":"\u0041sdf""#));
        assert!(raw.contains(r#""new_sibling":123456789012345678901"#));
        assert!(Settings::compare_exchange_jump_preferences(&path, &written, &before, || false).is_err());
        Settings::compare_exchange_jump_preferences(&path, &written, &before, || true).unwrap();
        assert_eq!(Settings::jump_preferences_snapshot(&path).unwrap(), before);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
    }

    #[test]
    fn jump_preferences_preserve_positional_settings_across_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let bytes = legacy_positional_settings(&settings);
        std::fs::write(&path, &bytes).unwrap();
        let before = Settings::jump_preferences_snapshot(&path).unwrap();
        let replacement = before.replacement(JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap()).unwrap();
        let (written, _) = Settings::compare_exchange_jump_preferences(&path, &before, &replacement, || true).unwrap();
        assert_eq!(written.values, replacement.values);
        Settings::compare_exchange_jump_preferences(&path, &written, &before, || true).unwrap();
        let restored = std::fs::read(&path).unwrap();
        let raw = |bytes: &[u8]| serde_json::from_slice::<Vec<Box<serde_json::value::RawValue>>>(bytes)
            .unwrap().into_iter().map(|raw| raw.get().to_owned()).collect::<Vec<_>>();
        assert_eq!(raw(&restored), raw(&bytes));
    }

    #[test]
    fn actions_preferences_read_retains_typed_values_if_chord_object_is_ambiguous() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"enable_toasts":false,"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null,"opaque":1,"opaque":2}}"#).unwrap();
        let (settings, chords) = Settings::read_current_with_playback_chords(path).unwrap();
        assert!(!settings.enable_toasts);
        assert!(chords.is_err());
    }
    #[test]
    fn playback_chords_cas_restores_exact_raw_leaves_and_refuses_same_value_raw_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"paste_sequence":{"next_hotkey":"\u004613","cancel_hotkey":null,"escape_cancel_enabled":false,"opaque":123456789012345678901},"unrelated":[1,2]}"#;
        std::fs::write(&path, original).unwrap();
        let prior = Settings::playback_chord_snapshot(&path).unwrap();
        assert_eq!(prior.chords, [Some("F13".into()), None]);
        let replacement = prior.replacement([None, Some("F14".into())]).unwrap();
        let (written, _) = Settings::compare_exchange_playback_chords(&path, &prior, &replacement, |_| Ok(()), || true).unwrap();
        Settings::compare_exchange_playback_chords(&path, &written, &prior, |_| Ok(()), || true).unwrap();
        let restored = std::fs::read_to_string(&path).unwrap();
        assert!(restored.contains(r#""next_hotkey":"\u004613""#));
        assert!(restored.contains("123456789012345678901"));
        assert!(restored.contains(r#""escape_cancel_enabled":false"#));
        std::fs::write(&path, restored.replace(r"\u004613", "F13")).unwrap();
        assert!(Settings::compare_exchange_playback_chords(&path, &prior, &replacement, |_| panic!("stale raw leaf cannot validate"), || true).is_err());
    }

    #[test]
    fn launcher_hotkey_cas_preserves_opaque_siblings_and_missing_leaf_on_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"opaque":{"large":123456789012345678901},"other":"keep"}"#;
        std::fs::write(&path, original).unwrap();
        let before = Settings::launcher_hotkey_snapshot(&path).unwrap();
        assert!(Settings::with_exact_launcher_hotkey_snapshot(&path, &before, || Ok(())).is_ok());
        let desired = before.replacement(Some("Ctrl+F8".into())).unwrap();
        let (written, _) =
            Settings::compare_exchange_launcher_hotkey(&path, &before, &desired, || true).unwrap();
        assert!(
            Settings::with_exact_launcher_hotkey_snapshot(
                &path,
                &before,
                || -> Result<(), String> { panic!("stale claim ran") }
            )
            .is_err()
        );
        let RawDocument::Object(raw) = root(Some(&std::fs::read(&path).unwrap())).unwrap() else {
            panic!("expected object")
        };
        assert_eq!(raw["opaque"].get(), "{\"large\":123456789012345678901}");
        assert!(
            Settings::compare_exchange_launcher_hotkey(&path, &before, &desired, || true).is_err()
        );
        assert!(
            Settings::compare_exchange_launcher_hotkey(&path, &written, &before, || false).is_err()
        );
        Settings::compare_exchange_launcher_hotkey(&path, &written, &before, || true).unwrap();
        let RawDocument::Object(after) = root(Some(&std::fs::read(&path).unwrap())).unwrap() else {
            panic!("expected object")
        };
        assert!(!after.contains_key("hotkey"));
        assert_eq!(after["opaque"].get(), "{\"large\":123456789012345678901}");
    }

    #[test]
    fn launcher_hotkey_cas_preserves_legacy_positional_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let bytes = legacy_positional_settings(&settings);
        std::fs::write(&path, &bytes).unwrap();
        let before = Settings::launcher_hotkey_snapshot(&path).unwrap();
        let replacement = before.replacement(Some("Ctrl+F8".into())).unwrap();
        let (written, _) =
            Settings::compare_exchange_launcher_hotkey(&path, &before, &replacement, || true)
                .unwrap();
        let original: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&bytes).unwrap();
        let changed: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(original.len(), changed.len());
        assert!(
            original
                .iter()
                .skip(1)
                .zip(changed.iter().skip(1))
                .all(|(a, b)| a.get() == b.get())
        );
        Settings::compare_exchange_launcher_hotkey(&path, &written, &before, || true).unwrap();
        assert_eq!(Settings::launcher_hotkey_snapshot(&path).unwrap(), before);
    }
}
