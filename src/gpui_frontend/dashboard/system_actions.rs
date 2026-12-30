//! Stock System actions, published per Dashboard slot.
use super::*;
use multi_launcher::commands::SystemCommand;
use multi_launcher::dashboard::widgets::{RefreshMode, SystemConfig};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::system::SystemPlugin;
use std::time::{Duration, Instant};

struct Publication {
    actions: Arc<[Action]>,
    lease: Arc<AtomicBool>,
    claims: Vec<Arc<AtomicBool>>,
    last: Instant,
    requested: bool,
}

impl Publication {
    fn owns_row(&self, index: usize, lease: &Arc<AtomicBool>, actions: &Arc<[Action]>, claimed: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.lease, lease) && Arc::ptr_eq(&self.actions, actions)
            && self.claims.get(index).is_some_and(|claim| Arc::ptr_eq(claim, claimed))
    }
}

fn canonical_command(actions: &[Action], index: usize) -> Option<SystemCommand> {
    if SystemPlugin.search("sys").as_slice() != actions { return None; }
    super::super::system_search::current_row("sys", actions.get(index)?, None, None)
}

fn claim_once(current: bool, claimed: &AtomicBool) -> bool {
    current && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

#[derive(Default)]
pub(super) struct Schedule {
    generation: Option<u64>,
    slots: HashMap<SlotIdentity, Publication>,
}
impl Schedule {
    fn interval(config: &SystemConfig) -> Duration {
        let seconds = config.refresh_interval_secs;
        Duration::from_secs_f32(if seconds.is_finite() { seconds.clamp(1.0, 31_536_000.0) } else { 1.0 })
    }
    pub(super) fn clear(&mut self) {
        for publication in self.slots.values() { publication.lease.store(false, Ordering::Release); }
        self.slots.clear();
        self.generation = None;
    }
    fn request(&mut self, id: &SlotIdentity) {
        if let Some(publication) = self.slots.get_mut(id) { publication.requested = true; }
    }
    fn wait(config: &SystemConfig, publication: &Publication, now: Instant) -> Option<Duration> {
        let secs = |v: f32, min: f32| Duration::from_secs_f32(if v.is_finite() { v.clamp(min, 31_536_000.0) } else { min });
        let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto { RefreshMode::Manual } else { config.refresh_mode };
        let interval = Self::interval(config);
        let throttle = secs(config.refresh_throttle_secs, 0.0);
        let delay = if publication.requested {
            if mode == RefreshMode::Throttled { throttle } else { Duration::ZERO }
        } else { match mode {
            RefreshMode::Manual => return None,
            RefreshMode::Auto => interval,
            RefreshMode::Throttled => interval.max(throttle),
        }};
        Some(delay.saturating_sub(now.saturating_duration_since(publication.last)))
    }
    pub(super) fn heartbeat(&self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> Option<Duration> {
        if !visible { return None; }
        slots.iter().filter_map(|slot| match &slot.widget {
            Widget::SystemActions { config, valid: true } => {
                if self.generation != Some(generation) { return Some(Duration::ZERO); }
                self.slots.get(&slot.identity).map_or(Some(Duration::ZERO), |p| Self::wait(config, p, now))
            }
            _ => None,
        }).min()
    }
    fn drive(&mut self, slots: &[Slot], generation: u64, visible: bool, enabled: bool, now: Instant) {
        if !visible || !enabled { self.clear(); return; }
        if self.generation != Some(generation) { self.clear(); self.generation = Some(generation); }
        self.slots.retain(|id, publication| {
            let keep = slots.iter().any(|slot| slot.identity == *id && matches!(slot.widget, Widget::SystemActions { valid: true, .. }));
            if !keep { publication.lease.store(false, Ordering::Release); }
            keep
        });
        for slot in slots {
            let Widget::SystemActions { config, valid: true } = &slot.widget else { continue; };
            let publication = self.slots.entry(slot.identity.clone()).or_insert_with(|| Publication {
                // TimedCache starts one interval old. Manual mode waits for Refresh,
                // while a longer throttle still delays the first automatic refresh.
                actions: Arc::from([]), lease: Arc::new(AtomicBool::new(true)), claims: vec![],
                last: now.checked_sub(Self::interval(config)).unwrap_or(now), requested: false,
            });
            if !Self::wait(config, publication, now).is_some_and(|delay| delay.is_zero()) { continue; }
            publication.lease.store(false, Ordering::Release);
            let actions = SystemPlugin.search("sys");
            publication.claims = actions.iter().map(|_| Arc::new(AtomicBool::new(false))).collect();
            publication.actions = actions.into();
            publication.lease = Arc::new(AtomicBool::new(true));
            publication.last = now;
            publication.requested = false;
        }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    slot: SlotIdentity, generation: u64, epoch: u64, revision: u64, index: usize,
    actions: Arc<[Action]>, source: Arc<Source>, lease: Arc<AtomicBool>, claimed: Arc<AtomicBool>,
}
impl Origin {
    pub(in crate::gpui_frontend) fn action(&self) -> Action { self.actions[self.index].clone() }
    pub(in crate::gpui_frontend) fn command(&self) -> Option<SystemCommand> {
        canonical_command(&self.actions, self.index)
    }
    fn layout_current(&self) -> bool {
        self.command().is_some() && self.source.claim(|snapshot| snapshot.generation == self.generation && snapshot.slots.iter().any(|slot|
                slot.identity == self.slot && matches!(slot.widget, Widget::SystemActions { valid: true, .. })))
    }
    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.lease.load(Ordering::Acquire) && self.layout_current()
    }
    pub(in crate::gpui_frontend) fn settlement_current(&self, root: &RootWindow) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && root.system_membership_enabled() && self.layout_current()
    }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        claim_once(self.current(), &self.claimed)
    }
    pub(in crate::gpui_frontend) fn settle(&self, root: &mut RootWindow) {
        self.claimed.store(true, Ordering::Release);
        if let Some(publication) = root.dashboard_ui.system_actions.slots.get_mut(&self.slot) {
            if Arc::ptr_eq(&publication.lease, &self.lease)
                && publication.claims.get(self.index).is_some_and(|claim| Arc::ptr_eq(claim, &self.claimed)) {
                publication.claims[self.index] = Arc::new(AtomicBool::new(false));
            }
        }
    }
    pub(super) fn jump_metadata(&self) -> (String, String, usize) {
        let action = &self.actions[self.index];
        let occurrence = self.actions[..self.index].iter().filter(|previous|
            previous.action == action.action && previous.args == action.args && previous.label == action.label
        ).count();
        let local = multi_launcher::dashboard::widgets::jump_action_identity(
            action, None, Some(&action.label), None, occurrence);
        (local, action.label.clone(), self.index)
    }
    pub(super) fn jump_current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        !self.claimed.load(Ordering::Acquire) && self.published_current(root, window, cx)
    }
    fn published_current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current() && root.system_membership_enabled()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && root.dashboard_ui.system_actions.slots.get(&self.slot).is_some_and(|p|
                p.owns_row(self.index, &self.lease, &self.actions, &self.claimed))
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.published_current(root, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !root.root_menu_or_dialog_open(&window.context_stack())
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn retire_dashboard_system_actions(&mut self) { self.dashboard_ui.system_actions.clear(); }
    pub(super) fn drive_dashboard_system_actions(&mut self, snapshot: &Snapshot, visible: bool) {
        let enabled = self.system_membership_enabled();
        self.dashboard_ui.system_actions.drive(&snapshot.slots, snapshot.generation, visible, enabled, Instant::now());
    }
    pub(super) fn dashboard_system_actions_tile(&mut self, slot: &Slot, generation: u64, epoch: u64, revision: u64,
        jump: Option<DashboardJumpDraft>, cx: &Context<Self>) -> AnyElement {
        let id = slot.identity.clone();
        let refresh = id.clone();
        let refresh_button = Button::new(SharedString::from(format!("dashboard-system-actions-refresh-{id:?}"))).small().label("Refresh")
            .on_click(cx.listener(move |root, _, window, cx| {
                if !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && root.dashboard_action_current(generation, &refresh, epoch, revision, window, cx) {
                    root.dashboard_ui.system_actions.request(&refresh);
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_system_actions(&snapshot, true); }
                    root.dashboard_tick(cx); cx.notify();
                }
            }));
        let refresh = self.dashboard_ui.pinned_commands.wrap_card_control(
            refresh_button, &id, pinned_commands::CardControl::Refresh, jump.clone(), cx);
        let mut tile = div().flex().flex_col().gap_1().child(div().flex().items_center().gap_2()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size))).child(refresh));
        let Some(publication) = self.dashboard_ui.system_actions.slots.get(&id) else {
            return tile.child(Label::new("System plugin not available.")).into_any_element();
        };
        if publication.actions.is_empty() { return tile.child(Label::new("No system actions available.")).into_any_element(); }
        for (index, action) in publication.actions.iter().enumerate() {
            let origin = Origin { slot: id.clone(), generation, epoch, revision, index,
                actions: publication.actions.clone(), source: self.dashboard_source.clone(),
                lease: publication.lease.clone(), claimed: publication.claims[index].clone() };
            let disabled = origin.claimed.load(Ordering::Acquire);
            let target = pinned_commands::CardControl::System(origin.clone());
            let button = Button::new(SharedString::from(format!("dashboard-system-action-{id:?}-{index}"))).small()
                .label(action.label.clone()).disabled(disabled)
                .on_click(cx.listener(move |root, _, window, cx| root.start_dashboard_system(origin.clone(), window, cx)));
            tile = tile.child(self.dashboard_ui.pinned_commands.wrap_card_control(
                button, &id, target, jump.clone().filter(|_| !disabled), cx));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: &str, mode: RefreshMode) -> Slot {
        Slot { identity: SlotIdentity::Id { id: id.into(), widget: "system".into(), occurrence: 0 },
            widget: Widget::SystemActions { config: SystemConfig { refresh_mode: mode, ..Default::default() }, valid: true },
            overflow: Default::default(), row: 0, col: 0, row_span: 1, col_span: 1 }
    }

    #[::core::prelude::v1::test]
    fn dashboard_jump_rejects_replaced_system_publication_and_settled_claim() {
        let now = Instant::now();
        let slots = [slot("system-jump", RefreshMode::Auto)];
        let mut schedule = Schedule::default();
        schedule.drive(&slots, 1, true, true, now);
        let key = &slots[0].identity;
        let page = schedule.slots.get_mut(key).unwrap();
        let lease = page.lease.clone();
        let actions = page.actions.clone();
        let claim = page.claims[0].clone();
        assert!(page.owns_row(0, &lease, &actions, &claim));
        assert!(!page.owns_row(1, &lease, &actions, &claim));
        assert!(!claim.load(Ordering::Acquire));
        page.claims[0] = Arc::new(AtomicBool::new(false));
        assert!(!page.owns_row(0, &lease, &actions, &claim));
        let replacement = page.claims[0].clone();
        schedule.request(key);
        schedule.drive(&slots, 1, true, true, now + Duration::from_secs(1));
        assert!(!schedule.slots[key].owns_row(0, &lease, &actions, &replacement));
    }

    #[::core::prelude::v1::test]
    fn stock_order_and_exact_one_shot_claim() {
        let actions = SystemPlugin.search("sys");
        assert_eq!(actions.len(), 4);
        for (index, expected) in [SystemCommand::Shutdown, SystemCommand::Reboot, SystemCommand::Lock, SystemCommand::Logoff].into_iter().enumerate() {
            assert_eq!(canonical_command(&actions, index), Some(expected));
        }
        let mut forged = actions.clone();
        forged.swap(0, 1);
        assert!(canonical_command(&forged, 0).is_none());
        assert!(canonical_command(&actions, 4).is_none());
        let claimed = AtomicBool::new(false);
        assert!(!claim_once(false, &claimed));
        assert!(claim_once(true, &claimed));
        assert!(!claim_once(true, &claimed));
    }

    #[::core::prelude::v1::test]
    fn dashboard_projection_uses_direct_stock_plugin_search() {
        let actions = SystemPlugin.search("sys");
        let caps = HashMap::from([("system".to_owned(), Vec::new())]);
        // Stock Dashboard calls the installed plugin directly. Search capability
        // filtering belongs to the routed launcher search.
        assert!(super::super::super::system_search::current_row("sys", &actions[0], None, Some(&caps)).is_none());
        assert_eq!(canonical_command(&actions, 0), Some(SystemCommand::Shutdown));
    }

    #[::core::prelude::v1::test]
    fn refresh_preserves_manual_sibling_and_retires_old_authority() {
        let now = Instant::now();
        let slots = [slot("auto", RefreshMode::Auto), slot("manual", RefreshMode::Manual)];
        let mut schedule = Schedule::default();
        schedule.drive(&slots, 1, true, true, now);
        let auto = schedule.slots[&slots[0].identity].lease.clone();
        assert!(schedule.slots[&slots[1].identity].actions.is_empty());
        schedule.request(&slots[1].identity);
        schedule.drive(&slots, 1, true, true, now);
        let manual = schedule.slots[&slots[1].identity].lease.clone();
        schedule.drive(&slots, 1, true, true, now + Duration::from_secs(30));
        assert!(!auto.load(Ordering::Acquire));
        assert!(manual.load(Ordering::Acquire));
        schedule.request(&slots[1].identity);
        schedule.drive(&slots, 1, true, true, now + Duration::from_secs(31));
        assert!(!manual.load(Ordering::Acquire));
        let replacement = schedule.slots[&slots[0].identity].lease.clone();
        schedule.drive(&slots, 1, true, false, now);
        assert!(!replacement.load(Ordering::Acquire));
        assert!(schedule.slots.is_empty());
    }

    #[::core::prelude::v1::test]
    fn initial_throttle_matches_stock_cache_age() {
        let now = Instant::now();
        let mut slot = slot("throttled", RefreshMode::Throttled);
        if let Widget::SystemActions { config, .. } = &mut slot.widget {
            config.refresh_interval_secs = 10.0;
            config.refresh_throttle_secs = 25.0;
        }
        let mut schedule = Schedule::default();
        schedule.drive(std::slice::from_ref(&slot), 1, true, true, now);
        assert!(schedule.slots[&slot.identity].actions.is_empty());
        assert_eq!(schedule.heartbeat(std::slice::from_ref(&slot), 1, true, now), Some(Duration::from_secs(15)));
        schedule.drive(std::slice::from_ref(&slot), 1, true, true, now + Duration::from_secs(15));
        assert_eq!(schedule.slots[&slot.identity].actions.len(), 4);
    }
}
