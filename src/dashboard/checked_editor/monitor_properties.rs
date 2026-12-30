//! Sparse edits for the four Dashboard enumeration and monitoring widgets.
use super::{
    DashboardDraft, RawObject, SlotConfig, SlotToken, slot_defaults, to_raw_value, unique_object,
};
use crate::dashboard::widgets::{
    ProcessesConfig, RecycleBinConfig, RefreshMode, WindowsConfig, WindowsOverviewConfig,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MonitorProperty {
    Limit(usize),
    ShowClose(bool),
    Interval(f32),
    Mode(RefreshMode),
    Throttle(f32),
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorSettings {
    pub limit: Option<usize>,
    pub show_close: Option<bool>,
    pub interval: f32,
    pub mode: RefreshMode,
    pub throttle: f32,
}

fn config<T: Default + serde::de::DeserializeOwned>(slot: &SlotConfig) -> anyhow::Result<T> {
    if slot.settings.is_null() {
        return Ok(T::default());
    }
    anyhow::ensure!(
        slot.settings.is_object(),
        "Expected a widget settings object"
    );
    Ok(serde_json::from_value(slot.settings.clone())?)
}

impl MonitorSettings {
    pub fn read(slot: &SlotConfig) -> anyhow::Result<Self> {
        let (limit, show_close, interval, mode, throttle, manual) = match slot.widget.as_str() {
            "windows" => {
                let c: WindowsConfig = config(slot)?;
                (
                    Some(c.limit),
                    None,
                    c.refresh_interval_secs,
                    c.refresh_mode,
                    c.refresh_throttle_secs,
                    c.manual_refresh_only,
                )
            }
            "windows_overview" => {
                let c: WindowsOverviewConfig = config(slot)?;
                (
                    Some(c.limit),
                    Some(c.show_close),
                    c.refresh_interval_secs,
                    c.refresh_mode,
                    c.refresh_throttle_secs,
                    c.manual_refresh_only,
                )
            }
            "processes" => {
                let c: ProcessesConfig = config(slot)?;
                (
                    Some(c.limit),
                    None,
                    c.refresh_interval_secs,
                    c.refresh_mode,
                    c.refresh_throttle_secs,
                    c.manual_refresh_only,
                )
            }
            "recycle_bin" => {
                let c: RecycleBinConfig = config(slot)?;
                (
                    None,
                    None,
                    c.refresh_interval_secs,
                    c.refresh_mode,
                    c.refresh_throttle_secs,
                    c.manual_refresh_only,
                )
            }
            _ => anyhow::bail!("The selected widget is not a monitor"),
        };
        let mode = if manual && mode == RefreshMode::Auto {
            RefreshMode::Manual
        } else {
            mode
        };
        Ok(Self {
            limit,
            show_close,
            interval,
            mode,
            throttle,
        })
    }
}

impl DashboardDraft {
    pub fn set_monitor_property(
        &mut self,
        token: SlotToken,
        expected: &SlotConfig,
        property: MonitorProperty,
    ) -> anyhow::Result<bool> {
        use MonitorProperty::*;
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.token == token && &slot.slot == expected)
            .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?;
        let widget = slot.slot.widget.as_str();
        anyhow::ensure!(
            matches!(
                widget,
                "windows" | "windows_overview" | "processes" | "recycle_bin"
            ),
            "Monitor widget changed"
        );
        let mut raw = match slot.raw.get("settings", 6) {
            None => RawObject::new(),
            Some(value) if value.get().trim() == "null" => RawObject::new(),
            Some(value)
                if matches!(property, Reset) && !value.get().trim_start().starts_with('{') =>
            {
                RawObject::new()
            }
            Some(value) => unique_object(value.get().as_bytes())?,
        };
        if matches!(property, Reset) {
            for key in [
                "refresh_mode",
                "manual_refresh_only",
                "refresh_interval_secs",
                "refresh_throttle_secs",
            ] {
                raw.remove(key);
            }
            if widget != "recycle_bin" {
                raw.remove("limit");
            }
            if widget == "windows_overview" {
                raw.remove("show_close");
            }
        } else {
            let current = MonitorSettings::read(expected)?;
            let mut mode = current.mode;
            match property {
                Limit(n) => {
                    anyhow::ensure!(
                        current.limit.is_some() && (1..=25).contains(&n),
                        "Choose a limit from 1 to 25"
                    );
                    raw.insert("limit".into(), to_raw_value(&n)?);
                }
                ShowClose(show) => {
                    anyhow::ensure!(
                        current.show_close.is_some(),
                        "Close buttons are only available on Windows Overview"
                    );
                    raw.insert("show_close".into(), to_raw_value(&show)?);
                }
                Interval(seconds) | Throttle(seconds) => {
                    anyhow::ensure!(
                        (1.0..=300.0).contains(&seconds),
                        "Choose an interval from 1 to 300 seconds"
                    );
                    let key = if matches!(property, Throttle(_)) {
                        anyhow::ensure!(
                            mode == RefreshMode::Throttled,
                            "Minimum interval requires Throttled mode"
                        );
                        "refresh_throttle_secs"
                    } else {
                        "refresh_interval_secs"
                    };
                    raw.insert(key.into(), to_raw_value(&seconds)?);
                }
                Mode(selected) => mode = selected,
                Reset => unreachable!(),
            }
            // Normalize legacy Manual on the next checked edit. Explicit Auto must also
            // remove the old flag's override. Keep otherwise sparse settings sparse.
            let manual = mode == RefreshMode::Manual;
            if matches!(property, Mode(_))
                || expected
                    .settings
                    .get("manual_refresh_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    != manual
                || (manual
                    && expected
                        .settings
                        .get("refresh_mode")
                        .and_then(|v| v.as_str())
                        != Some("manual"))
            {
                raw.insert("refresh_mode".into(), to_raw_value(&mode)?);
                raw.insert("manual_refresh_only".into(), to_raw_value(&manual)?);
            }
        }
        let updated = to_raw_value(&raw)?;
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
    use MonitorProperty::*;
    use serde_json::json;

    #[test]
    fn monitor_properties_checked_sparse_fractional_edits_and_legacy_modes() {
        for widget in ["windows", "windows_overview", "processes", "recycle_bin"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("dashboard.json");
            std::fs::write(&path,json!({"slots":[{"widget":widget,"row":0,"col":0,"settings":{"manual_refresh_only":true,"opaque":{"key":[1,2]}}},{"widget":"windows","row":1,"col":0,"settings":null}]}).to_string()).unwrap();
            let mut draft = DashboardDraft::load(&path).unwrap();
            let token = draft.slots()[0].token;
            let sibling = draft.slots()[1].raw.raw().unwrap();
            let initial = draft.slots()[0].slot.clone();
            let settings = MonitorSettings::read(&initial).unwrap();
            assert_eq!(settings.mode, RefreshMode::Manual);
            assert_eq!(settings.limit.is_some(), widget != "recycle_bin");
            assert_eq!(settings.show_close.is_some(), widget == "windows_overview");
            for property in [
                Interval(0.99),
                Interval(f32::NAN),
                Interval(301.),
                Throttle(2.),
                Limit(0),
                Limit(26),
            ] {
                assert!(
                    draft
                        .set_monitor_property(token, &initial, property)
                        .is_err()
                );
            }
            assert!(
                draft
                    .set_monitor_property(token, &initial, Interval(2.25))
                    .unwrap()
            );
            assert!(draft.set_monitor_property(token, &initial, Reset).is_err());
            assert_eq!(draft.slots()[0].slot.settings["refresh_mode"], "manual");
            for property in [
                Mode(RefreshMode::Auto),
                Mode(RefreshMode::Throttled),
                Throttle(7.5),
            ] {
                let current = draft.slots()[0].slot.clone();
                assert!(
                    draft
                        .set_monitor_property(token, &current, property)
                        .unwrap()
                );
                assert_eq!(draft.slots()[0].slot.settings["manual_refresh_only"], false);
            }
            for (property, allowed) in [
                (ShowClose(false), widget == "windows_overview"),
                (Limit(25), widget != "recycle_bin"),
            ] {
                let current = draft.slots()[0].slot.clone();
                assert_eq!(
                    draft
                        .set_monitor_property(token, &current, property)
                        .is_ok(),
                    allowed
                );
            }
            let current = draft.slots()[0].slot.clone();
            assert_eq!(current.settings["refresh_interval_secs"], 2.25);
            assert_eq!(current.settings["refresh_throttle_secs"], 7.5);
            assert!(
                draft
                    .set_monitor_property(token, &current, Mode(RefreshMode::Manual))
                    .unwrap()
            );
            assert_eq!(draft.slots()[0].slot.settings["manual_refresh_only"], true);
            let current = draft.slots()[0].slot.clone();
            assert!(draft.set_monitor_property(token, &current, Reset).unwrap());
            assert_eq!(
                draft.slots()[0].slot.settings,
                json!({"opaque":{"key":[1,2]}})
            );
            assert_eq!(draft.slots()[1].raw.raw().unwrap().get(), sibling.get());
            draft.save(|| true).unwrap();
        }
    }

    #[test]
    fn monitor_properties_malformed_settings_require_explicit_reset_and_preserve_foreign_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path,br#"{"slots":[{"widget":"recycle_bin","row":0,"col":0,"settings":{"refresh_mode":"bad","limit":17,"show_close":true}},{"widget":"windows","row":1,"col":0,"settings":"broken"},{"widget":"system_status","row":2,"col":0,"settings":null}]}"#).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        for i in 0..3 {
            let slot = &draft.slots()[i];
            let (token, expected) = (slot.token, slot.slot.clone());
            assert!(MonitorSettings::read(&expected).is_err());
            assert!(
                draft
                    .set_monitor_property(token, &expected, Interval(2.))
                    .is_err()
            );
            assert_eq!(
                draft.set_monitor_property(token, &expected, Reset).is_ok(),
                i < 2
            );
        }
        assert_eq!(
            draft.slots()[0].slot.settings,
            json!({"limit":17,"show_close":true})
        );
        assert_eq!(draft.slots()[1].slot.settings, json!({}));
        assert!(
            MonitorSettings::read(&draft.slots()[1].slot)
                .unwrap()
                .limit
                .is_some()
        );
    }
}
