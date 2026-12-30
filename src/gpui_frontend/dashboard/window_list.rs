//! Window List shares the retained Windows discovery worker.
use super::*;
use super::super::window_search::DashboardProjection;
use multi_launcher::dashboard::widgets::RefreshMode;
use multi_launcher::plugins::windows::{WindowOperation, WindowOperationRow};
use std::time::{Duration, Instant};

struct Schedule { last: Instant, requested: bool }

struct Config {
    refresh_interval_secs: f32, refresh_mode: RefreshMode, refresh_throttle_secs: f32,
    manual_refresh_only: bool, limit: usize, show_close: bool,
}

struct Publication {
    projection: Arc<DashboardProjection>,
    lease: Arc<AtomicBool>,
    settlement: Arc<AtomicBool>,
}

impl Publication {
    fn new(projection: Arc<DashboardProjection>) -> Self {
        Self { projection, lease: Arc::new(AtomicBool::new(true)), settlement: Arc::new(AtomicBool::new(true)) }
    }
    fn revoke(&self) {
        self.lease.store(false, Ordering::Release);
        self.settlement.store(false, Ordering::Release);
    }
}

fn config(widget: &Widget) -> Option<(Config, bool)> {
    match widget {
        Widget::Windows { config: c, valid } => Some((Config {
            refresh_interval_secs: c.refresh_interval_secs, refresh_mode: c.refresh_mode,
            refresh_throttle_secs: c.refresh_throttle_secs, manual_refresh_only: c.manual_refresh_only,
            limit: c.limit, show_close: true,
        }, *valid)),
        Widget::WindowsOverview { config: c, valid } => Some((Config {
            refresh_interval_secs: c.refresh_interval_secs, refresh_mode: c.refresh_mode,
            refresh_throttle_secs: c.refresh_throttle_secs, manual_refresh_only: c.manual_refresh_only,
            limit: c.limit, show_close: c.show_close,
        }, *valid)),
        _ => None,
    }
}

fn allows(widget: &Widget, operation: WindowOperation) -> bool {
    config(widget).is_some_and(|(config, valid)| valid && config.limit > 0
        && (operation != WindowOperation::Close || config.show_close))
}

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    schedules: HashMap<SlotIdentity, Schedule>,
    publications: HashMap<SlotIdentity, Publication>,
    pending: Option<Arc<AtomicBool>>,
    error: Option<String>,
}

impl State {
    pub(super) fn revoke_paint(&self) {
        for publication in self.publications.values() { publication.lease.store(false, Ordering::Release); }
    }
    pub(super) fn revoke(&self) {
        self.revoke_paint();
        for publication in self.publications.values() { publication.revoke(); }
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
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot && allows(&slot.widget, self.row.operation)))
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
            && root.dashboard_ui.windows.publications.get(&self.slot)
                .is_some_and(|p| Arc::ptr_eq(&p.projection, &self.projection))
    }
}

pub(super) fn enabled(snapshot: &Snapshot) -> bool {
    snapshot.slots.iter().any(|slot| config(&slot.widget).is_some_and(|(_, valid)| valid))
}

fn seconds(value: f32, min: f32) -> Duration {
    Duration::try_from_secs_f32(value.max(min)).unwrap_or(Duration::from_secs(300))
}

fn due(config: &Config, schedule: &Schedule, now: Instant) -> bool {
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

fn publication_targets(actual_generation: u64, slots: &[Slot], generation: u64, requested: &[SlotIdentity]) -> Vec<SlotIdentity> {
    if actual_generation != generation { return Vec::new(); }
    slots.iter().filter(|slot| requested.contains(&slot.identity)
        && config(&slot.widget).is_some_and(|(_, valid)| valid))
        .map(|slot| slot.identity.clone()).collect()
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
            state.publications.clear();
        }
        if state.pending.is_some() { return; }
        let now = Instant::now();
        let mut requested = Vec::new();
        for slot in &snapshot.slots {
            let Some((config, true)) = config(&slot.widget) else { continue; };
            let initial = now.checked_sub(seconds(config.refresh_interval_secs, 1.0).max(seconds(config.refresh_throttle_secs, 0.0))).unwrap_or(now);
            let schedule = state.schedules.entry(slot.identity.clone()).or_insert(Schedule { last: initial, requested: true });
            if force || due(&config, schedule, now) {
                requested.push(slot.identity.clone()); schedule.last = now; schedule.requested = false;
            }
        }
        // Restore interaction after focus returns without fetching Manual slots again.
        for publication in state.publications.values_mut() {
            if !publication.lease.load(Ordering::Acquire) && publication.projection.current() {
                publication.revoke();
                *publication = Publication::new(publication.projection.clone());
            }
        }
        if requested.is_empty() { return; }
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
                            let targets = root.dashboard_source.snapshot().map(|s| publication_targets(s.generation, &s.slots, generation, &requested)).unwrap_or_default();
                            let projection = Arc::new(projection);
                            for slot in targets {
                                if let Some(old) = state.publications.insert(slot, Publication::new(projection.clone())) { old.revoke(); }
                            }
                        }
                        Ok(_) => state.error = Some("Window snapshot changed".into()),
                        Err(error) => state.error = Some(error.into()),
                    }
                } else if state.generation == Some(generation) {
                    for slot in requested {
                        if let Some(schedule) = state.schedules.get_mut(&slot) { schedule.requested = true; }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn dashboard_window_list_tile(&self, slot: &Slot,
        generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        let Some((config, valid)) = config(&slot.widget) else { return tile.into_any_element(); };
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
        let Some(publication) = state.publications.get(&slot.identity) else {
            return tile.child(Label::new("Loading windows…")).into_any_element();
        };
        let projection = &publication.projection;
        if !projection.current() { tile = tile.child(Label::new("Refresh required to activate these windows.")); }
        let groups = grouped(&projection.rows, config.limit);
        if groups.is_empty() { return tile.child(Label::new("No windows found.")).into_any_element(); }
        for (index, (title, switch, close)) in groups.into_iter().enumerate() {
            let mut row = div().id(SharedString::from(format!("dashboard-window-{index}"))).flex().items_center().gap_1();
            if let Some(target) = switch {
                let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(), generation, epoch, revision,
                    projection: projection.clone(), row: target.clone(), lease: publication.lease.clone(), settlement: publication.settlement.clone(),
                    claimed: Arc::new(AtomicBool::new(false)) };
                row = row.child(Button::new("switch").small().label(target.action.label).disabled(!origin.current())
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if origin.current_ui(root, window, cx) && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                            root.start_dashboard_window_switch(origin.clone(), window, cx);
                        }
                    })));
            }
            if let Some(target) = close.filter(|_| config.show_close) {
                let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(), generation, epoch, revision,
                    projection: projection.clone(), row: target, lease: publication.lease.clone(), settlement: publication.settlement.clone(),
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
    use multi_launcher::dashboard::widgets::{WindowsConfig, WindowsOverviewConfig};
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
        let (mut config, _) = config(&Widget::Windows { config: WindowsConfig::default(), valid: true }).unwrap();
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
        let state = State { pending: Some(pending.clone()), ..State::default() };
        state.revoke();
        assert!(!pending.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn overview_defaults_and_close_visibility_are_slot_scoped() {
        let defaults = WindowsOverviewConfig::default();
        assert!(defaults.show_close);
        assert_eq!(defaults.limit, 8);
        let mut hidden = defaults.clone();
        hidden.show_close = false;
        let widget = Widget::WindowsOverview { config: hidden, valid: true };
        assert!(allows(&widget, WindowOperation::Switch));
        assert!(!allows(&widget, WindowOperation::Close));
        let normal = Widget::WindowsOverview { config: defaults, valid: true };
        assert!(allows(&normal, WindowOperation::Close));
        let list = Widget::Windows { config: WindowsConfig::default(), valid: true };
        assert!(allows(&list, WindowOperation::Close));
        let invalid = Widget::WindowsOverview { config: WindowsOverviewConfig::default(), valid: false };
        assert!(!allows(&invalid, WindowOperation::Switch));
    }

    #[::core::prelude::v1::test]
    fn malformed_overview_retains_only_its_own_runtime_config_and_independent_schedule() {
        let slot = |occurrence, widget| Slot {
            identity: SlotIdentity::Position { widget: "windows_overview".into(), row: 0, col: 0, occurrence },
            widget, overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1,
        };
        let mut hidden = WindowsOverviewConfig::default();
        hidden.show_close = false;
        hidden.refresh_mode = RefreshMode::Manual;
        let previous = vec![slot(0, Widget::WindowsOverview { config: hidden, valid: true }),
            slot(1, Widget::WindowsOverview { config: WindowsOverviewConfig::default(), valid: true })];
        let mut next = vec![slot(0, Widget::WindowsOverview { config: WindowsOverviewConfig::default(), valid: false }),
            slot(1, Widget::WindowsOverview { config: WindowsOverviewConfig::default(), valid: true })];
        super::super::retain_widget_runtime_config(&previous, &mut next);
        assert!(allows(&next[0].widget, WindowOperation::Switch));
        assert!(!allows(&next[0].widget, WindowOperation::Close));
        assert!(allows(&next[1].widget, WindowOperation::Close));
        let now = Instant::now();
        let schedule = Schedule { last: now, requested: false };
        let (manual, _) = config(&next[0].widget).unwrap();
        let (automatic, _) = config(&next[1].widget).unwrap();
        assert!(!due(&manual, &schedule, now + Duration::from_secs(10)));
        assert!(due(&automatic, &schedule, now + Duration::from_secs(10)));
    }

    #[::core::prelude::v1::test]
    fn shared_refresh_publishes_only_requested_slots_and_retains_manual_rows() {
        let slot = |occurrence, mode| {
            let mut config = WindowsOverviewConfig::default();
            config.refresh_mode = mode;
            Slot { identity: SlotIdentity::Position { widget: "windows_overview".into(), row: 0, col: 0, occurrence },
                widget: Widget::WindowsOverview { config, valid: true }, overflow: Default::default(),
                row: 0, col: 0, row_span: 1, col_span: 1 }
        };
        let slots = vec![slot(0, RefreshMode::Auto), slot(1, RefreshMode::Manual)];
        let now = Instant::now();
        let schedule = Schedule { last: now, requested: false };
        let requested: Vec<_> = slots.iter().filter(|s| {
            let (config, _) = config(&s.widget).unwrap();
            due(&config, &schedule, now + Duration::from_secs(10))
        }).map(|s| s.identity.clone()).collect();
        // Use the same target selection as the shared worker's completion.
        let targets = publication_targets(9, &slots, 9, &requested);
        assert_eq!(targets, vec![slots[0].identity.clone()]);
        let mut displayed = HashMap::from([(slots[0].identity.clone(), 1), (slots[1].identity.clone(), 1)]);
        for target in targets { displayed.insert(target, 2); }
        assert_eq!(displayed[&slots[0].identity], 2);
        assert_eq!(displayed[&slots[1].identity], 1);
        assert!(publication_targets(9, &slots, 10, &requested).is_empty());
        let manual = vec![slots[1].identity.clone()];
        assert_eq!(publication_targets(9, &slots, 9, &manual), manual);
    }
}
