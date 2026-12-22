//! Window List shares the retained Windows discovery worker.
use super::*;
use super::super::window_search::DashboardProjection;
use multi_launcher::dashboard::widgets::{RefreshMode, WindowsConfig};
use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
use std::time::{Duration, Instant};

struct Schedule { last: Instant, requested: bool }

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    schedules: HashMap<SlotIdentity, Schedule>,
    projection: Option<Arc<DashboardProjection>>,
    lease: Arc<AtomicBool>,
    settlement: Arc<AtomicBool>,
    pending: Option<Arc<AtomicBool>>,
    error: Option<String>,
}

impl State {
    pub(super) fn revoke_paint(&self) { self.lease.store(false, Ordering::Release); }
    pub(super) fn revoke(&self) {
        self.revoke_paint();
        self.settlement.store(false, Ordering::Release);
        if let Some(pending) = &self.pending { pending.store(false, Ordering::Release); }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    projection: Arc<DashboardProjection>, row: WindowOperationRow,
    lease: Arc<AtomicBool>, settlement: Arc<AtomicBool>, claimed: Arc<AtomicBool>,
}

impl Origin {
    pub(in crate::gpui_frontend) fn action(&self) -> Action { self.row.action.clone() }
    pub(in crate::gpui_frontend) fn row(&self) -> WindowOperationRow { self.row.clone() }
    pub(in crate::gpui_frontend) fn is_switch(&self) -> bool { self.row.operation == WindowOperation::Switch }
    pub(in crate::gpui_frontend) fn is_close(&self) -> bool { self.row.operation == WindowOperation::Close }
    pub(in crate::gpui_frontend) fn birth_current(&self) -> bool { self.projection.birth_current(&self.row) }
    fn source_current(&self) -> bool {
        (self.projection.switch_row(&self.row) || self.projection.close_row(&self.row))
            && self.source.claim(|snapshot| snapshot.generation == self.generation
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot && matches!(&slot.widget, Widget::Windows { config, valid: true } if config.limit > 0)))
    }
    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.lease.load(Ordering::Acquire) && self.source_current()
    }
    pub(in crate::gpui_frontend) fn settlement_current(&self) -> bool {
        self.claimed.load(Ordering::Acquire) && self.settlement.load(Ordering::Acquire) && self.source_current()
    }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        self.current() && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        self.current() && root.window_search_membership_enabled()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && root.dashboard_ui.windows.projection.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.projection))
    }
}

pub(super) fn enabled(snapshot: &Snapshot) -> bool {
    snapshot.slots.iter().any(|slot| matches!(&slot.widget, Widget::Windows { valid: true, .. }))
}

fn seconds(value: f32, min: f32) -> Duration {
    Duration::try_from_secs_f32(value.max(min)).unwrap_or(Duration::from_secs(300))
}

fn due(config: &WindowsConfig, schedule: &Schedule, now: Instant) -> bool {
    let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto { RefreshMode::Manual } else { config.refresh_mode };
    let elapsed = now.saturating_duration_since(schedule.last);
    let interval = seconds(config.refresh_interval_secs, 1.0);
    let throttle = seconds(config.refresh_throttle_secs, 0.0);
    if schedule.requested { return mode != RefreshMode::Throttled || elapsed >= throttle; }
    match mode {
        RefreshMode::Manual => false,
        RefreshMode::Auto => elapsed >= interval,
        RefreshMode::Throttled => elapsed >= interval.max(throttle),
    }
}

type Group = (String, Option<WindowOperationRow>, Option<WindowOperationRow>);
fn grouped(rows: &[WindowOperationRow], limit: usize) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        let label = row.action.label.to_lowercase();
        let title = label.strip_prefix("switch to ").or_else(|| label.strip_prefix("close "))
            .unwrap_or(&row.action.label).trim().to_owned();
        let index = groups.iter().position(|(name, _, _)| name == &title).unwrap_or_else(|| {
            groups.push((title, None, None)); groups.len() - 1
        });
        match row.operation {
            WindowOperation::Switch if label.starts_with("switch to") => groups[index].1 = Some(row.clone()),
            WindowOperation::Close if label.starts_with("close") => groups[index].2 = Some(row.clone()),
            _ => { groups[index].1.get_or_insert_with(|| row.clone()); }
        }
    }
    groups.truncate(limit);
    groups
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn retire_dashboard_windows(&mut self) { self.dashboard_ui.windows.revoke(); }

    pub(in crate::gpui_frontend) fn drive_dashboard_windows(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.dashboard_source.snapshot() else { return; };
        let eligible = self.dashboard_body_owned(cx) && self.root_visibility.visible.load(Ordering::Acquire)
            && self.window_search_membership_enabled() && !self.restart_admission.is_fenced() && enabled(&snapshot);
        let active = self.root_visibility.active.load(Ordering::Acquire)
            && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity));
        if !eligible { self.dashboard_ui.windows.revoke(); return; }
        if !active { self.dashboard_ui.windows.revoke_paint(); return; }
        let state = &mut self.dashboard_ui.windows;
        if state.generation != Some(snapshot.generation) {
            state.revoke();
            state.generation = Some(snapshot.generation);
            state.schedules.clear();
            state.projection = None;
        }
        if state.pending.is_some() { return; }
        let now = Instant::now();
        let mut requested = state.projection.is_some() && !state.lease.load(Ordering::Acquire);
        for slot in &snapshot.slots {
            let Widget::Windows { config, valid: true } = &slot.widget else { continue; };
            let initial = now.checked_sub(seconds(config.refresh_interval_secs, 1.0).max(seconds(config.refresh_throttle_secs, 0.0))).unwrap_or(now);
            let schedule = state.schedules.entry(slot.identity.clone()).or_insert(Schedule { last: initial, requested: true });
            if force || due(config, schedule, now) {
                requested = true; schedule.last = now; schedule.requested = false;
            }
        }
        if !requested { return; }
        state.revoke();
        state.projection = None;
        state.error = None;
        let pending = Arc::new(AtomicBool::new(true));
        state.pending = Some(pending.clone());
        let catalog = self.shared_window_catalog();
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let epoch = self.window_search.dashboard_epoch();
        let revision = epoch.load(Ordering::Acquire);
        let projection_epoch = epoch.clone();
        let generation = snapshot.generation;
        let task_pending = pending.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || task_pending.load(Ordering::Acquire) && epoch.load(Ordering::Acquire) == revision
                && visibility.active.load(Ordering::Acquire) && visibility.visible.load(Ordering::Acquire)
                && !admission.is_fenced() && source.claim(|s| s.generation == generation && enabled(s));
            DashboardProjection::resolve(catalog, projection_epoch, revision, current)
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.windows;
                if !state.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &pending)) { return; }
                state.pending = None;
                if pending.load(Ordering::Acquire) {
                    match result {
                        Ok(projection) if projection.current() => {
                            state.projection = Some(Arc::new(projection));
                            state.lease = Arc::new(AtomicBool::new(true));
                            state.settlement = Arc::new(AtomicBool::new(true));
                        }
                        Ok(_) => state.error = Some("Window snapshot changed".into()),
                        Err(error) => state.error = Some(error.into()),
                    }
                } else {
                    for schedule in state.schedules.values_mut() { schedule.requested = true; }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn dashboard_window_list_tile(&self, slot: &Slot, config: &WindowsConfig, valid: bool,
        generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1();
        if !valid { return tile.child(Label::new("Invalid Windows settings.")).into_any_element(); }
        let identity = slot.identity.clone();
        tile = tile.child(Button::new("dashboard-windows-refresh").small().label("Refresh").on_click(cx.listener(move |root, _, window, cx| {
            if !root.window_search_membership_enabled() || !root.dashboard_action_current(generation, &identity, epoch, revision, window, cx)
                || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
            if let Some(schedule) = root.dashboard_ui.windows.schedules.get_mut(&identity) { schedule.requested = true; }
            root.drive_dashboard_windows(false, cx);
            cx.notify();
        })));
        if !self.window_search_membership_enabled() { return tile.child(Label::new("Windows unavailable.")).into_any_element(); }
        let state = &self.dashboard_ui.windows;
        if let Some(error) = &state.error { tile = tile.child(Label::new(error.clone())); }
        let Some(projection) = state.projection.as_ref() else {
            return tile.child(Label::new("Loading windows…")).into_any_element();
        };
        if !projection.current() { tile = tile.child(Label::new("Refresh required to activate these windows.")); }
        let groups = grouped(&projection.rows, config.limit);
        if groups.is_empty() { return tile.child(Label::new("No windows found.")).into_any_element(); }
        for (index, (title, switch, close)) in groups.into_iter().enumerate() {
            let mut row = div().id(SharedString::from(format!("dashboard-window-{index}"))).flex().items_center().gap_1();
            if let Some(target) = switch {
                let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(), generation, epoch, revision,
                    projection: projection.clone(), row: target.clone(), lease: state.lease.clone(), settlement: state.settlement.clone(),
                    claimed: Arc::new(AtomicBool::new(false)) };
                row = row.child(Button::new("switch").small().label(target.action.label).disabled(!origin.current())
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if origin.current_ui(root, window, cx) && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                            root.start_dashboard_window_switch(origin.clone(), window, cx);
                        }
                    })));
            }
            if let Some(target) = close {
                let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(), generation, epoch, revision,
                    projection: projection.clone(), row: target, lease: state.lease.clone(), settlement: state.settlement.clone(),
                    claimed: Arc::new(AtomicBool::new(false)) };
                row = row.child(Button::new("close").small().label("Close").disabled(!origin.current())
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if origin.current_ui(root, window, cx) && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                            root.start_dashboard_window_close(origin.clone(), window, cx);
                        }
                    })));
            }
            tile = tile.child(row.child(Label::new(title).text_size(px(12.0))));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::window_catalog::{WindowDescriptor, WindowNativeIdentity, WindowSwitchIdentity, WindowTargetIdentity};

    fn row(title: &str, hwnd: usize, operation: WindowOperation) -> WindowOperationRow {
        let descriptor = WindowDescriptor { title: title.into(), hwnd, pid: 7, executable: None, process_path: None, class_name: None };
        let identity = WindowSwitchIdentity { native: WindowNativeIdentity { hwnd, pid: 7, tid: 8 },
            descriptor: WindowTargetIdentity::from_descriptor(&descriptor) };
        let (label, action) = match operation {
            WindowOperation::Switch => (format!("Switch to {title}"), format!("window:switch:{hwnd}")),
            WindowOperation::Close => (format!("Close {title}"), format!("window:close:{hwnd}")),
        };
        WindowOperationRow { operation, action: Action { label, desc: "Windows".into(), action, args: None },
            identity, published_title: title.into() }
    }

    #[::core::prelude::v1::test]
    fn groups_keep_source_order_and_last_pair_with_limit() {
        let rows = vec![row("Editor", 1, WindowOperation::Switch), row("Editor", 1, WindowOperation::Close),
            row("Browser", 2, WindowOperation::Switch), row("EDITOR", 3, WindowOperation::Switch),
            row("EDITOR", 3, WindowOperation::Close)];
        let groups = grouped(&rows, 1);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "editor");
        assert_eq!(groups[0].1.as_ref().unwrap().identity.native.hwnd, 3);
        assert_eq!(groups[0].2.as_ref().unwrap().identity.native.hwnd, 3);
        assert!(grouped(&rows, 0).is_empty());
    }

    #[::core::prelude::v1::test]
    fn refresh_schedule_and_revocation_are_bounded() {
        let now = Instant::now();
        let mut config = WindowsConfig::default();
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
        let pending = Arc::new(AtomicBool::new(true));
        let state = State { lease: Arc::new(AtomicBool::new(true)), settlement: Arc::new(AtomicBool::new(true)),
            pending: Some(pending.clone()), ..State::default() };
        state.revoke();
        assert!(!pending.load(Ordering::Acquire));
        assert!(!state.lease.load(Ordering::Acquire));
        assert!(!state.settlement.load(Ordering::Acquire));
    }
}
