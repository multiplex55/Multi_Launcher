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
    pub const CAPTION: &str = "Opens weather for the configured location.";

    pub fn widget_action(&self, default_location: Option<&str>) -> WidgetAction {
        let location = self
            .location
            .as_deref()
            .or(default_location)
            .unwrap_or("your city");
        WidgetAction {
            action: Action {
                label: format!("Weather: {location}"),
                desc: "Weather".into(),
                action: self
                    .url
                    .clone()
                    .unwrap_or_else(|| Self::google_url(location)),
                args: None,
            },
            query_override: Some(format!("weather {location}")),
        }
    }

    fn google_url(location: &str) -> String {
        format!("https://www.google.com/search?q=weather+{location}")
    }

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
            self.url = Some(Self::google_url(location));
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
}

impl Widget for WeatherSiteWidget {
    fn render(
        &mut self,
        ui: &mut eframe::egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        let action = self.cfg.widget_action(ctx.default_location);
        let clicked = ui.button(&action.action.label).clicked();
        ui.label(WeatherSiteConfig::CAPTION);
        clicked.then_some(action)
    }
}

#[cfg(test)]
mod tests {
    use super::WeatherSiteConfig;

    #[test]
    fn weather_site_projection_preserves_literal_location_and_query() {
        for (configured, default, expected) in [
            (None, None, "your city"),
            (None, Some(""), ""),
            (None, Some("New York"), "New York"),
            (Some(""), Some("London"), ""),
            (Some("  São Paulo  "), Some("London"), "  São Paulo  "),
        ] {
            let config = WeatherSiteConfig {
                location: configured.map(str::to_owned),
                url: None,
            };
            let projected = config.widget_action(default);
            assert_eq!(projected.action.label, format!("Weather: {expected}"));
            assert_eq!(projected.action.desc, "Weather");
            assert_eq!(projected.action.args, None);
            assert_eq!(
                projected.action.action,
                format!("https://www.google.com/search?q=weather+{expected}")
            );
            assert_eq!(
                projected.query_override,
                Some(format!("weather {expected}"))
            );
        }
    }

    #[test]
    fn weather_site_projection_never_rewrites_an_explicit_target() {
        for url in [
            "",
            "https://example.invalid/?q=New%20York",
            "queryexec:other",
        ] {
            let config = WeatherSiteConfig {
                location: None,
                url: Some(url.into()),
            };
            assert_eq!(config.widget_action(Some("London")).action.action, url);
        }
    }
}
