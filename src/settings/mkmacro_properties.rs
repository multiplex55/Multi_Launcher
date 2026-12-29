//! Checked transactions for MkMacro property disclosures.

use super::store::{raw_object, raw_value};
use super::{MkMacroPropertiesPreferences, Settings};
use std::path::Path;

#[derive(Clone, Copy)]
pub enum Disclosure {
    Sections,
    FocusSteps,
    Identity,
    Activation,
    Playback,
    ReusableSignature,
    Recording,
}

impl Disclosure {
    fn field(self) -> &'static str {
        match self {
            Self::Sections => "master_open",
            Self::FocusSteps => "focus_steps",
            Self::Identity => "identity_open",
            Self::Activation => "activation_open",
            Self::Playback => "playback_open",
            Self::ReusableSignature => "reusable_signature_open",
            Self::Recording => "recording_open",
        }
    }

    fn value_mut(self, preferences: &mut MkMacroPropertiesPreferences) -> &mut bool {
        match self {
            Self::Sections => &mut preferences.master_open,
            Self::FocusSteps => &mut preferences.focus_steps,
            Self::Identity => &mut preferences.identity_open,
            Self::Activation => &mut preferences.activation_open,
            Self::Playback => &mut preferences.playback_open,
            Self::ReusableSignature => &mut preferences.reusable_signature_open,
            Self::Recording => &mut preferences.recording_open,
        }
    }

    pub fn value(self, preferences: &MkMacroPropertiesPreferences) -> bool {
        match self {
            Self::Sections => preferences.master_open,
            Self::FocusSteps => preferences.focus_steps,
            Self::Identity => preferences.identity_open,
            Self::Activation => preferences.activation_open,
            Self::Playback => preferences.playback_open,
            Self::ReusableSignature => preferences.reusable_signature_open,
            Self::Recording => preferences.recording_open,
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

#[derive(Clone, Copy)]
pub enum AllSections {
    Expand,
    Collapse,
}

impl AllSections {
    pub fn persist(
        self,
        path: impl AsRef<Path>,
        expected: &MkMacroPropertiesPreferences,
    ) -> anyhow::Result<MkMacroPropertiesPreferences> {
        // Collapse leaves Focus Steps unchanged. Merge that leaf from disk,
        // but require every field touched by the operation to still match.
        let fields = [
            Disclosure::Sections, Disclosure::Identity, Disclosure::Activation,
            Disclosure::Playback, Disclosure::ReusableSignature, Disclosure::Recording,
            Disclosure::FocusSteps,
        ];
        let fields = &fields[..if matches!(self, Self::Expand) { 7 } else { 6 }];
        Settings::update_utility_envelope(
            path,
            "mkmacro_properties",
            |settings| {
                let prefs = &mut settings.mkmacro_properties;
                if fields.iter().any(|field| field.value(prefs) != field.value(expected)) {
                    return Ok((false, prefs.clone()));
                }
                let before = prefs.clone();
                match self {
                    Self::Expand => prefs.expand_all(),
                    Self::Collapse => prefs.collapse_all(),
                }
                Ok((*prefs != before, prefs.clone()))
            },
            |existing, settings| {
                let prefs = &settings.mkmacro_properties;
                let Some(mut raw) = existing.and_then(|value| raw_object(value).ok()) else {
                    return raw_value(prefs);
                };
                for field in fields {
                    raw.insert(field.field().into(), raw_value(&field.value(prefs))?);
                }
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
    fn mkmacro_disclosures_bulk_round_trip_is_atomic_and_keeps_unowned_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"future":7,"mkmacro_properties":{"focus_steps":true,"extra":19}}"#).unwrap();
        let initial = Settings::read_current(&path).unwrap().mkmacro_properties;
        let open = AllSections::Expand.persist(&path, &initial).unwrap();
        let mut expected = initial.clone();
        expected.expand_all();
        assert_eq!(open, expected);
        assert_eq!(Settings::read_current(&path).unwrap().mkmacro_properties, open);
        let edited = Disclosure::Activation.persist(&path, true, false).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(AllSections::Collapse.persist(&path, &open).unwrap(), edited);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        Disclosure::FocusSteps.persist(&path, false, true).unwrap();
        let closed = AllSections::Collapse.persist(&path, &edited).unwrap();
        expected.collapse_all();
        expected.focus_steps = true;
        assert_eq!(closed, expected);
        assert_eq!(Settings::read_current(&path).unwrap().mkmacro_properties, closed);
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["future"], 7);
        assert_eq!(raw["mkmacro_properties"]["extra"], 19);
    }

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
