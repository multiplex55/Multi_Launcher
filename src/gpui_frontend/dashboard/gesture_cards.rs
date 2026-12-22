//! Read-only projections of the shared gesture snapshot.
use super::*;
use multi_launcher::dashboard::DashboardDataSnapshot;
use multi_launcher::dashboard::data_cache::GestureSnapshot;
use multi_launcher::mouse_gestures::db::{GestureDb, GestureEntry, format_tokens};
use multi_launcher::mouse_gestures::usage::GestureUsageEntry;
use multi_launcher::plugins::mouse_gestures::GestureEdit;
use gpui_kit::component::input::InputEvent;

struct PendingMutation {
    lease: Arc<AtomicBool>,
    origin: ToggleOrigin,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
pub(super) struct MutationState {
    pending: Option<PendingMutation>,
    status: Option<String>,
}

#[derive(Clone)]
struct ToggleOrigin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    target: FocusTarget,
}

impl ToggleOrigin {
    fn current(&self) -> bool {
        self.source.claim(|snapshot| snapshot.generation == self.generation
            && snapshot.slots.iter().any(|slot| slot.identity == self.slot
                && matches!(&slot.widget, Widget::GestureCheatSheet { .. })
                && self.source.system_snapshot.snapshot().is_some_and(|data|
                    target_current(&data.gestures, &slot.widget, &self.target))))
    }
}

fn toggle_index(database: &GestureDb, target: &FocusTarget, enabled: bool) -> Option<usize> {
    if target.usage.is_some() || target.binding.is_some() || enabled == target.gesture.enabled { return None; }
    target.resolve(database).filter(|index| *index == target.position)
}

fn claim_mutation(claimed: &AtomicBool, current: &dyn Fn() -> bool) -> bool {
    current() && !claimed.swap(true, Ordering::AcqRel) && current()
}

fn toggle_with<T>(database: &GestureDb, target: &FocusTarget, enabled: bool, current: &dyn Fn() -> bool,
    commit: impl FnOnce(usize, GestureEntry, bool, &dyn Fn() -> bool) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let index = toggle_index(database, target, enabled)
        .ok_or_else(|| anyhow::anyhow!("Gesture changed or is ambiguous. Refresh and try again."))?;
    let claimed = AtomicBool::new(false);
    anyhow::ensure!(claim_mutation(&claimed, current), "Gesture change was superseded.");
    commit(index, target.gesture.clone(), enabled, current)
}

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
    pub(in crate::gpui_frontend) fn dashboard_gesture_mutation_pending(&self) -> bool {
        self.dashboard_ui.gesture_cards.pending.is_some()
    }

    pub(in crate::gpui_frontend) fn revoke_dashboard_gesture_mutation(&mut self) {
        if let Some(pending) = &self.dashboard_ui.gesture_cards.pending {
            pending.lease.store(false, Ordering::Release);
        }
    }

    fn toggle_dashboard_gesture(&mut self, origin: ToggleOrigin, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !Arc::ptr_eq(&self.dashboard_source, &origin.source)
            || !self.dashboard_action_current(origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx)
            || !origin.current() || !self.dashboard_gesture_add_available(cx)
            || enabled == origin.target.gesture.enabled
        { return; }
        let Some(owner) = self.gesture_owner.clone() else { return; };
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let editor = self.gesture_editor.clone();
        if let Some(view) = &editor {
            if !view.update(cx, |view, cx| view.begin_dashboard_mutation(&owner, lease.clone(), cx)) { return; }
        }
        let blur_lease = lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| blur_lease.store(false, Ordering::Release));
        let inactive_lease = lease.clone();
        let inactive = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive_lease.store(false, Ordering::Release); }
        });
        let query_lease = lease.clone();
        let query = cx.subscribe_in(&self.query, window, move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
            if matches!(event, InputEvent::Change) { query_lease.store(false, Ordering::Release); }
        });
        self.dashboard_ui.gesture_cards.pending = Some(PendingMutation {
            lease: lease.clone(), origin: origin.clone(), _subscriptions: vec![blur, inactive, query],
        });
        self.dashboard_ui.gesture_cards.status = None;
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let settings = self.favorite_effect_settings_epoch.clone();
        let settings_epoch = settings.load(Ordering::Acquire);
        let worker_lease = lease.clone();
        let worker_owner = owner.clone();
        let source = origin.source.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
                && settings.load(Ordering::Acquire) == settings_epoch
                && json_utility::native_host_current(&visibility, origin.revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity) && origin.current();
            anyhow::ensure!(current(), "Gesture change was superseded.");
            let snapshot = worker_owner.editor_snapshot()?;
            toggle_with(&snapshot.database, &origin.target, enabled, &current, |index, expected, enabled, current| {
                worker_owner.commit_editor(&snapshot, GestureEdit::Enabled { index, expected, enabled }, current)
            })
        });
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.dashboard_ui.gesture_cards.pending.as_ref().is_some_and(|p| Arc::ptr_eq(&p.lease, &lease)) { return; }
                root.dashboard_ui.gesture_cards.pending = None;
                let (snapshot, status) = match result {
                    Ok(snapshot) if owner.editor_snapshot_is_current(&snapshot) => (Some(snapshot), None),
                    Ok(_) => (None, Some("Gesture list changed. Refresh and try again.".into())),
                    Err(error) => (None, Some(format!("Could not change gesture: {error}"))),
                };
                if let Some(editor) = editor {
                    editor.update(cx, |editor, cx| editor.finish_dashboard_mutation(&lease, snapshot, cx));
                }
                root.dashboard_ui.gesture_cards.status = status;
                source.system_snapshot.refresh_gestures(&source.sender);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn dashboard_gesture_cards_tile(&self, slot: &Slot, generation: u64, epoch: u64, revision: u64,
        snapshot: Option<&DashboardDataSnapshot>, cx: &Context<Self>) -> AnyElement {
        let mut card = div().flex().flex_col().gap_1();
        if let Some(status) = &self.dashboard_ui.gesture_cards.status {
            card = card.child(Label::new(status.clone()));
        }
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
                    let label = format!("{} · {} · {}", g.label, format_tokens(&g.tokens), primary(&g));
                    let target = FocusTarget { gesture: g.clone(), binding: None, position: index, usage: None };
                    let origin = ToggleOrigin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                        generation, epoch, revision, target: target.clone() };
                    let pending_owns = self.dashboard_ui.gesture_cards.pending.as_ref().is_some_and(|pending|
                        pending.lease.load(Ordering::Acquire) && pending.origin.generation == generation
                            && pending.origin.slot == slot.identity && pending.origin.target == target);
                    let available = (self.dashboard_gesture_add_available(cx) || pending_owns)
                        && target_current(gestures, &slot.widget, &target);
                    let colors = appearance::current(cx).palette;
                    let toggle = Checkbox::new(("dashboard-gesture-enabled", index)).checked(g.enabled)
                        .min_w(px(26.0)).min_h(px(26.0))
                        .disabled(!available).accessibility_label(format!("Enable gesture {}", g.label))
                        .on_change({
                            let root = cx.weak_entity();
                            move |state, _, window, cx| {
                                let _ = root.update(cx, |root, cx| {
                                    root.toggle_dashboard_gesture(origin.clone(), state == CheckboxState::Checked, window, cx);
                                });
                            }
                        })
                        .child(CheckboxIndicator::new().checked(g.enabled).size(px(18.0)).rounded(px(3.0))
                            .border_1().border_color(appearance::to_hsla(colors.control_border))
                            .when(g.enabled, |indicator| indicator.bg(appearance::to_hsla(colors.accent))
                                .text_color(appearance::to_hsla(colors.primary_text)))
                            .items_center().justify_center().child(if g.enabled { "✓" } else { "" }));
                    card = card.child(div().flex().items_center().gap_1().child(toggle).child(add(label, Some(target), index)));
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
    use super::{cheat, claim_mutation, primary, recent, target_current, toggle_index, toggle_with, FocusTarget, GestureSnapshot,
        GestureCheatSheetConfig, GestureRecentConfig, Widget};
    use multi_launcher::mouse_gestures::{
        db::{BindingEntry, BindingKind, GestureDb, GestureEntry}, engine::DirMode,
        usage::GestureUsageEntry,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

    #[test]
    fn toggle_checks_exact_unique_old_row_and_never_repeats_or_reverses_stale_state() {
        let row = gesture("A", true, vec![binding("one", true)]);
        let db = GestureDb { gestures: vec![row.clone()], ..GestureDb::default() };
        let target = FocusTarget { gesture: row.clone(), binding: None, position: 0, usage: None };
        assert_eq!(toggle_index(&db, &target, false), Some(0));
        assert_eq!(toggle_index(&db, &target, true), None);
        let mut changed = db.clone();
        changed.gestures[0].enabled = false;
        assert_eq!(toggle_index(&changed, &target, false), None);
        changed = db.clone();
        changed.gestures.push(row);
        assert_eq!(toggle_index(&changed, &target, false), None);
        let claimed = AtomicBool::new(false);
        assert!(claim_mutation(&claimed, &|| true));
        assert!(!claim_mutation(&claimed, &|| true));
    }

    #[test]
    fn toggle_fake_commit_obeys_final_revocation_and_propagates_failure() {
        let row = gesture("A", true, vec![binding("one", true)]);
        let db = GestureDb { gestures: vec![row.clone()], ..GestureDb::default() };
        let target = FocusTarget { gesture: row, binding: None, position: 0, usage: None };
        let current = AtomicBool::new(true);
        let writes = AtomicUsize::new(0);
        let result = toggle_with(&db, &target, false, &|| current.load(Ordering::Acquire), |index, expected, enabled, current_check| {
            assert_eq!(index, 0);
            assert!(expected.enabled && !enabled);
            current.store(false, Ordering::Release);
            anyhow::ensure!(current_check(), "revoked");
            writes.fetch_add(1, Ordering::AcqRel);
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(writes.load(Ordering::Acquire), 0);
        assert!(toggle_with(&db, &target, false, &|| true, |_, _, _, _| -> anyhow::Result<()> {
            anyhow::bail!("disk failure")
        }).unwrap_err().to_string().contains("disk failure"));
        assert!(toggle_with(&db, &target, false, &|| true, |_, _, _, _| Ok(())).is_ok());
    }
}
