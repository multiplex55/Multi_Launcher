//! Read-only Dashboard diagnostics. Sampling consumes retained in-memory owners.
use super::*;
use multi_launcher::dashboard::diagnostics::{DashboardDiagnostics, DashboardDiagnosticsSnapshot,
    DIAGNOSTICS_REFRESH_INTERVAL, REFRESH_WARNING_THRESHOLD};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Counts {
    clipboard: Option<usize>,
    todos: Option<usize>,
    notes: Option<usize>,
    snippets: Option<usize>,
}

pub(super) fn configured(slots: &[Slot]) -> bool {
    slots.iter().any(|slot| matches!(slot.widget, Widget::Diagnostics))
}

fn key(identity: &SlotIdentity) -> String { format!("{identity:?}") }

fn refresh_label_id(index: usize) -> ElementId {
    ("dashboard-diagnostics-refresh", index).into()
}

fn heading_label_id(slot: &SlotIdentity) -> ElementId {
    SharedString::from(format!("dashboard-diagnostics-heading-{}", key(slot))).into()
}

#[derive(Default)]
struct RenderClock {
    revision: Option<u64>,
    last: Option<Instant>,
    interval: Option<Duration>,
}

impl RenderClock {
    fn record(&mut self, now: Instant, revision: u64) {
        if self.revision != Some(revision) {
            *self = Self { revision: Some(revision), ..Self::default() };
        }
        self.interval = self.last.and_then(|last| now.checked_duration_since(last)).filter(|dt| !dt.is_zero());
        self.last = Some(now);
    }
}

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    collector: DashboardDiagnostics,
    last_sample: Option<Instant>,
    snapshot: Option<DashboardDiagnosticsSnapshot>,
    counts: Counts,
    render_clock: RenderClock,
    render_host: Option<WindowId>,
    _render_activation: Option<Subscription>,
}

impl State {
    pub(super) fn clear(&mut self) { *self = Self::default(); }

    fn sync(&mut self, snapshot: &Snapshot, visible: bool, developer_mode: bool) {
        if !visible || !(developer_mode || configured(&snapshot.slots)) { self.clear(); return; }
        if self.generation != Some(snapshot.generation) {
            self.clear();
            self.generation = Some(snapshot.generation);
        }
        let live: HashSet<_> = snapshot.slots.iter().map(|slot| key(&slot.identity)).collect();
        self.collector.retain_widgets(|key| live.contains(key));
    }

    fn due(&self, now: Instant) -> bool {
        self.generation.is_some() && self.last_sample.is_none_or(|last| now.saturating_duration_since(last) >= DIAGNOSTICS_REFRESH_INTERVAL)
    }

    fn sample(&mut self, now: Instant, counts: Counts) {
        if !self.due(now) { return; }
        self.counts = counts;
        self.snapshot = Some(self.collector.snapshot());
        self.last_sample = Some(now);
    }

    pub(super) fn record(&mut self, slot: &SlotIdentity, start: Instant, end: Instant) {
        if self.generation.is_some() {
            self.collector.record_widget_refresh(key(slot), super::slot_heading(slot), start, end);
        }
    }

    pub(super) fn tile(&self, slot: &SlotIdentity) -> AnyElement {
        let mut tile = div().id(SharedString::from(format!("dashboard-diagnostics-{}", key(slot))))
            .flex().flex_col().gap_1().min_w(px(0.0))
            .child(Label::new(super::slot_heading(slot)).id(heading_label_id(slot)));
        let Some(snapshot) = &self.snapshot else { return tile.child(Label::new("Diagnostics unavailable")).into_any_element(); };
        let (fps, interval) = render_metrics(self.render_clock.interval);
        tile = tile.child(Label::new(fps)).child(Label::new(interval));
        let count = |n: Option<usize>| n.map_or_else(|| "unavailable".to_owned(), |n| n.to_string());
        tile = tile.child(Label::new(format!("Cache sizes: clipboard {}, todos {}, notes {}, snippets {}",
            count(self.counts.clipboard), count(self.counts.todos), count(self.counts.notes), count(self.counts.snippets))))
            .child(Label::new("Widget refresh · GPUI card build"));
        let now = Instant::now();
        for (index, row) in snapshot.widget_refreshes.iter().enumerate() {
            let elapsed = |at| duration(now.saturating_duration_since(at));
            let warning = if row.last_duration >= REFRESH_WARNING_THRESHOLD { " ⚠" } else { "" };
            let mode = if row.throttled { "Throttled" } else { "Normal" };
            tile = tile.child(Label::new(format!("{} · last {} ago · {}{} · start {} ago · end {} ago · {}",
                row.label, elapsed(row.last_refresh_at), duration(row.last_duration), warning,
                elapsed(row.last_refresh_start), elapsed(row.last_refresh_end), mode)).id(refresh_label_id(index)));
        }
        tile.into_any_element()
    }
}

fn duration(value: Duration) -> String {
    if value.as_secs() >= 1 { format!("{:.2}s", value.as_secs_f32()) }
    else { format!("{:.1}ms", value.as_secs_f32() * 1000.0) }
}

fn render_metrics(interval: Option<Duration>) -> (String, String) {
    let Some(interval) = interval.filter(|dt| !dt.is_zero()) else {
        return ("Dashboard render FPS: unavailable".into(), "Dashboard render interval: unavailable".into());
    };
    (format!("Dashboard render FPS: {:.1}", 1.0 / interval.as_secs_f64()),
        format!("Dashboard render interval: {:.2} ms", interval.as_secs_f64() * 1000.0))
}

impl RootWindow {
    pub(super) fn record_dashboard_diagnostics_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.dashboard_ui.diagnostics;
        if state.generation.is_none() { return; }
        let host = window.window_handle().window_id();
        if state.render_host != Some(host) {
            state.render_clock = RenderClock::default();
            state.render_host = Some(host);
            state._render_activation = Some(cx.observe_window_activation(window, move |root, _, _| {
                let state = &mut root.dashboard_ui.diagnostics;
                if state.render_host == Some(host) { state.render_clock = RenderClock::default(); }
            }));
        }
        if !window.is_window_active() {
            state.render_clock = RenderClock::default();
            return;
        }
        state.render_clock.record(Instant::now(), self.root_visibility.request_revision.load(Ordering::Acquire));
    }

    pub(super) fn sample_dashboard_diagnostics(&mut self, snapshot: &Snapshot, visible: bool) {
        self.dashboard_ui.diagnostics.sync(snapshot, visible, self.show_dashboard_diagnostics);
        let now = Instant::now();
        if !self.dashboard_ui.diagnostics.due(now) { return; }
        let clipboard = self.dashboard_source.current_clipboard_history().map(|rows| rows.rows_with_version().1.len());
        let todos = self.todo_owner.try_lock().ok().and_then(|owner| owner.as_ref().and_then(|owner| owner.as_ref().ok().cloned()))
            .map(|owner| owner.snapshot()).filter(|snapshot| snapshot.generation != 0 && snapshot.status.is_none())
            .map(|snapshot| snapshot.entries.len());
        let notes = multi_launcher::plugins::note::cached_note_count();
        let snippets = self.search_catalog.providers.snippets_owner().map(|owner| owner.snapshot())
            .filter(|snapshot| snapshot.healthy).map(|snapshot| snapshot.entries.len());
        self.dashboard_ui.diagnostics.sample(now, Counts { clipboard, todos, notes, snippets });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn refresh_rows_have_distinct_label_ids() {
        assert_ne!(refresh_label_id(0), refresh_label_id(1));
        assert_eq!(refresh_label_id(0), refresh_label_id(0));
        let slot = |id: &str| SlotIdentity::Id { id: id.into(), widget: "diagnostics".into(), occurrence: 0 };
        assert_ne!(heading_label_id(&slot("first")), heading_label_id(&slot("second")));
    }

    #[::core::prelude::v1::test]
    fn dashboard_render_metrics_use_consecutive_visible_renders() {
        let now = Instant::now();
        let mut clock = RenderClock::default();
        clock.record(now, 1);
        assert_eq!(clock.interval, None);
        clock.record(now + Duration::from_millis(20), 1);
        assert_eq!(clock.interval, Some(Duration::from_millis(20)));
        assert_eq!(render_metrics(clock.interval), ("Dashboard render FPS: 50.0".into(), "Dashboard render interval: 20.00 ms".into()));
        clock.record(now + Duration::from_secs(10), 2);
        assert_eq!(clock.interval, None);
        clock = RenderClock::default();
        clock.record(now + Duration::from_secs(30), 2);
        assert_eq!(clock.interval, None);
        assert_eq!(render_metrics(Some(Duration::ZERO)), render_metrics(None));
    }
    #[::core::prelude::v1::test]
    fn samples_are_bounded_and_preserve_unavailable_counts() {
        let now = Instant::now();
        let mut state = State { generation: Some(1), ..Default::default() };
        state.sample(now, Counts { clipboard: Some(0), todos: None, notes: Some(3), snippets: None });
        assert_eq!(state.counts.clipboard, Some(0));
        assert_eq!(state.counts.todos, None);
        assert!(!state.due(now + DIAGNOSTICS_REFRESH_INTERVAL - Duration::from_millis(1)));
        assert!(state.due(now + DIAGNOSTICS_REFRESH_INTERVAL));
        state.clear();
        assert!(!state.due(now + DIAGNOSTICS_REFRESH_INTERVAL));
        assert_eq!(duration(Duration::from_millis(100)), "100.0ms");
    }

    #[::core::prelude::v1::test]
    fn records_real_slot_durations_and_warning_threshold() {
        let now = Instant::now();
        let mut state = State { generation: Some(1), ..Default::default() };
        let slot = SlotIdentity::Id { id: "a".into(), widget: "test".into(), occurrence: 0 };
        state.record(&slot, now, now + REFRESH_WARNING_THRESHOLD);
        state.sample(now, Counts::default());
        let rows = &state.snapshot.as_ref().unwrap().widget_refreshes;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_duration, REFRESH_WARNING_THRESHOLD);
        assert!(rows[0].throttled);
    }

    #[::core::prelude::v1::test]
    fn hidden_removed_and_replaced_slots_stop_sampling() {
        let slot = |id: &str, widget: Widget| Slot {
            identity: SlotIdentity::Id { id: id.into(), widget: id.into(), occurrence: 0 },
            widget, overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1,
        };
        let mut snapshot = Snapshot {
            generation: 1,
            layout: DashboardLayout { config: Default::default(), slots: Vec::new(), warnings: Vec::new() },
            slots: vec![slot("diagnostics", Widget::Diagnostics), slot("context_links", Widget::ContextLinks)],
            pinned_favorites: None, pinned_favorites_stamp: None,
        };
        let now = Instant::now();
        let mut state = State::default();
        state.sync(&snapshot, true, false);
        state.record(&snapshot.slots[1].identity, now, now);
        snapshot.slots.pop();
        state.sync(&snapshot, true, false);
        state.sample(now, Counts::default());
        assert!(state.snapshot.as_ref().unwrap().widget_refreshes.is_empty());
        snapshot.generation += 1;
        state.sync(&snapshot, false, false);
        assert!(!state.due(now + DIAGNOSTICS_REFRESH_INTERVAL));
        state.sync(&snapshot, true, false);
        assert!(state.due(now));
        snapshot.slots.clear();
        state.sync(&snapshot, true, true);
        assert!(state.due(now));
        state.sync(&snapshot, false, true);
        assert!(!state.due(now));
        state.sync(&snapshot, true, false);
        assert!(!state.due(now));
    }
}
