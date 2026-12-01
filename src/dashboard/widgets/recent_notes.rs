use super::{
    Widget, WidgetAction, WidgetSettingsContext, WidgetSettingsUiResult, edit_typed_settings,
};
use crate::actions::Action;
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use crate::plugins::note::Note;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::SystemTime};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum NoteOpenMode {
    #[default]
    Panel,
    Dialog,
    Query,
}

fn default_count() -> usize {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentNotesConfig {
    #[serde(default = "default_count")]
    pub count: usize,
    #[serde(default)]
    pub filter_tag: Option<String>,
    #[serde(default = "default_show_snippet")]
    pub show_snippet: bool,
    #[serde(default)]
    pub open_mode: NoteOpenMode,
}

fn default_show_snippet() -> bool {
    true
}

impl Default for RecentNotesConfig {
    fn default() -> Self {
        Self {
            count: default_count(),
            filter_tag: None,
            show_snippet: default_show_snippet(),
            open_mode: NoteOpenMode::default(),
        }
    }
}

impl RecentNotesConfig {
    pub fn matches_tag(&self, note: &Note) -> bool {
        self.filter_tag.as_ref().is_none_or(|tag| {
            note.tags
                .iter()
                .any(|value| value.eq_ignore_ascii_case(tag))
        })
    }
}

pub struct RecentNotesWidget {
    cfg: RecentNotesConfig,
    cached: Vec<RecentNoteRow>,
    last_notes_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentNoteRow {
    pub note: Arc<Note>,
    pub title: String,
    pub snippet: String,
}

pub fn recent_note_modified_ts(note: &Note) -> u64 {
    note.path
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|age| age.as_secs())
        .unwrap_or(0)
}

pub fn project_recent_notes(
    config: &RecentNotesConfig,
    notes: &[(Arc<Note>, u64)],
) -> Vec<RecentNoteRow> {
    let mut notes: Vec<_> = notes
        .iter()
        .filter(|(note, _)| config.matches_tag(note))
        .collect();
    notes.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
    notes
        .into_iter()
        .take(config.count)
        .map(|(note, _)| {
            let body = note
                .content
                .lines()
                .skip_while(|line| line.starts_with("# ") || line.starts_with("Alias:"))
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default()
                .trim();
            let snippet = if body.len() > 120 {
                let end = body.floor_char_boundary(120);
                format!("{}…", &body[..end])
            } else {
                body.to_owned()
            };
            RecentNoteRow {
                note: note.clone(),
                title: note.alias.as_ref().unwrap_or(&note.title).clone(),
                snippet,
            }
        })
        .collect()
}

impl RecentNoteRow {
    pub fn action(&self, mode: NoteOpenMode) -> (Action, Option<String>) {
        match mode {
            NoteOpenMode::Panel => (
                Action {
                    label: self.title.clone(),
                    desc: "Note".into(),
                    action: format!("note:open:{}", self.note.slug),
                    args: None,
                },
                None,
            ),
            NoteOpenMode::Dialog => (
                Action {
                    label: "Notes".into(),
                    desc: "Note".into(),
                    action: "note:dialog".into(),
                    args: None,
                },
                Some(format!("note open {}", self.note.slug)),
            ),
            NoteOpenMode::Query => (
                Action {
                    label: "Open note".into(),
                    desc: "Note".into(),
                    action: "query:note open ".into(),
                    args: None,
                },
                Some(format!("note open {}", self.title)),
            ),
        }
    }
}

impl RecentNotesWidget {
    pub fn new(cfg: RecentNotesConfig) -> Self {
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
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut RecentNotesConfig, _ctx| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Show");
                let response = ui.add(egui::DragValue::new(&mut cfg.count).range(1..=50));
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "recent-notes/count",
                    "Recent note count",
                    crate::gui::jump_mode::TargetKind::Slider,
                );
                changed |= response.changed();
                ui.label("notes");
            });
            ui.horizontal(|ui| {
                ui.label("Filter by tag");
                let mut tag = cfg.filter_tag.clone().unwrap_or_default();
                let response = ui.text_edit_singleline(&mut tag);
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "recent-notes/filter-tag",
                    "Filter notes by tag",
                    crate::gui::jump_mode::TargetKind::TextEntry,
                );
                if response.changed() {
                    cfg.filter_tag = if tag.trim().is_empty() {
                        None
                    } else {
                        Some(tag.trim().to_string())
                    };
                    changed = true;
                }
            });
            let response = ui.checkbox(&mut cfg.show_snippet, "Show snippet");
            ctx.register_jump_mode_target(
                ui,
                &response,
                "recent-notes/show-snippet",
                "Show note snippets",
                crate::gui::jump_mode::TargetKind::Checkbox,
            );
            changed |= response.changed();
            let mode_anchor = "recent-notes/open-mode";
            let mode_popup = ctx.combo_popup_scope(mode_anchor);
            let mode_combo = egui::ComboBox::from_id_salt(ui.id().with("recent-notes-open-mode"))
                .selected_text(match cfg.open_mode {
                    NoteOpenMode::Panel => "Open note panel",
                    NoteOpenMode::Dialog => "Open note dialog",
                    NoteOpenMode::Query => "Fill query only",
                })
                .show_ui(ui, |ui| {
                    for (id, mode, label) in [
                        ("panel", NoteOpenMode::Panel, "Open note panel"),
                        ("dialog", NoteOpenMode::Dialog, "Open note dialog"),
                        ("query", NoteOpenMode::Query, "Fill query only"),
                    ] {
                        let response = ui.selectable_value(&mut cfg.open_mode, mode, label);
                        ctx.register_jump_mode_target_in_scope(
                            mode_popup.as_ref(),
                            ui,
                            &response,
                            format!("recent-notes/open-mode/{id}"),
                            "Note open mode option",
                            crate::gui::jump_mode::TargetKind::Selectable,
                        );
                        changed |= response.changed();
                    }
                });
            ctx.register_jump_mode_target(
                ui,
                &mode_combo.response,
                mode_anchor,
                "Note open mode",
                crate::gui::jump_mode::TargetKind::ComboBox,
            );
            changed
        })
    }

    fn refresh_cache(&mut self, ctx: &DashboardContext<'_>) {
        if self.last_notes_version == ctx.notes_version {
            return;
        }

        let snapshot = ctx.data_cache.snapshot();
        let notes: Vec<_> = snapshot
            .notes
            .iter()
            .filter(|note| self.cfg.matches_tag(note))
            .map(|note| (Arc::new(note.clone()), recent_note_modified_ts(note)))
            .collect();
        self.cached = project_recent_notes(&self.cfg, &notes);

        self.last_notes_version = ctx.notes_version;
    }
}

impl Default for RecentNotesWidget {
    fn default() -> Self {
        Self::new(RecentNotesConfig::default())
    }
}

impl Widget for RecentNotesWidget {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        self.refresh_cache(ctx);

        if self.cached.is_empty() {
            ui.label("No notes found");
            return None;
        }

        let mut clicked = None;
        let body_height = ui.text_style_height(&egui::TextStyle::Body);
        let small_height = ui.text_style_height(&egui::TextStyle::Small);
        let mut row_height = body_height + ui.spacing().item_spacing.y + 8.0;
        if self.cfg.show_snippet {
            row_height += small_height + 2.0;
        }
        row_height += small_height + 2.0;

        let scroll_id = ui.id().with("recent_notes_scroll");
        egui::ScrollArea::both()
            .id_salt(scroll_id)
            .auto_shrink([false; 2])
            .show_rows(ui, row_height, self.cached.len(), |ui, range| {
                for note in &self.cached[range] {
                    let (action, query_override) = note.action(self.cfg.open_mode);
                    let mut clicked_row = false;
                    ui.vertical(|ui| {
                        clicked_row |= ui
                            .add(
                                egui::Button::new(&note.title)
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .clicked();
                        if self.cfg.show_snippet {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&note.snippet).small())
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                        if !note.note.tags.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("#{}", note.note.tags.join(" #")))
                                        .small(),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                        ui.add_space(4.0);
                    });
                    if clicked_row {
                        clicked = Some(WidgetAction {
                            action,
                            query_override,
                        });
                    }
                }
            });

        clicked
    }

    fn on_config_updated(&mut self, settings: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<RecentNotesConfig>(settings.clone()) {
            self.cfg = cfg;
            self.last_notes_version = u64::MAX;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(slug: &str, tag: &str, alias: Option<&str>, content: String) -> Arc<Note> {
        Arc::new(Note {
            title: slug.into(),
            path: std::path::PathBuf::from(format!("{slug}.md")),
            content,
            tags: vec![tag.into()],
            links: Vec::new(),
            slug: slug.into(),
            alias: alias.map(str::to_owned),
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        })
    }

    #[test]
    fn recent_note_projection_preserves_order_alias_filter_limit_and_unicode() {
        let content = format!(
            "# Title\nAlias: Current Review\n\n{}é follows",
            "a".repeat(119)
        );
        let first = note("first", "REVIEW", Some("Current Review"), content);
        let second = note("second", "review", None, "Second".into());
        let excluded = note("excluded", "other", None, "Other".into());
        let old = note("old", "review", None, String::new());
        let notes = [
            (old, 0),
            (first.clone(), 3),
            (excluded, 4),
            (second.clone(), 3),
        ];
        let config = RecentNotesConfig {
            count: 2,
            filter_tag: Some("Review".into()),
            ..Default::default()
        };
        let rows = project_recent_notes(&config, &notes);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].note, first);
        assert_eq!(rows[1].note, second);
        assert_eq!(rows[0].title, "Current Review");
        assert_eq!(rows[0].snippet, format!("{}…", "a".repeat(119)));
        assert_eq!(
            rows[0].action(NoteOpenMode::Panel).0.action,
            "note:open:first"
        );
        assert_eq!(
            rows[0].action(NoteOpenMode::Dialog).1.as_deref(),
            Some("note open first")
        );
        assert_eq!(
            rows[0].action(NoteOpenMode::Query).0.action,
            "query:note open "
        );
    }
}
