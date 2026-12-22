//! System settings accompanying the shared master audio snapshot.
use super::*;
use multi_launcher::actions::system::{get_power_plans, PowerPlan};
use multi_launcher::dashboard::widgets::{SystemControlsConfig, VolumeConfig};
use multi_launcher::brightness_service::{BrightnessCompletion, MonitorInventory};
use std::time::Instant;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Data {
    pub plans: Result<Vec<PowerPlan>, String>,
}

// Called on the shared audio refresh worker, never during rendering.
pub(super) fn read() -> Data {
    Data { plans: get_power_plans() }
}

#[derive(Default)]
pub(super) struct BrightnessState {
    generation: Option<u64>,
    slots: HashMap<SlotIdentity, BrightnessCard>,
}
struct BrightnessCard {
    lease: Arc<AtomicBool>,
    config: VolumeConfig,
    last: Option<Instant>,
    pending: bool,
    inventory: Option<Arc<MonitorInventory>>,
    error: Option<String>,
}
impl Drop for BrightnessCard {
    fn drop(&mut self) { self.lease.store(false, Ordering::Release); }
}
impl BrightnessState {
    pub(super) fn clear(&mut self) { self.generation = None; self.slots.clear(); }
    pub(super) fn request(&mut self, id: &SlotIdentity) {
        if let Some(card) = self.slots.get_mut(id) { card.pending = true; }
    }
    pub(super) fn basis(&self, id: &SlotIdentity) -> Option<Arc<MonitorInventory>> {
        let inventory = self.slots.get(id)?.inventory.as_ref()?;
        (inventory.has_complete_unique_targets()
            && inventory.entries.iter().filter(|entry| entry.target.is_some()).all(|entry|
                entry.unavailable.is_none() && entry.native_range.and_then(|range| range.percent().ok()) == entry.percent
                    && entry.percent.is_some())).then(|| inventory.clone())
    }
    pub(super) fn retire_bases(&mut self) {
        for card in self.slots.values_mut() {
            card.lease.store(false, Ordering::Release);
            card.lease = Arc::new(AtomicBool::new(true));
            card.inventory = None;
            card.pending = true;
        }
    }
    pub(super) fn display(&self, id: &SlotIdentity) -> String {
        let Some(card) = self.slots.get(id) else { return "Brightness unavailable.".into(); };
        if let Some(error) = &card.error { return format!("Brightness unavailable: {error}"); }
        let Some(inventory) = &card.inventory else { return "Checking brightness…".into(); };
        if !inventory.has_complete_unique_targets() { return "Brightness unavailable.".into(); }
        inventory.entries.first().filter(|entry| entry.target.is_some() && entry.unavailable.is_none()
            && entry.native_range.and_then(|range| range.percent().ok()) == entry.percent)
            .and_then(|entry| entry.percent.filter(|percent| *percent <= 100))
            .map(|value| format!("{value}%")).unwrap_or_else(|| "Brightness unavailable.".into())
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn retire_dashboard_brightness_bases(&mut self) {
        self.dashboard_ui.volume.brightness_mut().retire_bases();
    }

    pub(in crate::gpui_frontend) fn dashboard_brightness_batch_current(&self,
        receipt: &crate::gpui_frontend::brightness::DashboardBatchReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.dashboard_action_current(receipt.generation, &receipt.slot, receipt.epoch, receipt.revision, window, cx)
            && window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && receipt.authority.load(Ordering::Acquire) && receipt.lease.load(Ordering::Acquire)
            && self.dashboard_ui.volume.brightness().slots.get(&receipt.slot).is_some_and(|card|
                Arc::ptr_eq(&card.lease, &receipt.lease)
                    && card.inventory.as_ref().is_some_and(|inventory| Arc::ptr_eq(inventory, &receipt.inventory)))
    }

    pub(super) fn set_dashboard_brightness(&mut self, id: &SlotIdentity, generation: u64, epoch: u64,
        revision: u64, inventory: &Arc<MonitorInventory>, percent: u8, window: &mut Window, cx: &mut Context<Self>) {
        if !self.brightness.dashboard_idle() || window.has_active_prompt() || window.has_active_dialog(cx)
            || !self.brightness.inventory_is_authoritative(inventory)
            || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        let Some(card) = self.dashboard_ui.volume.brightness().slots.get(id) else { return; };
        if !card.inventory.as_ref().is_some_and(|live| Arc::ptr_eq(live, inventory)) { return; }
        let Some(focus) = window.focused(cx) else { return; };
        let Some(native) = self.native_window else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let authority = Arc::new(AtomicBool::new(true));
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let slot = id.clone();
        let lease = card.lease.clone();
        let current = authority.clone();
        let native_guard = Arc::new(move || current.load(Ordering::Acquire) && lease.load(Ordering::Acquire)
            && !admission.is_fenced() && command_epoch.load(Ordering::Acquire) == expected_epoch
            && crate::gpui_frontend::json_utility::native_host_current(&visibility, revision, Some(native), false)
            && native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
            && source.claim(|snapshot| super::volume::audio_slot(snapshot, generation, &slot, true)));
        let receipt = crate::gpui_frontend::brightness::DashboardBatchReceipt {
            slot: id.clone(), generation, epoch, revision, lease: card.lease.clone(),
            authority: authority.clone(), inventory: inventory.clone(), percent, native_guard,
        };
        if !self.dashboard_brightness_batch_current(&receipt, window, cx) { return; }
        let blur = authority.clone();
        let inactive = authority;
        let guard = Subscription::join(
            cx.on_blur(&focus, window, move |root, _, _| {
                blur.store(false, Ordering::Release); root.brightness.revoke_batch();
            }),
            cx.observe_window_activation(window, move |root, window, _| {
                if !window.is_window_active() { inactive.store(false, Ordering::Release); root.brightness.revoke_batch(); }
            }),
        );
        if let Err(error) = self.brightness.start_batch(receipt, guard, permit) {
            tracing::warn!(%error, "Dashboard brightness change rejected");
        }
        cx.notify();
    }
    pub(in crate::gpui_frontend) fn retire_dashboard_brightness(&mut self) {
        self.dashboard_ui.volume.clear_brightness();
        self.brightness.set_dashboard_active(false);
    }

    pub(super) fn drive_dashboard_brightness(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        if !visible { self.retire_dashboard_brightness(); return; }
        let configs: Vec<_> = snapshot.slots.iter().filter_map(|slot| match &slot.widget {
            Widget::SystemControls { config, valid: true } => Some((slot.identity.clone(), volume_config(config))),
            _ => None,
        }).collect();
        if configs.is_empty() { self.retire_dashboard_brightness(); return; }
        self.brightness.set_dashboard_active(true);
        self.brightness.dashboard_start();
        self.ensure_brightness_driver(cx);
        let state = self.dashboard_ui.volume.brightness_mut();
        if state.generation != Some(snapshot.generation) { state.clear(); state.generation = Some(snapshot.generation); }
        state.slots.retain(|id, _| configs.iter().any(|(candidate, _)| candidate == id));
        for (id, config) in configs {
            state.slots.entry(id).or_insert_with(|| BrightnessCard {
                lease: Arc::new(AtomicBool::new(true)), config, last: None, pending: false, inventory: None, error: None,
            });
        }
        if !self.brightness.dashboard_idle() { return; }
        let now = Instant::now();
        let mut targets: Vec<_> = self.dashboard_ui.volume.brightness().slots.iter()
            .filter(|(_, card)| super::volume::due(&card.config, card.last, card.pending, now))
            .map(|(id, card)| (id.clone(), card.lease.clone())).collect();
        if targets.is_empty() { return; }
        // A just-completed pane or dashboard read can satisfy initial/automatic
        // demand. Explicit Refresh always asks the helper again.
        if let Some(inventory) = self.brightness.recent_inventory() {
            let mut cached = Vec::new();
            targets.retain(|(id, lease)| {
                let reusable = self.dashboard_ui.volume.brightness().slots.get(id).is_some_and(|card| !card.pending);
                if reusable { cached.push((id.clone(), lease.clone())); }
                !reusable
            });
            for (id, _) in &cached {
                if let Some(card) = self.dashboard_ui.volume.brightness_mut().slots.get_mut(id) { card.last = Some(now); }
            }
            if !cached.is_empty() {
                self.accept_dashboard_brightness(
                    crate::gpui_frontend::brightness::DashboardReceipt { generation: snapshot.generation, targets: cached },
                    BrightnessCompletion::Refreshed(Ok(inventory)), cx);
            }
        }
        if targets.is_empty() { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let receipt = crate::gpui_frontend::brightness::DashboardReceipt { generation: snapshot.generation, targets: targets.clone() };
        if let Err(error) = self.brightness.dashboard_refresh(receipt, permit) {
            for (id, _) in targets {
                if let Some(card) = self.dashboard_ui.volume.brightness_mut().slots.get_mut(&id) {
                    card.last = Some(now); card.pending = false; card.error = Some(error.clone());
                }
            }
            return;
        }
        for (id, _) in targets {
            if let Some(card) = self.dashboard_ui.volume.brightness_mut().slots.get_mut(&id) {
                card.last = Some(now); card.pending = false;
            }
        }
    }

    pub(in crate::gpui_frontend) fn accept_dashboard_brightness(&mut self,
        receipt: crate::gpui_frontend::brightness::DashboardReceipt, result: BrightnessCompletion, cx: &mut Context<Self>) {
        if !self.dashboard_body_owned(cx) || !self.root_visibility.visible.load(Ordering::Acquire) { return; }
        for (id, lease) in receipt.targets {
            if !self.dashboard_source.claim(|snapshot| super::volume::audio_slot(snapshot, receipt.generation, &id, true)) { continue; }
            let Some(card) = self.dashboard_ui.volume.brightness_mut().slots.get_mut(&id) else { continue; };
            if !Arc::ptr_eq(&card.lease, &lease) || !lease.load(Ordering::Acquire) { continue; }
            match &result {
                BrightnessCompletion::Refreshed(Ok(inventory)) => { card.inventory = Some(Arc::new(inventory.clone())); card.error = None; }
                BrightnessCompletion::Refreshed(Err(error)) => { card.inventory = None; card.error = Some(crate::gpui_frontend::brightness::failure_message(error)); }
                _ => { card.inventory = None; card.error = Some("Monitor refresh cancelled.".into()); }
            }
        }
        cx.notify();
    }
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
    fn brightness_requires_complete_unique_current_physical_inventory() {
        let id = SlotIdentity::Id { id: "controls".into(), widget: "system_controls".into(), occurrence: 0 };
        let identity = serde_json::json!({"logical_device":"display","logical_index":0,"physical_index":0,"description":"Panel"});
        let entry = serde_json::json!({"id":1,"identity":identity,"target":{"session":13,"generation":5,"id":1,"identity":identity},
            "display_name":"Panel","native_range":{"minimum":0,"current":42,"maximum":100},"percent":42,"unavailable":null});
        let raw = serde_json::json!({"session":13,"generation":5,"entries":[entry],"topology_complete":true,"topology":[identity]});
        let mut state = BrightnessState::default();
        let mut inventory: MonitorInventory = serde_json::from_value(raw).unwrap();
        state.slots.insert(id.clone(), BrightnessCard { lease: Arc::new(AtomicBool::new(true)),
            config: VolumeConfig::default(), last: None, pending: false, inventory: Some(Arc::new(inventory.clone())), error: None });
        assert_eq!(state.display(&id), "42%");
        inventory.topology_complete = false;
        state.slots.get_mut(&id).unwrap().inventory = Some(Arc::new(inventory.clone()));
        assert_eq!(state.display(&id), "Brightness unavailable.");
        inventory.topology_complete = true;
        inventory.entries.push(inventory.entries[0].clone());
        state.slots.get_mut(&id).unwrap().inventory = Some(Arc::new(inventory));
        assert_eq!(state.display(&id), "Brightness unavailable.");
        let lease = state.slots[&id].lease.clone();
        state.clear();
        assert!(!lease.load(Ordering::Acquire));
    }
    #[::core::prelude::v1::test]
    fn active_plan_and_errors_are_distinct() {
        let plan = |name: &str, active| PowerPlan { guid: name.into(), name: name.into(), active };
        assert_eq!(plan_label(&Ok(vec![plan("first", false), plan("active", true)])), "active");
        assert_eq!(plan_label(&Ok(vec![plan("first", false)])), "Active power plan unavailable.");
        assert_eq!(plan_label(&Ok(vec![])), "No power plans available.");
        assert_eq!(plan_label(&Err("failed".into())), "Power plans unavailable: failed");
    }
}
