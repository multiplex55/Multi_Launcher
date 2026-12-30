use super::*;
use crate::dashboard::widgets::{
    GestureCheatSheetConfig, GestureRecentConfig, SnippetsFavoritesConfig,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceWidget {
    GestureRecent,
    GestureCheatSheet,
    SnippetsFavorites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceProperty {
    Count(usize),
    ShowDisabled(bool),
    Reset,
}

impl ReferenceWidget {
    pub fn id(self) -> &'static str {
        match self {
            Self::GestureRecent => "gesture_recent",
            Self::GestureCheatSheet => "gesture_cheat_sheet",
            Self::SnippetsFavorites => "snippets_favorites",
        }
    }

    pub fn settings(self, value: &serde_json::Value) -> serde_json::Result<(usize, Option<bool>)> {
        fn read<T: serde::de::DeserializeOwned + Default>(
            value: &serde_json::Value,
        ) -> serde_json::Result<T> {
            if value.is_null() {
                Ok(T::default())
            } else {
                serde_json::from_value(value.clone())
            }
        }
        match self {
            Self::GestureRecent => Ok((read::<GestureRecentConfig>(value)?.count, None)),
            Self::GestureCheatSheet => {
                let config = read::<GestureCheatSheetConfig>(value)?;
                Ok((config.count, Some(config.show_disabled)))
            }
            Self::SnippetsFavorites => Ok((read::<SnippetsFavoritesConfig>(value)?.count, None)),
        }
    }

    fn defaults(self) -> serde_json::Result<Box<RawValue>> {
        match self {
            Self::GestureRecent => to_raw_value(&GestureRecentConfig::default()),
            Self::GestureCheatSheet => to_raw_value(&GestureCheatSheetConfig::default()),
            Self::SnippetsFavorites => to_raw_value(&SnippetsFavoritesConfig::default()),
        }
    }
}

impl DashboardDraft {
    pub fn set_reference_property(
        &mut self,
        token: SlotToken,
        widget: ReferenceWidget,
        property: ReferenceProperty,
    ) -> anyhow::Result<bool> {
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        anyhow::ensure!(slot.slot.widget == widget.id(), "Dashboard widget changed");
        let updated = if property == ReferenceProperty::Reset {
            widget.defaults()?
        } else {
            widget.settings(&slot.slot.settings)?;
            let (key, value) = match property {
                ReferenceProperty::Count(count) => {
                    anyhow::ensure!((1..=50).contains(&count), "Show between 1 and 50 items.");
                    ("count", to_raw_value(&count)?)
                }
                ReferenceProperty::ShowDisabled(show) => {
                    anyhow::ensure!(
                        widget == ReferenceWidget::GestureCheatSheet,
                        "Only the gesture cheat sheet shows disabled gestures."
                    );
                    ("show_disabled", to_raw_value(&show)?)
                }
                ReferenceProperty::Reset => unreachable!(),
            };
            let mut settings = match slot.raw.get("settings", 6) {
                None => RawObject::new(),
                Some(value) if value.get().trim() == "null" => RawObject::new(),
                Some(value) => unique_object(value.get().as_bytes())?,
            };
            settings.insert(key.into(), value);
            to_raw_value(&settings)?
        };
        let settings = serde_json::from_str(updated.get())?;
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
    use super::*;
    use ReferenceWidget::*;
    use serde_json::json;

    #[test]
    fn reference_properties_validate_widget_limits_and_reset_independent_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        for (kind, wrong, defaults) in [
            (GestureRecent, GestureCheatSheet, json!({"count":5})),
            (
                GestureCheatSheet,
                SnippetsFavorites,
                json!({"count":5,"show_disabled":false}),
            ),
            (SnippetsFavorites, GestureRecent, json!({"count":6})),
        ] {
            assert_eq!(
                kind.settings(&serde_json::Value::Null).unwrap(),
                kind.settings(&defaults).unwrap()
            );
            let sibling = json!({"widget":kind.id(),"row":1,"col":0,"settings":{"count":9}});
            let source = json!({"slots":[["a",kind.id(),0,0,1,1,{"opaque":[42]}],sibling]});
            std::fs::write(&path, source.to_string()).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let token = draft.slots()[0].token;
            assert!(
                draft
                    .set_reference_property(token, wrong, ReferenceProperty::Reset)
                    .is_err()
            );
            for count in [0, 51] {
                assert!(
                    draft
                        .set_reference_property(token, kind, ReferenceProperty::Count(count))
                        .is_err()
                );
            }
            let toggle =
                draft.set_reference_property(token, kind, ReferenceProperty::ShowDisabled(true));
            if kind == GestureCheatSheet {
                assert!(toggle.unwrap());
                assert_eq!(
                    draft.slots()[0].slot.settings,
                    json!({"opaque":[42],"show_disabled":true})
                );
            } else {
                assert!(toggle.is_err());
            }
            for count in [1, 50] {
                assert!(
                    draft
                        .set_reference_property(token, kind, ReferenceProperty::Count(count))
                        .unwrap()
                );
                assert!(
                    !draft
                        .set_reference_property(token, kind, ReferenceProperty::Count(count))
                        .unwrap()
                );
            }
            draft.save(|| true).unwrap();
            let value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(value["slots"][0][6]["opaque"], json!([42]));
            assert_eq!(value["slots"][0][6]["count"], 50);
            assert_eq!(
                value["slots"][0][6]
                    .get("show_disabled")
                    .and_then(|v| v.as_bool()),
                (kind == GestureCheatSheet).then_some(true)
            );
            assert_eq!(value["slots"][1], sibling);
            assert!(
                draft
                    .set_reference_property(token, kind, ReferenceProperty::Reset)
                    .unwrap()
            );
            assert_eq!(draft.slots()[0].slot.settings, defaults);
            assert!(
                !draft
                    .set_reference_property(token, kind, ReferenceProperty::Reset)
                    .unwrap()
            );
        }
    }
}
