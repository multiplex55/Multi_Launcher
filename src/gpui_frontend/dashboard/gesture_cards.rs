//! Read-only projections of the shared gesture snapshot.
use super::*;
use multi_launcher::dashboard::DashboardDataSnapshot;
use multi_launcher::dashboard::data_cache::GestureSnapshot;
use multi_launcher::mouse_gestures::db::{GestureEntry, format_tokens};
use multi_launcher::mouse_gestures::usage::GestureUsageEntry;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::gpui_frontend) struct FocusTarget {
    pub(in crate::gpui_frontend) gesture: GestureEntry,
    pub(in crate::gpui_frontend) binding: Option<usize>,
    position: usize,
    usage: Option<GestureUsageEntry>,
}

impl FocusTarget {
    pub(in crate::gpui_frontend) fn resolve(&self, db: &multi_launcher::mouse_gestures::db::GestureDb) -> Option<usize> {
        let mut matches = db.gestures.iter().enumerate().filter(|(_, g)|
            same_identity(g, &self.gesture.label, &self.gesture.tokens, self.gesture.dir_mode));
        let (index, gesture) = matches.next()?;
        if matches.next().is_some() || gesture != &self.gesture
            || self.binding.is_some_and(|i| gesture.bindings.get(i).is_none_or(|b| !b.enabled))
        { return None; }
        Some(index)
    }
}

fn same_identity(gesture: &GestureEntry, label: &str, tokens: &str, mode: multi_launcher::mouse_gestures::engine::DirMode) -> bool {
    gesture.label == label && gesture.tokens == tokens && gesture.dir_mode == mode
}

fn unique_gesture<'a>(snapshot: &'a GestureSnapshot, label: &str, tokens: &str, mode: multi_launcher::mouse_gestures::engine::DirMode) -> Option<&'a GestureEntry> {
    let mut matches = snapshot.db.gestures.iter().filter(|g| same_identity(g, label, tokens, mode));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn primary(gesture: &GestureEntry) -> &str {
    gesture.bindings.iter().find(|binding| binding.enabled).or_else(|| gesture.bindings.first())
        .map_or("Unbound", |binding| binding.label.as_str())
}

fn cheat(snapshot: &GestureSnapshot, config: &GestureCheatSheetConfig) -> Vec<(usize, usize, GestureEntry)> {
    let mut rows: Vec<_> = snapshot.db.gestures.iter().enumerate()
        .filter(|(_, g)| !g.bindings.is_empty() && (config.show_disabled || g.enabled))
        .map(|(index, g)| {
            let count = snapshot.usage.iter().filter(|u| same_identity(g, &u.gesture_label, &u.tokens, u.dir_mode)).count();
            (index, count, g.clone())
        }).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.label.cmp(&b.2.label)));
    rows.truncate(config.count.max(1));
    rows
}

fn recent(snapshot: &GestureSnapshot, config: &GestureRecentConfig) -> Vec<(GestureUsageEntry, String, Option<FocusTarget>)> {
    snapshot.usage.iter().rev().take(config.count.max(1)).enumerate().map(|(position, usage)| {
        // Stock labels use the first matching gesture and the enabled binding index.
        let gesture = snapshot.db.gestures.iter().find(|g| same_identity(g, &usage.gesture_label, &usage.tokens, usage.dir_mode));
        let binding = gesture.and_then(|g| g.bindings.iter().enumerate().filter(|(_, b)| b.enabled).nth(usage.binding_idx));
        let label = binding.map_or_else(|| "Unknown".into(), |(_, b)| b.label.clone());
        let target = unique_gesture(snapshot, &usage.gesture_label, &usage.tokens, usage.dir_mode)
            .zip(binding)
            .map(|(g, (index, _))| FocusTarget {
                gesture: g.clone(), binding: Some(index), position, usage: Some(usage.clone()),
            });
        (usage.clone(), label, target)
    }).collect()
}

fn target_current(snapshot: &GestureSnapshot, widget: &Widget, target: &FocusTarget) -> bool {
    match widget {
        Widget::GestureCheatSheet { config, .. } => target.usage.is_none()
            && cheat(snapshot, config).iter().any(|(index, _, g)| *index == target.position && *g == target.gesture)
            && unique_gesture(snapshot, &target.gesture.label, &target.gesture.tokens, target.gesture.dir_mode) == Some(&target.gesture),
        Widget::GestureRecent { config, .. } => recent(snapshot, config).iter().any(|(_, _, row)| row.as_ref() == Some(target)),
        _ => false,
    }
}

impl RootWindow {
    pub(super) fn dashboard_gesture_cards_tile(&self, slot: &Slot, generation: u64, epoch: u64, revision: u64,
        snapshot: Option<&DashboardDataSnapshot>, cx: &Context<Self>) -> AnyElement {
        let mut card = div().flex().flex_col().gap_1();
        let Some(snapshot) = snapshot else { return card.child(Label::new("Gesture data unavailable.")).into_any_element(); };
        let gestures = &snapshot.gestures;
        let mut add = |label: String, target: Option<FocusTarget>, index: usize| {
            let source = self.dashboard_source.clone();
            let identity = slot.identity.clone();
            let target_for_click = target.clone();
            Button::new(("dashboard-gesture-card", index)).label(label).small().tab_stop(true)
                .disabled(target.as_ref().is_none_or(|t| !target_current(gestures, &slot.widget, t))
                    || !self.dashboard_gesture_focus_available(cx))
                .on_click(cx.listener(move |root, _, window, cx| {
                    let Some(target) = target_for_click.clone() else { return; };
                    if window.has_active_dialog(cx) || window.has_active_prompt()
                        || !root.dashboard_action_current(generation, &identity, epoch, revision, window, cx)
                        || !root.dashboard_gesture_focus_available(cx) { return; }
                    let Some(native) = root.native_window else { return; };
                    let slot_id = identity.clone();
                    let checked_source = source.clone();
                    let checked_target = target.clone();
                    let origin = super::super::gesture_editor::DashboardAddOrigin {
                        revision, epoch, root_window: window.window_handle().window_id(), root_native: native,
                        source: source.clone(),
                        layout_current: Arc::new(move || checked_source.claim(|s| s.generation == generation
                            && s.slots.iter().any(|slot| slot.identity == slot_id
                                && checked_source.system_snapshot.snapshot().is_some_and(|data|
                                    target_current(&data.gestures, &slot.widget, &checked_target))))),
                    };
                    root.open_dashboard_gesture_focus(origin, target, window, cx);
                })).into_any_element()
        };
        match &slot.widget {
            Widget::GestureCheatSheet { config, .. } => {
                card = card.child(Label::new("Gesture cheat sheet"));
                let rows = cheat(gestures, config);
                if rows.is_empty() { card = card.child(Label::new("No bound gestures configured.")); }
                for (index, _, g) in rows {
                    let label = format!("{} · {} · {} · {}", if g.enabled { "On" } else { "Off" }, g.label, format_tokens(&g.tokens), primary(&g));
                    let target = FocusTarget { gesture: g, binding: None, position: index, usage: None };
                    card = card.child(add(label, Some(target), index));
                }
            }
            Widget::GestureRecent { config, .. } => {
                card = card.child(Label::new("Recent gestures"));
                let rows = recent(gestures, config);
                if rows.is_empty() { card = card.child(Label::new("No recent gestures.")); }
                for (index, (u, label, target)) in rows.into_iter().enumerate() {
                    card = card.child(add(format!("{} · {} · #{} · {}", u.gesture_label, format_tokens(&u.tokens), u.binding_idx.saturating_add(1), label), target, index));
                }
            }
            _ => {}
        }
        card.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{cheat, primary, recent, target_current, FocusTarget, GestureSnapshot,
        GestureCheatSheetConfig, GestureRecentConfig, Widget};
    use multi_launcher::mouse_gestures::{
        db::{BindingEntry, BindingKind, GestureDb, GestureEntry}, engine::DirMode,
        usage::GestureUsageEntry,
    };
    use std::sync::Arc;

    fn binding(label: &str, enabled: bool) -> BindingEntry {
        BindingEntry { label: label.into(), enabled, kind: BindingKind::SetQuery,
            action: "query:test".into(), args: None }
    }

    fn gesture(label: &str, enabled: bool, bindings: Vec<BindingEntry>) -> GestureEntry {
        GestureEntry { label: label.into(), tokens: "RD".into(), dir_mode: DirMode::Four,
            stroke: Vec::new(), enabled, bindings }
    }

    fn usage(label: &str, binding_idx: usize) -> GestureUsageEntry {
        GestureUsageEntry { timestamp: 1, gesture_label: label.into(), tokens: "RD".into(),
            dir_mode: DirMode::Four, binding_idx }
    }

    #[test]
    fn stock_projection_orders_counts_filters_and_uses_enabled_binding_index() {
        let a = gesture("A", true, vec![binding("off", false), binding("first", true), binding("second", true)]);
        let b = gesture("B", false, vec![binding("fallback", false)]);
        let c = gesture("C", true, vec![]);
        let snapshot = GestureSnapshot {
            db: Arc::new(GestureDb { gestures: vec![b, c, a.clone()], ..GestureDb::default() }),
            usage: Arc::new(vec![usage("A", 1), usage("missing", 0), usage("A", 0)]),
        };
        assert_eq!(primary(&a), "first");
        let config = GestureCheatSheetConfig { count: 0, show_disabled: true };
        assert_eq!(cheat(&snapshot, &config)[0].2.label, "A");
        let config = GestureCheatSheetConfig { count: 9, show_disabled: true };
        let rows = cheat(&snapshot, &config);
        assert_eq!(rows.len(), 2);
        assert_eq!(primary(&rows[1].2), "fallback");
        let recent_rows = recent(&snapshot, &GestureRecentConfig { count: 9 });
        assert_eq!(recent_rows[0].1, "first");
        assert_eq!(recent_rows[0].2.as_ref().unwrap().binding, Some(1));
        assert_eq!(recent_rows[1].1, "Unknown");
        assert!(recent_rows[1].2.is_none());
        assert_eq!(recent_rows[2].1, "second");
        assert_eq!(recent_rows[2].2.as_ref().unwrap().binding, Some(2));
    }

    #[test]
    fn focus_rejects_ambiguous_changed_and_reordered_source_rows() {
        let a = gesture("A", true, vec![binding("one", true)]);
        let snapshot = GestureSnapshot { db: Arc::new(GestureDb { gestures: vec![a.clone()], ..GestureDb::default() }),
            usage: Arc::new(vec![usage("A", 0)]) };
        let target = recent(&snapshot, &GestureRecentConfig::default())[0].2.clone().unwrap();
        let widget = Widget::GestureRecent { config: GestureRecentConfig::default(), valid: true };
        assert!(target_current(&snapshot, &widget, &target));
        assert_eq!(target.resolve(&snapshot.db), Some(0));
        let mut changed = snapshot.clone();
        Arc::make_mut(&mut changed.db).gestures.push(a.clone());
        assert_eq!(target.resolve(&changed.db), None);
        assert!(!target_current(&changed, &widget, &target));
        let mut changed = snapshot.clone();
        Arc::make_mut(&mut changed.db).gestures[0].bindings[0].action = "query:changed".into();
        assert_eq!(target.resolve(&changed.db), None);
        let mut changed = snapshot.clone();
        Arc::make_mut(&mut changed.usage).push(usage("missing", 0));
        assert!(!target_current(&changed, &widget, &target));
        let invalid = FocusTarget { binding: Some(9), ..target };
        assert_eq!(invalid.resolve(&snapshot.db), None);
    }

    #[test]
    fn recent_focus_retains_enabled_binding_identity_for_gesture_only_actions() {
        let mut toggle = binding("Toggle", true);
        toggle.kind = BindingKind::ToggleLauncher;
        let snapshot = GestureSnapshot {
            db: Arc::new(GestureDb { gestures: vec![gesture("A", true, vec![binding("off", false), toggle])], ..GestureDb::default() }),
            usage: Arc::new(vec![usage("A", 0)]),
        };
        let target = recent(&snapshot, &GestureRecentConfig::default())[0].2.clone().unwrap();
        assert_eq!(target.binding, Some(1));
        assert_eq!(target.resolve(&snapshot.db), Some(0));
        let mut changed = snapshot.clone();
        Arc::make_mut(&mut changed.db).gestures[0].bindings[1].enabled = false;
        assert_eq!(target.resolve(&changed.db), None);
    }

    #[test]
    fn malformed_live_configs_retain_last_valid_counts() {
        use super::super::{project, retain_widget_runtime_config, DashboardLayout, WidgetRegistry};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[
            {"id":"cheat","widget":"gesture_cheat_sheet","row":0,"col":0,"settings":{"count":2,"show_disabled":true}},
            {"id":"recent","widget":"gesture_recent","row":1,"col":0,"settings":{"count":3}}
        ]}"#).unwrap();
        let mut layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let previous = project(&layout);
        for slot in &mut layout.slots { slot.settings = serde_json::json!({"count":"invalid"}); }
        let mut next = project(&layout);
        retain_widget_runtime_config(&previous, &mut next);
        assert!(matches!(&next[0].widget, Widget::GestureCheatSheet { config, .. } if config.count == 2 && config.show_disabled));
        assert!(matches!(&next[1].widget, Widget::GestureRecent { config, .. } if config.count == 3));
    }
}
