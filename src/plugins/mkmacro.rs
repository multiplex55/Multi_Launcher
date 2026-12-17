use crate::{actions::Action, mkmacro::MkMacroStore, plugin::Plugin};
use eframe::egui;
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub fn open_action() -> Action {
    Action {
        label: "Open Mouse/Keyboard Macros".into(),
        desc: "Mouse and keyboard automation macros".into(),
        action: "mkmacro:dialog".into(),
        args: None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MkMacroPluginSettings {
    pub enabled: bool,
}
impl Default for MkMacroPluginSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

pub struct MkMacroPlugin {
    store: Arc<MkMacroStore>,
    matcher: SkimMatcherV2,
    settings: MkMacroPluginSettings,
}
impl MkMacroPlugin {
    pub fn new(store: Arc<MkMacroStore>) -> Self {
        Self {
            store,
            matcher: SkimMatcherV2::default(),
            settings: Default::default(),
        }
    }
    fn results(
        document: &crate::mkmacro::MkMacroDocument,
        matcher: &SkimMatcherV2,
        filter: &str,
        enabled_only: bool,
    ) -> Vec<Action> {
        let mut matches: Vec<_> = document
            .macros
            .iter()
            .filter(|m| {
                (!enabled_only || m.enabled)
                    && (filter.is_empty()
                        || matcher.fuzzy_match(&m.name, filter).is_some()
                        || matcher.fuzzy_match(&m.description, filter).is_some())
            })
            .cloned()
            .collect();
        matches.sort_by_key(|m| {
            if filter.is_empty() {
                0
            } else {
                -matcher
                    .fuzzy_match(&format!("{} {}", m.name, m.description), filter)
                    .unwrap_or(i64::MIN)
            }
        });
        matches
            .into_iter()
            .map(|m| Action {
                label: if m.enabled {
                    m.name
                } else {
                    format!("{} (disabled)", m.name)
                },
                desc: if m.description.is_empty() {
                    "Mouse/keyboard macro".into()
                } else {
                    m.description
                },
                action: if m.enabled {
                    format!("mkmacro:run:{}", m.id)
                } else {
                    "mkmacro:dialog".into()
                },
                args: None,
            })
            .collect()
    }
    fn project(
        document: &crate::mkmacro::MkMacroDocument,
        matcher: &SkimMatcherV2,
        query: &str,
    ) -> Vec<Action> {
        let q = query.trim();
        if q.eq_ignore_ascii_case("mkmacro") {
            return vec![open_action()];
        }
        let Some(rest) = crate::common::strip_prefix_ci(q, "mkmacro ") else {
            return vec![];
        };
        if rest.trim().eq_ignore_ascii_case("list") {
            Self::results(document, matcher, "", true)
        } else {
            Self::results(document, matcher, rest.trim(), false)
        }
    }
}

pub fn project_macro_search(
    document: &crate::mkmacro::MkMacroDocument,
    query: &str,
) -> Vec<Action> {
    MkMacroPlugin::project(document, &SkimMatcherV2::default(), query)
}

pub fn macro_search_commands() -> Vec<Action> {
    vec![
        Action {
            label: "mkmacro".into(),
            desc: "Mouse and keyboard automation macros".into(),
            action: "query:mkmacro".into(),
            args: None,
        },
        Action {
            label: "mkmacro list".into(),
            desc: "Mouse and keyboard automation macros".into(),
            action: "query:mkmacro list".into(),
            args: None,
        },
    ]
}

impl Plugin for MkMacroPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        if !self.settings.enabled {
            return vec![];
        }
        Self::project(&self.store.snapshot(), &self.matcher, query)
    }
    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }
    fn description(&self) -> &str {
        "Mouse and keyboard automation macros"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["mkmacro"]
    }
    fn commands(&self) -> Vec<Action> {
        macro_search_commands()
    }
    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(MkMacroPluginSettings::default()).ok()
    }
    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(v) = serde_json::from_value(value.clone()) {
            self.settings = v;
        }
    }
    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut s: MkMacroPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        let response = ui.checkbox(&mut s.enabled, "Enable mouse/keyboard macros");
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.mkmacro.enabled",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        if response.changed() {
            *value = serde_json::to_value(s).unwrap();
        }
    }
}
