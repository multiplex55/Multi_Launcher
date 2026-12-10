use super::{
    BackgroundLoader, RefreshMode, TimedCache, Widget, WidgetAction, WidgetSettingsContext,
    WidgetSettingsUiResult, default_refresh_throttle_secs, edit_typed_settings,
    jump_response_clicked, refresh_schedule, refresh_settings_ui, run_refresh_schedule,
    submit_background_refresh,
};
use crate::actions::Action;
use crate::actions::tempfiles::{
    dashboard_alias_for, dashboard_file_name, dashboard_open_action, dashboard_remove_action,
};
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use crate::plugins::tempfile::list_files;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use super::render::RefreshSchedule;

fn default_limit() -> usize {
    8
}

fn default_refresh_interval() -> f32 {
    10.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TempfilesConfig {
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval_secs: f32,
    #[serde(default)]
    pub refresh_mode: RefreshMode,
    #[serde(default = "default_refresh_throttle_secs")]
    pub refresh_throttle_secs: f32,
    #[serde(default)]
    pub manual_refresh_only: bool,
}

impl Default for TempfilesConfig {
    fn default() -> Self {
        Self {
            limit: default_limit(),
            refresh_interval_secs: default_refresh_interval(),
            refresh_mode: RefreshMode::Auto,
            refresh_throttle_secs: default_refresh_throttle_secs(),
            manual_refresh_only: false,
        }
    }
}

impl TempfilesConfig {
    pub fn refresh_interval(&self) -> Duration {
        Duration::from_secs_f32(self.refresh_interval_secs.max(1.0))
    }

    fn schedule(&self) -> RefreshSchedule {
        refresh_schedule(
            self.refresh_interval(),
            self.refresh_mode,
            self.manual_refresh_only,
            self.refresh_throttle_secs,
        )
    }

    pub fn refresh_due(&self, elapsed: Duration, requested: bool) -> bool {
        self.refresh_wait(elapsed, requested) == Some(Duration::ZERO)
    }

    pub fn refresh_wait(&self, elapsed: Duration, requested: bool) -> Option<Duration> {
        let schedule = self.schedule();
        let interval = match (requested, schedule.mode) {
            (true, RefreshMode::Throttled) => schedule.throttle,
            (true, _) => Duration::ZERO,
            (false, RefreshMode::Manual) => return None,
            (false, _) => schedule.effective_interval(),
        };
        Some(interval.saturating_sub(elapsed))
    }

    pub fn refresh_tooltip(&self) -> String {
        let schedule = self.schedule();
        match schedule.mode {
            RefreshMode::Manual => "Manual refresh only.".to_string(),
            RefreshMode::Throttled => {
                format!("Minimum refresh interval {:.0}s.", schedule.throttle.as_secs_f32())
            }
            RefreshMode::Auto => format!(
                "Cached for {:.0}s. Refresh to update the tempfile list immediately.",
                self.refresh_interval_secs
            ),
        }
    }
}

#[derive(Clone, Debug)]
struct TempfileEntry {
    path: PathBuf,
    file_name: String,
    alias: Option<String>,
}

pub struct TempfilesWidget {
    cfg: TempfilesConfig,
    cache: TimedCache<Vec<TempfileEntry>>,
    error: Option<String>,
    loader: BackgroundLoader<usize, (Vec<TempfileEntry>, Option<String>)>,
    refresh_pending: bool,
}

impl TempfilesWidget {
    pub fn new(cfg: TempfilesConfig) -> Self {
        let interval = cfg.refresh_interval();
        Self {
            cfg,
            cache: TimedCache::new(Vec::new(), interval),
            error: None,
            loader: BackgroundLoader::new(Self::load_files),
            refresh_pending: false,
        }
    }

    pub fn settings_ui(
        ui: &mut egui::Ui,
        value: &mut serde_json::Value,
        ctx: &WidgetSettingsContext<'_>,
    ) -> WidgetSettingsUiResult {
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut TempfilesConfig, _ctx| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Show up to");
                let response = ui.add(egui::DragValue::new(&mut cfg.limit).range(1..=50));
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "limit",
                    "Temporary file limit",
                    crate::gui::jump_mode::TargetKind::Slider,
                );
                changed |= response.changed();
                ui.label("files");
            });
            changed |= refresh_settings_ui(
                ui,
                ctx,
                "tempfiles",
                &mut cfg.refresh_interval_secs,
                &mut cfg.refresh_mode,
                &mut cfg.refresh_throttle_secs,
                Some(&mut cfg.manual_refresh_only),
                "Tempfile listing is cached. The widget will skip refreshing until this many seconds have passed. Use Refresh to update immediately.",
            );
            changed
        })
    }

    fn update_interval(&mut self) {
        self.cache.set_interval(self.cfg.refresh_interval());
    }

    fn maybe_refresh(&mut self, ctx: &DashboardContext<'_>, repaint: &egui::Context) {
        self.update_interval();
        if let Some((entries, error)) = self.loader.poll() {
            self.error = error;
            self.cache.refresh(|data| *data = entries);
        }
        if run_refresh_schedule(
            ctx,
            self.cfg.schedule(),
            &mut self.refresh_pending,
            &mut self.cache.last_refresh,
        ) {
            submit_background_refresh(
                &mut self.loader,
                self.cfg.limit.max(1),
                repaint,
                &mut self.refresh_pending,
                &mut self.cache.last_refresh,
            );
        }
    }

    fn load_files(limit: usize) -> (Vec<TempfileEntry>, Option<String>) {
        let mut files = match list_files() {
            Ok(list) => list,
            Err(e) => return (Vec::new(), Some(format!("Failed to list temp files: {e}"))),
        };
        files.sort_by(|a, b| {
            let a_name = a
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_lowercase();
            let b_name = b
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_lowercase();
            a_name.cmp(&b_name)
        });
        if files.len() > limit {
            files.truncate(limit);
        }
        let entries = files
            .into_iter()
            .map(|path| {
                let file_name = dashboard_file_name(&path);
                let alias = dashboard_alias_for(&path);
                TempfileEntry {
                    path,
                    file_name,
                    alias,
                }
            })
            .collect();
        (entries, None)
    }

    fn add_action() -> Action {
        Action {
            label: "Create temp file".into(),
            desc: "Tempfile".into(),
            action: "tempfile:dialog".into(),
            args: None,
        }
    }

    fn clear_all_action() -> Action {
        Action {
            label: "Clear temp files".into(),
            desc: "Tempfile".into(),
            action: "tempfile:clear".into(),
            args: None,
        }
    }

}

impl Default for TempfilesWidget {
    fn default() -> Self {
        Self::new(TempfilesConfig::default())
    }
}

impl Widget for TempfilesWidget {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        self.maybe_refresh(ctx, ui.ctx());

        if let Some(err) = &self.error {
            ui.colored_label(egui::Color32::YELLOW, err);
        }

        let mut clicked = None;
        ui.horizontal(|ui| {
            let add_response = ui.button("Add");
            if jump_response_clicked(
                ui,
                ctx,
                &add_response,
                || "tempfile:add".into(),
                || "Add".into(),
                0,
            ) {
                let action = Self::add_action();
                clicked = Some(WidgetAction {
                    query_override: Some(action.label.clone()),
                    action,
                });
            }
            let clear_all_response = ui.button("Clear all");
            if jump_response_clicked(
                ui,
                ctx,
                &clear_all_response,
                || "tempfile:clear-all".into(),
                || "Clear all".into(),
                1,
            ) {
                let action = Self::clear_all_action();
                clicked = Some(WidgetAction {
                    query_override: Some(action.label.clone()),
                    action,
                });
            }
        });

        if clicked.is_some() {
            return clicked;
        }

        if self.cache.data.is_empty() {
            ui.label("No temp files found.");
            return None;
        }

        let row_height =
            ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y + 8.0;
        let scroll_id = ui.id().with("tempfiles_scroll");
        egui::ScrollArea::both()
            .id_salt(scroll_id)
            .auto_shrink([false; 2])
            .show_rows(ui, row_height, self.cache.data.len(), |ui, range| {
                for entry in &self.cache.data[range] {
                    ui.push_id(("tempfile", entry.path.as_path()), |ui| {
                        ui.horizontal(|ui| {
                            let display_name = entry.alias.as_deref().unwrap_or(&entry.file_name);
                            ui.add(
                                egui::Label::new(display_name)
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(entry.path.to_string_lossy());
                            if let Some(alias) = &entry.alias
                                && alias != &entry.file_name
                            {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("({})", entry.file_name))
                                            .small(),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                            let open_response = ui
                                .small_button("Open")
                                .on_hover_text("Open file (not folder)");
                            if jump_response_clicked(
                                ui,
                                ctx,
                                &open_response,
                                || format!("tempfile:{}:open", entry.path.to_string_lossy()),
                                || "Open".into(),
                                2,
                            ) {
                                let action = dashboard_open_action(&entry.path, display_name);
                                clicked = Some(WidgetAction {
                                    query_override: Some(action.label.clone()),
                                    action,
                                });
                            }
                            let clear_response = ui.small_button("Clear");
                            if jump_response_clicked(
                                ui,
                                ctx,
                                &clear_response,
                                || format!("tempfile:{}:clear", entry.path.to_string_lossy()),
                                || "Clear".into(),
                                3,
                            ) {
                                let action = dashboard_remove_action(&entry.path, display_name);
                                clicked = Some(WidgetAction {
                                    query_override: Some(action.label.clone()),
                                    action,
                                });
                            }
                        });
                    });
                }
            });

        clicked
    }

    fn on_config_updated(&mut self, settings: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<TempfilesConfig>(settings.clone()) {
            self.cfg = cfg;
            self.update_interval();
            self.cache.invalidate();
            self.refresh_pending = true;
        }
    }

    fn header_ui(&mut self, ui: &mut egui::Ui, ctx: &DashboardContext<'_>) -> Option<WidgetAction> {
        let response = ui.small_button("Refresh").on_hover_text(self.cfg.refresh_tooltip());
        if jump_response_clicked(
            ui,
            ctx,
            &response,
            || "refresh".into(),
            || "Refresh".into(),
            0,
        ) {
            self.refresh_pending = true;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, RefreshMode, TempfilesConfig};

    #[test]
    fn dashboard_tempfile_refresh_obeys_stock_manual_and_throttled_settings() {
        let mut config = TempfilesConfig {
            manual_refresh_only: true,
            refresh_interval_secs: 2.0,
            refresh_throttle_secs: 5.0,
            ..TempfilesConfig::default()
        };
        assert_eq!(config.refresh_wait(Duration::from_secs(30), false), None);
        assert!(config.refresh_due(Duration::ZERO, true));
        config.refresh_mode = RefreshMode::Throttled;
        assert!(!config.refresh_due(Duration::from_secs(4), true));
        assert!(config.refresh_due(Duration::from_secs(5), false));
        config.refresh_mode = RefreshMode::Auto;
        config.manual_refresh_only = false;
        assert!(config.refresh_due(Duration::from_secs(2), false));
    }
}
