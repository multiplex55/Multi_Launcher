use super::*;
use multi_launcher::dashboard::widgets::{BrowserTabsConfig, RefreshMode};
use multi_launcher::plugins::browser_tabs::{BrowserTabReceipt, BrowserTabsPlugin};
use std::time::{Duration, Instant};

struct Cache {
    generation: u64,
    settings: Option<serde_json::Value>,
    plugin: BrowserTabsPlugin,
    refreshed: Instant,
    pending: bool,
    lease: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    focus: HashMap<String, FocusHandle>,
    pending_action: Option<PendingAction>,
}

struct PendingAction {
    lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

impl Drop for Cache {
    fn drop(&mut self) {
        self.lease.store(false, Ordering::Release);
    }
}

impl Cache {
    fn retire_actions(&mut self) {
        self.lease.store(false, Ordering::Release);
        self.lease = Arc::new(AtomicBool::new(true));
        self.pending_action = None;
    }

    fn admit_action(&mut self) -> bool {
        if self.busy.swap(true, Ordering::AcqRel) { return false; }
        // Each admission owns a distinct lease, even if the previous worker
        // finished before its UI completion was delivered.
        self.retire_actions();
        true
    }

    fn finish_action(&mut self, lease: &Arc<AtomicBool>) {
        if self.pending_action.as_ref().is_some_and(|pending| self.owns_action(&pending.lease) && Arc::ptr_eq(&pending.lease, lease)) {
            self.pending_action = None;
        }
    }

    fn owns_action(&self, lease: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.lease, lease)
    }
}

#[derive(Default)]
pub(super) struct UiState {
    slots: HashMap<SlotIdentity, Cache>,
    in_flight: Vec<Arc<AtomicBool>>,
}

impl UiState {
    pub(super) fn cancel_pending(&mut self) {
        for cache in self.slots.values_mut() {
            cache.retire_actions();
        }
    }

    pub(super) fn retain(&mut self, snapshot: &Snapshot) {
        self.slots.retain(|id, _| snapshot.slots.iter().any(|slot|
            &slot.identity == id && matches!(slot.widget, Widget::BrowserTabs(_))));
    }

    fn mutation_busy(&self) -> bool {
        self.in_flight.iter().any(|busy| busy.load(Ordering::Acquire))
            || self.slots.values().any(|cache| cache.busy.load(Ordering::Acquire))
    }

    fn track_busy(&mut self, busy: &Arc<AtomicBool>) {
        self.in_flight.retain(|entry| entry.load(Ordering::Acquire));
        if !self.in_flight.iter().any(|entry| Arc::ptr_eq(entry, busy)) {
            self.in_flight.push(busy.clone());
        }
    }

    fn retire_membership(&mut self) {
        self.slots.clear();
        self.in_flight.retain(|busy| busy.load(Ordering::Acquire));
    }
}

pub(super) fn needs_tick(snapshot: &Snapshot, enabled: bool) -> bool {
    enabled && snapshot.slots.iter().any(|slot| matches!(slot.widget, Widget::BrowserTabs(_)))
}

fn due(config: &BrowserTabsConfig, elapsed: Duration, pending: bool) -> bool {
    let throttle = if config.refresh_mode == RefreshMode::Throttled && config.refresh_throttle_secs.is_finite() {
        config.refresh_throttle_secs.max(0.0)
    } else { 0.0 };
    if pending { return elapsed.as_secs_f64() >= f64::from(throttle); }
    if config.refresh_mode == RefreshMode::Manual || (config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto) {
        return false;
    }
    let interval = if config.refresh_interval_secs.is_finite() { config.refresh_interval_secs.max(1.0) } else { 1.0 };
    elapsed.as_secs_f64() >= f64::from(interval.max(throttle))
}

pub(super) fn render(
    state: &mut UiState, slot: &Slot, generation: u64, epoch: u64, revision: u64,
    slot_index: usize, config: &BrowserTabsConfig, settings: Option<&serde_json::Value>, enabled: bool, visible: bool,
    cx: &Context<RootWindow>,
) -> AnyElement {
    let id = slot.identity.clone();
    if !enabled {
        state.slots.remove(&id);
        return Label::new("Browser Tabs search is disabled.").into_any_element();
    }
    if !visible { return Empty.into_any_element(); }
    let settings = settings.cloned();
    let replace = state.slots.get(&id).is_none_or(|cache| cache.generation != generation || cache.settings != settings);
    if replace {
        let mut plugin = BrowserTabsPlugin::for_gpui(Arc::new(|| {}));
        if let Some(settings) = &settings { multi_launcher::plugin::Plugin::apply_settings(&mut plugin, settings); }
        // A query is admitted only when the visible card is first mounted.
        plugin.search_tabs("tab");
        state.slots.insert(id.clone(), Cache {
            generation, settings, plugin, refreshed: Instant::now(), pending: false,
            lease: Arc::new(AtomicBool::new(true)), busy: Arc::new(AtomicBool::new(false)),
            focus: HashMap::new(), pending_action: None,
        });
    }
    let cache = state.slots.get_mut(&id).expect("mounted Browser Tabs slot");
    if !cache.busy.load(Ordering::Acquire) && due(config, cache.refreshed.elapsed(), cache.pending) {
        cache.plugin.rebuild_tabs();
        cache.refreshed = Instant::now();
        cache.pending = false;
        cache.retire_actions();
    }
    let refresh_id = id.clone();
    let refresh = Button::new(SharedString::from(format!("browser-tabs-refresh-{slot_index}")))
        .label("Refresh").small().on_click(cx.listener(move |root, _, window, cx| {
            if !window.has_active_dialog(cx) && !window.has_active_prompt() && root.browser_tabs_membership_enabled()
                && root.dashboard_action_current(generation, &refresh_id, epoch, revision, window, cx) {
                if let Some(cache) = root.dashboard_ui.browser_tabs.slots.get_mut(&refresh_id) { cache.pending = true; }
                cx.notify();
            }
        }));
    let mut content = div().flex().flex_col().gap_1()
        .child(div().flex().items_center().gap_2()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size))).child(refresh));
    let rows = cache.plugin.checked_tab_rows("");
    if rows.is_empty() { content = content.child(Label::new("No browser tabs found.")); }
    for (index, (action, receipt)) in rows.into_iter().take(config.limit.clamp(1, 50)).enumerate() {
        let identity = id.clone();
        let label = action.label.clone();
        let focus = cache.focus.entry(action.action.clone()).or_insert_with(|| cx.focus_handle()).clone();
        let click_focus = focus.clone();
        content = content.child(Button::new(SharedString::from(format!("browser-tabs-{slot_index}-{index}")))
            .label(label).small().track_focus(&focus).on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx) || window.has_active_prompt() || root.external_launch.operation_pending()
                    || !root.dashboard_action_current(generation, &identity, epoch, revision, window, cx) { return; }
                root.start_dashboard_browser_tab(identity.clone(), generation, epoch, revision, action.clone(), receipt.clone(), &click_focus, window, cx);
            })));
    }
    content.into_any_element()
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn dashboard_browser_tabs_busy(&self) -> bool {
        self.dashboard_ui.browser_tabs.mutation_busy()
    }

    pub(in crate::gpui_frontend) fn retire_dashboard_browser_tabs_membership(&mut self) {
        self.dashboard_ui.browser_tabs.retire_membership();
    }
    fn start_dashboard_browser_tab(
        &mut self, slot: SlotIdentity, generation: u64, epoch: u64, revision: u64,
        action: Action, receipt: BrowserTabReceipt, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(cache) = self.dashboard_ui.browser_tabs.slots.get_mut(&slot) else { return; };
        if cache.generation != generation || cache.settings.as_ref() != self.search_catalog.providers.browser_tabs.settings() || !receipt.is_current()
            || !cache.plugin.checked_tab_rows("").iter().any(|(row, _)| row == &action)
            || self.dashboard_epoch != epoch || self.restart_admission.is_fenced()
        { return; }
        if !super::super::browser_tabs::enabled(plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending).as_deref(), self.enabled_capabilities.as_ref()) { return; }
        let Some(native) = self.native_window else { return; };
        if current_foreground_identity() != Some(native.identity) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if !cache.admit_action() { return; }
        focus.focus(window, cx);
        let blur = cache.lease.clone();
        let activation = cache.lease.clone();
        cache.pending_action = Some(PendingAction {
            lease: cache.lease.clone(),
            _blur: cx.on_focus_out(focus, window, move |_, _, _, _| blur.store(false, Ordering::Release)),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() { activation.store(false, Ordering::Release); }
            }),
        });
        let busy = cache.busy.clone();
        let source = self.dashboard_source.clone();
        let lease = cache.lease.clone();
        let completed_lease = lease.clone();
        let completed_slot = slot.clone();
        self.dashboard_ui.browser_tabs.track_busy(&busy);
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let settings_revision = self.search_catalog.providers.browser_tabs.settings_revision();
        let expected_settings = settings_revision.load(Ordering::Acquire);
        let current = Arc::new(move || {
            command_epoch.load(Ordering::Acquire) == expected_epoch && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && settings_revision.load(Ordering::Acquire) == expected_settings
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && source.claim(|snapshot| snapshot.generation == generation && snapshot.slots.iter().any(|s|
                    s.identity == slot && matches!(s.widget, Widget::BrowserTabs(_))))
        });
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            use multi_launcher::window_activation::{CheckedWindowSwitch, activate_checked_window_switch};
            use multi_launcher::window_catalog::{current_switch_window, native_window_identity};
            let target = receipt.target();
            let issuer = multi_launcher::window_catalog::WindowNativeIdentity {
                hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id,
            };
            let gate = external_launch::EffectGate::default();
            let handoff = external_launch::EffectGate::default();
            let target_foreground = ForegroundIdentity { hwnd: target.hwnd, process_id: target.pid, thread_id: target.tid };
            let result = receipt.select(&action,
                || gate.claim(|| current() && current_foreground_identity() == Some(native.identity)),
                || handoff.claim(|| gate.is_entered() && current()
                    && (current_foreground_identity() == Some(native.identity) || current_foreground_identity() == Some(target_foreground))),
                || {
                    if !current() || native_window_identity(target.hwnd) != Some(target) { return false; }
                    let Some((_, selected)) = current_switch_window(target.hwnd) else { return false; };
                    if selected.native != target { return false; }
                    let current = current.clone();
                    let checked = CheckedWindowSwitch { initiating: issuer, selected, is_current: Arc::new(move || current()) };
                    activate_checked_window_switch(checked).is_ok() && current_foreground_identity() == Some(target_foreground)
                });
            busy.store(false, Ordering::Release);
            result.is_ok()
        });
        cx.spawn(async move |root, cx| {
            let _ = task.await;
            let _ = root.update(cx, |root, cx| {
                if let Some(cache) = root.dashboard_ui.browser_tabs.slots.get_mut(&completed_slot) {
                    cache.finish_action(&completed_lease);
                }
                root.dashboard_ui.browser_tabs.in_flight.retain(|busy| busy.load(Ordering::Acquire));
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn late_completion_cannot_own_a_later_admission() {
        let mut cache = Cache {
            generation: 1, settings: None, plugin: BrowserTabsPlugin::for_gpui(Arc::new(|| {})),
            refreshed: Instant::now(), pending: false,
            lease: Arc::new(AtomicBool::new(true)), busy: Arc::new(AtomicBool::new(false)),
            focus: HashMap::new(), pending_action: None,
        };
        assert!(cache.admit_action());
        let first = cache.lease.clone();
        assert!(!cache.admit_action());
        // The worker can finish before its UI completion is delivered.
        cache.busy.store(false, Ordering::Release);
        assert!(cache.admit_action());
        assert!(!first.load(Ordering::Acquire));
        assert!(!cache.owns_action(&first));
        assert!(cache.owns_action(&cache.lease));
        assert!(cache.lease.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn invalidation_retires_selection_without_discarding_slot_cache() {
        let mut state = UiState::default();
        let slot = SlotIdentity::Position { widget: "browser_tabs".into(), row: 0, col: 0, occurrence: 0 };
        state.slots.insert(slot.clone(), Cache {
            generation: 7, settings: None,
            plugin: BrowserTabsPlugin::for_gpui(Arc::new(|| {})),
            refreshed: Instant::now(), pending: false,
            lease: Arc::new(AtomicBool::new(true)), busy: Arc::new(AtomicBool::new(true)),
            focus: HashMap::new(), pending_action: None,
        });
        let selection = state.slots[&slot].lease.clone();
        let may_select = || selection.load(Ordering::Acquire);
        assert!(may_select());
        state.cancel_pending();
        assert!(!may_select());
        assert!(state.slots[&slot].lease.load(Ordering::Acquire));
        assert_eq!(state.slots[&slot].generation, 7);
        assert!(state.slots[&slot].busy.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn browser_tabs_membership_retires_cache_lease_and_keeps_busy_handoff_until_drained() {
        let mut state = UiState::default();
        let slot = SlotIdentity::Position { widget: "browser_tabs".into(), row: 0, col: 0, occurrence: 0 };
        let cache = || Cache { generation: 7, settings: None, plugin: BrowserTabsPlugin::for_gpui(Arc::new(|| {})),
            refreshed: Instant::now(), pending: false, lease: Arc::new(AtomicBool::new(true)),
            busy: Arc::new(AtomicBool::new(false)), focus: HashMap::new(), pending_action: None };
        state.slots.insert(slot.clone(), cache());
        assert!(state.slots.get_mut(&slot).unwrap().admit_action());
        let busy = state.slots[&slot].busy.clone();
        let issued = state.slots[&slot].lease.clone();
        state.track_busy(&busy);
        assert!(state.mutation_busy());
        state.slots.remove(&slot); // Layout can independently retire a cache while its worker drains.
        assert!(!issued.load(Ordering::Acquire));
        assert!(state.mutation_busy());
        busy.store(false, Ordering::Release);
        assert!(!state.mutation_busy());
        state.slots.insert(slot.clone(), cache());
        let current = state.slots[&slot].lease.clone();
        state.retire_membership();
        assert!(state.slots.is_empty() && state.in_flight.is_empty());
        assert!(!current.load(Ordering::Acquire));
        state.slots.insert(slot.clone(), cache());
        assert!(state.slots[&slot].lease.load(Ordering::Acquire));
        assert!(!state.slots[&slot].owns_action(&issued) && !state.slots[&slot].owns_action(&current));
    }

    #[::core::prelude::v1::test]
    fn disabled_browser_tabs_card_never_requests_a_tick() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"id":"tabs","widget":"browser_tabs","row":0,"col":0}]}"#).unwrap();
        let layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let slots = project(&layout);
        let snapshot = Snapshot { generation: 1, layout, slots, pinned_favorites: None, pinned_favorites_stamp: None };
        assert!(needs_tick(&snapshot, true));
        assert!(!needs_tick(&snapshot, false));
    }

    #[::core::prelude::v1::test]
    fn manual_refresh_obeys_throttle() {
        let config = BrowserTabsConfig { refresh_mode: RefreshMode::Throttled, refresh_throttle_secs: 10.0, ..Default::default() };
        assert!(!due(&config, Duration::from_secs(2), true));
        assert!(due(&config, Duration::from_secs(10), true));
        let config = BrowserTabsConfig { refresh_mode: RefreshMode::Manual, ..config };
        assert!(!due(&config, Duration::from_secs(100), false));
        assert!(due(&config, Duration::ZERO, true));
    }
}
