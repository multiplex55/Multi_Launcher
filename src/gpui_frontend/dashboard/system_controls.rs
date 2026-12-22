//! Read-only system settings accompanying the shared master audio snapshot.
use multi_launcher::actions::system::{get_main_display_brightness, get_power_plans, PowerPlan};
use multi_launcher::dashboard::widgets::{SystemControlsConfig, VolumeConfig};

#[derive(Clone)]
pub(super) struct Data {
    pub brightness: Option<u8>,
    pub plans: Result<Vec<PowerPlan>, String>,
}

// Called on the shared audio refresh worker, never during rendering.
pub(super) fn read() -> Data {
    Data { brightness: get_main_display_brightness(), plans: get_power_plans() }
}

pub(super) fn volume_config(config: &SystemControlsConfig) -> VolumeConfig {
    VolumeConfig {
        refresh_interval_secs: config.refresh_interval_secs,
        refresh_mode: config.refresh_mode,
        refresh_throttle_secs: config.refresh_throttle_secs,
        manual_refresh_only: config.manual_refresh_only,
    }
}

pub(super) fn plan_label(plans: &Result<Vec<PowerPlan>, String>) -> String {
    match plans {
        Err(error) => format!("Power plans unavailable: {error}"),
        Ok(plans) if plans.is_empty() => "No power plans available.".into(),
        Ok(plans) => {
            let mut active = plans.iter().filter(|plan| plan.active);
            match (active.next(), active.next()) {
                (Some(plan), None) => plan.name.clone(),
                _ => "Active power plan unavailable.".into(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn active_plan_and_errors_are_distinct() {
        let plan = |name: &str, active| PowerPlan { guid: name.into(), name: name.into(), active };
        assert_eq!(plan_label(&Ok(vec![plan("first", false), plan("active", true)])), "active");
        assert_eq!(plan_label(&Ok(vec![plan("first", false)])), "Active power plan unavailable.");
        assert_eq!(plan_label(&Ok(vec![])), "No power plans available.");
        assert_eq!(plan_label(&Err("failed".into())), "Power plans unavailable: failed");
    }
}
