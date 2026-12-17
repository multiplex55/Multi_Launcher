use crate::actions::Action;
use crate::plugin::Plugin;
use crate::settings::NetUnit;
use eframe::egui;
use rates::{Counters, Rates};
use std::sync::Mutex;
use std::time::Instant;
use sysinfo::Networks;

mod rates;
pub use rates::NetworkSnapshot;

pub fn is_network_query(query: &str) -> bool {
    crate::common::strip_prefix_ci(query, "net").is_some_and(|rest| rest.trim().is_empty())
}

pub fn network_command() -> Action {
    Action {
        label: "net".into(),
        desc: "Network".into(),
        action: "query:net".into(),
        args: None,
    }
}

fn fmt_speed(bytes_per_sec: f64, unit: NetUnit) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    match unit {
        NetUnit::Auto => {
            if bytes_per_sec >= MB {
                format!("{:.2} MB/s", bytes_per_sec / MB)
            } else if bytes_per_sec >= KB {
                format!("{:.1} kB/s", bytes_per_sec / KB)
            } else {
                format!("{:.0} B/s", bytes_per_sec)
            }
        }
        NetUnit::B => format!("{:.0} B/s", bytes_per_sec),
        NetUnit::Kb => format!("{:.1} kB/s", bytes_per_sec / KB),
        NetUnit::Mb => format!("{:.2} MB/s", bytes_per_sec / MB),
    }
}

/// Display network usage per interface using the `net` prefix.
pub struct NetworkPlugin {
    sampler: Mutex<NetworkSampler>,
    settings: NetworkPluginSettings,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct NetworkPluginSettings {
    pub refresh_rate: f32,
    pub unit: NetUnit,
}

impl Default for NetworkPluginSettings {
    fn default() -> Self {
        Self {
            refresh_rate: 1.0,
            unit: NetUnit::Auto,
        }
    }
}

impl NetworkPluginSettings {
    /// Cold settings for a retained Search driver. Preserve the saved unit and
    /// legacy long intervals; keep the driver's minimum wait at the UI floor.
    pub fn from_saved(net_unit: NetUnit, override_value: Option<&serde_json::Value>) -> Self {
        let mut settings = override_value
            .and_then(|value| serde_json::from_value::<Self>(value.clone()).ok())
            .unwrap_or(Self {
                unit: net_unit,
                ..Self::default()
            });
        settings.refresh_rate = if settings.refresh_rate.is_finite() {
            settings.refresh_rate.max(0.1)
        } else {
            Self::default().refresh_rate
        };
        settings
    }
}

fn counters(networks: &Networks) -> impl Iterator<Item = Counters> + '_ {
    networks.iter().map(|(name, data)| Counters {
        name: name.clone(),
        received: data.received(),
        transmitted: data.transmitted(),
        total_received: data.total_received(),
        total_transmitted: data.total_transmitted(),
    })
}

/// A single owner's counter history. Default construction performs no IO.
#[derive(Default)]
pub struct NetworkSampler {
    state: Option<(Networks, Rates)>,
}

impl NetworkSampler {
    fn initialize() -> (Networks, Rates) {
        let mut networks = Networks::new_with_refreshed_list();
        networks.refresh(true);
        let rates = Rates::new(Instant::now(), counters(&networks));
        (networks, rates)
    }

    /// Run on the host's sampling worker. Only a due call reads counters again.
    pub fn sample(&mut self, settings: NetworkPluginSettings) -> NetworkSnapshot {
        let (networks, rates) = self.state.get_or_insert_with(Self::initialize);
        let now = Instant::now();
        if rates.due(now, settings.refresh_rate) {
            networks.refresh(true);
            rates.refresh(now, counters(networks))
        } else {
            rates.cached(now)
        }
    }
}

impl NetworkPlugin {
    pub fn new(unit: NetUnit) -> Self {
        Self {
            sampler: Mutex::new(NetworkSampler {
                state: Some(NetworkSampler::initialize()),
            }),
            settings: NetworkPluginSettings {
                unit,
                ..Default::default()
            },
        }
    }
}

impl Default for NetworkPlugin {
    fn default() -> Self {
        Self::new(NetUnit::Auto)
    }
}

impl Plugin for NetworkPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        if !is_network_query(query) {
            return Vec::new();
        }
        let Ok(mut sampler) = self.sampler.lock() else {
            return Vec::new();
        };
        sampler.sample(self.settings).actions(self.settings.unit)
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Show network usage per interface (prefix: `net`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![network_command()]
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(self.settings).ok()
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<NetworkPluginSettings>(value.clone()) {
            self.settings = cfg;
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: NetworkPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label("Refresh rate (s)");
            let response = ui.add(
                egui::DragValue::new(&mut cfg.refresh_rate)
                    .range(0.1..=60.0)
                    .speed(0.1),
            );
            crate::settings_editor::render::observe_scoped_settings_navigation_response(
                ui,
                &response,
                "plugin.network.refresh_rate",
                crate::gui::jump_mode::TargetKind::Slider,
            );
        });
        ui.horizontal(|ui| {
            ui.label("Units");
            let response = egui::ComboBox::from_id_salt("net_units")
                .selected_text(cfg.unit.to_string())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut cfg.unit, NetUnit::Auto, "Auto");
                    ui.selectable_value(&mut cfg.unit, NetUnit::B, "B/s");
                    ui.selectable_value(&mut cfg.unit, NetUnit::Kb, "kB/s");
                    ui.selectable_value(&mut cfg.unit, NetUnit::Mb, "MB/s");
                });
            crate::settings_editor::render::observe_scoped_settings_navigation_response(
                ui,
                &response.response,
                "plugin.network.units",
                crate::gui::jump_mode::TargetKind::ComboBox,
            );
        });
        self.settings = cfg;
        match serde_json::to_value(&cfg) {
            Ok(v) => *value = v,
            Err(e) => tracing::error!("failed to serialize network settings: {e}"),
        }
    }
}

impl NetworkPlugin {
    /// Clear the internal history of network statistics.
    pub fn clear_history(&self) {
        if let Ok(mut sampler) = self.sampler.lock()
            && let Some((_, rates)) = &mut sampler.state
        {
            rates.clear_history();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_query_and_command_are_passive_and_exact() {
        let sampler = NetworkSampler::default();
        for query in ["net", "NET", "Net  "] {
            assert!(is_network_query(query));
        }
        for query in ["", "ne", "network", "net address", "net:adapter", " net"] {
            assert!(!is_network_query(query));
        }
        assert_eq!(network_command().action, "query:net");
        assert!(sampler.state.is_none());
    }

    #[test]
    fn network_saved_override_preserves_unit_and_long_interval_without_spinning() {
        let saved = |rate| serde_json::json!({"unit": "mb", "refresh_rate": rate});
        let defaults = NetworkPluginSettings::from_saved(NetUnit::Kb, None);
        assert_eq!(defaults.unit, NetUnit::Kb);
        assert_eq!(defaults.refresh_rate, 1.0);
        assert_eq!(
            NetworkPluginSettings::from_saved(NetUnit::Kb, Some(&serde_json::json!({}))),
            defaults
        );
        for (rate, expected) in [(0.0, 0.1), (-1.0, 0.1), (2.5, 2.5), (90.0, 90.0)] {
            let settings = NetworkPluginSettings::from_saved(NetUnit::B, Some(&saved(rate)));
            assert_eq!(settings.unit, NetUnit::Mb);
            assert_eq!(settings.refresh_rate, expected);
        }
    }
}
