//! Clipboard card projection of the shared Dashboard system refresh worker.
use super::*;
use multi_launcher::dashboard::{DashboardDataCache, DashboardDataSnapshot, DashboardRefreshRequest, DashboardRuntime};
use multi_launcher::dashboard::widgets::{RefreshMode, SystemStatusConfig};
use std::time::{Duration, Instant};

pub(super) fn enabled(slot: &Slot) -> bool {
    matches!(&slot.widget, Widget::ClipboardSnippets(config) if config.show_system)
        || matches!(&slot.widget, Widget::SystemStatus(_) | Widget::RecycleBin { .. } | Widget::GestureHealth | Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. })
}

#[derive(Default)]
pub(super) struct Bridge {
    generation: AtomicU64,
    requests: AtomicU64,
    gesture_requests: AtomicU64,
    recycle_requests: Mutex<(u64, u64)>,
    recycle_ticket: Mutex<Option<(u64, Option<u64>)>>,
    visible: AtomicBool,
    cache: Mutex<Option<DashboardDataCache>>,
}

impl Bridge {
    pub(super) fn refresh_recycle(&self, generation: u64, sender: &SyncSender<()>) -> u64 {
        self.request(generation, sender);
        let mut requests = self.recycle_requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let request = requests.0.wrapping_add(1).max(1);
        *requests = (request, generation);
        drop(requests);
        let _ = sender.try_send(());
        request
    }

    pub(super) fn recycle_snapshot(&self, request: u64) -> Option<Result<Arc<DashboardDataSnapshot>, ()>> {
        let (issued, ticket) = (*self.recycle_ticket.lock().ok()?)?;
        if issued < request { return None; }
        let Some(ticket) = ticket else { return Some(Err(())); };
        self.cache.lock().ok()?.as_ref()?.completed_snapshot(ticket).map(Ok)
    }

    pub(super) fn visibility(&self, visible: bool, sender: &SyncSender<()>) {
        if self.visible.swap(visible, Ordering::AcqRel) != visible {
            if !visible {
                self.recycle_requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1 = 0;
            }
            let _ = sender.try_send(());
        }
    }

    pub(super) fn refresh(&self, sender: &SyncSender<()>) {
        self.requests.fetch_add(1, Ordering::AcqRel);
        let _ = sender.try_send(());
    }

    pub(super) fn refresh_gestures(&self, sender: &SyncSender<()>) {
        self.gesture_requests.fetch_add(1, Ordering::AcqRel);
        let _ = sender.try_send(());
    }

    pub(super) fn request(&self, generation: u64, sender: &SyncSender<()>) {
        if self.generation.swap(generation, Ordering::AcqRel) != generation {
            let _ = sender.try_send(());
        }
    }

    pub(super) fn snapshot(&self) -> Option<Arc<DashboardDataSnapshot>> {
        self.cache.lock().ok()?.as_ref().map(DashboardDataCache::snapshot)
    }
}

#[derive(Default)]
pub(super) struct Worker {
    runtime: Option<DashboardRuntime>,
    slots: SystemSlots,
    requests: u64,
    gesture_requests: u64,
    recycle_requests: u64,
    gesture_sampled: HashSet<SlotIdentity>,
}

impl Worker {
    fn take_recycle_request(&mut self, slots: &[Slot], generation: u64, dashboard_enabled: bool, bridge: &Bridge) -> bool {
        let requests = bridge.recycle_requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (request, requested_generation) = *requests;
        if request == self.recycle_requests || requested_generation != generation || !dashboard_enabled
            || !bridge.visible.load(Ordering::Acquire) || bridge.generation.load(Ordering::Acquire) != generation
            || !slots.iter().any(|slot| matches!(slot.widget, Widget::RecycleBin { valid: true, .. })) {
            return false;
        }
        self.recycle_requests = request;
        true
    }

    pub(super) fn remap_slots(&mut self, retained: Vec<(SlotIdentity, SlotIdentity)>) {
        let previous = std::mem::take(&mut self.gesture_sampled);
        self.gesture_sampled.extend(retained.iter().filter_map(|(before, after)|
            previous.contains(before).then_some(after.clone())));
        self.slots.remap(retained);
    }

    pub(super) fn refresh(
        &mut self,
        slots: &[Slot],
        generation: u64,
        dashboard_enabled: bool,
        bridge: &Bridge,
        active: &Arc<AtomicBool>,
        wake: &Arc<HashWakeSignal>,
    ) {
        let visible = bridge.visible.load(Ordering::Acquire);
        let rendered = visible && bridge.generation.load(Ordering::Acquire) == generation;
        let requested = bridge.requests.load(Ordering::Acquire);
        let forced = self.requests != requested && dashboard_enabled && rendered;
        self.requests = requested;
        let gesture_requests = bridge.gesture_requests.load(Ordering::Acquire);
        let gesture_forced = self.gesture_requests != gesture_requests && dashboard_enabled && rendered;
        self.gesture_requests = gesture_requests;
        let recycle = self.take_recycle_request(slots, generation, dashboard_enabled, bridge);
        let recycle_requests = self.recycle_requests;
        let gestures: HashSet<_> = slots.iter().filter(|slot| matches!(slot.widget, Widget::GestureHealth | Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. }))
            .map(|slot| slot.identity.clone()).collect();
        self.gesture_sampled.retain(|id| gestures.contains(id));
        let new_gestures = dashboard_enabled && rendered && !gestures.is_subset(&self.gesture_sampled);
        if dashboard_enabled && rendered { self.gesture_sampled.extend(gestures.iter().cloned()); }
        let system = self.slots.observe(slots, dashboard_enabled && rendered) || forced;
        if !system && !recycle && !new_gestures && !(gesture_forced && !gestures.is_empty()) {
            return;
        }
        let runtime = self.runtime.get_or_insert_with(|| {
            let wake = wake.clone();
            let lifetime = active.clone();
            let runtime = DashboardRuntime::start(move || {
                if lifetime.load(Ordering::Acquire) {
                    wake.notify();
                }
            });
            *bridge.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(runtime.cache());
            runtime
        });
        if system { runtime.cache().request_refresh(DashboardRefreshRequest::SystemStatus); }
        if recycle {
            let ticket = runtime.cache().request_refresh_ticket(DashboardRefreshRequest::RecycleBin);
            *bridge.recycle_ticket.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((recycle_requests, ticket));
            if ticket.is_none() { wake.notify(); }
        }
        if new_gestures || (gesture_forced && !gestures.is_empty()) {
            runtime.cache().request_refresh(DashboardRefreshRequest::Gestures);
        }
    }
}

#[derive(Default)]
struct SystemSlots {
    sampled: HashSet<SlotIdentity>,
}

impl SystemSlots {
    fn remap(&mut self, retained: Vec<(SlotIdentity, SlotIdentity)>) {
        let previous = std::mem::take(&mut self.sampled);
        self.sampled.extend(retained.into_iter().filter_map(|(before, after)| {
            previous.contains(&before).then_some(after)
        }));
    }

    fn observe(&mut self, slots: &[Slot], rendered: bool) -> bool {
        let enabled: HashSet<_> = slots.iter()
            .filter(|slot| matches!(&slot.widget, Widget::ClipboardSnippets(config) if config.show_system))
            .map(|slot| &slot.identity).collect();
        self.sampled.retain(|key| enabled.contains(&key));
        if !rendered {
            return false;
        }
        let before = self.sampled.len();
        self.sampled.extend(enabled.into_iter().cloned());
        self.sampled.len() != before
    }
}

struct Clock {
    last: Instant,
    pending: bool,
}

#[derive(Default)]
pub(super) struct Schedule {
    generation: Option<u64>,
    clocks: HashMap<SlotIdentity, Clock>,
}

fn seconds(value: f32, minimum: f32) -> Duration {
    let value = if value.is_finite() { value.clamp(minimum, 31_536_000.0) } else { minimum };
    Duration::from_secs_f32(value)
}

fn wait(config: &SystemStatusConfig, elapsed: Duration, pending: bool) -> Option<Duration> {
    let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
        RefreshMode::Manual
    } else { config.refresh_mode };
    let interval = seconds(config.refresh_interval_secs, 1.0);
    let throttle = seconds(config.refresh_throttle_secs, 0.0);
    let due = match (pending, mode) {
        (true, RefreshMode::Throttled) => throttle,
        (true, _) => Duration::ZERO,
        (false, RefreshMode::Manual) => return None,
        (false, RefreshMode::Throttled) => interval.max(throttle),
        (false, RefreshMode::Auto) => interval,
    };
    Some(due.saturating_sub(elapsed))
}

impl Schedule {
    pub(super) fn clear(&mut self) {
        self.generation = None;
        self.clocks.clear();
    }

    pub(super) fn drive(&mut self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> bool {
        if !visible {
            self.clear();
            return false;
        }
        if self.generation != Some(generation) {
            self.clear();
            self.generation = Some(generation);
        }
        self.clocks.retain(|id, _| slots.iter().any(|slot|
            slot.identity == *id && matches!(slot.widget, Widget::SystemStatus(_))));
        let mut refresh = false;
        for slot in slots {
            let Widget::SystemStatus(config) = &slot.widget else { continue };
            let clock = self.clocks.entry(slot.identity.clone()).or_insert_with(|| Clock {
                last: now.checked_sub(seconds(config.refresh_interval_secs, 1.0)).unwrap_or(now),
                pending: false,
            });
            if wait(config, now.saturating_duration_since(clock.last), clock.pending)
                .is_some_and(|wait| wait.is_zero()) {
                clock.last = now;
                clock.pending = false;
                refresh = true;
            }
        }
        refresh
    }

    pub(super) fn request(&mut self, id: &SlotIdentity) {
        if let Some(clock) = self.clocks.get_mut(id) { clock.pending = true; }
    }

    pub(super) fn heartbeat(&self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> Option<Duration> {
        if !visible || self.generation != Some(generation) { return None; }
        slots.iter().filter_map(|slot| {
            let Widget::SystemStatus(config) = &slot.widget else { return None };
            let clock = self.clocks.get(&slot.identity)?;
            wait(config, now.saturating_duration_since(clock.last), clock.pending)
        }).min().map(|duration| duration.max(Duration::from_millis(16)))
    }
}

fn speed(value: f64) -> String {
    if value >= 1024.0 * 1024.0 { format!("{:.2} MB/s", value / (1024.0 * 1024.0)) }
    else if value >= 1024.0 { format!("{:.1} kB/s", value / 1024.0) }
    else { format!("{value:.0} B/s") }
}

fn rows(config: &SystemStatusConfig, snapshot: Option<&DashboardDataSnapshot>) -> Vec<(&'static str, String)> {
    let Some(status) = snapshot.and_then(|snapshot| snapshot.system_status.as_ref()) else {
        return vec![("dashboard-system-unavailable", "System data unavailable.".into())];
    };
    let mut rows = Vec::new();
    if config.show_cpu { rows.push(("dashboard-system-cpu", format!("CPU: {:.0}%", status.cpu_percent))); }
    if config.show_memory { rows.push(("dashboard-system-memory", format!("Mem: {:.0}%", status.mem_percent))); }
    if config.show_disk { rows.push(("dashboard-system-disk", format!("Disk: {:.0}%", status.disk_percent))); }
    if config.show_network { rows.push(("dashboard-system-network", format!("Net: ↓ {}  ↑ {}", speed(status.net_rx_per_sec), speed(status.net_tx_per_sec)))); }
    if config.show_volume { rows.push(("dashboard-system-volume", status.volume_percent.map_or_else(|| "Volume: unavailable".into(), |v| format!("Volume: {v}%")))); }
    if config.show_brightness { rows.push(("dashboard-system-brightness", status.brightness_percent.map_or_else(|| "Brightness: unavailable".into(), |v| format!("Brightness: {v}%")))); }
    rows
}

pub(super) fn tile(
    config: &ClipboardSnippetsConfig,
    snapshot: Option<&DashboardDataSnapshot>,
    cx: &App,
) -> AnyElement {
    if !config.show_system {
        return gpui::Empty.into_any_element();
    }
    let theme = appearance::current(cx);
    let metrics = theme.metrics;
    div().id("dashboard-system-snapshot").flex_shrink_0().flex().flex_col().items_start()
        .gap(px(metrics.item_spacing_y)).pt(px(metrics.item_spacing_y))
        .border_t_1().border_color(appearance::to_hsla(theme.palette.control_border))
        .child(Label::new("System snapshot").text_size(px(metrics.body_text_size)))
        // Labels created at one call site share a default GPUI element ID.
        .children(rows(&SystemStatusConfig { show_network: false, show_volume: false, show_brightness: false, ..Default::default() }, snapshot).into_iter().map(|(id, value)| {
            Label::new(value).id(id).text_size(px(metrics.body_text_size))
        }))
        .into_any_element()
}

pub(super) fn status_tile(
    slot: &SlotIdentity, config: &SystemStatusConfig, snapshot: Option<&DashboardDataSnapshot>, refresh: AnyElement,
) -> AnyElement {
    div().flex().flex_col().gap_1()
        .child(div().flex().items_center().justify_between()
            .child(Label::new(super::slot_heading(slot))).child(refresh))
        .children(rows(config, snapshot).into_iter().map(|(id, value)| Label::new(value).id(id)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{ClipboardSnippetsConfig, DashboardDataSnapshot, Slot, SlotIdentity, SystemSlots, Widget,
        SystemStatusConfig, RefreshMode, Schedule, Duration, Instant, rows, speed, wait};

    #[::core::prelude::v1::test]
    fn recycle_request_waits_for_generation_and_visibility_without_consuming() {
        use super::{Bridge, Worker, Ordering};
        let (tx, _rx) = std::sync::mpsc::sync_channel(1);
        let bridge = Bridge::default();
        let slot = Slot { identity: SlotIdentity::Id { id: "bin".into(), widget: "recycle_bin".into(), occurrence: 0 },
            widget: Widget::RecycleBin { config: Default::default(), valid: true },
            overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1 };
        let mut worker = Worker::default();
        bridge.visibility(true, &tx);
        *bridge.recycle_requests.lock().unwrap() = (1, 7);
        assert!(!worker.take_recycle_request(std::slice::from_ref(&slot), 7, true, &bridge));
        bridge.generation.store(7, Ordering::Release);
        assert!(worker.take_recycle_request(std::slice::from_ref(&slot), 7, true, &bridge));
        assert!(!worker.take_recycle_request(std::slice::from_ref(&slot), 7, true, &bridge));
        let next = bridge.refresh_recycle(7, &tx);
        bridge.visibility(false, &tx);
        bridge.visibility(true, &tx);
        assert!(!worker.take_recycle_request(std::slice::from_ref(&slot), 7, true, &bridge));
        let reveal = bridge.refresh_recycle(8, &tx);
        assert!(reveal > next);
        assert!(!worker.take_recycle_request(std::slice::from_ref(&slot), 7, true, &bridge));
        assert!(worker.take_recycle_request(std::slice::from_ref(&slot), 8, true, &bridge));
    }

    #[::core::prelude::v1::test]
    fn rejected_recycle_ticket_is_terminal_for_exact_request() {
        let bridge = super::Bridge::default();
        *bridge.recycle_ticket.lock().unwrap() = Some((4, None));
        assert!(bridge.recycle_snapshot(5).is_none());
        assert!(matches!(bridge.recycle_snapshot(4), Some(Err(()))));
    }

    fn slot(id: &str, show_system: bool) -> Slot {
        Slot {
            identity: SlotIdentity::Id { id: id.into(), widget: "clipboard_snippets".into(), occurrence: 0 },
            widget: Widget::ClipboardSnippets(ClipboardSnippetsConfig { show_system, ..Default::default() }),
            overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1,
        }
    }

    #[test]
    fn dashboard_system_snapshot_requests_once_per_rendered_enabled_incarnation() {
        let mut state = SystemSlots::default();
        assert!(!state.observe(&[slot("a", false)], true));
        assert!(!state.observe(&[slot("a", true), slot("b", true)], false));
        assert!(state.observe(&[slot("a", true), slot("b", true)], true));
        assert!(!state.observe(&[slot("a", true), slot("b", true)], true));
        assert!(!state.observe(&[slot("a", false), slot("b", true)], false));
        assert!(state.observe(&[slot("a", true), slot("b", true)], true));
        assert!(!state.observe(&[slot("a", true)], true));
        assert!(state.observe(&[slot("a", true), slot("b", true)], true));
    }

    #[test]
    fn dashboard_system_snapshot_retains_only_reused_widget_requests_after_reload() {
        let old = slot("old", true);
        let retained = slot("retained", true);
        let fresh = slot("fresh", true);
        let mut state = SystemSlots::default();
        assert!(state.observe(&[old.clone()], true));
        state.remap(vec![(old.identity, retained.identity.clone())]);
        assert!(!state.observe(&[retained.clone()], true));
        assert!(state.observe(&[retained, fresh], true));
    }

    #[test]
    fn clipboard_system_prefetch_survives_hide_and_show() {
        let slots = [slot("a", true)];
        let mut state = SystemSlots::default();
        assert!(state.observe(&slots, true));
        assert!(!state.observe(&slots, false));
        assert!(!state.observe(&slots, true));
    }

    #[test]
    fn dashboard_system_snapshot_uses_stock_rows_and_unavailable_fallback() {
        let config = SystemStatusConfig::default();
        let unavailable = [("dashboard-system-unavailable", String::from("System data unavailable."))];
        assert_eq!(rows(&config, None), unavailable);
        let mut snapshot = DashboardDataSnapshot::default();
        assert_eq!(rows(&config, Some(&snapshot)), unavailable);
        let status = snapshot.system_status.get_or_insert_with(Default::default);
        status.cpu_percent = 10.7;
        status.mem_percent = 53.2;
        status.disk_percent = 9.0;
        assert_eq!(rows(&config, Some(&snapshot)), [
            ("dashboard-system-cpu", String::from("CPU: 11%")),
            ("dashboard-system-memory", String::from("Mem: 53%")),
            ("dashboard-system-disk", String::from("Disk: 9%")),
            ("dashboard-system-network", String::from("Net: ↓ 0 B/s  ↑ 0 B/s")),
            ("dashboard-system-volume", String::from("Volume: unavailable")),
            ("dashboard-system-brightness", String::from("Brightness: unavailable")),
        ]);
    }

    #[test]
    fn dashboard_system_snapshot_row_ids_are_distinct_and_stable_as_values_change() {
        let mut snapshot = DashboardDataSnapshot::default();
        let config = SystemStatusConfig::default();
        let fallback = rows(&config, Some(&snapshot))[0].0;
        snapshot.system_status = Some(Default::default());
        let initial: Vec<_> = rows(&config, Some(&snapshot)).into_iter().map(|(id, _)| id).collect();
        let unique: std::collections::HashSet<_> = initial.iter().copied().collect();
        assert_eq!(unique.len(), 6);
        assert!(!unique.contains(fallback));
        snapshot.system_status.as_mut().unwrap().cpu_percent = 91.0;
        let changed: Vec<_> = rows(&config, Some(&snapshot)).into_iter().map(|(id, _)| id).collect();
        assert_eq!(initial, changed);
    }

    #[test]
    fn system_status_flags_and_units_match_stock() {
        let mut snapshot = DashboardDataSnapshot::default();
        let status = snapshot.system_status.get_or_insert_with(Default::default);
        status.net_rx_per_sec = 1024.0;
        status.net_tx_per_sec = 1024.0 * 1024.0;
        status.volume_percent = Some(42);
        status.brightness_percent = Some(17);
        let mut config = SystemStatusConfig::default();
        assert_eq!(rows(&config, Some(&snapshot))[3].1, "Net: ↓ 1.0 kB/s  ↑ 1.00 MB/s");
        assert_eq!(rows(&config, Some(&snapshot))[4].1, "Volume: 42%");
        assert_eq!(rows(&config, Some(&snapshot))[5].1, "Brightness: 17%");
        assert_eq!(speed(12.0), "12 B/s");
        for index in 0..6 {
            config = SystemStatusConfig::default();
            match index {
                0 => config.show_cpu = false, 1 => config.show_memory = false,
                2 => config.show_disk = false, 3 => config.show_network = false,
                4 => config.show_volume = false, _ => config.show_brightness = false,
            }
            let actual = rows(&config, Some(&snapshot));
            assert_eq!(actual.len(), 5);
            assert!(!actual.iter().any(|(id, _)| *id == [
                "dashboard-system-cpu", "dashboard-system-memory", "dashboard-system-disk",
                "dashboard-system-network", "dashboard-system-volume", "dashboard-system-brightness",
            ][index]));
        }
    }

    fn status_slot(id: &str, config: SystemStatusConfig) -> Slot {
        Slot { identity: SlotIdentity::Id { id: id.into(), widget: "system_status".into(), occurrence: 0 },
            widget: Widget::SystemStatus(config), overflow: Default::default(),
            row: 0, col: 0, row_span: 1, col_span: 1 }
    }

    #[test]
    fn system_status_schedule_legacy_throttle_and_manual_requests() {
        let mut config = SystemStatusConfig::default();
        config.manual_refresh_only = true;
        assert_eq!(wait(&config, Duration::from_secs(20), false), None);
        assert_eq!(wait(&config, Duration::ZERO, true), Some(Duration::ZERO));
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_interval_secs = 2.0;
        config.refresh_throttle_secs = 5.0;
        assert_eq!(wait(&config, Duration::from_secs(1), false), Some(Duration::from_secs(4)));
        assert_eq!(wait(&config, Duration::from_secs(1), true), Some(Duration::from_secs(4)));
        config.refresh_mode = RefreshMode::Manual;
        assert_eq!(wait(&config, Duration::from_secs(20), false), None);
    }

    #[test]
    fn system_status_schedule_is_per_slot_and_retires_on_hide_and_reload() {
        let now = Instant::now();
        let mut config = SystemStatusConfig::default();
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_interval_secs = 10.0;
        config.refresh_throttle_secs = 5.0;
        let slots = [status_slot("a", config.clone()), status_slot("b", config)];
        let mut schedule = Schedule::default();
        assert!(!schedule.drive(&slots, 1, false, now));
        assert!(schedule.drive(&slots, 1, true, now));
        assert!(!schedule.drive(&slots, 1, true, now));
        assert_eq!(schedule.heartbeat(&slots, 1, true, now), Some(Duration::from_secs(10)));
        schedule.request(&slots[0].identity);
        assert!(!schedule.drive(&slots, 1, true, now + Duration::from_secs(2)));
        let later = now + Duration::from_secs(5);
        assert!(schedule.drive(&slots, 1, true, later));
        assert!(!schedule.drive(&slots, 1, true, later));
        assert_eq!(schedule.heartbeat(&slots[..1], 1, true, later), Some(Duration::from_secs(10)));
        assert_eq!(schedule.heartbeat(&slots[1..], 1, true, later), Some(Duration::from_secs(5)));
        assert!(schedule.drive(&slots, 1, true, later + Duration::from_secs(5)));
        assert!(!schedule.drive(&slots, 1, false, later));
        assert!(schedule.drive(&slots, 2, true, now));
        assert!(schedule.heartbeat(&slots, 1, true, now).is_none());
    }
}
