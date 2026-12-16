use super::{
    Widget, WidgetAction, WidgetSettingsContext, WidgetSettingsUiResult, edit_typed_settings,
};
use crate::actions::Action;
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WeatherSiteConfig {
    pub location: Option<String>,
    pub url: Option<String>,
}

impl WeatherSiteConfig {
    /// The URL is seeded once. Later location changes leave the literal template intact.
    pub(crate) fn materialize(&mut self, default_location: Option<&str>) -> bool {
        let mut changed = false;
        if self.location.is_none()
            && let Some(location) = default_location
        {
            self.location = Some(location.to_owned());
            changed = true;
        }
        if self.url.is_none()
            && let Some(location) = &self.location
        {
            self.url = Some(format!(
                "https://www.google.com/search?q=weather+{location}"
            ));
            changed = true;
        }
        changed
    }

    pub(crate) fn edited_text(text: String) -> Option<String> {
        (!text.trim().is_empty()).then_some(text)
    }
}

#[derive(Default)]
pub struct WeatherSiteWidget {
    cfg: WeatherSiteConfig,
}

impl WeatherSiteWidget {
    pub fn new(cfg: WeatherSiteConfig) -> Self {
        Self { cfg }
    }

    pub fn settings_ui(
        ui: &mut egui::Ui,
        value: &mut serde_json::Value,
        ctx: &WidgetSettingsContext<'_>,
    ) -> WidgetSettingsUiResult {
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut WeatherSiteConfig, ctx| {
            let mut changed = cfg.materialize(ctx.default_location);
            let default_location = ctx.default_location.map(str::to_string);
            ui.horizontal(|ui| {
                ui.label("Location");
                let mut text = cfg.location.clone().unwrap_or_default();
                let response = ui.text_edit_singleline(&mut text);
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "weather-site/location",
                    "Weather location",
                    crate::gui::jump_mode::TargetKind::TextEntry,
                );
                if response.changed() {
                    cfg.location = WeatherSiteConfig::edited_text(text);
                    changed = true;
                }
            });
            if let Some(loc) = default_location {
                ui.horizontal(|ui| {
                    ui.label("Dashboard default");
                    ui.monospace(&loc);
                    let response = ui.button("Use default");
                    ctx.register_jump_mode_target(
                        ui,
                        &response,
                        "weather-site/use-default",
                        "Use dashboard default location",
                        crate::gui::jump_mode::TargetKind::Button,
                    );
                    if response.clicked() {
                        cfg.location = Some(loc);
                        changed = true;
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label("URL template");
                let mut url = cfg.url.clone().unwrap_or_default();
                let response = ui.text_edit_singleline(&mut url);
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "weather-site/url-template",
                    "Weather URL template",
                    crate::gui::jump_mode::TargetKind::TextEntry,
                );
                if response.changed() {
                    cfg.url = WeatherSiteConfig::edited_text(url);
                    changed = true;
                }
            });
            changed
        })
    }

    fn effective_location<'a>(&'a self, ctx: &'a DashboardContext<'_>) -> Option<&'a str> {
        self.cfg.location.as_deref().or(ctx.default_location)
    }
}

impl Widget for WeatherSiteWidget {
    fn render(
        &mut self,
        ui: &mut eframe::egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        let loc = self.effective_location(ctx).unwrap_or("your city");
        let url = self
            .cfg
            .url
            .clone()
            .unwrap_or_else(|| format!("https://www.google.com/search?q=weather+{loc}"));
        let label = format!("Weather: {loc}");
        let clicked = ui.button(&label).clicked();
        ui.label("Opens weather for the configured location.");
        if clicked {
            return Some(WidgetAction {
                action: Action {
                    label,
                    desc: "Weather".into(),
                    action: url,
                    args: None,
                },
                query_override: Some(format!("weather {loc}")),
            });
        }
        None
    }
}
