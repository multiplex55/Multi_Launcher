//! Clipboard card projection of the shared Dashboard system refresh worker.
use super::*;
use multi_launcher::dashboard::{DashboardDataCache, DashboardDataSnapshot, DashboardRefreshRequest, DashboardRuntime};

pub(super) fn enabled(slot: &Slot) -> bool {
    matches!(&slot.widget, Widget::ClipboardSnippets(config) if config.show_system)
}

#[derive(Default)]
pub(super) struct Bridge {
    generation: AtomicU64,
    cache: Mutex<Option<DashboardDataCache>>,
}

impl Bridge {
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
}

impl Worker {
    pub(super) fn remap_slots(&mut self, retained: Vec<(SlotIdentity, SlotIdentity)>) {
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
        let rendered = bridge.generation.load(Ordering::Acquire) == generation;
        if !self.slots.observe(slots, dashboard_enabled && rendered) {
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
        runtime.cache().request_refresh(DashboardRefreshRequest::SystemStatus);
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
        let enabled: HashSet<_> = slots.iter().filter(|slot| enabled(slot)).map(|slot| &slot.identity).collect();
        self.sampled.retain(|key| enabled.contains(&key));
        if !rendered {
            return false;
        }
        let before = self.sampled.len();
        self.sampled.extend(enabled.into_iter().cloned());
        self.sampled.len() != before
    }
}

fn rows(snapshot: Option<&DashboardDataSnapshot>) -> Vec<(&'static str, String)> {
    let Some(status) = snapshot.and_then(|snapshot| snapshot.system_status.as_ref()) else {
        return vec![("dashboard-system-unavailable", "System data unavailable.".into())];
    };
    vec![
        ("dashboard-system-cpu", format!("CPU: {:.0}%", status.cpu_percent)),
        ("dashboard-system-memory", format!("Mem: {:.0}%", status.mem_percent)),
        ("dashboard-system-disk", format!("Disk: {:.0}%", status.disk_percent)),
    ]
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
        .children(rows(snapshot).into_iter().map(|(id, value)| {
            Label::new(value).id(id).text_size(px(metrics.body_text_size))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{ClipboardSnippetsConfig, DashboardDataSnapshot, Slot, SlotIdentity, SystemSlots, Widget, rows};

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
    fn dashboard_system_snapshot_uses_stock_rows_and_unavailable_fallback() {
        let unavailable = [("dashboard-system-unavailable", String::from("System data unavailable."))];
        assert_eq!(rows(None), unavailable);
        let mut snapshot = DashboardDataSnapshot::default();
        assert_eq!(rows(Some(&snapshot)), unavailable);
        let status = snapshot.system_status.get_or_insert_with(Default::default);
        status.cpu_percent = 10.7;
        status.mem_percent = 53.2;
        status.disk_percent = 9.0;
        assert_eq!(rows(Some(&snapshot)), [
            ("dashboard-system-cpu", String::from("CPU: 11%")),
            ("dashboard-system-memory", String::from("Mem: 53%")),
            ("dashboard-system-disk", String::from("Disk: 9%")),
        ]);
    }

    #[test]
    fn dashboard_system_snapshot_row_ids_are_distinct_and_stable_as_values_change() {
        let mut snapshot = DashboardDataSnapshot::default();
        let fallback = rows(Some(&snapshot))[0].0;
        snapshot.system_status = Some(Default::default());
        let initial: Vec<_> = rows(Some(&snapshot)).into_iter().map(|(id, _)| id).collect();
        let unique: std::collections::HashSet<_> = initial.iter().copied().collect();
        assert_eq!(unique.len(), 3);
        assert!(!unique.contains(fallback));
        snapshot.system_status.as_mut().unwrap().cpu_percent = 91.0;
        let changed: Vec<_> = rows(Some(&snapshot)).into_iter().map(|(id, _)| id).collect();
        assert_eq!(initial, changed);
    }
}
