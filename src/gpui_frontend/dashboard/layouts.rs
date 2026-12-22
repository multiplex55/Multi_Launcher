//! Saved layout projections and checked restore receipts.
use super::*;
use multi_launcher::common::persistence::LoadState;
use multi_launcher::dashboard::widgets::{layout_health_counts, LayoutsConfig, RefreshMode};
use multi_launcher::plugins::layout::{dashboard_restore_receipt, LayoutCommandReceipt};
use multi_launcher::plugins::layouts_storage::{self, LayoutMatch, LayoutStore};
use multi_launcher::windows_layout::{collect_layout_windows, LayoutWindowOptions};
use std::{path::PathBuf, time::{Duration, Instant}};

struct Row {
    name: String, created: Option<String>, notes: Option<String>,
    health: Option<(usize, usize)>, restore: Option<(Action, LayoutCommandReceipt)>,
}
struct Projection {
    path: PathBuf, resolved: Option<PathBuf>, store: LayoutStore, rows: Vec<Row>, exists: bool, source_version: u64,
}
impl Projection {
    fn version_current(&self, version: u64) -> bool { self.source_version == version }
    fn same_basis(&self, other: &Self) -> bool {
        self.source_version == other.source_version && self.path == other.path
            && self.resolved == other.resolved && self.store == other.store
    }
}
struct Publication { projection: Arc<Projection>, lease: Arc<AtomicBool>, claims: Vec<Arc<AtomicBool>> }
struct Clock { last: Instant, requested: bool }
#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>, clocks: HashMap<SlotIdentity, Clock>, displayed: HashMap<SlotIdentity, Publication>,
    selected: HashMap<SlotIdentity, String>, pending: Option<Arc<AtomicBool>>, error: Option<String>,
    observed_version: Option<u64>,
}
impl State {
    pub(super) fn retire(&mut self) {
        if let Some(pending) = &self.pending { pending.store(false, Ordering::Release); }
        for publication in self.displayed.values() { publication.lease.store(false, Ordering::Release); }
        self.displayed.clear(); self.clocks.clear(); self.selected.clear(); self.generation = None; self.observed_version = None;
    }
    pub(super) fn heartbeat(&self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> Option<Duration> {
        if !visible { return None; }
        if self.pending.is_some() { return Some(Duration::from_millis(100)); }
        let scheduled = slots.iter().filter_map(|slot| match &slot.widget {
            Widget::Layouts { config, valid: true } => Some(self.clocks.get(&slot.identity)
                .filter(|_| self.generation == Some(generation)).map_or(Some(Duration::ZERO), |clock| wait(config, clock, now))),
            _ => None,
        }).flatten().min();
        // The version signal has no wake channel. Check it on the existing
        // Dashboard heartbeat, including Manual cards, without reading the store.
        let version_check = slots.iter().any(|s| matches!(s.widget, Widget::Layouts { valid: true, .. }))
            .then_some(Duration::from_secs(1));
        scheduled.into_iter().chain(version_check).min()
    }
}
fn wait(config: &LayoutsConfig, clock: &Clock, now: Instant) -> Option<Duration> {
    let secs = |v: f32, min: f32| Duration::from_secs_f32(if v.is_finite() { v.clamp(min, 31_536_000.0) } else { min });
    let interval = secs(config.refresh_interval_secs, 1.0);
    let throttle = secs(config.refresh_throttle_secs, 0.0);
    let delay = match (clock.requested, config.refresh_mode) {
        (true, RefreshMode::Throttled) => throttle,
        (true, _) => Duration::ZERO,
        (false, RefreshMode::Manual) => return None,
        (false, RefreshMode::Auto) => interval,
        (false, RefreshMode::Throttled) => interval.max(throttle),
    };
    Some(delay.saturating_sub(now.saturating_duration_since(clock.last)))
}
fn project(path: PathBuf, health: bool, source_version: u64) -> Result<Projection, String> {
    project_with(path, health, source_version, || collect_layout_windows(LayoutWindowOptions::default()).unwrap_or_default()
        .into_iter().map(|window| window.matcher).collect())
}
fn project_with(path: PathBuf, health: bool, source_version: u64, collect: impl FnOnce() -> Vec<LayoutMatch>) -> Result<Projection, String> {
    let (loaded, _) = layouts_storage::load_layouts_normalized_typed(&path).map_err(|e| format!("Failed to load layouts: {e}"))?;
    let (store, exists) = match loaded {
        LoadState::Missing => (LayoutStore::default(), false),
        LoadState::Empty => (LayoutStore::default(), true),
        LoadState::Loaded(store) => (store, true),
    };
    let resolved = if exists { Some(std::fs::canonicalize(&path).map_err(|e| e.to_string())?) } else { None };
    let candidates = if health && !store.layouts.is_empty() {
        collect()
    } else { Vec::new() };
    let rows = store.layouts.iter().enumerate().map(|(index, layout)| Row {
        name: layout.name.clone(), created: layout.created_at.clone(),
        notes: (!layout.notes.trim().is_empty()).then(|| layout.notes.trim().to_owned()),
        health: if health { layout_health_counts(layout, &candidates) } else { None },
        restore: resolved.as_ref().and_then(|resolved| dashboard_restore_receipt(&path, resolved, &store, index)),
    }).collect();
    Ok(Projection { path, resolved, store, rows, exists, source_version })
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
    projection: Arc<Projection>, index: usize, lease: Arc<AtomicBool>, claimed: Arc<AtomicBool>,
}
impl Origin {
    pub(in crate::gpui_frontend) fn action(&self) -> Action { self.projection.rows[self.index].restore.as_ref().unwrap().0.clone() }
    pub(in crate::gpui_frontend) fn receipt(&self) -> Option<&LayoutCommandReceipt> {
        self.projection.rows.get(self.index)?.restore.as_ref().map(|(_, receipt)| receipt)
    }
    pub(in crate::gpui_frontend) fn source_current(&self) -> bool {
        self.projection.version_current(layouts_storage::layouts_version())
            && self.receipt().is_some() && self.source.claim(|snapshot| snapshot.generation == self.generation
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot && matches!(slot.widget, Widget::Layouts { valid: true, .. })))
    }
    pub(in crate::gpui_frontend) fn current(&self) -> bool { self.lease.load(Ordering::Acquire) && self.source_current() }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        self.current() && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.dashboard_ui.layouts.displayed.get(&self.slot).is_some_and(|p|
                Arc::ptr_eq(&p.projection, &self.projection) && Arc::ptr_eq(&p.lease, &self.lease)
                    && p.claims.get(self.index).is_some_and(|claim| Arc::ptr_eq(claim, &self.claimed)))
    }
    pub(in crate::gpui_frontend) fn settle(&self, root: &mut RootWindow) {
        self.claimed.store(true, Ordering::Release);
        if let Some(p) = root.dashboard_ui.layouts.displayed.get_mut(&self.slot)
            && Arc::ptr_eq(&p.lease, &self.lease)
            && p.claims.get(self.index).is_some_and(|claim| Arc::ptr_eq(claim, &self.claimed)) {
            p.claims[self.index] = Arc::new(AtomicBool::new(false));
        }
    }
}
impl RootWindow {
    pub(super) fn drive_dashboard_layouts(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        let state = &mut self.dashboard_ui.layouts;
        if !visible { state.retire(); return; }
        if state.generation != Some(snapshot.generation) {
            state.retire(); state.generation = Some(snapshot.generation);
        }
        let version = layouts_storage::layouts_version();
        if state.observed_version.is_some_and(|previous| previous != version) {
            for publication in state.displayed.values() { publication.lease.store(false, Ordering::Release); }
            if let Some(pending) = &state.pending { pending.store(false, Ordering::Release); }
            for slot in &snapshot.slots {
                if let Widget::Layouts { config, valid: true } = &slot.widget
                    && config.refresh_mode != RefreshMode::Manual
                    && let Some(clock) = state.clocks.get_mut(&slot.identity) {
                    clock.requested = true;
                }
            }
        }
        state.observed_version = Some(version);
        if state.pending.is_some() { return; }
        let now = Instant::now();
        let mut requested = Vec::new();
        let mut health = false;
        for slot in &snapshot.slots {
            let Widget::Layouts { config, valid: true } = &slot.widget else { continue; };
            let interval = Duration::try_from_secs_f32(config.refresh_interval_secs.max(1.0)).unwrap_or(Duration::from_secs(30));
            let clock = state.clocks.entry(slot.identity.clone()).or_insert(Clock {
                last: now.checked_sub(interval).unwrap_or(now), requested: false,
            });
            if wait(config, clock, now).is_some_and(|d| d.is_zero()) {
                requested.push(slot.identity.clone()); health |= config.show_health_indicator;
                clock.last = now; clock.requested = false;
                if let Some(p) = state.displayed.get(&slot.identity) { p.lease.store(false, Ordering::Release); }
            }
        }
        if requested.is_empty() { return; }
        let pending = Arc::new(AtomicBool::new(true));
        state.pending = Some(pending.clone()); state.error = None;
        let source = self.dashboard_source.clone();
        let generation = snapshot.generation;
        let work = pending.clone();
        let task = cx.background_executor().spawn(async move {
            if !work.load(Ordering::Acquire) || !source.claim(|s| s.generation == generation) {
                return Err("Layout refresh was superseded.".to_owned());
            }
            let result = project(layouts_storage::layouts_config_path(), health, version);
            if layouts_storage::layouts_version() != version {
                Err("Layouts changed. Refresh Dashboard.".into())
            } else { result }
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.layouts;
                if !state.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &pending)) { return; }
                state.pending = None;
                if pending.load(Ordering::Acquire) && layouts_storage::layouts_version() == version
                    && root.dashboard_source.claim(|s| s.generation == generation) {
                    match result {
                        Ok(projection) => {
                            let projection = Arc::new(projection);
                            for p in state.displayed.values() {
                            if !p.projection.same_basis(&projection) {
                                    p.lease.store(false, Ordering::Release);
                                }
                            }
                            for id in requested {
                                let selected = state.selected.get(&id).filter(|name| projection.rows.iter()
                                    .any(|row| &row.name == *name && row.restore.is_some())).cloned()
                                    .or_else(|| projection.rows.iter().find(|row| row.restore.is_some()).map(|row| row.name.clone()));
                                if let Some(name) = selected { state.selected.insert(id.clone(), name); } else { state.selected.remove(&id); }
                                if let Some(old) = state.displayed.insert(id, Publication { claims: projection.rows.iter().map(|_| Arc::new(AtomicBool::new(false))).collect(),
                                    projection: projection.clone(), lease: Arc::new(AtomicBool::new(true)) }) { old.lease.store(false, Ordering::Release); }
                            }
                        }
                        Err(error) => {
                            for p in state.displayed.values() { p.lease.store(false, Ordering::Release); }
                            state.error = Some(error);
                        }
                    }
                } else if state.generation == Some(generation) {
                    for id in requested {
                        let retry = layouts_storage::layouts_version() == version
                            || root.dashboard_source.claim(|s| s.slots.iter().any(|slot| slot.identity == id
                                && matches!(&slot.widget, Widget::Layouts { config, valid: true } if config.refresh_mode != RefreshMode::Manual)));
                        if retry && let Some(clock) = state.clocks.get_mut(&id) { clock.requested = true; }
                    }
                }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn dashboard_layouts_tile(&self, slot: &Slot, generation: u64, epoch: u64, revision: u64, cx: &Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1();
        let Widget::Layouts { config, valid } = &slot.widget else { return tile.into_any_element(); };
        if !valid { return tile.child(Label::new("Invalid Layouts settings.")).into_any_element(); }
        let id = slot.identity.clone(); let refresh = id.clone();
        tile = tile.child(Button::new(SharedString::from(format!("layouts-refresh-{id:?}"))).small().label("Refresh")
            .on_click(cx.listener(move |root, _, window, cx| {
                if !window.has_active_dialog(cx) && !window.has_active_prompt() && root.dashboard_action_current(generation, &refresh, epoch, revision, window, cx) {
                    if let Some(clock) = root.dashboard_ui.layouts.clocks.get_mut(&refresh) { clock.requested = true; }
                    if let Some(p) = root.dashboard_ui.layouts.displayed.get(&refresh) { p.lease.store(false, Ordering::Release); }
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_layouts(&snapshot, true, cx); }
                    root.dashboard_tick(cx); cx.notify();
                }
            })));
        let Some(p) = self.dashboard_ui.layouts.displayed.get(&id) else {
            let empty = if config.refresh_mode == RefreshMode::Manual { "Refresh to load layouts." } else { "Loading layouts…" };
            return tile.child(Label::new(self.dashboard_ui.layouts.error.as_deref().unwrap_or(empty).to_owned())).into_any_element();
        };
        if let Some(error) = &self.dashboard_ui.layouts.error { tile = tile.child(Label::new(error.clone())); }
        let current_version = p.projection.version_current(layouts_storage::layouts_version());
        if !current_version || !p.lease.load(Ordering::Acquire) {
            tile = tile.child(Label::new("Layouts changed. Refresh required."));
        }
        if !p.projection.exists { return tile.child(Label::new("Layouts file not found.")).into_any_element(); }
        if p.projection.rows.is_empty() { return tile.child(Label::new("No layouts saved.")).into_any_element(); }
        for (index, row) in p.projection.rows.iter().enumerate() {
            tile = tile.child(Label::new(row.name.clone()));
            let mut meta = Vec::new();
            if let Some(created) = &row.created { meta.push(format!("Created {created}")); }
            if let Some(notes) = &row.notes { meta.push(notes.clone()); }
            if config.show_health_indicator && let Some((matched, expected)) = row.health { meta.push(format!("{matched}/{expected}")); }
            if !meta.is_empty() { tile = tile.child(Label::new(meta.join(" · "))); }
            if row.restore.is_some() {
                let selected = self.dashboard_ui.layouts.selected.get(&id) == Some(&row.name);
                let selected_name = row.name.clone();
                let selected_slot = id.clone();
                let lease = p.lease.clone();
                let source_version = p.projection.source_version;
                tile = tile.child(Button::new(SharedString::from(format!("layouts-select-{id:?}-{index}"))).small()
                    .label(if selected { "Selected" } else { "Select" }).disabled(selected || !current_version || !lease.load(Ordering::Acquire))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if lease.load(Ordering::Acquire) && layouts_storage::layouts_version() == source_version
                            && !window.has_active_dialog(cx) && !window.has_active_prompt()
                            && root.dashboard_action_current(generation, &selected_slot, epoch, revision, window, cx)
                            && root.dashboard_ui.layouts.displayed.get(&selected_slot).is_some_and(|p| Arc::ptr_eq(&p.lease, &lease)) {
                            root.dashboard_ui.layouts.selected.insert(selected_slot.clone(), selected_name.clone());
                            cx.notify();
                        }
                    })));
                let origin = Origin { source: self.dashboard_source.clone(), slot: id.clone(), generation, epoch, revision, index,
                    projection: p.projection.clone(), lease: p.lease.clone(), claimed: p.claims[index].clone() };
                tile = tile.child(Button::new(SharedString::from(format!("layouts-restore-{id:?}-{index}"))).small().label("Restore")
                    .disabled(!current_version || !p.lease.load(Ordering::Acquire) || origin.claimed.load(Ordering::Acquire))
                    .on_click(cx.listener(move |root, _, window, cx| root.start_dashboard_layout(origin.clone(), window, cx))));
            }
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[::core::prelude::v1::test]
    fn store_projection_is_bounded_and_rejects_ambiguous_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let missing = project_with(path.clone(), false, 7, || panic!("no health requested")).unwrap();
        assert!(!missing.exists && missing.rows.is_empty());
        std::fs::write(&path, br#"{"version":1,"layouts":[
            {"name":"Work","notes":"  useful  ","created_at":"today"},
            {"name":"Duplicate"},{"name":"Duplicate"},{"name":"Bad|dry_run"},{"name":"--dry-run"}
        ]}"#).unwrap();
        let calls = Cell::new(0);
        let projected = project_with(path.clone(), true, 7, || { calls.set(calls.get() + 1); vec![] }).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(projected.rows[0].notes.as_deref(), Some("useful"));
        assert_eq!(projected.rows[0].created.as_deref(), Some("today"));
        assert!(projected.rows[0].restore.is_some());
        assert!(projected.rows[1..].iter().all(|row| row.restore.is_none()));
        let same = project_with(path.clone(), false, 7, || panic!("no health requested")).unwrap();
        assert!(projected.same_basis(&same));
        std::fs::write(&path, br#"{"version":2,"layouts":[{"name":"Work"}]}"#).unwrap();
        let changed = project_with(path.clone(), false, 7, || vec![]).unwrap();
        assert!(!projected.same_basis(&changed));
        std::fs::write(&path, b"{malformed").unwrap();
        assert!(project_with(path, false, 7, || vec![]).is_err());
    }

    #[::core::prelude::v1::test]
    fn manual_and_throttled_schedule_preserve_stock_cache_age() {
        let now = Instant::now();
        let mut config = LayoutsConfig { refresh_mode: RefreshMode::Manual, ..Default::default() };
        let mut clock = Clock { last: now - Duration::from_secs(30), requested: false };
        assert_eq!(wait(&config, &clock, now), None);
        clock.requested = true;
        assert_eq!(wait(&config, &clock, now), Some(Duration::ZERO));
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 45.0;
        clock.requested = false;
        assert_eq!(wait(&config, &clock, now), Some(Duration::from_secs(15)));
    }

    #[::core::prelude::v1::test]
    fn legacy_store_is_normalized_without_writing_and_version_retires_actions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let legacy = br#"{"version":0,"layouts":[{"name":"Work"}]}"#;
        std::fs::write(&path, legacy).unwrap();
        let projection = project_with(path.clone(), false, 42, || panic!("no health requested")).unwrap();
        assert_eq!(projection.store.version, 1);
        assert!(projection.rows[0].restore.is_some());
        assert!(projection.version_current(42));
        assert!(!projection.version_current(43));
        assert_eq!(std::fs::read(path).unwrap(), legacy);
    }
}
