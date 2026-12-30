//! Per-card refresh and display of the shared Recycle Bin snapshot.
use super::*;
use multi_launcher::dashboard::data_cache::RecycleBinSnapshot;
use multi_launcher::dashboard::widgets::{RecycleBinConfig, RefreshMode};
use std::time::{Duration, Instant};

struct Clock { last: Instant, requested: bool }

struct Publication {
    info: Option<RecycleBinSnapshot>,
    lease: Arc<AtomicBool>,
    claimed: Arc<AtomicBool>,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    source: Arc<Source>, lease: Arc<AtomicBool>, claimed: Arc<AtomicBool>,
}

impl Origin {
    pub(in crate::gpui_frontend) fn available(&self) -> bool {
        self.worker_current() && !self.claimed.load(Ordering::Acquire)
    }

    pub(in crate::gpui_frontend) fn claim_delivery(&self) -> bool {
        claim_once(self.worker_current(), &self.claimed)
    }

    pub(in crate::gpui_frontend) fn worker_current(&self) -> bool {
        self.lease.load(Ordering::Acquire) && self.source.claim(|snapshot|
            snapshot.generation == self.generation && snapshot.slots.iter().any(|slot|
                slot.identity == self.slot && matches!(slot.widget, Widget::RecycleBin { valid: true, .. })))
    }

    pub(in crate::gpui_frontend) fn scope_current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.worker_current() && root.dashboard_scope_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && root.dashboard_ui.recycle_bin.displayed.get(&self.slot).is_some_and(|p|
                p.info.is_some() && Arc::ptr_eq(&p.lease, &self.lease))
    }

    pub(in crate::gpui_frontend) fn action_current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.scope_current(root, window, cx) && root.dashboard_action_current(
            self.generation, &self.slot, self.epoch, self.revision, window, cx)
    }
}

fn claim_once(current: bool, claimed: &AtomicBool) -> bool {
    current && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

#[derive(Default)]
pub(super) struct Schedule {
    generation: Option<u64>,
    clocks: HashMap<SlotIdentity, Clock>,
    displayed: HashMap<SlotIdentity, Publication>,
    pending: Option<(u64, Vec<SlotIdentity>)>,
}

fn seconds(value: f32, min: f32) -> Duration {
    let value = if value.is_finite() { value.clamp(min, 31_536_000.0) } else { min };
    Duration::from_secs_f32(value)
}

fn refresh_mode(config: &RecycleBinConfig) -> RefreshMode {
    if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto {
        RefreshMode::Manual
    } else {
        config.refresh_mode
    }
}

fn refresh_tooltip(config: &RecycleBinConfig) -> String {
    match refresh_mode(config) {
        RefreshMode::Manual => "Manual refresh only.".into(),
        RefreshMode::Throttled => format!("Minimum refresh interval {:.0}s.",
            seconds(config.refresh_throttle_secs, 0.0).as_secs_f32()),
        RefreshMode::Auto => format!("Cached for {:.0}s. Refresh to update recycle bin stats immediately.",
            seconds(config.refresh_interval_secs, 1.0).as_secs_f32()),
    }
}

fn wait(config: &RecycleBinConfig, clock: &Clock, now: Instant) -> Option<Duration> {
    let mode = refresh_mode(config);
    let interval = seconds(config.refresh_interval_secs, 1.0);
    let throttle = seconds(config.refresh_throttle_secs, 0.0);
    let delay = if clock.requested {
        if mode == RefreshMode::Throttled { throttle } else { Duration::ZERO }
    } else {
        match mode {
            RefreshMode::Manual => return None,
            RefreshMode::Auto => interval,
            RefreshMode::Throttled => interval.max(throttle),
        }
    };
    Some(delay.saturating_sub(now.saturating_duration_since(clock.last)))
}

impl Schedule {
    pub(super) fn clear(&mut self) {
        for publication in self.displayed.values() { publication.lease.store(false, Ordering::Release); }
        *self = Self::default();
    }

    fn finish(&mut self, info: Option<RecycleBinSnapshot>) {
        if let Some((_, targets)) = self.pending.take() {
            for id in targets {
                if let Some(old) = self.displayed.insert(id, Publication {
                    info: info.clone(), lease: Arc::new(AtomicBool::new(true)), claimed: Arc::new(AtomicBool::new(false)),
                }) { old.lease.store(false, Ordering::Release); }
            }
        }
    }

    fn plan(&mut self, slots: &[Slot], generation: u64, now: Instant) -> Vec<SlotIdentity> {
        if self.generation != Some(generation) {
            self.clear();
            self.generation = Some(generation);
        }
        let mut due = Vec::new();
        for slot in slots {
            let Widget::RecycleBin { config, valid: true } = &slot.widget else { continue };
            let initial = now.checked_sub(seconds(config.refresh_interval_secs, 1.0)
                .max(seconds(config.refresh_throttle_secs, 0.0))).unwrap_or(now);
            let clock = self.clocks.entry(slot.identity.clone()).or_insert(Clock { last: initial, requested: true });
            if wait(config, clock, now).is_some_and(|delay| delay.is_zero()) {
                due.push(slot.identity.clone());
            }
        }
        due
    }

    pub(super) fn drive(&mut self, slots: &[Slot], generation: u64, visible: bool, now: Instant,
        bridge: &system_snapshot::Bridge, sender: &SyncSender<()>) {
        if !visible { self.clear(); return; }
        let due = self.plan(slots, generation, now);
        if let Some((ticket, _)) = &self.pending {
            let Some(result) = bridge.recycle_snapshot(*ticket) else { return; };
            self.finish(result.ok().and_then(|snapshot| snapshot.recycle_bin.clone()));
        }
        if due.is_empty() { return; }
        for id in &due {
            if let Some(clock) = self.clocks.get_mut(id) { clock.last = now; clock.requested = false; }
        }
        self.pending = Some((bridge.refresh_recycle(generation, sender), due));
    }

    pub(super) fn request(&mut self, id: &SlotIdentity) {
        if let Some(clock) = self.clocks.get_mut(id) { clock.requested = true; }
    }

    pub(super) fn heartbeat(&self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> Option<Duration> {
        if !visible || self.generation != Some(generation) { return None; }
        if self.pending.is_some() { return Some(Duration::from_millis(100)); }
        slots.iter().filter_map(|slot| {
            let Widget::RecycleBin { config, valid: true } = &slot.widget else { return None };
            wait(config, self.clocks.get(&slot.identity)?, now)
        }).min().map(|delay| delay.max(Duration::from_millis(16)))
    }
}

fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if value >= KB.powi(4) { format!("{:.2} TB", value / KB.powi(4)) }
    else if value >= KB.powi(3) { format!("{:.2} GB", value / KB.powi(3)) }
    else if value >= KB.powi(2) { format!("{:.1} MB", value / KB.powi(2)) }
    else if value >= KB { format!("{:.1} KB", value / KB) }
    else { format!("{bytes} B") }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn refresh_dashboard_recycle_bin(&mut self, origin: &Origin,
        window: &Window, cx: &mut Context<Self>) {
        if !origin.scope_current(self, window, cx) { return; }
        origin.lease.store(false, Ordering::Release);
        self.dashboard_ui.recycle_bin.request(&origin.slot);
        if let Some(snapshot) = self.dashboard_source.snapshot() { self.drive_dashboard_system(&snapshot, true); }
        self.dashboard_tick(cx);
        cx.notify();
    }

    pub(super) fn dashboard_recycle_bin_tile(&mut self, slot: &Slot, valid: bool, generation: u64,
        epoch: u64, revision: u64, jump: Option<DashboardJumpDraft>, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        if !valid { return tile.child(Label::new("Invalid Recycle Bin settings.")).into_any_element(); }
        let Widget::RecycleBin { config, .. } = &slot.widget else { return tile.into_any_element(); };
        let identity = slot.identity.clone();
        let refresh = Button::new("recycle-bin-refresh").small().label("Refresh").tooltip(refresh_tooltip(config))
            .on_click(cx.listener(move |root, _, window, cx| {
                if !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && root.dashboard_action_current(generation, &identity, epoch, revision, window, cx) {
                    root.dashboard_ui.recycle_bin.request(&identity);
                    if let Some(snapshot) = root.dashboard_source.snapshot() {
                        root.drive_dashboard_system(&snapshot, true);
                    }
                    root.dashboard_tick(cx);
                    cx.notify();
                }
            }));
        tile = tile.child(self.dashboard_ui.pinned_commands.wrap_card_control(
            refresh, &slot.identity, pinned_commands::CardControl::Refresh, jump.clone(), cx));
        match self.dashboard_ui.recycle_bin.displayed.get(&slot.identity) {
            None => tile.child(Label::new("Loading Recycle Bin…")).into_any_element(),
            Some(Publication { info: None, .. }) => tile.child(Label::new("Recycle bin data unavailable.")).into_any_element(),
            Some(Publication { info: Some(info), lease, claimed }) => {
                let origin = Origin { slot: slot.identity.clone(), generation, epoch, revision,
                    source: self.dashboard_source.clone(), lease: lease.clone(), claimed: claimed.clone() };
                let target = pinned_commands::CardControl::Clean(origin.clone());
                let available = origin.available();
                let clean = Button::new("recycle-bin-clean").small().label("Clean").disabled(!available)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.start_dashboard_recycle_clean(origin.clone(), window, cx);
                    }));
                tile.child(Label::new(format!("Size: {}", size(info.size_bytes))))
                    .child(Label::new(format!("Items: {}", info.items)))
                    .child(self.dashboard_ui.pinned_commands.wrap_card_control(
                        clean, &slot.identity, target, jump.filter(|_| available), cx)).into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: &str, mode: RefreshMode) -> Slot {
        Slot { identity: SlotIdentity::Id { id: id.into(), widget: "recycle_bin".into(), occurrence: 0 },
            widget: Widget::RecycleBin { config: RecycleBinConfig { refresh_mode: mode, ..Default::default() }, valid: true },
            overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1 }
    }

    #[::core::prelude::v1::test]
    fn refresh_help_matches_the_effective_schedule() {
        let mut config = RecycleBinConfig {
            refresh_interval_secs: 12.0,
            refresh_mode: RefreshMode::Auto,
            manual_refresh_only: false,
            ..Default::default()
        };
        assert_eq!(refresh_tooltip(&config), "Cached for 12s. Refresh to update recycle bin stats immediately.");
        config.manual_refresh_only = true;
        assert_eq!(refresh_tooltip(&config), "Manual refresh only.");
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 7.0;
        assert_eq!(refresh_tooltip(&config), "Minimum refresh interval 7s.");
        config.refresh_mode = RefreshMode::Manual;
        assert_eq!(refresh_tooltip(&config), "Manual refresh only.");
    }

    #[::core::prelude::v1::test]
    fn independent_manual_and_auto_targets_and_stale_generation() {
        let now = Instant::now();
        let slots = [slot("auto", RefreshMode::Auto), slot("manual", RefreshMode::Manual)];
        let mut schedule = Schedule::default();
        assert_eq!(schedule.plan(&slots, 1, now).len(), 2);
        for clock in schedule.clocks.values_mut() { clock.last = now; clock.requested = false; }
        assert_eq!(schedule.plan(&slots, 1, now + Duration::from_secs(60)), vec![slots[0].identity.clone()]);
        schedule.request(&slots[1].identity);
        assert_eq!(schedule.plan(&slots, 1, now).len(), 1);
        assert_eq!(schedule.plan(&slots, 2, now).len(), 2);
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(1024 * 1024), "1.0 MB");
        assert_eq!(size(0), "0 B");
    }

    #[::core::prelude::v1::test]
    fn rejected_refresh_releases_pending_and_can_be_requested_again() {
        let now = Instant::now();
        let slot = slot("manual", RefreshMode::Manual);
        let mut schedule = Schedule::default();
        schedule.plan(std::slice::from_ref(&slot), 1, now);
        schedule.clocks.get_mut(&slot.identity).unwrap().requested = false;
        schedule.pending = Some((4, vec![slot.identity.clone()]));
        schedule.finish(None);
        assert!(schedule.pending.is_none());
        assert!(schedule.displayed.get(&slot.identity).is_some_and(|p| p.info.is_none()));
        schedule.request(&slot.identity);
        assert_eq!(schedule.plan(std::slice::from_ref(&slot), 1, now), vec![slot.identity]);
    }

    #[::core::prelude::v1::test]
    fn painted_claim_survives_cancel_but_rejects_replay_and_replacement() {
        let lease = Arc::new(AtomicBool::new(true));
        let claimed = Arc::new(AtomicBool::new(false));
        let callback = claimed.clone();
        // Opening and canceling review never claims the painted action.
        assert!(!claimed.load(Ordering::Acquire));
        assert!(claim_once(lease.load(Ordering::Acquire), &callback));
        assert!(!claim_once(lease.load(Ordering::Acquire), &claimed));
        let replacement = Arc::new(AtomicBool::new(false));
        lease.store(false, Ordering::Release);
        assert!(!claim_once(lease.load(Ordering::Acquire), &replacement));
        assert!(claim_once(true, &replacement));
    }
}
