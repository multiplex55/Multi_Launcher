//! Visible Dashboard audio snapshots and checked master output writes.
use super::*;
use multi_launcher::actions::system::master_volume::{self, MasterSnapshot};
use multi_launcher::dashboard::widgets::{VolumeConfig, RefreshMode, read_process_volumes, ProcessVolumeObservation};
use std::time::Instant;

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    slots: HashMap<SlotIdentity, Card>,
}

struct Card {
    lease: Arc<AtomicBool>,
    last: Option<Instant>,
    pending: bool,
    busy: bool,
    config: VolumeConfig,
    master: Option<MasterSnapshot>,
    processes: Result<Vec<ProcessVolumeObservation>, String>,
    error: Option<String>,
    guard: Option<Subscription>,
}

impl Drop for Card {
    fn drop(&mut self) { self.lease.store(false, Ordering::Release); }
}

fn duration(value: f32, minimum: f32) -> Duration {
    Duration::from_secs_f32(if value.is_finite() { value.clamp(minimum, 31_536_000.0) } else { minimum })
}

fn wait(config: &VolumeConfig, last: Option<Instant>, pending: bool, now: Instant) -> Option<Duration> {
    let Some(last) = last else { return Some(Duration::ZERO); };
    let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto { RefreshMode::Manual } else { config.refresh_mode };
    let interval = duration(config.refresh_interval_secs, 1.0);
    let throttle = duration(config.refresh_throttle_secs, 0.0);
    let due = match (pending, mode) {
        (true, RefreshMode::Throttled) => throttle,
        (true, _) => Duration::ZERO,
        (false, RefreshMode::Manual) => return None,
        (false, RefreshMode::Auto) => interval,
        (false, RefreshMode::Throttled) => interval.max(throttle),
    };
    Some(due.saturating_sub(now.saturating_duration_since(last)))
}

impl State {
    pub(super) fn clear(&mut self) { self.generation = None; self.slots.clear(); }
    pub(super) fn heartbeat(&self, visible: bool, now: Instant) -> Duration {
        if !visible { return Duration::from_secs(60); }
        self.slots.values().filter(|card| !card.busy)
            .filter_map(|card| wait(&card.config, card.last, card.pending, now))
            .min().unwrap_or(Duration::from_secs(60)).max(Duration::from_millis(16))
    }
    pub(super) fn needs_tick(&self) -> bool {
        self.slots.values().any(|card| !card.busy && wait(&card.config, card.last, card.pending, Instant::now()).is_some())
    }
}

fn process_labels(processes: &Result<Vec<ProcessVolumeObservation>, String>) -> Vec<String> {
    match processes {
        Err(error) => vec![format!("Audio sessions unavailable: {error}")],
        Ok(rows) if rows.is_empty() => vec!["No audio sessions found.".into()],
        Ok(rows) => rows.iter().map(|process| {
            let mute = match process.muted { Some(true) => " · muted", Some(false) => "", None => " · mute unavailable" };
            format!("{} (PID {}) · {}%{}", process.name, process.pid, process.value, mute)
        }).collect(),
    }
}

impl RootWindow {
    fn dashboard_volume_enabled(&self) -> bool {
        self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("volume"))
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "volume")
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "volume")
    }

    pub(super) fn drive_dashboard_volume(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        let enabled = self.dashboard_volume_enabled();
        let state = &mut self.dashboard_ui.volume;
        if !visible || !enabled { state.clear(); return; }
        if state.generation != Some(snapshot.generation) { state.clear(); state.generation = Some(snapshot.generation); }
        state.slots.retain(|id, _| snapshot.slots.iter().any(|slot| slot.identity == *id && matches!(slot.widget, Widget::Volume(_))));
        for slot in &snapshot.slots {
            let Widget::Volume(config) = &slot.widget else { continue; };
            let card = state.slots.entry(slot.identity.clone()).or_insert_with(|| Card {
                config: config.clone(), lease: Arc::new(AtomicBool::new(true)), last: None, pending: false,
                busy: false, master: None, processes: Err("Audio sessions not loaded.".into()), error: None, guard: None,
            });
            let now = Instant::now();
            if card.busy || !wait(config, card.last, card.pending, now).is_some_and(|delay| delay.is_zero()) { continue; }
            card.busy = true;
            card.last = Some(now);
            card.pending = false;
            let lease = card.lease.clone();
            let id = slot.identity.clone();
            let generation = snapshot.generation;
            let task = cx.background_executor().spawn(async move {
                let master = master_volume::read_default();
                let mut processes = read_process_volumes();
                if let Ok(rows) = &mut processes { rows.sort_by(|a,b| a.name.cmp(&b.name).then(a.pid.cmp(&b.pid))); }
                (master, processes)
            });
            cx.spawn(async move |root, cx| {
                let (master, processes) = task.await;
                let _ = root.update(cx, |root, cx| {
                    if !root.dashboard_body_owned(cx) || !root.root_visibility.visible.load(Ordering::Acquire) || !root.dashboard_volume_enabled()
                        || !root.dashboard_source.claim(|snapshot| current_slot(snapshot, generation, &id)) {
                        if root.dashboard_ui.volume.slots.get(&id).is_some_and(|card| Arc::ptr_eq(&card.lease, &lease)) {
                            root.dashboard_ui.volume.slots.remove(&id);
                        }
                        return;
                    }
                    let Some(card) = root.dashboard_ui.volume.slots.get_mut(&id) else { return; };
                    if !Arc::ptr_eq(&card.lease, &lease) || !lease.load(Ordering::Acquire) { return; }
                    card.busy = false;
                    card.processes = processes;
                    match master {
                        Ok(master) => { card.master = Some(master); card.error = None; }
                        Err(error) => { card.master = None; card.error = Some(error.to_string()); }
                    }
                    root.dashboard_tick(cx);
                    cx.notify();
                });
            }).detach();
        }
    }

    pub(super) fn dashboard_volume_tile(&self, slot: &Slot, generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>) -> AnyElement {
        let id = slot.identity.clone();
        let widget_id = format!("dashboard-volume-{id:?}");
        let card = self.dashboard_ui.volume.slots.get(&id);
        let refresh_id = id.clone();
        let mut tile = div().flex().flex_col().gap_1().child(Label::new("System volume"))
            .child(Button::new(SharedString::from(format!("{widget_id}-refresh"))).small().label("Refresh").disabled(card.is_none_or(|card| card.busy))
                .on_click(cx.listener(move |root, _, window, cx| {
                    if window.has_active_dialog(cx) || !root.dashboard_action_current(generation, &refresh_id, epoch, revision, window, cx) { return; }
                    if let Some(card) = root.dashboard_ui.volume.slots.get_mut(&refresh_id) { card.pending = true; }
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_volume(&snapshot, true, cx); }
                    root.dashboard_tick(cx);
                    cx.notify();
                })));
        let Some(card) = card else { return tile.child(Label::new("Volume unavailable.")).into_any_element(); };
        if let Some(error) = &card.error { tile = tile.child(Label::new(error.clone())); }
        if let Some(master) = &card.master {
            let percent = master.percent();
            tile = tile.child(Label::new(format!("{percent}%")));
            for (label, value) in [("−5", percent.saturating_sub(5)), ("−1", percent.saturating_sub(1)), ("+1", percent.saturating_add(1).min(100)), ("+5", percent.saturating_add(5).min(100))] {
                let id = id.clone();
                let master = master.clone();
                tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-{label}"))).small().label(label).disabled(card.busy || percent == value)
                    .on_click(cx.listener(move |root, _, window, cx| root.set_dashboard_volume(&id, generation, epoch, revision, &master, value, window, cx))));
            }
        }
        tile = tile.child(Label::new("Audio sessions"));
        for label in process_labels(&card.processes) { tile = tile.child(Label::new(label)); }
        tile.into_any_element()
    }

    fn set_dashboard_volume(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, master: &MasterSnapshot, percent: u8, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !self.dashboard_volume_enabled() || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || card.master.as_ref() != Some(master) { return; }
        let Ok(request) = master.relative_request(percent) else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
        let completed_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            master_volume::set_checked(&request, || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| current_slot(snapshot, generation, &target)))
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                if !Arc::ptr_eq(&card.lease, &completed_lease) { return; }
                card.guard = None;
                card.busy = false;
                match outcome {
                    Ok(ack) => { card.master = Some(ack.observed); card.error = None; }
                    Err(error) => { card.master = None; card.error = Some(error.to_string()); card.pending = true; }
                }
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{wait, process_labels};
    use multi_launcher::dashboard::widgets::ProcessVolumeObservation;
    use multi_launcher::dashboard::widgets::{VolumeConfig, RefreshMode};
    use std::time::{Duration, Instant};

    #[test]
    fn process_read_error_empty_and_unknown_mute_remain_distinct() {
        assert_eq!(process_labels(&Err("failed".into())), vec!["Audio sessions unavailable: failed"]);
        assert_eq!(process_labels(&Ok(vec![])), vec!["No audio sessions found."]);
        let row = ProcessVolumeObservation { pid: 4, name: "app".into(), value: 29, muted: None };
        assert!(process_labels(&Ok(vec![row]))[0].contains("mute unavailable"));
    }

    #[test]
    fn initial_manual_and_throttled_refresh() {
        let now = Instant::now();
        let mut config = VolumeConfig { manual_refresh_only: true, ..Default::default() };
        assert_eq!(wait(&config, None, false, now), Some(Duration::ZERO));
        assert_eq!(wait(&config, Some(now), false, now), None);
        assert_eq!(wait(&config, Some(now), true, now), Some(Duration::ZERO));
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 10.0;
        assert_eq!(wait(&config, Some(now), true, now), Some(Duration::from_secs(10)));
    }
}
