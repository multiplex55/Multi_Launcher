//! Processes card backed by the process search owner's identity snapshot.
use super::*;
use super::super::process_search::DashboardProjection;
use multi_launcher::dashboard::widgets::{ProcessesConfig, RefreshMode};
use multi_launcher::plugins::processes::ProcessIdentity;
use std::time::{Duration, Instant};

struct Schedule { last: Instant, requested: bool }

#[derive(Default)]
pub(super) struct State {
    schedules: HashMap<SlotIdentity, Schedule>,
    generation: Option<u64>,
    projection: Option<Arc<DashboardProjection>>,
    lease: Arc<AtomicBool>,
    settlement: Arc<AtomicBool>,
    awaiting: bool,
}

impl State {
    pub(super) fn revoke_paint(&self) { self.lease.store(false, Ordering::Release); }
    pub(super) fn revoke(&self) {
        self.revoke_paint();
        self.settlement.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    projection: Arc<DashboardProjection>, lease: Arc<AtomicBool>, settlement: Arc<AtomicBool>,
    claimed: Arc<AtomicBool>, action: Action, identity: ProcessIdentity, operation: Operation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation { Switch, Kill }

impl Origin {
    pub(in crate::gpui_frontend) fn action(&self) -> Action { self.action.clone() }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        claim_once(self.current(), &self.claimed)
    }
    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.lease.load(Ordering::Acquire) && self.source_current()
    }
    fn source_current(&self) -> bool {
        self.projection.current()
            && self.source.claim(|snapshot| snapshot.generation == self.generation
                && snapshot.slots.iter().any(|slot| &slot.identity == &self.slot
                    && matches!(&slot.widget, Widget::Processes { config, valid: true } if config.limit > 0)))
            && match self.operation {
                Operation::Switch => self.projection.switch_authority(&self.action, self.identity).is_some(),
                Operation::Kill => self.projection.kill_authority(&self.action, self.identity).is_some(),
            }
    }
    pub(in crate::gpui_frontend) fn settlement_current(&self) -> bool {
        settlement_claim_current(&self.claimed, &self.settlement) && self.source_current()
    }

    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.current() && root.dashboard_processes_enabled()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && root.dashboard_ui.processes.projection.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.projection))
    }

    pub(in crate::gpui_frontend) fn authority(&self) -> Option<super::super::process_search::Authority> {
        (self.operation == Operation::Switch && self.current()).then(|| self.projection.switch_authority(&self.action, self.identity)).flatten()
    }

    pub(in crate::gpui_frontend) fn kill_authority(&self) -> Option<super::super::process_search::KillAuthority> {
        (self.operation == Operation::Kill && self.current()).then(|| self.projection.kill_authority(&self.action, self.identity)).flatten()
    }
}

pub(super) fn enabled(snapshot: &Snapshot) -> bool {
    snapshot.slots.iter().any(|slot| matches!(&slot.widget, Widget::Processes { valid: true, .. }))
}

fn due(config: &ProcessesConfig, schedule: &Schedule, now: Instant) -> bool {
    let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto { RefreshMode::Manual } else { config.refresh_mode };
    let interval = seconds(config.refresh_interval_secs, 1.0);
    let throttle = seconds(config.refresh_throttle_secs, 0.0);
    let elapsed = now.saturating_duration_since(schedule.last);
    if schedule.requested { return mode != RefreshMode::Throttled || elapsed >= throttle; }
    match mode {
        RefreshMode::Manual => false,
        RefreshMode::Auto => elapsed >= interval,
        RefreshMode::Throttled => elapsed >= interval.max(throttle),
    }
}

fn seconds(value: f32, minimum: f32) -> Duration {
    Duration::try_from_secs_f32(value.max(minimum)).unwrap_or(Duration::from_secs(300))
}

fn claim_once(current: bool, claimed: &AtomicBool) -> bool {
    current && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

fn settlement_claim_current(claimed: &AtomicBool, settlement: &AtomicBool) -> bool {
    claimed.load(Ordering::Acquire) && settlement.load(Ordering::Acquire)
}

fn grouped(rows: &[(Action, Option<ProcessIdentity>)], limit: usize) -> Vec<(String, Option<(Action, Option<ProcessIdentity>)>, Option<(Action, Option<ProcessIdentity>)>)> {
    let mut groups: Vec<(String, Option<(Action, Option<ProcessIdentity>)>, Option<(Action, Option<ProcessIdentity>)>)> = Vec::new();
    for (action, identity) in rows {
        let index = groups.iter().position(|(desc, _, _)| desc == &action.desc).unwrap_or_else(|| {
            groups.push((action.desc.clone(), None, None)); groups.len() - 1
        });
        let group = &mut groups[index];
        let label = action.label.to_lowercase();
        if label.starts_with("switch to") { group.1 = Some((action.clone(), *identity)); }
        else if label.starts_with("kill") { group.2 = Some((action.clone(), *identity)); }
        else if group.1.is_none() { group.1 = Some((action.clone(), *identity)); }
    }
    groups.sort_by_key(|(desc, _, _)| std::cmp::Reverse(desc.strip_prefix("PID ").and_then(|pid| pid.parse::<u32>().ok()).unwrap_or(0)));
    groups.truncate(limit);
    groups
}

impl RootWindow {
    pub(super) fn dashboard_processes_enabled(&self) -> bool {
        let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        enabled.as_ref().is_none_or(|set| set.contains("processes"))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "processes")
    }

    pub(in crate::gpui_frontend) fn drive_dashboard_processes(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.dashboard_source.snapshot() else { return; };
        let active = self.root_visibility.active.load(Ordering::Acquire);
        let eligible = self.dashboard_body_owned(cx) && self.root_visibility.visible.load(Ordering::Acquire)
            && self.dashboard_processes_enabled() && !self.restart_admission.is_fenced() && enabled(&snapshot);
        let state = &mut self.dashboard_ui.processes;
        if !eligible { state.revoke(); return; }
        if !active { state.revoke_paint(); return; }
        let now = Instant::now();
        if state.generation != Some(snapshot.generation) {
            state.revoke();
            state.generation = Some(snapshot.generation);
            state.schedules.clear();
            state.projection = None;
            state.awaiting = false;
        }
        let mut requested = false;
        for slot in &snapshot.slots {
            let Widget::Processes { config, valid: true } = &slot.widget else { continue; };
            let initial = now.checked_sub(seconds(config.refresh_interval_secs, 1.0)
                .max(seconds(config.refresh_throttle_secs, 0.0))).unwrap_or(now);
            let schedule = state.schedules.entry(slot.identity.clone()).or_insert(Schedule { last: initial, requested: true });
            if force || due(config, schedule, now) {
                requested = true;
                schedule.last = now;
                schedule.requested = false;
            }
        }
        if requested {
            let refresh = state.projection.is_some() || force;
            state.revoke();
            state.projection = None;
            state.awaiting = true;
            if let Some(projection) = self.search_catalog.providers.processes.dashboard_projection(refresh) {
                state.projection = Some(Arc::new(projection));
                state.awaiting = false;
            }
            cx.notify();
        } else if state.awaiting {
            if let Some(projection) = self.search_catalog.providers.processes.dashboard_projection(false) {
                state.projection = Some(Arc::new(projection));
                state.awaiting = false;
                cx.notify();
            }
        }
        if !state.lease.load(Ordering::Acquire) && state.projection.as_ref().is_some_and(|p| p.current()) {
            state.revoke();
            state.lease = Arc::new(AtomicBool::new(true));
            state.settlement = Arc::new(AtomicBool::new(true));
        }
    }

    pub(super) fn dashboard_process_list_tile(&self, slot: &Slot, config: &ProcessesConfig, valid: bool, generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        if !valid { return tile.child(Label::new("Invalid Processes settings.")).into_any_element(); }
        let identity = slot.identity.clone();
        tile = tile.child(Button::new("dashboard-processes-refresh").small().label("Refresh")
            .on_click(cx.listener(move |root, _, window, cx| {
                if !root.dashboard_processes_enabled() || !root.dashboard_action_current(generation, &identity, epoch, revision, window, cx)
                    || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
                if let Some(schedule) = root.dashboard_ui.processes.schedules.get_mut(&identity) { schedule.requested = true; }
                root.drive_dashboard_processes(false, cx);
                cx.notify();
            })));
        if !self.dashboard_processes_enabled() { return tile.child(Label::new("Processes unavailable.")).into_any_element(); }
        let state = &self.dashboard_ui.processes;
        let Some(projection) = state.projection.as_ref() else {
            return tile.child(Label::new("Loading processes…")).into_any_element();
        };
        if !projection.current() { tile = tile.child(Label::new("Refresh required to activate these processes.")); }
        let rows = grouped(&projection.rows, config.limit);
        if rows.is_empty() { return tile.child(Label::new("No processes found.")).into_any_element(); }
        for (index, (desc, switch, kill)) in rows.into_iter().enumerate() {
            let mut row = div().id(SharedString::from(format!("dashboard-process-{index}"))).flex().items_center().gap_1();
            if let Some((action, identity)) = switch {
                let origin = identity.map(|identity| Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                    generation, epoch, revision, projection: projection.clone(), lease: state.lease.clone(), settlement: state.settlement.clone(),
                    claimed: Arc::new(AtomicBool::new(false)), action: action.clone(), identity, operation: Operation::Switch });
                row = row.child(Button::new("switch").small().label(action.label.clone()).disabled(origin.as_ref().is_none_or(|origin| !origin.current()))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if let Some(origin) = &origin && origin.current_ui(root, window, cx)
                            && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                            root.start_dashboard_process_switch(origin.clone(), window, cx);
                        }
                    })));
            }
            if let Some((action, identity)) = kill {
                let origin = identity.map(|identity| Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                    generation, epoch, revision, projection: projection.clone(), lease: state.lease.clone(), settlement: state.settlement.clone(),
                    claimed: Arc::new(AtomicBool::new(false)), action, identity, operation: Operation::Kill });
                row = row.child(Button::new("kill").small().label("Kill").disabled(origin.as_ref().is_none_or(|origin| !origin.current()))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if let Some(origin) = &origin && origin.current_ui(root, window, cx)
                            && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                            root.start_dashboard_process_kill(origin.clone(), window, cx);
                        }
                    })));
            }
            tile = tile.child(row.child(Label::new(desc).text_size(px(12.0))));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(label: &str, pid: u32) -> Action {
        Action { label: label.into(), desc: format!("PID {pid}"), action: String::new(), args: None }
    }

    #[::core::prelude::v1::test]
    fn grouping_orders_by_pid_and_limits_groups_without_inventing_identity() {
        let id = ProcessIdentity::from_snapshot(42, 123);
        let rows = vec![
            (action("Switch to first", 42), id),
            (action("Kill first", 42), id),
            (action("Switch to unknown", 99), None),
            (action("Switch to last", 1), ProcessIdentity::from_snapshot(1, 7)),
        ];
        let groups = grouped(&rows, 2);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "PID 99");
        assert!(groups[0].1.as_ref().unwrap().1.is_none());
        assert_eq!(groups[1].0, "PID 42");
        assert_eq!(groups[1].1.as_ref().unwrap().1, id);
        assert!(groups[1].2.is_some());
        assert!(grouped(&rows, 0).is_empty());
    }

    #[::core::prelude::v1::test]
    fn scheduling_respects_manual_throttle_and_invalid_durations() {
        let now = Instant::now();
        let mut config = ProcessesConfig::default();
        let mut schedule = Schedule { last: now, requested: false };
        assert!(!due(&config, &schedule, now));
        assert!(due(&config, &schedule, now + Duration::from_secs(5)));
        config.refresh_mode = RefreshMode::Manual;
        assert!(!due(&config, &schedule, now + Duration::from_secs(30)));
        schedule.requested = true;
        assert!(due(&config, &schedule, now));
        config.refresh_mode = RefreshMode::Throttled;
        assert!(!due(&config, &schedule, now));
        assert!(due(&config, &schedule, now + Duration::from_secs(5)));
        assert_eq!(seconds(f32::INFINITY, 1.0), Duration::from_secs(300));
    }

    #[::core::prelude::v1::test]
    fn revoked_claim_does_not_consume_and_success_is_single_use() {
        let claimed = AtomicBool::new(false);
        assert!(!claim_once(false, &claimed));
        assert!(claim_once(true, &claimed));
        assert!(!claim_once(true, &claimed));
    }

    #[::core::prelude::v1::test]
    fn paint_retirement_preserves_only_claimed_settlement_until_full_revocation() {
        let state = State {
            lease: Arc::new(AtomicBool::new(true)),
            settlement: Arc::new(AtomicBool::new(true)),
            ..State::default()
        };
        let claimed = AtomicBool::new(false);
        assert!(!settlement_claim_current(&claimed, &state.settlement));
        assert!(claim_once(true, &claimed));
        state.revoke_paint();
        assert!(!state.lease.load(Ordering::Acquire));
        assert!(settlement_claim_current(&claimed, &state.settlement));
        state.revoke();
        assert!(!settlement_claim_current(&claimed, &state.settlement));
    }
}
