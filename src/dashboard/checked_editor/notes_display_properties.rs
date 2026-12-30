use super::*;
use crate::dashboard::widgets::{NotesGraphConfig, NotesRecentConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotesRecentProperty {
    Count(usize),
    ShowSnippet(bool),
    ShowTags(bool),
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotesGraphProperty {
    MaxNodes(usize),
    Reset,
}

impl DashboardDraft {
    pub fn set_notes_recent_property(
        &mut self,
        token: SlotToken,
        property: NotesRecentProperty,
    ) -> anyhow::Result<bool> {
        let field = match property {
            NotesRecentProperty::Count(n) => {
                anyhow::ensure!((1..=50).contains(&n), "Show between 1 and 50 notes.");
                Some(("count", to_raw_value(&n)?))
            }
            NotesRecentProperty::ShowSnippet(show) => Some(("show_snippet", to_raw_value(&show)?)),
            NotesRecentProperty::ShowTags(show) => Some(("show_tags", to_raw_value(&show)?)),
            NotesRecentProperty::Reset => None,
        };
        self.update_notes_display::<NotesRecentConfig>(token, "notes_recent", field)
    }

    pub fn set_notes_graph_property(
        &mut self,
        token: SlotToken,
        property: NotesGraphProperty,
    ) -> anyhow::Result<bool> {
        let field = match property {
            NotesGraphProperty::MaxNodes(n) => {
                anyhow::ensure!((4..=64).contains(&n), "Show between 4 and 64 nodes.");
                Some(("max_nodes", to_raw_value(&n)?))
            }
            NotesGraphProperty::Reset => None,
        };
        self.update_notes_display::<NotesGraphConfig>(token, "notes_graph", field)
    }

    fn update_notes_display<T: Default + Serialize + serde::de::DeserializeOwned>(
        &mut self,
        token: SlotToken,
        widget: &str,
        field: Option<(&str, Box<RawValue>)>,
    ) -> anyhow::Result<bool> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == widget, "Dashboard widget changed");
        let updated = if let Some((key, value)) = field {
            if !slot.slot.settings.is_null() {
                serde_json::from_value::<T>(slot.slot.settings.clone())?;
            }
            let mut settings = match slot.raw.get("settings", 6) {
                Some(raw) if raw.get().trim() != "null" => unique_object(raw.get().as_bytes())?,
                _ => RawObject::new(),
            };
            settings.insert(key.into(), value);
            to_raw_value(&settings)?
        } else {
            to_raw_value(&T::default())?
        };
        let settings: serde_json::Value = serde_json::from_str(updated.get())?;
        if slot.slot.settings == settings {
            return Ok(false);
        }
        slot.slot.settings = settings;
        slot.raw.set("settings", 6, Some(updated), &slot_defaults());
        self.slots_changed = true;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{DashboardDraft, NotesGraphProperty as Graph, NotesRecentProperty as Recent};

    #[test]
    fn notes_display_sparse_edits_preserve_siblings_and_isolate_recent_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = r#"{"grid":{"rows":4,"cols":2},"slots":[["a","notes_recent",0,0,1,1,{"opaque":{ "x": [1,2] }}],{"widget":"notes_graph","row":1,"col":0,"settings":{"extra":[ 3,4 ]}},{"widget":"recent_notes","row":2,"col":0},{"widget":"notes_graph","row":3,"col":0,"settings":"broken"}]}"#;
        std::fs::write(&path, original).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let tokens: Vec<_> = draft.slots().iter().map(|s| s.token).collect();
        let (a, b, c, d) = (tokens[0], tokens[1], tokens[2], tokens[3]);
        for n in [0, 51] {
            assert!(
                draft
                    .set_notes_recent_property(a, Recent::Count(n))
                    .is_err()
            );
        }
        for n in [3, 65] {
            assert!(
                draft
                    .set_notes_graph_property(b, Graph::MaxNodes(n))
                    .is_err()
            );
        }
        assert!(draft.set_notes_recent_property(c, Recent::Reset).is_err());
        assert!(draft.set_notes_graph_property(a, Graph::Reset).is_err());
        assert!(
            draft
                .set_notes_graph_property(d, Graph::MaxNodes(24))
                .is_err()
        );
        for n in [1, 50] {
            assert!(
                draft
                    .set_notes_recent_property(a, Recent::Count(n))
                    .unwrap()
            );
        }
        for n in [4, 64] {
            assert!(
                draft
                    .set_notes_graph_property(b, Graph::MaxNodes(n))
                    .unwrap()
            );
        }
        assert!(
            draft
                .set_notes_recent_property(a, Recent::ShowSnippet(false))
                .unwrap()
        );
        assert!(
            draft
                .set_notes_recent_property(a, Recent::ShowTags(false))
                .unwrap()
        );
        assert!(
            !draft
                .set_notes_recent_property(a, Recent::ShowTags(false))
                .unwrap()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        draft.save(|| true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#"{ "x": [1,2] }"#) && saved.contains("[ 3,4 ]"));
        let json: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(json["slots"][0][6]["count"], 50);
        assert_eq!(json["slots"][0][6]["show_snippet"], false);
        assert_eq!(json["slots"][0][6]["show_tags"], false);
        assert_eq!(json["slots"][1]["settings"]["max_nodes"], 64);
        assert!(draft.set_notes_recent_property(a, Recent::Reset).unwrap());
        assert!(draft.set_notes_graph_property(d, Graph::Reset).unwrap());
        assert!(draft.slots()[0].slot.settings.get("opaque").is_none());
        assert_eq!(draft.slots()[0].slot.settings["show_tags"], true);
        assert_eq!(draft.slots()[3].slot.settings["max_nodes"], 16);
    }
}
