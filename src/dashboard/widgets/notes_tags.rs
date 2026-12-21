use super::{
    Widget, WidgetAction, WidgetSettingsContext, WidgetSettingsUiResult, edit_typed_settings,
};
use crate::actions::Action;
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn default_count() -> usize {
    10
}

fn default_show_counts() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotesTagsConfig {
    #[serde(default = "default_count")]
    pub count: usize,
    #[serde(default = "default_show_counts")]
    pub show_counts: bool,
}

impl Default for NotesTagsConfig {
    fn default() -> Self {
        Self {
            count: default_count(),
            show_counts: true,
        }
    }
}

/// Project the stock Notes Tags ordering without changing tag spelling.
pub fn project_notes_tags<'a>(
    tags: impl IntoIterator<Item = &'a [String]>,
    count: usize,
) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for note_tags in tags {
        for tag in note_tags {
            *counts.entry(tag.clone()).or_insert(0) += 1;
        }
    }
    let mut tags: Vec<_> = counts.into_iter().collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    tags.truncate(count);
    tags
}

pub struct NotesTagsWidget {
    cfg: NotesTagsConfig,
    cached: Vec<(String, usize)>,
    last_notes_version: u64,
}

impl NotesTagsWidget {
    pub fn new(cfg: NotesTagsConfig) -> Self {
        Self {
            cfg,
            cached: Vec::new(),
            last_notes_version: u64::MAX,
        }
    }

    pub fn settings_ui(
        ui: &mut egui::Ui,
        value: &mut serde_json::Value,
        ctx: &WidgetSettingsContext<'_>,
    ) -> WidgetSettingsUiResult {
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut NotesTagsConfig, _ctx| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Show up to");
                let response = ui.add(egui::DragValue::new(&mut cfg.count).range(1..=50));
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "count",
                    "Tag count",
                    crate::gui::jump_mode::TargetKind::Slider,
                );
                changed |= response.changed();
                ui.label("tags");
            });
            let response = ui.checkbox(&mut cfg.show_counts, "Show counts");
            ctx.register_jump_mode_target(
                ui,
                &response,
                "show-counts",
                "Show counts",
                crate::gui::jump_mode::TargetKind::Checkbox,
            );
            changed |= response.changed();
            changed
        })
    }

    fn refresh_cache(&mut self, ctx: &DashboardContext<'_>) {
        if self.last_notes_version == ctx.notes_version {
            return;
        }
        let snapshot = ctx.data_cache.snapshot();
        self.cached = project_notes_tags(
            snapshot.notes.iter().map(|note| note.tags.as_slice()),
            self.cfg.count,
        );
        self.last_notes_version = ctx.notes_version;
    }
}

impl Default for NotesTagsWidget {
    fn default() -> Self {
        Self::new(NotesTagsConfig::default())
    }
}

impl Widget for NotesTagsWidget {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        self.refresh_cache(ctx);

        if self.cached.is_empty() {
            ui.label("No tags found.");
            return None;
        }

        let mut clicked = None;
        for (tag, count) in &self.cached {
            let label = if self.cfg.show_counts {
                format!("#{tag} ({count})")
            } else {
                format!("#{tag}")
            };
            if ui.button(label).clicked() {
                clicked = Some(WidgetAction {
                    action: Action {
                        label: format!("#{tag}"),
                        desc: "Note".into(),
                        action: format!("query:note list #{tag}"),
                        args: None,
                    },
                    query_override: Some(format!("note list #{tag}")),
                });
            }
        }

        clicked
    }

    fn on_config_updated(&mut self, settings: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<NotesTagsConfig>(settings.clone()) {
            self.cfg = cfg;
            self.last_notes_version = u64::MAX;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_tags_preserve_case_count_occurrences_sort_and_limit() {
        let first = vec!["work".into(), "Work".into(), "work".into(), "alpha".into()];
        let second = vec!["Work".into(), "beta".into()];
        assert_eq!(
            project_notes_tags([first.as_slice(), second.as_slice()], 3),
            vec![("Work".into(), 2), ("work".into(), 2), ("alpha".into(), 1)]
        );
        assert!(project_notes_tags([first.as_slice()], 0).is_empty());
        assert!(project_notes_tags([], 50).is_empty());
        assert_eq!(project_notes_tags([first.as_slice()], usize::MAX).len(), 3);
    }

    #[test]
    fn notes_tags_defaults_and_saved_counts_are_preserved() {
        let defaults: NotesTagsConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.count, 10);
        assert!(defaults.show_counts);
        for count in [0, 51, usize::MAX] {
            let config: NotesTagsConfig = serde_json::from_value(serde_json::json!({"count": count})).unwrap();
            assert_eq!(config.count, count);
            assert!(config.show_counts);
        }
    }
}
