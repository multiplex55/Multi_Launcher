//! Retained scratchpad drafts. All file operations share one background lane.
use super::*;
use multi_launcher::dashboard::widgets::{ScratchpadBaseline, ScratchpadConfig, RefreshMode,
    scratchpad_storage_path, load_scratchpad_checked, save_scratchpad_checked_if,
    format_scratchpad_timestamp, insert_scratchpad_at_char_index};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Binding {
    input: Entity<TextareaState>,
    _events: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control { Copy, Append, Refresh, Text }

impl Control {
    fn metadata(self) -> (&'static str, &'static str, &'static str, usize) {
        match self {
            Self::Copy => ("body", "scratchpad:copy", "Copy", 0),
            Self::Append => ("body", "scratchpad:append-timestamp", "Append timestamp", 1),
            Self::Refresh => ("header", "refresh", "Refresh", 0),
            Self::Text => ("body", "scratchpad:text", "Scratchpad text", 2),
        }
    }

    fn enabled(self, ready: bool, dirty: bool) -> bool {
        if self == Self::Refresh { !dirty } else { ready }
    }
}

#[derive(Clone)]
pub(super) struct Target {
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    id: u64,
    control: Control,
}

impl Target {
    pub(super) fn is_text(&self) -> bool { self.control == Control::Text }

    pub(super) fn metadata(&self) -> (String, &'static str, usize) {
        let (layer, local, label, order) = self.control.metadata();
        (pinned_commands::stock_target_name(&self.slot, layer, local), label, order)
    }

    fn accepts(&self, card: &Card, composing: bool) -> bool {
        self.id == card.id && card.lease.load(Ordering::Acquire) && !composing
            && self.control.enabled(card.baseline.is_some(), card.dirty)
    }

    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && root.dashboard_ui.scratchpad.cards.get(&self.slot).is_some_and(|card| {
                card.binding.as_ref().is_some_and(|binding| {
                    self.accepts(card, binding.input.read(cx).has_active_composition())
                })
            })
    }
}

struct Card {
    id: u64,
    path: PathBuf,
    config: ScratchpadConfig,
    content: String,
    baseline: Option<ScratchpadBaseline>,
    dirty: bool,
    due: Option<Instant>,
    last_refresh: Instant,
    refresh: bool,
    error: Option<String>,
    notice: Option<String>,
    binding: Option<Binding>,
    sync_from: Option<(String, ScratchpadBaseline)>,
    lease: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
}

impl Card {
    fn new(id: u64, config: ScratchpadConfig, now: Instant) -> Self {
        Self { id, path: scratchpad_storage_path(&config), config, content: String::new(), baseline: None,
            dirty: false, due: None, last_refresh: now.checked_sub(Duration::from_secs(301)).unwrap_or(now),
            refresh: true, error: None, notice: None, binding: None, sync_from: None, lease: Arc::new(AtomicBool::new(true)),
            revision: Arc::new(AtomicU64::new(0)) }
    }

    fn edit(&mut self, value: String, now: Instant) {
        if self.content == value { return; }
        self.content = value;
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.dirty = true;
        self.due = Some(now + seconds(self.config.debounce_secs, 0.1));
    }
}

fn seconds(value: f32, minimum: f32) -> Duration {
    Duration::from_secs_f32(if value.is_finite() { value.clamp(minimum, 300.0) } else { minimum })
}

fn insert_at_primary(content: &mut String, byte: usize, stamp: &str) -> Option<usize> {
    let char_index = content.get(..byte)?.chars().count();
    let cursor = insert_scratchpad_at_char_index(content, stamp, char_index);
    Some(content.char_indices().nth(cursor).map_or(content.len(), |(byte, _)| byte))
}

fn clamp_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) { byte -= 1; }
    byte
}

fn committed_text(composing: bool, read: impl FnOnce() -> String) -> Option<String> {
    if composing { None } else { Some(read()) }
}

#[derive(Default)]
pub(super) struct State {
    cards: HashMap<SlotIdentity, Card>,
    retired: HashMap<u64, Card>,
    next_id: u64,
    running: Option<u64>,
    wake_at: Option<Instant>,
    wake_id: u64,
    copy_lease: Arc<AtomicBool>,
    copy_pending: bool,
    copy_dashboard_scoped: bool,
    discard_confirm: Option<RecoveryReceipt>,
}

#[derive(Clone, PartialEq, Eq)]
struct RecoveryReceipt {
    id: u64,
    path: PathBuf,
    revision: u64,
    content: String,
    error: String,
}

impl RecoveryReceipt {
    fn from_card(card: &Card) -> Option<Self> {
        Some(Self { id: card.id, path: card.path.clone(), revision: card.revision.load(Ordering::Acquire),
            content: card.content.clone(), error: card.error.clone()? })
    }
    fn matches(&self, card: &Card) -> bool { card.dirty && Self::from_card(card).as_ref() == Some(self) }
}

enum Job {
    Load { id: u64, path: PathBuf },
    Save { id: u64, path: PathBuf, baseline: ScratchpadBaseline, content: String, lease: Arc<AtomicBool> },
}

impl State {
    pub(super) fn revoke_copy(&self) { self.copy_lease.store(false, Ordering::Release); }
    pub(super) fn revoke_dashboard_copy(&self) {
        if self.copy_dashboard_scoped { self.revoke_copy(); }
    }
    fn card_mut(&mut self, id: u64) -> Option<&mut Card> {
        if let Some(slot) = self.cards.iter().find_map(|(slot, card)| (card.id == id).then(|| slot.clone())) {
            return self.cards.get_mut(&slot);
        }
        self.retired.get_mut(&id)
    }

    fn card(&self, id: u64) -> Option<&Card> {
        self.cards.values().find(|card| card.id == id).or_else(|| self.retired.get(&id))
    }

    fn clear_stale_confirmation(&mut self) {
        if self.discard_confirm.as_ref().is_some_and(|receipt| !self.card(receipt.id).is_some_and(|card| receipt.matches(card))) {
            self.discard_confirm = None;
        }
    }

    fn reconcile(&mut self, snapshot: &Snapshot, now: Instant) {
        let configs: HashMap<_, _> = snapshot.slots.iter().filter_map(|slot| match &slot.widget {
            Widget::Scratchpad { config, .. } => Some((slot.identity.clone(), config.clone())),
            _ => None,
        }).collect();
        let stale: Vec<_> = self.cards.iter().filter(|(slot, card)| {
            configs.get(*slot).is_none_or(|config| scratchpad_storage_path(config) != card.path)
        }).map(|(slot, _)| slot.clone()).collect();
        for slot in stale {
            self.revoke_copy();
            let mut card = self.cards.remove(&slot).unwrap();
            card.lease.store(false, Ordering::Release);
            card.binding = None;
            if card.dirty {
                card.due = None;
                card.error = Some("The widget path changed. The original draft was retained.".into());
                self.retired.insert(card.id, card);
            }
        }
        for (slot, config) in configs {
            if let Some(card) = self.cards.get_mut(&slot) { card.config = config; }
            else {
                self.next_id = self.next_id.wrapping_add(1);
                self.cards.insert(slot, Card::new(self.next_id, config, now));
            }
        }
        self.clear_stale_confirmation();
    }

    fn next_job(&mut self, now: Instant, visible: bool) -> (Option<Job>, Option<Instant>) {
        if self.running.is_some() { return (None, None); }
        let mut wake = None;
        let mut job = None;
        for card in self.cards.values_mut().chain(self.retired.values_mut()) {
            if card.dirty && card.error.is_none() {
                if let (Some(due), Some(baseline)) = (card.due, card.baseline.clone()) {
                    if due <= now {
                        job = Some(Job::Save { id: card.id, path: card.path.clone(), baseline,
                            content: card.content.clone(), lease: card.lease.clone() });
                        card.due = None;
                        break;
                    }
                    wake = Some(wake.map_or(due, |prior: Instant| prior.min(due)));
                }
            }
        }
        if job.is_none() && visible {
            for card in self.cards.values_mut() {
                if card.dirty || card.error.is_some() { continue; }
                let mode = if card.config.manual_refresh_only && card.config.refresh_mode == RefreshMode::Auto {
                    RefreshMode::Manual
                } else { card.config.refresh_mode };
                let interval = seconds(card.config.refresh_interval_secs, 1.0);
                let throttle = seconds(card.config.refresh_throttle_secs, 0.0);
                let due = if card.refresh {
                    if mode == RefreshMode::Throttled { card.last_refresh + throttle } else { now }
                } else if mode == RefreshMode::Manual { continue; }
                else { card.last_refresh + if mode == RefreshMode::Throttled { interval.max(throttle) } else { interval } };
                if due <= now {
                    card.refresh = false;
                    card.last_refresh = now;
                    job = Some(Job::Load { id: card.id, path: card.path.clone() });
                    break;
                }
                wake = Some(wake.map_or(due, |prior: Instant| prior.min(due)));
            }
        }
        if let Some(job) = &job {
            self.running = Some(match job { Job::Load { id, .. } | Job::Save { id, .. } => *id });
        }
        (job, wake)
    }

    fn finish_save(&mut self, id: u64, sent: &str, result: Result<ScratchpadBaseline, String>, now: Instant) {
        if self.running != Some(id) { return; }
        self.running = None;
        let retired = self.retired.contains_key(&id);
        if let Some(card) = self.card_mut(id) {
            match result {
                Ok(baseline) => {
                    card.baseline = Some(baseline);
                    card.dirty = card.content != sent;
                    card.error = None;
                    if card.dirty && !retired && card.due.is_none() { card.due = Some(now); }
                    if retired && card.dirty { card.error = Some("The original draft was retained.".into()); }
                }
                Err(error) => { card.error = Some(error); card.due = None; }
            }
        }
        if retired && self.retired.get(&id).is_some_and(|card| !card.dirty) { self.retired.remove(&id); }
        self.clear_stale_confirmation();
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn revoke_dashboard_scratchpad_copy(&mut self) {
        self.dashboard_ui.scratchpad.revoke_copy();
    }
    pub(in crate::gpui_frontend) fn dashboard_scratchpad_blocks_close(&self) -> bool {
        let state = &self.dashboard_ui.scratchpad;
        state.running.is_some() || state.copy_pending || state.cards.values().chain(state.retired.values()).any(|card| card.dirty)
    }

    pub(super) fn prepare_dashboard_scratchpad(&mut self, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.dashboard_ui.scratchpad.reconcile(snapshot, Instant::now());
        let slots: Vec<_> = self.dashboard_ui.scratchpad.cards.keys().cloned().collect();
        for slot in slots {
            if let Some(binding) = &self.dashboard_ui.scratchpad.cards[&slot].binding {
                let input = binding.input.clone();
                let card = self.dashboard_ui.scratchpad.cards.get_mut(&slot).unwrap();
                if let Some((prior, baseline)) = card.sync_from.take() {
                    let field = input.read(cx);
                    if !field.has_active_composition() && field.value().as_str() == prior && !card.dirty {
                        let selection = field.selected_range();
                        let reversed = field.is_selection_reversed();
                        let content = card.content.clone();
                        let selection = clamp_boundary(&content, selection.start)..clamp_boundary(&content, selection.end);
                        input.update(cx, |field, cx| {
                            field.set_value(content, window, cx);
                            field.set_selected_range_with_direction(selection, reversed, cx);
                        });
                        card.baseline = Some(baseline);
                    } else {
                        let composing = field.has_active_composition();
                        card.content = prior;
                        if !composing {
                            let value = input.read(cx).value().to_string();
                            card.edit(value, Instant::now());
                        }
                    }
                }
                continue;
            }
            let card = self.dashboard_ui.scratchpad.cards.get_mut(&slot).unwrap();
            if let Some((_, baseline)) = card.sync_from.take() { card.baseline = Some(baseline); }
            let id = card.id;
            let input = cx.new(|cx| TextareaState::new(window, cx).default_value(card.content.clone()).auto_grow(8, 24));
            let event_slot = slot.clone();
            let events = cx.subscribe_in(&input, window, move |root, source, event: &InputEvent, _, cx| {
                if root.restart_admission.is_fenced() || !matches!(event, InputEvent::Change | InputEvent::Blur) { return; }
                let composing = source.read(cx).has_active_composition();
                let Some(value) = committed_text(composing, || source.read(cx).value().to_string()) else { return; };
                let Some(card) = root.dashboard_ui.scratchpad.cards.get_mut(&event_slot) else { return; };
                if card.id != id || !card.binding.as_ref().is_some_and(|binding| binding.input == *source)
                    || card.baseline.is_none() || !card.lease.load(Ordering::Acquire) { return; }
                if let Some((prior, _)) = &card.sync_from {
                    if &value == prior { return; }
                    card.sync_from = None;
                }
                card.edit(value, Instant::now());
                if card.dirty && card.due.is_none() && card.error.is_none() {
                    card.due = Some(Instant::now() + seconds(card.config.debounce_secs, 0.1));
                }
                root.drive_dashboard_scratchpad(cx);
                cx.notify();
            });
            self.dashboard_ui.scratchpad.cards.get_mut(&slot).unwrap().binding = Some(Binding { input, _events: events });
        }
        self.drive_dashboard_scratchpad(cx);
    }

    pub(in crate::gpui_frontend) fn drive_dashboard_scratchpad(&mut self, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.dashboard_source.snapshot() {
            self.dashboard_ui.scratchpad.reconcile(&snapshot, Instant::now());
        }
        let visible = self.root_visibility.visible.load(Ordering::Acquire) && self.dashboard_body_owned(cx)
            && (!self.dashboard_source.reduce_work_when_unfocused() || self.root_visibility.active.load(Ordering::Acquire))
            && !self.restart_admission.is_fenced();
        let state = &mut self.dashboard_ui.scratchpad;
        let (job, wake) = state.next_job(Instant::now(), visible);
        if let Some(job) = job {
            let permit = if matches!(&job, Job::Save { .. }) {
                let Some(permit) = self.restart_admission.admit() else { state.running = None; return; };
                Some(Arc::new(permit))
            } else { None };
            let worker_permit = permit.clone();
            state.wake_at = None;
            state.wake_id = state.wake_id.wrapping_add(1);
            let source = self.dashboard_source.clone();
            let admission = self.restart_admission.clone();
            let active_slot = match &job {
                Job::Save { id, .. } => state.cards.iter().find_map(|(slot, card)| (card.id == *id).then(|| slot.clone())),
                _ => None,
            };
            let worker = cx.background_executor().spawn(async move {
                let _permit = worker_permit;
                match job {
                    Job::Load { id, path } => (id, None, load_scratchpad_checked(&path).map(|(content, baseline)| (content, baseline))),
                    Job::Save { id, path, baseline, content, lease } => {
                        let current = || !admission.is_fenced() && lease.load(Ordering::Acquire)
                            && active_slot.as_ref().is_none_or(|slot| source.claim(|snapshot| snapshot.slots.iter().any(|entry|
                                &entry.identity == slot && matches!(&entry.widget, Widget::Scratchpad { config, .. } if scratchpad_storage_path(config) == path))));
                        let result = save_scratchpad_checked_if(&path, &baseline, &content, current);
                        (id, Some(content), result.map(|baseline| (String::new(), baseline)))
                    }
                }
            });
            cx.spawn(async move |root, cx| {
                let (id, sent, result) = worker.await;
                let _ = root.update(cx, |root, cx| {
                    if let Some(snapshot) = root.dashboard_source.snapshot() {
                        root.dashboard_ui.scratchpad.reconcile(&snapshot, Instant::now());
                    }
                    if let Some(sent) = sent {
                        root.dashboard_ui.scratchpad.finish_save(id, &sent, result.map(|(_, baseline)| baseline), Instant::now());
                    } else if root.dashboard_ui.scratchpad.running == Some(id) {
                        root.dashboard_ui.scratchpad.running = None;
                        if let Some(card) = root.dashboard_ui.scratchpad.card_mut(id) {
                            match result {
                                Ok((content, baseline)) => {
                                    let input_changed = card.binding.as_ref().is_some_and(|binding| {
                                        let input = binding.input.read(cx);
                                        input.has_active_composition() || input.value().as_str() != card.content
                                    });
                                    if !card.dirty && !input_changed {
                                        if card.content == content {
                                            card.baseline = Some(baseline);
                                        } else {
                                            card.sync_from = Some((card.content.clone(), baseline));
                                            card.content = content;
                                            card.revision.fetch_add(1, Ordering::AcqRel);
                                        }
                                        card.error = None;
                                    }
                                }
                                Err(error) => card.error = Some(error),
                            }
                        }
                    }
                    root.drive_dashboard_scratchpad(cx);
                    cx.notify();
                });
                drop(permit);
            }).detach();
        } else if let Some(wake) = wake {
            if state.wake_at == Some(wake) { return; }
            state.wake_at = Some(wake);
            state.wake_id = state.wake_id.wrapping_add(1);
            let id = state.wake_id;
            cx.spawn(async move |root, cx| {
                cx.background_executor().timer(wake.saturating_duration_since(Instant::now())).await;
                let _ = root.update(cx, |root, cx| {
                    if root.dashboard_ui.scratchpad.wake_id == id {
                        root.dashboard_ui.scratchpad.wake_at = None;
                        root.drive_dashboard_scratchpad(cx);
                    }
                });
            }).detach();
        }
    }

    pub(super) fn dashboard_scratchpad_tile(&mut self, slot: &Slot, generation: u64, epoch: u64, revision: u64, jump: Option<DashboardJumpDraft>, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let mut tile = div().flex().flex_col().gap_1().min_w(px(0.0));
        let Some(card) = self.dashboard_ui.scratchpad.cards.get(&slot.identity) else {
            return (gpui::Empty.into_any_element(), tile.child(Label::new("Loading scratchpad…")).into_any_element());
        };
        let id = card.id;
        let slot_id = slot.identity.clone();
        let ready = card.baseline.is_some();
        let target = |control| Target { slot: slot_id.clone(), generation, epoch, revision, id, control };
        let mut refresh = gpui::Empty.into_any_element();
        let mut controls = div().flex().items_center().gap_1();
        for (index, control) in [Control::Copy, Control::Append, Control::Refresh].into_iter().enumerate() {
            let identity = slot_id.clone();
            let enabled = control.enabled(ready, card.dirty);
            let origin = target(control);
            let button = Button::new(SharedString::from(format!("scratchpad-{index}")))
                .small().label(control.metadata().2).disabled(!enabled)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if window.has_active_dialog(cx) || window.has_active_prompt()
                        || !origin.current(root, window, cx) { return; }
                    let Some(card) = root.dashboard_ui.scratchpad.cards.get(&identity) else { return; };
                    if control == Control::Copy {
                        root.copy_dashboard_scratchpad(id, Some((identity.clone(), generation)), window, cx);
                    } else if control == Control::Append {
                        let Some(input) = card.binding.as_ref().map(|binding| binding.input.clone()) else { return; };
                        let field = input.read(cx);
                        if field.has_active_composition() { return; }
                        let selection = field.selected_range();
                        let byte = if field.is_selection_reversed() { selection.start } else { selection.end };
                        let mut content = field.value().to_string();
                        let stamp = format_scratchpad_timestamp(chrono::Local::now().naive_local());
                        let Some(_) = insert_at_primary(&mut content, byte, &stamp) else { return; };
                        let card = root.dashboard_ui.scratchpad.cards.get_mut(&identity).unwrap();
                        // The helper inserts without replacing the selected range.
                        card.edit(content.clone(), Instant::now());
                        input.update(cx, |field, cx| {
                            field.set_selected_range(byte..byte, cx);
                            field.replace(stamp, window, cx);
                        });
                        root.drive_dashboard_scratchpad(cx);
                    } else {
                        let card = root.dashboard_ui.scratchpad.cards.get_mut(&identity).unwrap();
                        if card.dirty { return; }
                        card.error = None;
                        card.refresh = true;
                        root.drive_dashboard_scratchpad(cx);
                    }
                    cx.notify();
                }));
            let button = if enabled && let Some(draft) = jump.clone() {
                self.dashboard_ui.pinned_commands.wrap_scratchpad_button(button, target(control), draft, cx)
            } else { button.into_any_element() };
            if control == Control::Refresh { refresh = button; }
            else { controls = controls.child(button); }
        }
        tile = tile.child(controls);
        if let Some(error) = &card.error { tile = tile.child(Label::new(error.clone())); }
        if let Some(notice) = &card.notice { tile = tile.child(Label::new(notice.clone())); }
        if let Some(binding) = &card.binding {
            let input = Textarea::new(&binding.input).aria_label("Scratchpad text").disabled(!ready).into_any_element();
            tile = tile.child(if ready && let Some(draft) = jump {
                self.dashboard_ui.pinned_commands.wrap_scratchpad_text(
                    input, binding.input.focus_handle(cx), target(Control::Text), draft, cx,
                )
            } else { input });
        }
        (refresh, tile.into_any_element())
    }

    fn copy_dashboard_scratchpad(&mut self, id: u64, scope: Option<(SlotIdentity, u64)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_ui.scratchpad.copy_pending || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt() || self.restart_admission.is_fenced() { return; }
        let (Some(focus), Some(native)) = (window.focused(cx), self.native_window) else { return; };
        if !self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            || current_foreground_identity() != Some(native.identity) { return; }
        let Some(card) = self.dashboard_ui.scratchpad.card_mut(id) else { return; };
        let content = card.content.clone();
        let content_revision = card.revision.load(Ordering::Acquire);
        let card_revision = card.revision.clone();
        self.dashboard_ui.scratchpad.revoke_copy();
        let copy_lease = Arc::new(AtomicBool::new(true));
        self.dashboard_ui.scratchpad.copy_lease = copy_lease.clone();
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let Some(permit) = admission.admit() else { return; };
        let permit = Arc::new(permit);
        let worker_permit = permit.clone();
        let blur_lease = copy_lease.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| { blur_lease.store(false, Ordering::Release); });
        let active_lease = copy_lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { active_lease.store(false, Ordering::Release); }
        });
        let worker_lease = copy_lease.clone();
        self.dashboard_ui.scratchpad.copy_pending = true;
        self.dashboard_ui.scratchpad.copy_dashboard_scoped = scope.is_some();
        let worker = cx.background_executor().spawn(async move {
            let _permit = worker_permit;
            let current = || !admission.is_fenced() && worker_lease.load(Ordering::Acquire)
                && card_revision.load(Ordering::Acquire) == content_revision
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity)
                && scope.as_ref().is_none_or(|(slot, generation)| source.claim(|snapshot| current_slot(snapshot, *generation, slot)));
            let result = external_launch::copy_if_current(&multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend, &content, &current);
            result
        });
        cx.spawn(async move |root, cx| {
            let result = worker.await;
            let _ = root.update(cx, |root, cx| {
                if Arc::ptr_eq(&root.dashboard_ui.scratchpad.copy_lease, &copy_lease) {
                    root.dashboard_ui.scratchpad.copy_pending = false;
                    if let Err(error) = result && let Some(card) = root.dashboard_ui.scratchpad.card_mut(id)
                        && card.revision.load(Ordering::Acquire) == content_revision {
                        card.notice = Some(error);
                    }
                    cx.notify();
                }
            });
            drop(blur);
            drop(activation);
            drop(permit);
        }).detach();
    }

    /// Recovery remains reachable when a slot is removed or the dashboard is hidden.
    pub(in crate::gpui_frontend) fn dashboard_scratchpad_recovery(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.dashboard_ui.scratchpad;
        let failures: Vec<_> = state.cards.values().chain(state.retired.values())
            .filter(|card| card.dirty && card.error.is_some())
            .filter_map(RecoveryReceipt::from_card).collect();
        if failures.is_empty() { return None; }
        let mut panel = div().id("scratchpad-recovery").flex().flex_col().gap_1().child(Label::new("Scratchpad recovery"));
        for receipt in failures {
            let id = receipt.id;
            let confirming = state.discard_confirm.as_ref() == Some(&receipt);
            let mut row = div().id(("scratchpad-recovery-row", id)).flex().flex_col().gap_1()
                .child(Label::new(receipt.path.display().to_string())).child(Label::new(receipt.error.clone()));
            if let Some(notice) = state.card(id).and_then(|card| card.notice.clone()) { row = row.child(Label::new(notice)); }
            for (index, label) in ["Retry save", "Copy draft", if confirming { "Confirm discard" } else { "Discard draft" }].into_iter().enumerate() {
                let receipt = receipt.clone();
                row = row.child(Button::new(SharedString::from(format!("scratchpad-recovery-{id}-{index}")))
                    .small().label(label).disabled(state.running == Some(id) || state.copy_pending)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if root.restart_admission.is_fenced() || !window.is_window_active()
                            || window.has_active_dialog(cx) || window.has_active_prompt()
                            || !root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                            || !root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
                            || root.dashboard_ui.scratchpad.running == Some(id) || root.dashboard_ui.scratchpad.copy_pending
                            || !root.dashboard_ui.scratchpad.card(id).is_some_and(|card| receipt.matches(card)) { return; }
                        if index == 1 {
                            root.copy_dashboard_scratchpad(id, None, window, cx);
                            return;
                        }
                        if index == 2 && root.dashboard_ui.scratchpad.discard_confirm.as_ref() != Some(&receipt) {
                            root.dashboard_ui.scratchpad.discard_confirm = Some(receipt.clone());
                            cx.notify();
                            return;
                        }
                        root.dashboard_ui.scratchpad.discard_confirm = None;
                        root.dashboard_ui.scratchpad.revoke_copy();
                        let retired = root.dashboard_ui.scratchpad.retired.contains_key(&id);
                        if index == 2 && retired { root.dashboard_ui.scratchpad.retired.remove(&id); }
                        else if let Some(card) = root.dashboard_ui.scratchpad.card_mut(id) {
                            if index == 0 {
                                card.lease = Arc::new(AtomicBool::new(true));
                                card.error = None;
                                card.due = Some(Instant::now());
                            } else {
                                card.dirty = false;
                                card.due = None;
                                card.error = None;
                                card.refresh = true;
                                card.baseline = None;
                                card.sync_from = None;
                                card.binding = None;
                            }
                        }
                        root.drive_dashboard_scratchpad(cx);
                        cx.notify();
                    })));
            }
            panel = panel.child(row);
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jump_target(control: Control, occurrence: usize) -> Target {
        Target {
            slot: SlotIdentity::Id { id: "pad".into(), widget: "scratchpad".into(), occurrence },
            generation: 1, epoch: 2, revision: 3, id: 4, control,
        }
    }

    #[::core::prelude::v1::test]
    fn scratchpad_jump_keeps_stock_header_and_body_order_and_distinct_slot_targets() {
        for (control, layer, local, label, order) in [
            (Control::Copy, "body", "scratchpad:copy", "Copy", 0),
            (Control::Refresh, "header", "refresh", "Refresh", 0),
            (Control::Append, "body", "scratchpad:append-timestamp", "Append timestamp", 1),
            (Control::Text, "body", "scratchpad:text", "Scratchpad text", 2),
        ] {
            let target = jump_target(control, 0);
            assert_eq!(target.metadata(), (pinned_commands::stock_target_name(&target.slot, layer, local), label, order));
            assert_ne!(target.metadata().0, jump_target(control, 1).metadata().0);
            assert_eq!(target.is_text(), control == Control::Text);
        }
    }

    #[::core::prelude::v1::test]
    fn scratchpad_jump_rechecks_load_dirty_composition_and_replacement() {
        let mut card = Card::new(4, ScratchpadConfig::default(), Instant::now());
        for control in [Control::Text, Control::Copy, Control::Append] {
            assert!(!jump_target(control, 0).accepts(&card, false));
        }
        card.baseline = Some(ScratchpadBaseline::Missing);
        card.dirty = true;
        assert!(!jump_target(Control::Refresh, 0).accepts(&card, false));
        for control in [Control::Text, Control::Copy, Control::Append] {
            let target = jump_target(control, 0);
            assert!(target.accepts(&card, false));
            assert!(!target.accepts(&card, true));
        }
        let text = jump_target(Control::Text, 0);
        card.id += 1;
        assert!(!text.accepts(&card, false));
        card.id -= 1;
        card.lease.store(false, Ordering::Release);
        assert!(!text.accepts(&card, false));
    }

    #[::core::prelude::v1::test]
    fn dashboard_disappearance_keeps_recovery_copy_but_global_revoke_stops_it() {
        let mut state = State::default();
        state.copy_lease = Arc::new(AtomicBool::new(true));
        state.copy_dashboard_scoped = false;
        state.revoke_dashboard_copy();
        assert!(state.copy_lease.load(Ordering::Acquire));
        state.revoke_copy();
        assert!(!state.copy_lease.load(Ordering::Acquire));
        state.copy_lease = Arc::new(AtomicBool::new(true));
        state.copy_dashboard_scoped = true;
        state.revoke_dashboard_copy();
        assert!(!state.copy_lease.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn marked_text_is_never_read_as_committed_content() {
        assert_eq!(committed_text(true, || panic!("must not read preedit")), None);
        assert_eq!(committed_text(false, || "committed".into()), Some("committed".into()));
    }

    #[::core::prelude::v1::test]
    fn debounce_saves_hidden_and_rebases_newer_edit_after_prior_save() {
        let now = Instant::now();
        let slot = SlotIdentity::Id { id: "pad".into(), widget: "scratchpad".into(), occurrence: 0 };
        let mut card = Card::new(1, ScratchpadConfig::default(), now);
        card.baseline = Some(ScratchpadBaseline::Missing);
        card.edit("first".into(), now);
        let mut state = State::default();
        state.cards.insert(slot.clone(), card);
        assert!(state.next_job(now, false).0.is_none());
        let due = now + Duration::from_millis(500);
        assert!(matches!(state.next_job(due, false).0, Some(Job::Save { id: 1, .. })));
        state.cards.get_mut(&slot).unwrap().edit("second".into(), due);
        let baseline = ScratchpadBaseline::Loaded(b"first".to_vec());
        state.finish_save(1, "first", Ok(baseline.clone()), due);
        let card = &state.cards[&slot];
        assert!(card.dirty);
        assert_eq!(card.baseline, Some(baseline.clone()));
        assert!(state.next_job(due, false).0.is_none());
        assert!(matches!(state.next_job(due + Duration::from_millis(500), false).0,
            Some(Job::Save { baseline: actual, content, .. }) if actual == baseline && content == "second"));
    }

    #[::core::prelude::v1::test]
    fn failed_and_retired_drafts_do_not_automatically_write() {
        let now = Instant::now();
        let mut card = Card::new(2, ScratchpadConfig::default(), now);
        card.baseline = Some(ScratchpadBaseline::Missing);
        card.edit("retained".into(), now);
        card.due = None;
        card.error = Some("Path changed".into());
        card.lease.store(false, Ordering::Release);
        let mut state = State::default();
        state.retired.insert(2, card);
        assert!(state.next_job(now + Duration::from_secs(60), false).0.is_none());
        assert_eq!(state.retired[&2].content, "retained");
        assert!(!state.retired[&2].lease.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn recovery_confirmation_cannot_discard_a_newer_or_different_draft() {
        let now = Instant::now();
        let mut card = Card::new(3, ScratchpadConfig::default(), now);
        card.edit("first".into(), now);
        card.error = Some("conflict".into());
        let receipt = RecoveryReceipt::from_card(&card).unwrap();
        assert!(receipt.matches(&card));
        card.edit("newer".into(), now);
        assert!(!receipt.matches(&card));
        let fresh = RecoveryReceipt::from_card(&card).unwrap();
        card.path = "another.json".into();
        assert!(!fresh.matches(&card));
        assert_eq!(clamp_boundary("a🌟b", 3), 1);
        assert_eq!(clamp_boundary("a🌟b", 99), 6);
    }

    #[::core::prelude::v1::test]
    fn timestamp_inserts_at_primary_utf8_boundary_without_replacing_selection() {
        let mut text = "a🌟bc".to_owned();
        assert_eq!(insert_at_primary(&mut text, 2, "X"), None);
        assert_eq!(insert_at_primary(&mut text, 5, "TIME"), Some(9));
        assert_eq!(text, "a🌟TIMEbc");
        let date = chrono::NaiveDate::from_ymd_opt(2024, 1, 2).unwrap().and_hms_opt(3, 4, 5).unwrap();
        assert_eq!(format_scratchpad_timestamp(date), "2024-01-02 03:04:05");
    }

    #[::core::prelude::v1::test]
    fn revoked_copy_does_not_replace_clipboard() {
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        struct Fake(std::sync::Mutex<String>);
        impl ClipboardBackend for Fake {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("unexpected clipboard read") }
            fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
                *self.0.lock().unwrap() = text.to_owned();
                Ok(())
            }
            fn write_text_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if !current() { return Ok(false); }
                self.write_text(text)?;
                Ok(true)
            }
            fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                self.write_text_if(text, current)
            }
        }
        let clipboard = Fake(std::sync::Mutex::new("original".into()));
        assert!(external_launch::copy_if_current(&clipboard, "new", &|| false).is_err());
        assert_eq!(*clipboard.0.lock().unwrap(), "original");
        assert!(external_launch::copy_if_current(&clipboard, "new", &|| true).is_ok());
        assert_eq!(*clipboard.0.lock().unwrap(), "new");
    }
}
