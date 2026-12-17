//! Transactions for individual MkMacro property disclosures.

use super::store::{raw_object, raw_value};
use super::{MkMacroPropertiesPreferences, Settings};
use std::path::Path;

#[derive(Clone, Copy)]
pub enum Disclosure {
    Sections,
    FocusSteps,
    Identity,
    Playback,
}

impl Disclosure {
    fn field(self) -> &'static str {
        match self {
            Self::Sections => "master_open",
            Self::FocusSteps => "focus_steps",
            Self::Identity => "identity_open",
            Self::Playback => "playback_open",
        }
    }

    fn value_mut(self, preferences: &mut MkMacroPropertiesPreferences) -> &mut bool {
        match self {
            Self::Sections => &mut preferences.master_open,
            Self::FocusSteps => &mut preferences.focus_steps,
            Self::Identity => &mut preferences.identity_open,
            Self::Playback => &mut preferences.playback_open,
        }
    }

    pub fn value(self, preferences: &MkMacroPropertiesPreferences) -> bool {
        match self {
            Self::Sections => preferences.master_open,
            Self::FocusSteps => preferences.focus_steps,
            Self::Identity => preferences.identity_open,
            Self::Playback => preferences.playback_open,
        }
    }

    pub fn persist(
        self,
        path: impl AsRef<Path>,
        expected: bool,
        desired: bool,
    ) -> anyhow::Result<MkMacroPropertiesPreferences> {
        Settings::update_utility_envelope(
            path,
            "mkmacro_properties",
            |settings| {
                let prefs = &mut settings.mkmacro_properties;
                let value = self.value_mut(prefs);
                let changed = *value == expected && *value != desired;
                if changed {
                    *value = desired;
                }
                Ok((changed, prefs.clone()))
            },
            |existing, settings| {
                let prefs = &settings.mkmacro_properties;
                let Some(mut raw) = existing.and_then(|value| raw_object(value).ok()) else {
                    return raw_value(prefs);
                };
                raw.insert(self.field().into(), raw_value(&self.value(prefs))?);
                raw_value(&raw)
            },
            |expected, persisted| expected.mkmacro_properties == persisted.mkmacro_properties,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkmacro_disclosures_merge_fresh_settings_and_ignore_stale_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"foreign":{"keep":1},"mkmacro_properties":{"activation_open":false,"recording_open":false,"future":5}}"#,
        ).unwrap();

        let master = Disclosure::Sections.persist(&path, false, true).unwrap();
        assert!(master.master_open);
        let playback = Disclosure::Playback.persist(&path, false, true).unwrap();
        assert!(playback.master_open && playback.playback_open);
        let focus = Disclosure::FocusSteps.persist(&path, false, true).unwrap();
        assert!(focus.master_open && focus.playback_open && focus.focus_steps);
        assert!(!focus.activation_open && !focus.recording_open);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            Disclosure::Playback.persist(&path, false, false).unwrap(),
            focus
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let raw: serde_json::Value = serde_json::from_slice(&before).unwrap();
        assert_eq!(raw["mkmacro_properties"]["future"], 5);
        assert_eq!(raw["foreign"]["keep"], 1);
    }
}
