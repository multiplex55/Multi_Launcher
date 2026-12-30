//! Prepare one listener edit and the rest of the Settings draft without
//! holding the Settings transaction while awaiting listener admission.
use super::super::scoped_preferences::{PreferenceScope, screenshot_snapshot_from_bytes};
use super::*;
use crate::plugins::omni_search::OmniSearchSettings;
use crate::plugins::screenshot::ScreenshotPluginSettings;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MainRouteEdit {
    Shortcut(ShortcutEditSnapshot, Option<String>),
    Jump(JumpPreferencesSnapshot, JumpPreferences),
    ShortcutAndJump {
        shortcut: (ShortcutEditSnapshot, Option<String>),
        jump: (JumpPreferencesSnapshot, JumpPreferences),
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MainRouteSnapshot {
    Shortcut(ShortcutEditSnapshot),
    Jump(JumpPreferencesSnapshot),
    ShortcutAndJump(ShortcutEditSnapshot, JumpPreferencesSnapshot),
}

pub(crate) struct PreparedMainRoute {
    pub(crate) settings: Settings,
    pub(crate) route: MainRouteSnapshot,
    pub(crate) preferences: MainPreferencesAcknowledgement,
    file: PreparedFile,
}

/// One effective Settings candidate, retained across playback observer settlement.
pub struct PreparedMainPlayback {
    settings: Settings,
    chords: PlaybackChordSnapshot,
    preferences: MainPreferencesAcknowledgement,
    file: PreparedFile,
}

struct PreparedFile {
    path: PathBuf,
    original: Vec<u8>,
    candidate: Vec<u8>,
}

impl ShortcutEditSnapshot {
    fn observed(&self, settings: &Settings, document: &RawDocument) -> anyhow::Result<Self> {
        Ok(match self {
            Self::Launcher(_) => Self::Launcher(launcher_snapshot(settings, document)),
            Self::Stock(before) => {
                Self::Stock(stock_snapshot(settings, document, before.shortcut)?)
            }
        })
    }
}

impl MainRouteEdit {
    fn shortcut(&self) -> Option<(&ShortcutEditSnapshot, &Option<String>)> {
        match self {
            Self::Shortcut(before, after) | Self::ShortcutAndJump { shortcut: (before, after), .. } => Some((before, after)),
            Self::Jump(..) => None,
        }
    }

    fn jump(&self) -> Option<(&JumpPreferencesSnapshot, &JumpPreferences)> {
        match self {
            Self::Jump(before, after) | Self::ShortcutAndJump { jump: (before, after), .. } => Some((before, after)),
            Self::Shortcut(..) => None,
        }
    }

    fn validate_baseline(&self, settings: &Settings, document: &RawDocument) -> anyhow::Result<()> {
        if let Some((before, desired)) = self.shortcut() {
            anyhow::ensure!(before.value() != desired, "No shortcut change to prepare.");
            anyhow::ensure!(
                before.observed(settings, document)? == *before,
                "Shortcut changed since opening Settings."
            );
        }
        if let Some((before, desired)) = self.jump() {
            anyhow::ensure!(&before.values != desired, "No Jump change to prepare.");
            anyhow::ensure!(
                jump_snapshot(settings, document)? == *before,
                "Jump preferences changed since opening Settings."
            );
        }
        Ok(())
    }

    fn patch(&self, settings: &Settings, document: &mut RawDocument) -> anyhow::Result<()> {
        let fields = match document {
            RawDocument::Object(_) => Vec::new(),
            RawDocument::Positional(_) => super::super::omni_preferences::ordered_fields(settings)?,
        };
        let mut replace = |key: &str, raw: String| -> anyhow::Result<()> {
            let value = serde_json::value::RawValue::from_string(raw)?;
            match document {
                RawDocument::Object(root) => {
                    root.insert(key.to_owned(), value);
                }
                RawDocument::Positional(values) => {
                    let index = fields
                        .iter()
                        .position(|(name, _)| name == key)
                        .with_context(|| format!("Missing {key} position in Settings."))?;
                    while values.len() <= index {
                        values.push(fields[values.len()].1.clone());
                    }
                    values[index] = value;
                }
            }
            Ok(())
        };
        if let Some((before, desired)) = self.shortcut() {
            let key = match before {
                ShortcutEditSnapshot::Launcher(_) => "hotkey",
                ShortcutEditSnapshot::Stock(before) => before.shortcut.key(),
            };
            replace(key, serde_json::to_string(desired)?)?;
        }
        if let Some((before, desired)) = self.jump() {
            let replacement = before.replacement(desired.clone())?;
            for (key, raw) in JUMP_KEYS.into_iter().zip(replacement.raw) {
                // Extending a legacy array may already have filled absent defaults.
                if let Some(raw) = raw {
                    replace(key, raw)?;
                }
            }
        }
        Ok(())
    }

    fn verified_snapshot(
        &self,
        settings: &Settings,
        document: &RawDocument,
    ) -> anyhow::Result<MainRouteSnapshot> {
        let shortcut = |before: &ShortcutEditSnapshot, desired: &Option<String>| -> anyhow::Result<_> {
            let after = before.observed(settings, document)?;
            anyhow::ensure!(after.value() == desired, "Invalid shortcut replacement.");
            Ok(after)
        };
        let jump = |desired: &JumpPreferences| -> anyhow::Result<_> {
            let after = jump_snapshot(settings, document)?;
            anyhow::ensure!(&after.values == desired, "Invalid Jump replacement.");
            // Validate against all final routes, including any shortcut just moved.
            desired.validate_for(settings).map_err(anyhow::Error::msg)?;
            Ok(after)
        };
        Ok(match self {
            Self::Shortcut(before, desired) => MainRouteSnapshot::Shortcut(shortcut(before, desired)?),
            Self::Jump(_, desired) => MainRouteSnapshot::Jump(jump(desired)?),
            Self::ShortcutAndJump { shortcut: (before, desired), jump: (_, preferences) } => {
                MainRouteSnapshot::ShortcutAndJump(shortcut(before, desired)?, jump(preferences)?)
            }
        })
    }
}

impl Settings {
    pub(crate) fn prepare_main_route(
        path: &Path,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        route: &MainRouteEdit,
    ) -> anyhow::Result<PreparedMainRoute> {
        Self::prepare_main_route_with_playback(path, changes, omni, screenshot, route, None)
    }

    pub(crate) fn prepare_main_route_with_playback(
        path: &Path,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        route: &MainRouteEdit,
        chords: Option<&(PlaybackChordSnapshot, PlaybackChordSnapshot)>,
    ) -> anyhow::Result<PreparedMainRoute> {
        let _transaction = transaction_guard();
        // The exact inverse of creating a new store would require a checked
        // removal. Do not admit the listener until a restorable source exists.
        let original = source(path)?
            .context("Save Settings before combining a shortcut change with other preferences.")?;
        let before = parse_effective_settings(path, &original)?;
        let document = playback_document(Some(&original))?;
        route.validate_baseline(&before, &document)?;
        let playback = playback_snapshot(&before, &document)?;
        if let Some((baseline, expected)) = chords {
            anyhow::ensure!(
                &playback == baseline,
                "Playback shortcuts changed since opening Settings."
            );
            anyhow::ensure!(
                baseline.chords != expected.chords
                    && baseline.replacement(expected.chords.clone())? == *expected,
                "Invalid playback shortcut replacement."
            );
        }
        let draft = Self::main_preferences_candidate(
            path,
            Some(&original),
            changes,
            omni,
            screenshot,
            PreferenceScope::Route,
        )?;
        let mut document = playback_document(Some(&draft.bytes))?;
        route.patch(
            &parse_effective_settings(path, &draft.bytes)?,
            &mut document,
        )?;
        if let Some((_, expected)) = chords {
            patch_playback_document(&before, &mut document, expected)?;
        }
        let (file, settings, preferences) =
            PreparedFile::verified(path, original, &document, draft.ack)?;
        let route = route.verified_snapshot(&settings, &document)?;
        let saved = playback_snapshot(&settings, &document)?;
        if let Some((_, expected)) = chords {
            anyhow::ensure!(&saved == expected, "Playback shortcuts did not match the requested replacement.");
        } else {
            anyhow::ensure!(
                saved.chords == playback.chords,
                "The combined edit changed playback shortcuts."
            );
        }
        Ok(PreparedMainRoute {
            settings,
            route,
            preferences,
            file,
        })
    }

    pub fn prepare_main_playback(
        path: &Path,
        changes: &[ScopedSettingChange],
        omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
        screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
        baseline: &PlaybackChordSnapshot,
        expected: &PlaybackChordSnapshot,
    ) -> anyhow::Result<PreparedMainPlayback> {
        let _transaction = transaction_guard();
        let original = source(path)?
            .context("Save Settings before combining playback shortcuts with other preferences.")?;
        let before = parse_effective_settings(path, &original)?;
        anyhow::ensure!(
            playback_snapshot(&before, &playback_document(Some(&original))?)? == *baseline,
            "Playback shortcuts changed since opening Settings."
        );
        anyhow::ensure!(
            baseline.chords != expected.chords
                && baseline.replacement(expected.chords.clone())? == *expected,
            "Invalid playback shortcut replacement."
        );
        let draft = Self::main_preferences_candidate(
            path,
            Some(&original),
            changes,
            omni,
            screenshot,
            PreferenceScope::Route,
        )?;
        // The staged parent also contains this save's visibility and Escape edits.
        let mut document = playback_document(Some(&draft.bytes))?;
        patch_playback_document(&before, &mut document, expected)?;
        let (file, settings, preferences) =
            PreparedFile::verified(path, original, &document, draft.ack)?;
        let chords = playback_snapshot(&settings, &document)?;
        anyhow::ensure!(
            chords == *expected,
            "Playback shortcuts did not match the requested replacement."
        );
        Ok(PreparedMainPlayback {
            settings,
            chords,
            preferences,
            file,
        })
    }
}

impl PreparedMainRoute {
    pub(crate) fn install(&self, current: &dyn Fn() -> bool) -> anyhow::Result<Settings> {
        self.file.install(current)?;
        Ok(self.settings.clone())
    }

    pub(crate) fn rollback(&self) -> anyhow::Result<()> {
        self.file.rollback()
    }
}

impl PreparedMainPlayback {
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn install(
        &self,
        token: &SettingsBooleanSaveToken,
        current: &dyn Fn() -> bool,
    ) -> anyhow::Result<()> {
        if !token.mark_waiting_for_settings() {
            return Err(ScopedSettingsError::Cancelled.into());
        }
        let result = self
            .file
            .install(&|| current() && token.begin_irrevocable_commit());
        if token.is_canceled() {
            return Err(ScopedSettingsError::Cancelled.into());
        }
        result
    }

    pub fn canonical_current(&self) -> bool {
        let _transaction = transaction_guard();
        std::fs::read(&self.file.path).is_ok_and(|bytes| bytes == self.file.candidate)
    }

    pub fn rollback(&self) -> anyhow::Result<()> {
        self.file.rollback()
    }

    pub fn into_receipt(self) -> (MainPreferencesAcknowledgement, PlaybackChordSnapshot) {
        (self.preferences, self.chords)
    }
}

impl PreparedFile {
    fn verified(
        path: &Path,
        original: Vec<u8>,
        document: &RawDocument,
        mut preferences: MainPreferencesAcknowledgement,
    ) -> anyhow::Result<(Self, Settings, MainPreferencesAcknowledgement)> {
        let candidate = document.bytes()?;
        let settings = parse_effective_settings(path, &candidate)?;
        anyhow::ensure!(
            preferences
                .scoped
                .values
                .iter()
                .all(|(field, value)| field.value(&settings) == *value),
            "The combined edit did not preserve the requested Settings values."
        );
        if let Some(expected) = &preferences.omni {
            anyhow::ensure!(
                super::super::omni_preferences::snapshot_from_bytes(path, Some(&candidate))?
                    == *expected,
                "The combined edit did not preserve Omni Search settings."
            );
        }
        if let Some(expected) = &preferences.screenshot {
            anyhow::ensure!(
                screenshot_snapshot_from_bytes(path, Some(&candidate))? == *expected,
                "The combined edit did not preserve Screenshot settings."
            );
        }
        preferences.scoped.persisted = true;
        Ok((
            Self {
                path: path.to_owned(),
                original,
                candidate,
            },
            settings,
            preferences,
        ))
    }

    fn install(&self, current: &dyn Fn() -> bool) -> anyhow::Result<()> {
        self.exchange(&self.original, &self.candidate, current)
    }

    fn rollback(&self) -> anyhow::Result<()> {
        self.exchange(&self.candidate, &self.original, &|| true)
    }

    fn exchange(
        &self,
        expected: &[u8],
        replacement: &[u8],
        current: &dyn Fn() -> bool,
    ) -> anyhow::Result<()> {
        let _transaction = transaction_guard();
        anyhow::ensure!(
            std::fs::read(&self.path)? == expected,
            "Settings changed after preparation. Reload before retrying."
        );
        crate::common::atomic_file::save_atomic_if(&self.path, replacement, || {
            current() && std::fs::read(&self.path).is_ok_and(|bytes| bytes == expected)
        })?;
        match std::fs::read(&self.path) {
            Ok(bytes) if bytes == replacement => Ok(()),
            Ok(_) => Err(ScopedSettingsError::CommittedUnverified(
                "Settings changed after shortcut installation.".into(),
            )
            .into()),
            Err(error) => Err(ScopedSettingsError::CommittedUnverified(error.to_string()).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search_edit() -> ScopedSettingChange {
        ScopedSettingChange {
            field: ScopedSetting::QueryAutocomplete,
            baseline: ScopedSettingValue::Bool(false),
            desired: ScopedSettingValue::Bool(true),
        }
    }

    fn help(path: &Path) -> MainRouteEdit {
        let rows = Settings::shortcut_edit_snapshots(path).unwrap();
        MainRouteEdit::Shortcut(rows[2].clone(), Some("Ctrl+F9".into()))
    }

    fn playback_edit(path: &Path) -> (PlaybackChordSnapshot, PlaybackChordSnapshot) {
        let baseline = Settings::playback_chord_snapshot(path).unwrap();
        let expected = baseline
            .replacement([Some("Ctrl+F9".into()), None])
            .unwrap();
        (baseline, expected)
    }

    #[test]
    fn settings_footer_playback_merges_staged_members_and_returns_cold_snapshots() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = br#"{"query_autocomplete":false,"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null,"escape_cancel_enabled":true,"keep_dialog_visible_during_playback":false,"opaque":123456789012345678901},"plugin_settings":{"omni_search":{"include_folders":true}},"screenshot_dir":"old"}"#;
        std::fs::write(&path, source).unwrap();
        let (before, expected) = playback_edit(&path);
        let omni = Settings::omni_preferences_snapshot(&path).unwrap();
        let mut categories = omni.values.clone();
        categories.include_folders = false;
        let screenshot = Settings::screenshot_preferences_snapshot(&path).unwrap();
        let mut capture = screenshot.values.clone();
        capture.screenshot_dir = "test-output".into();
        let changes = [
            search_edit(),
            ScopedSettingChange {
                field: ScopedSetting::PasteSequencesEscapeCancelEnabled,
                baseline: ScopedSettingValue::Bool(true),
                desired: ScopedSettingValue::Bool(false),
            },
            ScopedSettingChange {
                field: ScopedSetting::PasteSequencesKeepDialogVisible,
                baseline: ScopedSettingValue::Bool(false),
                desired: ScopedSettingValue::Bool(true),
            },
        ];
        let prepared = Settings::prepare_main_playback(
            &path,
            &changes,
            Some(&(omni, categories)),
            Some(&(screenshot, capture)),
            &before,
            &expected,
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), source);
        assert!(!prepared.settings().paste_sequence.escape_cancel_enabled);
        assert!(
            prepared
                .settings()
                .paste_sequence
                .keep_dialog_visible_during_playback
        );
        let token = SettingsBooleanSaveToken::new(1);
        prepared.install(&token, &|| true).unwrap();
        assert!(!token.request_cancel());
        assert!(prepared.canonical_current());
        let (ack, written) = prepared.into_receipt();
        assert_eq!(ack.scoped.values.len(), changes.len());
        assert!(ack.scoped.persisted);
        assert_eq!(
            ack.omni,
            Some(Settings::omni_preferences_snapshot(&path).unwrap())
        );
        assert_eq!(
            ack.screenshot,
            Some(Settings::screenshot_preferences_snapshot(&path).unwrap())
        );
        assert_eq!(written, expected);
        assert_eq!(written, Settings::playback_chord_snapshot(&path).unwrap());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("123456789012345678901")
        );
    }

    #[test]
    fn settings_footer_playback_positional_install_honors_cancellation_and_exact_inverse() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.query_autocomplete = false;
        let source = legacy_positional_settings(&settings);
        std::fs::write(&path, &source).unwrap();
        let (before, expected) = playback_edit(&path);
        let prepared = Settings::prepare_main_playback(
            &path,
            &[search_edit()],
            None,
            None,
            &before,
            &expected,
        )
        .unwrap();
        let cancel = SettingsBooleanSaveToken::new(2);
        let error = prepared
            .install(&cancel, &|| cancel.request_cancel())
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<ScopedSettingsError>(),
            Some(&ScopedSettingsError::Cancelled)
        );
        assert_eq!(std::fs::read(&path).unwrap(), source);
        prepared
            .install(&SettingsBooleanSaveToken::new(3), &|| true)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap().first(), Some(&b'['));
        assert!(Settings::read_current(&path).unwrap().query_autocomplete);
        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap(), expected);
        prepared.rollback().unwrap();
        assert!(!prepared.canonical_current());
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }

    #[test]
    fn settings_footer_playback_refuses_missing_or_stale_inputs_and_intervening_writes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let (missing, replacement) = playback_edit(&path);
        assert!(
            Settings::prepare_main_playback(&path, &[], None, None, &missing, &replacement)
                .is_err()
        );
        assert!(!path.exists());
        let source = r#"{"paste_sequence":{"next_hotkey":"Ctrl+\u00468","cancel_hotkey":null}}"#;
        std::fs::write(&path, source).unwrap();
        let (before, expected) = playback_edit(&path);
        let prepare =
            || Settings::prepare_main_playback(&path, &[], None, None, &before, &expected);
        let prepared = prepare().unwrap();
        std::fs::write(&path, source.replace(r"\u00468", "F8")).unwrap();
        assert!(prepare().is_err());
        assert!(
            prepared
                .install(&SettingsBooleanSaveToken::new(4), &|| panic!(
                    "stale install"
                ))
                .is_err()
        );
        std::fs::write(&path, source).unwrap();
        prepared
            .install(&SettingsBooleanSaveToken::new(5), &|| true)
            .unwrap();
        let newer = format!("{}\n", std::fs::read_to_string(&path).unwrap());
        std::fs::write(&path, &newer).unwrap();
        assert!(!prepared.canonical_current());
        assert!(prepared.rollback().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    #[test]
    fn settings_footer_route_combines_snapshots_and_restores_exact_original_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = br#"{ "query_autocomplete":false,"help_hotkey":null,"plugin_settings":{"omni_search":{"opaque":123456789012345678901},"screenshot":{"v":5}},"screenshot_dir":"old" }"#;
        std::fs::write(&path, source).unwrap();
        let omni = Settings::omni_preferences_snapshot(&path).unwrap();
        let mut categories = omni.values.clone();
        categories.include_folders = false;
        let screenshot = Settings::screenshot_preferences_snapshot(&path).unwrap();
        let mut capture = screenshot.values.clone();
        capture.screenshot_dir = "test-output".into();
        let prepared = Settings::prepare_main_route(
            &path,
            &[search_edit()],
            Some(&(omni, categories)),
            Some(&(screenshot, capture)),
            &help(&path),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), source);
        assert!(prepared.settings.query_autocomplete);
        assert_eq!(prepared.settings.help_hotkey.as_deref(), Some("Ctrl+F9"));
        assert_eq!(
            prepared.settings.screenshot_dir.as_deref(),
            Some("test-output")
        );
        assert!(prepared.install(&|| false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), source);
        prepared.install(&|| true).unwrap();
        assert_eq!(
            Settings::shortcut_edit_snapshots(&path).unwrap()[2]
                .value()
                .as_deref(),
            Some("Ctrl+F9")
        );
        assert_eq!(
            prepared.preferences.omni,
            Some(Settings::omni_preferences_snapshot(&path).unwrap())
        );
        assert_eq!(
            prepared.preferences.screenshot,
            Some(Settings::screenshot_preferences_snapshot(&path).unwrap())
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("123456789012345678901")
        );
        prepared.rollback().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }

    #[test]
    fn settings_footer_route_install_and_inverse_reject_concurrent_sibling_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = r#"{"query_autocomplete":false,"hotkey":"F2","sibling":1}"#;
        std::fs::write(&path, source).unwrap();
        let before = Settings::shortcut_edit_snapshots(&path).unwrap();
        let edit = MainRouteEdit::Shortcut(before[0].clone(), Some("F3".into()));
        let prepared =
            Settings::prepare_main_route(&path, &[search_edit()], None, None, &edit).unwrap();
        let concurrent = source.replace(":1}", ":2}");
        std::fs::write(&path, &concurrent).unwrap();
        assert!(
            prepared
                .install(&|| panic!("must not claim a stale source"))
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), concurrent);
        std::fs::write(&path, source).unwrap();
        prepared.install(&|| true).unwrap();
        let changed = std::fs::read_to_string(&path)
            .unwrap()
            .replace(r#""sibling":1"#, r#""sibling":3"#);
        std::fs::write(&path, &changed).unwrap();
        assert!(prepared.rollback().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
        assert_eq!(
            Settings::read_current(&path).unwrap().hotkey.as_deref(),
            Some("F3")
        );
    }

    #[test]
    fn settings_footer_route_checks_raw_baselines_ambiguity_and_missing_store_before_prepare() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let missing = help(&path);
        assert!(
            Settings::prepare_main_route(&path, &[search_edit()], None, None, &missing).is_err()
        );
        assert!(!path.exists());
        let source = r#"{"query_autocomplete":false,"help_hotkey":"Ctrl+\u00468","jump_mode_hint_alphabet":"\u0041sdf"}"#;
        std::fs::write(&path, source).unwrap();
        let edit = help(&path);
        let jump = MainRouteEdit::Jump(
            Settings::jump_preferences_snapshot(&path).unwrap(),
            JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap(),
        );
        let mixed = MainRouteEdit::ShortcutAndJump {
            shortcut: (Settings::shortcut_edit_snapshots(&path).unwrap()[2].clone(), Some("Ctrl+F9".into())),
            jump: (
                Settings::jump_preferences_snapshot(&path).unwrap(),
                JumpPreferences::parse(true, "Ctrl+Shift+F8", "QWER").unwrap(),
            ),
        };
        for (stale, route) in [
            (source.replace(r"\u00468", "F8"), &mixed),
            (source.replace(r"\u0041sdf", "Asdf"), &mixed),
            (source.replace(r"\u00468", "F8"), &edit),
            (source.replace(r"\u0041sdf", "Asdf"), &jump),
            (
                source.replace(
                    r#""query_autocomplete":"#,
                    r#""dup":1,"dup":2,"query_autocomplete":"#,
                ),
                &edit,
            ),
        ] {
            assert_ne!(source, stale);
            std::fs::write(&path, &stale).unwrap();
            assert!(
                Settings::prepare_main_route(&path, &[search_edit()], None, None, route).is_err()
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), stale);
        }
    }

    #[test]
    fn settings_footer_route_playback_checks_both_baselines_and_restores_positional_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.help_hotkey = None;
        settings.query_autocomplete = false;
        let bytes = legacy_positional_settings(&settings);
        std::fs::write(&path, &bytes).unwrap();
        let before = Settings::playback_chord_snapshot(&path).unwrap();
        let expected = before.replacement([Some("Ctrl+F10".into()), None]).unwrap();
        let route = help(&path);
        let prepare = |prior: PlaybackChordSnapshot, next: PlaybackChordSnapshot| {
            Settings::prepare_main_route_with_playback(
                &path, &[search_edit()], None, None, &route, Some(&(prior, next)),
            )
        };
        assert!(prepare(expected.clone(), before.clone()).is_err());
        assert!(prepare(before.clone(), before.clone()).is_err());
        let mut forged = expected.clone();
        forged.chords[0] = Some("Ctrl+F11".into());
        assert!(prepare(before.clone(), forged).is_err());
        let prepared = prepare(before.clone(), expected.clone()).unwrap();
        assert!(prepared.install(&|| false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        prepared.install(&|| true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap().first(), Some(&b'['));
        let saved = Settings::read_current(&path).unwrap();
        assert!(saved.query_autocomplete);
        assert_eq!(saved.help_hotkey.as_deref(), Some("Ctrl+F9"));
        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap(), expected);
        prepared.rollback().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        settings.help_hotkey = Some("Ctrl+F7".into());
        let newer = legacy_positional_settings(&settings);
        std::fs::write(&path, &newer).unwrap();
        assert!(prepare(before, expected).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), newer);
    }

    #[test]
    fn settings_footer_route_positional_jump_and_shortcut_round_trip_without_format_loss() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        settings.query_autocomplete = false;
        settings.help_hotkey = None;
        let bytes = legacy_positional_settings(&settings);
        std::fs::write(&path, &bytes).unwrap();
        let jump = MainRouteEdit::Jump(
            Settings::jump_preferences_snapshot(&path).unwrap(),
            JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap(),
        );
        let mixed = MainRouteEdit::ShortcutAndJump {
            shortcut: (Settings::shortcut_edit_snapshots(&path).unwrap()[2].clone(), Some("Ctrl+F9".into())),
            jump: (
                Settings::jump_preferences_snapshot(&path).unwrap(),
                JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap(),
            ),
        };
        for edit in [jump, help(&path), mixed] {
            let prepared =
                Settings::prepare_main_route(&path, &[search_edit()], None, None, &edit).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            prepared.install(&|| true).unwrap();
            assert_eq!(std::fs::read(&path).unwrap().first(), Some(&b'['));
            let expected = match edit {
                MainRouteEdit::Jump(..) => {
                    MainRouteSnapshot::Jump(Settings::jump_preferences_snapshot(&path).unwrap())
                }
                MainRouteEdit::Shortcut(..) => MainRouteSnapshot::Shortcut(
                    Settings::shortcut_edit_snapshots(&path).unwrap()[2].clone(),
                ),
                MainRouteEdit::ShortcutAndJump { .. } => MainRouteSnapshot::ShortcutAndJump(
                    Settings::shortcut_edit_snapshots(&path).unwrap()[2].clone(),
                    Settings::jump_preferences_snapshot(&path).unwrap(),
                ),
            };
            assert_eq!(prepared.route, expected);
            prepared.rollback().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn settings_footer_route_combined_jump_checks_only_final_help_and_launcher_bindings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = br#"{"hotkey":"Ctrl+Shift+F7","help_hotkey":"Ctrl+Shift+F8","paste_sequence":{"next_hotkey":null,"cancel_hotkey":null},"other":123456789012345678901}"#;
        std::fs::write(&path, original).unwrap();
        let rows = Settings::shortcut_edit_snapshots(&path).unwrap();
        for index in [0, 2] {
            let route = |chord| MainRouteEdit::ShortcutAndJump {
                shortcut: (rows[index].clone(), Some("Ctrl+Shift+F9".into())),
                jump: (
                    Settings::jump_preferences_snapshot(&path).unwrap(),
                    JumpPreferences::parse(true, chord, "QWER").unwrap(),
                ),
            };
            let conflict = route("Ctrl+Shift+F9");
            assert!(Settings::prepare_main_route(&path, &[], None, None, &conflict).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
            let moved = route(rows[index].value().as_deref().unwrap());
            let prepared = Settings::prepare_main_route(&path, &[], None, None, &moved).unwrap();
            prepared.install(&|| true).unwrap();
            assert_eq!(
                prepared.route,
                MainRouteSnapshot::ShortcutAndJump(
                    Settings::shortcut_edit_snapshots(&path).unwrap()[index].clone(),
                    Settings::jump_preferences_snapshot(&path).unwrap(),
                )
            );
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
            prepared.rollback().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
    }

    #[test]
    fn settings_footer_route_cannot_authorize_an_externally_matched_escape_edit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let bytes = br#"{"help_hotkey":null,"paste_sequence":{"escape_cancel_enabled":false}}"#;
        std::fs::write(&path, bytes).unwrap();
        let field = ScopedSetting::PasteSequencesEscapeCancelEnabled;
        let change = ScopedSettingChange {
            field,
            baseline: ScopedSettingValue::Bool(true),
            desired: ScopedSettingValue::Bool(false),
        };
        let error = Settings::prepare_main_route(&path, &[change], None, None, &help(&path))
            .err()
            .unwrap();
        assert_eq!(
            error.downcast_ref::<ScopedSettingsError>(),
            Some(&ScopedSettingsError::Conflict(field))
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}
