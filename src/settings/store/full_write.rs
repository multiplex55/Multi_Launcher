//! Full Settings writes retain fields the typed model does not own. The disk
//! snapshot, typed baseline and mutation all belong to one store transaction.
use super::{RawSettingsObject, Settings};
use crate::common::persistence::{LoadState, PersistenceError, read_bytes};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, value::RawValue};
use std::path::Path;

pub(super) struct Source {
    bytes: Vec<u8>,
    pub(super) baseline: Value,
}

impl Source {
    pub(super) fn read(path: &Path) -> Result<(Settings, Self), PersistenceError> {
        let bytes = match read_bytes(path)? {
            LoadState::Missing | LoadState::Empty => Vec::new(),
            LoadState::Loaded(bytes) => bytes,
        };
        Self::decode(path, bytes)
    }

    pub(super) fn decode(
        path: &Path,
        bytes: Vec<u8>,
    ) -> Result<(Settings, Self), PersistenceError> {
        let settings = if bytes.iter().all(u8::is_ascii_whitespace) {
            Settings::default()
        } else {
            serde_json::from_slice(&bytes).map_err(|source| PersistenceError::MalformedJson {
                path: path.to_owned(),
                source,
            })?
        };
        let baseline =
            serde_json::to_value(&settings).map_err(|source| PersistenceError::SerializeJson {
                path: path.to_owned(),
                source,
            })?;
        Ok((settings, Self { bytes, baseline }))
    }

    pub(super) fn save(self, path: &Path, settings: &Settings) -> Result<(), PersistenceError> {
        let bytes = self.encode(path, settings)?;
        crate::common::atomic_file::save_atomic(path, &bytes).map_err(|source| {
            PersistenceError::AtomicWrite {
                path: path.to_owned(),
                source,
            }
        })
    }

    pub(super) fn encode(
        self,
        path: &Path,
        settings: &Settings,
    ) -> Result<Vec<u8>, PersistenceError> {
        self.merge(settings)
            .map_err(|source| PersistenceError::SerializeJson {
                path: path.to_owned(),
                source,
            })
    }

    fn merge(self, settings: &Settings) -> serde_json::Result<Vec<u8>> {
        let typed = serde_json::to_vec_pretty(settings)?;
        // Empty and legacy positional documents have no named extensions.
        if self.bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Ok(typed);
        }
        let after = serde_json::to_value(settings)?;
        let Some(merged) = merge_object(&self.bytes, &self.baseline, &after, &typed, true)? else {
            return Ok(typed);
        };
        // Fail closed if a retained spelling conflicts with a known field.
        let _: Settings = serde_json::from_slice(&merged)?;
        Ok(merged)
    }
}

// Unlike Value or a map, preserve repeated unowned names and the original
// number tokens inside extension payloads, even beyond JSON Value's precision.
struct Fields(Vec<(String, Box<RawValue>)>);

impl Serialize for Fields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(key, value)| (key, value)))
    }
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;
        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a Settings object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_map(FieldsVisitor)
    }
}

fn merge_object(
    source: &[u8],
    before: &Value,
    after: &Value,
    typed: &[u8],
    root: bool,
) -> serde_json::Result<Option<Vec<u8>>> {
    let Fields(fields) = serde_json::from_slice(source)?;
    let mut target: RawSettingsObject = serde_json::from_slice(typed)?;
    let mut extensions = Vec::new();
    let mut owned = RawSettingsObject::new();
    let mut changed = false;
    for (key, mut raw) in fields {
        // These retired Multi Manager preferences are owned even though the
        // model no longer emits them. Strip them before the unchanged fast path.
        if root && key == "multi_manager" && raw.get().starts_with('{') {
            let mut manager: Fields = serde_json::from_str(raw.get())?;
            let count = manager.0.len();
            manager.0.retain(|(field, _)| {
                !matches!(
                    field.as_str(),
                    "periodic_reconnect_enabled"
                        | "reconnect_interval_ms"
                        | "auto_reconnect_period_ms"
                )
            });
            if manager.0.len() != count {
                raw = serde_json::value::to_raw_value(&manager)?;
            }
        }
        if before.get(&key).is_some() {
            // Value-valued plugin maps accept duplicate keys with last-value
            // semantics. Never associate an earlier payload with that value.
            owned.insert(key, raw);
        } else {
            // The optional migration receipt is omitted when None. Explicit
            // null is still an owned value, not a future extension.
            if !target.contains_key(&key) && !(root && key == "radial_submenu_migration") {
                extensions.push((key, raw));
            }
        }
    }
    for (key, raw) in owned {
        let previous = &before[&key];
        let (Some(current), Some(destination)) = (after.get(&key), target.get_mut(&key)) else {
            // A key present in the original typed map was deliberately removed.
            continue;
        };
        if previous == current
            && (previous.is_object() || previous.is_array() || previous.is_number())
        {
            if raw.get() != destination.get() {
                *destination = raw;
                changed = true;
            }
        } else if previous.is_object() && current.is_object() && raw.get().starts_with('{') {
            // Only recurse into objects. A reordered or replaced list does not
            // establish identity between the old and new items at an index.
            if let Some(bytes) = merge_object(
                raw.get().as_bytes(),
                previous,
                current,
                destination.get().as_bytes(),
                false,
            )? {
                *destination = serde_json::from_slice(&bytes)?;
                changed = true;
            }
        }
    }
    if !changed && extensions.is_empty() {
        return Ok(None);
    }
    let fields = Fields(target.into_iter().chain(extensions).collect());
    serde_json::to_vec_pretty(&fields).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::store::settings_file_sha256;

    const EXTENSION: &str = r#"{"version":1,"version":2,"id":184467440737095516160001}"#;

    #[test]
    fn full_write_retires_only_obsolete_multi_manager_reconnect_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for change_manager in [false, true] {
            let initial = format!(
                r#"{{
                "multi_manager":{{
                    "periodic_reconnect_enabled":true,"reconnect_interval_ms":1000,
                    "auto_reconnect_period_ms":2500,"future_reconnect":{EXTENSION},
                    "auto_reconnect_on_load":true
                }},
                "plugin_settings":{{"multi_manager":{{"periodic_reconnect_enabled":true}}}}
            }}"#
            );
            std::fs::write(&path, initial).unwrap();
            Settings::update(path.to_str().unwrap(), |settings| {
                settings.show_examples = true;
                settings.multi_manager.auto_reconnect_on_load = !change_manager;
                Ok(())
            })
            .unwrap();
            let raw: RawSettingsObject =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let manager: RawSettingsObject =
                serde_json::from_str(raw["multi_manager"].get()).unwrap();
            assert!(!manager.contains_key("periodic_reconnect_enabled"));
            assert!(!manager.contains_key("reconnect_interval_ms"));
            assert!(!manager.contains_key("auto_reconnect_period_ms"));
            assert_eq!(manager["future_reconnect"].get(), EXTENSION);
            let persisted = Settings::load(path.to_str().unwrap()).unwrap();
            assert_eq!(
                persisted.multi_manager.auto_reconnect_on_load,
                !change_manager
            );
            assert_eq!(
                persisted.plugin_settings["multi_manager"]["periodic_reconnect_enabled"],
                true
            );
        }
    }

    #[test]
    fn full_writes_preserve_raw_extensions_and_respect_typed_removals() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let name = path.to_str().unwrap();
        let initial = format!(
            r#"{{
            "future":{EXTENSION},"future":1e+40,
            "paste_sequence":{{"next_hotkey":null,"cancel_hotkey":null,"future_nested":{EXTENSION}}},
            "plugin_settings":{{"remove":{{}},"edit":{{"obsolete":3,"active":true}}}},
            "enabled_capabilities":{{"remove":["search"],"keep":[]}},
            "radial_submenu_migration":null
        }}"#
        );
        std::fs::write(&path, initial).unwrap();
        let check = || {
            let bytes = std::fs::read(&path).unwrap();
            let Fields(fields) = serde_json::from_slice(&bytes).unwrap();
            let future: Vec<_> = fields
                .iter()
                .filter(|(k, _)| k == "future")
                .map(|(_, value)| value.get())
                .collect();
            assert_eq!(future, [EXTENSION, "1e+40"]);
            let object: RawSettingsObject = serde_json::from_slice(&bytes).unwrap();
            let playback: RawSettingsObject =
                serde_json::from_str(object["paste_sequence"].get()).unwrap();
            assert_eq!(playback["future_nested"].get(), EXTENSION);
            assert!(!object.contains_key("radial_submenu_migration"));
            let persisted = Settings::load(name).unwrap();
            assert!(!persisted.plugin_settings.contains_key("remove"));
            assert_eq!(
                persisted.plugin_settings["edit"],
                serde_json::json!({"active":true})
            );
            assert!(
                !persisted
                    .enabled_capabilities
                    .unwrap()
                    .contains_key("remove")
            );
            assert!(!persisted.paste_sequence.escape_cancel_enabled);
        };
        let mut settings = Settings::load(name).unwrap();
        settings.paste_sequence.escape_cancel_enabled = false;
        settings.plugin_settings.remove("remove");
        settings
            .plugin_settings
            .get_mut("edit")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("obsolete");
        settings
            .enabled_capabilities
            .as_mut()
            .unwrap()
            .remove("remove");
        settings.save_typed(&path).unwrap();
        check();
        Settings::update(name, |latest| {
            latest.paste_sequence.keep_dialog_visible_during_playback = true;
            Ok(())
        })
        .unwrap();
        check();
        let before = std::fs::read(&path).unwrap();
        assert!(!Settings::update_if_changed(name, |_| Ok(())).unwrap().0);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(
            Settings::update_if_changed(name, |latest| {
                latest.clear_query_after_run = !latest.clear_query_after_run;
                Ok(())
            })
            .unwrap()
            .0
        );
        check();
        let expected = settings_file_sha256(&path).unwrap();
        let (_, actual) = Settings::update_checked(&path, &expected, |latest| {
            latest.show_examples = !latest.show_examples;
            Ok(())
        })
        .unwrap();
        assert_eq!(settings_file_sha256(&path).unwrap(), actual);
        assert_ne!(expected, actual);
        check();
    }

    #[test]
    fn full_write_keeps_only_the_effective_plugin_value_and_edited_alias() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let initial = br#"{"plugin_settings":{
            "file_search":{"earlier":1},
            "file_search":{"global_content_search_roots":["old"],"retained":184467440737095516160001}
        }}"#;
        std::fs::write(&path, initial).unwrap();
        Settings::update(path.to_str().unwrap(), |latest| {
            let file_search = latest
                .plugin_settings
                .get_mut("file_search")
                .unwrap()
                .as_object_mut()
                .unwrap();
            file_search.remove("global_content_search_roots");
            file_search.insert("global_search_roots".into(), serde_json::json!(["new"]));
            Ok(())
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("184467440737095516160001"));
        assert!(!text.contains("earlier"));
        assert!(!text.contains("global_content_search_roots"));
        let current = Settings::load(path.to_str().unwrap()).unwrap();
        assert_eq!(
            current.plugin_settings["file_search"]["global_search_roots"],
            serde_json::json!(["new"])
        );
    }

    #[test]
    fn full_save_refuses_to_replace_invalid_sources_and_accepts_positional_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for invalid in [r#"{"show_examples":"bad"}"#, "{broken"] {
            std::fs::write(&path, invalid).unwrap();
            assert!(matches!(
                Settings::default().save_typed(&path),
                Err(PersistenceError::MalformedJson { .. })
            ));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
        }
        std::fs::write(
            &path,
            super::super::legacy_positional_settings(&Settings::default()),
        )
        .unwrap();
        let mut settings = Settings::load(path.to_str().unwrap()).unwrap();
        settings.show_examples = true;
        settings.save_typed(&path).unwrap();
        assert!(
            Settings::load(path.to_str().unwrap())
                .unwrap()
                .show_examples
        );
    }
}
