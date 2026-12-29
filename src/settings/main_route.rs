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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MainRouteSnapshot {
    Shortcut(ShortcutEditSnapshot),
    Jump(JumpPreferencesSnapshot),
}

pub(crate) struct PreparedMainRoute {
    pub(crate) settings: Settings,
    pub(crate) route: MainRouteSnapshot,
    pub(crate) preferences: MainPreferencesAcknowledgement,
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
    fn validate_baseline(&self, settings: &Settings, document: &RawDocument) -> anyhow::Result<()> {
        match self {
            Self::Shortcut(before, desired) => {
                anyhow::ensure!(before.value() != desired, "No shortcut change to prepare.");
                anyhow::ensure!(
                    before.observed(settings, document)? == *before,
                    "Shortcut changed since opening Settings."
                );
            }
            Self::Jump(before, desired) => {
                anyhow::ensure!(&before.values != desired, "No Jump change to prepare.");
                anyhow::ensure!(
                    jump_snapshot(settings, document)? == *before,
                    "Jump preferences changed since opening Settings."
                );
            }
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
        match self {
            Self::Shortcut(before, desired) => {
                let key = match before {
                    ShortcutEditSnapshot::Launcher(_) => "hotkey",
                    ShortcutEditSnapshot::Stock(before) => before.shortcut.key(),
                };
                replace(key, serde_json::to_string(desired)?)?;
            }
            Self::Jump(before, desired) => {
                let replacement = before.replacement(desired.clone())?;
                for (key, raw) in JUMP_KEYS.into_iter().zip(replacement.raw) {
                    // An unchanged absent positional slot may have been filled
                    // with its default while extending the ordinary draft.
                    if let Some(raw) = raw {
                        replace(key, raw)?;
                    }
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
        match self {
            Self::Shortcut(before, desired) => {
                let after = before.observed(settings, document)?;
                anyhow::ensure!(after.value() == desired, "Invalid shortcut replacement.");
                Ok(MainRouteSnapshot::Shortcut(after))
            }
            Self::Jump(_, desired) => {
                let after = jump_snapshot(settings, document)?;
                anyhow::ensure!(&after.values == desired, "Invalid Jump replacement.");
                desired.validate_for(settings).map_err(anyhow::Error::msg)?;
                Ok(MainRouteSnapshot::Jump(after))
            }
        }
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
        let _transaction = transaction_guard();
        // The exact inverse of creating a new store would require a checked
        // removal. Do not admit the listener until a restorable source exists.
        let original = source(path)?
            .context("Save Settings before combining a shortcut change with other preferences.")?;
        let before = parse_effective_settings(path, &original)?;
        let document = playback_document(Some(&original))?;
        route.validate_baseline(&before, &document)?;
        let playback = playback_snapshot(&before, &document)?;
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
        let candidate = match &document {
            RawDocument::Object(root) => serde_json::to_vec(root)?,
            RawDocument::Positional(values) => serde_json::to_vec(values)?,
        };
        let settings = parse_effective_settings(path, &candidate)?;
        let route = route.verified_snapshot(&settings, &document)?;
        let mut preferences = draft.ack;
        anyhow::ensure!(
            playback_snapshot(&settings, &document)?.chords == playback.chords,
            "The combined edit changed playback shortcuts."
        );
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
        Ok(PreparedMainRoute {
            settings,
            route,
            preferences,
            path: path.to_owned(),
            original,
            candidate,
        })
    }
}

impl PreparedMainRoute {
    pub(crate) fn install(&self, current: &dyn Fn() -> bool) -> anyhow::Result<Settings> {
        self.exchange(&self.original, &self.candidate, current)?;
        Ok(self.settings.clone())
    }

    pub(crate) fn rollback(&self) -> anyhow::Result<()> {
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
        for (stale, route) in [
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
        for edit in [jump, help(&path)] {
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
            };
            assert_eq!(prepared.route, expected);
            prepared.rollback().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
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
