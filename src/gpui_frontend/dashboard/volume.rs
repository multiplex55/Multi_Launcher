//! Visible Dashboard audio snapshots and checked master output writes.
use super::*;
use multi_launcher::actions::system::master_volume::{self, MasterSnapshot};
use multi_launcher::dashboard::widgets::{VolumeConfig, RefreshMode};
use multi_launcher::actions::system::session_volume::{self, SessionSnapshot, SessionAction, SessionScan, ForegroundTarget};
use std::time::Instant;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    slots: HashMap<SlotIdentity, Card>,
    // Retained across layout retirement until the worker actually returns.
    flight: Option<Arc<AtomicBool>>,
    // A write may already have entered the native API when its card is
    // retired. Keep the lane occupied until that exact worker settles.
    write_flight: Option<Arc<()>>,
    brightness: system_controls::BrightnessState,
}

struct Card {
    lease: Arc<AtomicBool>,
    last: Option<Instant>,
    pending: bool,
    busy: bool,
    config: VolumeConfig,
    controls: bool,
    controls_data: Option<system_controls::Data>,
    master: Option<MasterSnapshot>,
    processes: Result<SessionScan, String>,
    error: Option<String>,
    guard: Option<Subscription>,
    sliders: Vec<VolumeSlider>,
}

#[derive(Clone, PartialEq, Eq)]
enum SliderBasis {
    Master(MasterSnapshot),
    Session(SessionSnapshot),
    Brightness(Arc<multi_launcher::brightness_service::MonitorInventory>),
}
impl SliderBasis {
    fn value(&self) -> u8 { match self {
        Self::Master(value) => value.percent(), Self::Session(value) => value.value,
        Self::Brightness(inventory) => inventory.entries.first().and_then(|entry| entry.percent).unwrap_or(0),
    } }
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Master(a), Self::Master(b)) => a.same_endpoint(b),
            (Self::Session(a), Self::Session(b)) => a.same_session(b),
            (Self::Brightness(a), Self::Brightness(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Default)]
struct Draft(Option<u8>, bool);
impl Draft {
    fn change(&mut self, value: f32) {
        if !self.1 { self.0 = valid_level(value); }
    }
    fn retire(&mut self) { self.0 = None; self.1 = true; }
    fn release(&mut self, value: f32, basis: u8) -> Option<u8> {
        let draft = self.0.take()?;
        (valid_level(value) == Some(draft) && draft != basis).then_some(draft)
    }
}
fn valid_level(value: f32) -> Option<u8> {
    (value.is_finite() && (0.0..=100.0).contains(&value)).then(|| value.round() as u8)
}

struct VolumeSlider {
    basis: SliderBasis,
    stamp: (u64, u64, u64),
    state: Entity<SliderState>,
    focus: FocusHandle,
    draft: Draft,
    _subscription: Subscription,
    _blur: Subscription,
    _activation: Subscription,
}

impl Card {
    fn editing(&self) -> bool { self.sliders.iter().any(|slider| slider.draft.0.is_some()) }
}

fn render_slider(slider: &VolumeSlider, enabled: bool, label: &str, cx: &App) -> AnyElement {
    let state = &slider.state;
    let progress = gpui::relative(state.read(cx).percentage().end);
    let palette = appearance::current(cx).palette;
    let fill = appearance::to_hsla(palette.control_fill);
    let outline = appearance::to_hsla(palette.primary_text);
    Slider::new(state).track_focus(&slider.focus).accessibility_label(label.to_owned()).disabled(!enabled)
        .w(px(150.0)).h(px(24.0)).flex().items_center()
        .child(SliderTrack::new(state).disabled(!enabled).w_full().h(px(24.0)).flex().items_center()
            .child(SliderIndicator::new(state).relative().w_full().h(px(8.0)).bg(fill).rounded(px(4.0))
                .child(SliderThumb::new(state).disabled(!enabled).absolute().left(progress).top(px(-7.0)).ml(px(-8.0))
                    .w(px(16.0)).h(px(22.0)).rounded(px(4.0)).border_1().border_color(outline).bg(fill))))
        .into_any_element()
}

impl Drop for Card {
    fn drop(&mut self) { self.lease.store(false, Ordering::Release); }
}

fn duration(value: f32, minimum: f32) -> Duration {
    Duration::from_secs_f32(if value.is_finite() { value.clamp(minimum, 31_536_000.0) } else { minimum })
}

fn wait(config: &VolumeConfig, last: Option<Instant>, pending: bool, now: Instant) -> Option<Duration> {
    let Some(last) = last else { return Some(Duration::ZERO); };
    let mode = if config.manual_refresh_only && config.refresh_mode == RefreshMode::Auto { RefreshMode::Manual } else { config.refresh_mode };
    let interval = duration(config.refresh_interval_secs, 1.0);
    let throttle = duration(config.refresh_throttle_secs, 0.0);
    let due = match (pending, mode) {
        (true, RefreshMode::Throttled) => throttle,
        (true, _) => Duration::ZERO,
        (false, RefreshMode::Manual) => return None,
        (false, RefreshMode::Auto) => interval,
        (false, RefreshMode::Throttled) => interval.max(throttle),
    };
    Some(due.saturating_sub(now.saturating_duration_since(last)))
}

pub(super) fn due(config: &VolumeConfig, last: Option<Instant>, pending: bool, now: Instant) -> bool {
    wait(config, last, pending, now).is_some_and(|delay| delay.is_zero())
}

impl State {
    pub(super) fn clear(&mut self) { self.generation = None; self.slots.clear(); self.brightness.clear(); }
    pub(super) fn clear_brightness(&mut self) { self.brightness.clear(); }
    pub(super) fn brightness(&self) -> &system_controls::BrightnessState { &self.brightness }
    pub(super) fn brightness_mut(&mut self) -> &mut system_controls::BrightnessState { &mut self.brightness }
    fn revoke_effects(&mut self) {
        // A blocked render may repeat. Only revoke an outstanding effect;
        // ordinary cached observations need not be reloaded on each frame.
        if self.write_flight.is_none() { return; }
        for card in self.slots.values_mut() {
            card.lease.store(false, Ordering::Release);
            card.pending = true;
            card.guard = None;
            card.sliders.clear();
        }
    }
    fn finish_write(&mut self, flight: &Arc<()>, id: &SlotIdentity, lease: &Arc<AtomicBool>) -> bool {
        if !self.write_flight.as_ref().is_some_and(|current| Arc::ptr_eq(current, flight)) { return false; }
        self.write_flight = None;
        let Some(card) = self.slots.get_mut(id) else { return false; };
        if !Arc::ptr_eq(&card.lease, lease) { return false; }
        card.guard = None;
        card.busy = false;
        if !lease.load(Ordering::Acquire) { card.pending = true; return false; }
        true
    }
    pub(super) fn heartbeat(&self, visible: bool, now: Instant) -> Duration {
        if !visible { return Duration::from_secs(60); }
        self.slots.values().filter(|card| !card.busy && !card.editing())
            .filter_map(|card| wait(&card.config, card.last, card.pending, now))
            .min().unwrap_or(Duration::from_secs(60)).max(Duration::from_millis(16))
    }
    pub(super) fn needs_tick(&self) -> bool {
        self.slots.values().any(|card| !card.busy && !card.editing() && wait(&card.config, card.last, card.pending, Instant::now()).is_some())
    }
}

fn mute_label(muted: Option<bool>) -> &'static str {
    match muted { Some(true) => " · muted", Some(false) => "", None => " · mute unavailable" }
}

fn process_labels(processes: &Result<SessionScan, String>) -> Vec<String> {
    match processes {
        Err(error) => vec![format!("Audio sessions unavailable: {error}")],
        Ok(scan) if scan.rows.is_empty() && scan.unavailable == 0 => vec!["No audio sessions found.".into()],
        Ok(scan) => scan.rows.iter().map(|process| {
            let mute = mute_label(process.muted);
            format!("{} (PID {}) · {}%{}", process.name, process.pid(), process.value, mute)
        }).chain((scan.unavailable > 0).then(|| format!("{} audio sessions unavailable", scan.unavailable))).collect(),
    }
}

pub(super) fn audio_slot(snapshot: &Snapshot, generation: u64, id: &SlotIdentity, controls: bool) -> bool {
    snapshot.generation == generation && snapshot.slots.iter().any(|slot| slot.identity == *id &&
        if controls { matches!(slot.widget, Widget::SystemControls { valid: true, .. }) }
        else { matches!(slot.widget, Widget::Volume(_)) })
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn revoke_dashboard_audio_effects(&mut self) {
        self.brightness.revoke_batch();
        self.dashboard_ui.volume.revoke_effects();
    }
    fn dashboard_volume_enabled(&self) -> bool {
        self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("volume"))
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "volume")
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "volume")
    }

    fn dashboard_audio_enabled(&self, id: &SlotIdentity) -> bool {
        let volume_enabled = self.dashboard_volume_enabled();
        self.dashboard_source.snapshot().is_some_and(|snapshot| snapshot.slots.iter().any(|slot|
            slot.identity == *id && (matches!(slot.widget, Widget::Volume(_)) && volume_enabled
                || matches!(slot.widget, Widget::SystemControls { valid: true, .. }))))
    }

    fn retire_other_audio_bases(&mut self, id: &SlotIdentity) {
        for (other, card) in &mut self.dashboard_ui.volume.slots {
            if other != id {
                card.lease.store(false, Ordering::Release);
                card.sliders.clear();
            }
        }
    }

    pub(super) fn drive_dashboard_volume(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        if self.dashboard_ui.volume.generation != Some(snapshot.generation) {
            self.brightness.revoke_batch();
            self.dashboard_ui.volume.clear();
            self.dashboard_ui.volume.generation = Some(snapshot.generation);
        }
        self.drive_dashboard_brightness(snapshot, visible, cx);
        let enabled = self.dashboard_volume_enabled();
        let state = &mut self.dashboard_ui.volume;
        if !visible { state.clear(); return; }
        if state.generation != Some(snapshot.generation) { state.clear(); state.generation = Some(snapshot.generation); }
        state.slots.retain(|id, _| snapshot.slots.iter().any(|slot| slot.identity == *id &&
            (matches!(slot.widget, Widget::Volume(_)) && enabled || matches!(slot.widget, Widget::SystemControls { valid: true, .. }))));
        for slot in &snapshot.slots {
            let (config, controls) = match &slot.widget {
                Widget::Volume(config) if enabled => (config.clone(), false),
                Widget::SystemControls { config, valid: true } => (system_controls::volume_config(config), true),
                _ => continue,
            };
            state.slots.entry(slot.identity.clone()).or_insert_with(|| Card {
                config, controls, controls_data: None, lease: Arc::new(AtomicBool::new(false)), last: None, pending: false,
                busy: false, master: None, processes: Err("Audio sessions not loaded.".into()), error: None, guard: None, sliders: vec![],
            });
        }
        if state.flight.is_some() || state.write_flight.is_some() || state.slots.values().any(|card| card.busy || card.editing()) { return; }
        let now = Instant::now();
        let due: Vec<_> = state.slots.iter().filter(|(_, card)|
            due(&card.config, card.last, card.pending, now))
            .map(|(id, card)| (id.clone(), card.controls)).collect();
        if due.is_empty() { return; }
        let read_controls = due.iter().any(|(_, controls)| *controls);
        let read_sessions = due.iter().any(|(_, controls)| !*controls);
        // A new device observation invalidates older action bases, including
        // manual cards whose displayed snapshot is deliberately retained.
        for card in state.slots.values_mut() {
            card.lease.store(false, Ordering::Release);
            card.sliders.clear();
        }
        for (id, _) in &due {
            if let Some(card) = state.slots.get_mut(id) { card.last = Some(now); card.pending = false; }
        }
        let flight = Arc::new(AtomicBool::new(true));
        state.flight = Some(flight.clone());
        let generation = snapshot.generation;
        let task = cx.background_executor().spawn(async move {
            let master = master_volume::read_default();
            let processes = read_sessions.then(|| {
                let mut processes = session_volume::read_default();
                if let Ok(scan) = &mut processes { scan.rows.sort_by(|a,b| a.name.cmp(&b.name).then(a.pid().cmp(&b.pid()))); }
                processes
            });
            let controls = read_controls.then(system_controls::read);
            (master, processes, controls)
        });
        cx.spawn(async move |root, cx| {
            let (master, processes, controls) = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &mut root.dashboard_ui.volume;
                if !state.flight.as_ref().is_some_and(|current| Arc::ptr_eq(current, &flight)) { return; }
                state.flight = None;
                let publish = root.dashboard_body_owned(cx) && root.root_visibility.visible.load(Ordering::Acquire);
                let volume_enabled = root.dashboard_volume_enabled();
                if publish && root.dashboard_ui.volume.generation == Some(generation) {
                    for (id, is_controls) in due {
                        if !is_controls && !volume_enabled { continue; }
                        if !root.dashboard_source.claim(|snapshot| audio_slot(snapshot, generation, &id, is_controls)) { continue; }
                        let Some(card) = root.dashboard_ui.volume.slots.get_mut(&id) else { continue; };
                        if card.controls != is_controls { continue; }
                        card.lease = Arc::new(AtomicBool::new(true));
                        if is_controls { card.controls_data = controls.clone(); }
                        else if let Some(processes) = &processes {
                            card.processes = processes.as_ref().map(|scan| SessionScan {
                                rows: scan.rows.clone(), unavailable: scan.unavailable,
                            }).map_err(Clone::clone);
                        }
                        match &master {
                            Ok(master) => { card.master = Some(master.clone()); card.error = None; }
                            Err(error) => { card.master = None; card.error = Some(error.to_string()); }
                        }
                    }
                }
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }

    fn prepare_volume_sliders(&mut self, id: &SlotIdentity, stamp: (u64, u64, u64), window: &mut Window, cx: &mut Context<Self>) {
        let brightness = self.dashboard_ui.volume.brightness().basis(id);
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        let mut bases: Vec<_> = card.master.iter().cloned().map(SliderBasis::Master).collect();
        if let Ok(scan) = &card.processes { bases.extend(scan.rows.iter().cloned().map(SliderBasis::Session)); }
        if card.controls { bases.extend(brightness.map(SliderBasis::Brightness)); }
        card.sliders.retain(|slider| slider.stamp == stamp && bases.iter().any(|basis| basis.same_target(&slider.basis)
            && (slider.draft.0.is_none() || slider.basis == *basis)));
        for basis in bases {
            if let Some(slider) = card.sliders.iter_mut().find(|slider| slider.basis.same_target(&basis)) {
                if slider.basis != basis {
                    slider.draft.0 = None;
                    slider.basis = basis.clone();
                }
                let value = f32::from(slider.draft.0.unwrap_or_else(|| basis.value()));
                if slider.state.read(cx).value().end() != value {
                    slider.state.update(cx, |state, cx| state.set_value(value, window, cx));
                }
                continue;
            }
            let state = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0).default_value(f32::from(basis.value())));
            let focus = cx.focus_handle().tab_stop(true);
            let event_id = id.clone();
            let subscription = cx.subscribe_in(&state, window, move |root, state, event: &SliderEvent, window, cx| {
                root.dashboard_volume_slider_event(&event_id, stamp, state, event, window, cx);
            });
            let blur_id = id.clone();
            let blur_state = state.clone();
            let blur = cx.on_blur(&focus, window, move |root, _, cx| {
                root.cancel_volume_draft(&blur_id, &blur_state, cx);
            });
            let activation_id = id.clone();
            let activation_state = state.clone();
            let activation = cx.observe_window_activation(window, move |root, window, cx| {
                if !window.is_window_active() { root.cancel_volume_draft(&activation_id, &activation_state, cx); }
            });
            card.sliders.push(VolumeSlider { basis, stamp, state, focus, draft: Draft::default(), _subscription: subscription, _blur: blur, _activation: activation });
        }
    }

    fn cancel_volume_draft(&mut self, id: &SlotIdentity, state: &Entity<SliderState>, cx: &mut Context<Self>) {
        if let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) {
            if let Some(index) = card.sliders.iter().position(|slider| slider.state == *state) {
                // Drop this exact event subscription and its focus owner. An old drag payload may
                // still hold the retired entity, but cannot deliver another event to this card.
                let mut retired = card.sliders.remove(index);
                retired.draft.retire();
                self.dashboard_tick(cx);
                cx.notify();
            }
        }
    }

    fn dashboard_volume_slider_event(&mut self, id: &SlotIdentity, stamp: (u64, u64, u64), state: &Entity<SliderState>, event: &SliderEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (generation, epoch, revision) = stamp;
        if window.has_active_dialog(cx) || window.has_active_prompt() || !self.dashboard_audio_enabled(id) || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) {
            self.cancel_volume_draft(id, state, cx);
            return;
        }
        let stale_brightness = self.dashboard_ui.volume.slots.get(id)
            .and_then(|card| card.sliders.iter().find(|slider| slider.stamp == stamp && slider.state == *state))
            .is_some_and(|slider| matches!(&slider.basis, SliderBasis::Brightness(inventory)
                if !self.brightness.inventory_is_authoritative(inventory) || !self.brightness.dashboard_idle()));
        if stale_brightness { self.cancel_volume_draft(id, state, cx); return; }
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || !card.lease.load(Ordering::Acquire) { self.cancel_volume_draft(id, state, cx); return; }
        let Some(slider) = card.sliders.iter_mut().find(|slider| slider.stamp == stamp && slider.state == *state) else { return; };
        if !slider.focus.is_focused(window) { self.cancel_volume_draft(id, state, cx); return; }
        match event {
            SliderEvent::Change(SliderValue::Single(value)) => { slider.draft.change(*value); cx.notify(); }
            SliderEvent::Release(SliderValue::Single(value)) => {
                let basis = slider.basis.clone();
                let Some(percent) = slider.draft.release(*value, basis.value()) else { cx.notify(); return; };
                match basis {
                    SliderBasis::Master(basis) => self.set_dashboard_volume(id, generation, epoch, revision, &basis, percent, true, window, cx),
                    SliderBasis::Session(basis) => self.set_dashboard_session(id, generation, epoch, revision, &basis, SessionAction::Level(percent), None, window, cx),
                    SliderBasis::Brightness(basis) => self.set_dashboard_brightness(id, generation, epoch, revision, &basis, percent, window, cx),
                }
                self.dashboard_tick(cx);
                cx.notify();
            }
            _ => { self.cancel_volume_draft(id, state, cx); }
        }
    }

    pub(super) fn dashboard_volume_tile(&mut self, slot: &Slot, generation: u64, epoch: u64, revision: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = slot.identity.clone();
        let widget_id = format!("dashboard-volume-{id:?}");
        self.prepare_volume_sliders(&id, (generation, epoch, revision), window, cx);
        let card = self.dashboard_ui.volume.slots.get(&id);
        let refresh_id = id.clone();
        let mut tile = div().id(SharedString::from(widget_id.clone())).flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)))
            .child(Button::new(SharedString::from(format!("{widget_id}-refresh"))).small().label("Refresh").disabled(card.is_none_or(|card| card.busy || card.editing()))
                .on_click(cx.listener(move |root, _, window, cx| {
                    if window.has_active_dialog(cx) || !root.dashboard_action_current(generation, &refresh_id, epoch, revision, window, cx) { return; }
                    if let Some(card) = root.dashboard_ui.volume.slots.get_mut(&refresh_id) { card.pending = true; }
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_volume(&snapshot, true, cx); }
                    root.dashboard_tick(cx);
                    cx.notify();
                })));
        let Some(card) = card else { return tile.child(Label::new("Volume unavailable.")).into_any_element(); };
        if let Some(error) = &card.error { tile = tile.child(Label::new(error.clone())); }
        if let Some(master) = &card.master {
            let percent = master.percent();
            if let Some(slider) = card.sliders.iter().find(|slider| slider.basis == SliderBasis::Master(master.clone())) {
                tile = tile.child(render_slider(slider, !card.busy && card.lease.load(Ordering::Acquire), "Master output level slider", cx))
                    .child(Label::new(format!("{}%", slider.draft.0.unwrap_or(percent))));
            }
            for (label, value) in [("−5", percent.saturating_sub(5)), ("−1", percent.saturating_sub(1)), ("+1", percent.saturating_add(1).min(100)), ("+5", percent.saturating_add(5).min(100))] {
                let id = id.clone();
                let master = master.clone();
                tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-{label}"))).small().label(label).disabled(card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || percent == value)
                    .on_click(cx.listener(move |root, _, window, cx| root.set_dashboard_volume(&id, generation, epoch, revision, &master, value, false, window, cx))));
            }
        }
        // The stock action targets the actual foreground at click time. A launcher click normally owns that foreground.
        let foreground_basis = self.native_window.and_then(|native| {
            (current_foreground_identity() == Some(native.identity)).then_some(native.identity.process_id)
        }).and_then(|pid| card.processes.as_ref().ok().filter(|scan| scan.unavailable == 0).and_then(|scan| {
            let mut matches = scan.rows.iter().filter(|row| row.pid() == pid);
            let row = matches.next()?;
            if matches.next().is_some() || row.muted.is_none() { return None; }
            Some(row.clone())
        }));
        let active_id = id.clone();
        tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-mute-active"))).small().label("Mute active")
            .disabled(card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || foreground_basis.is_none())
            .on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx) || !root.dashboard_action_current(generation, &active_id, epoch, revision, window, cx) { return; }
                let Some(basis) = foreground_basis.as_ref() else { return; };
                let Some(native) = root.native_window else { return; };
                let identity = native.identity;
                let Ok(target) = ForegroundTarget::capture(identity.hwnd, identity.process_id, identity.thread_id) else { return; };
                root.set_dashboard_session(&active_id, generation, epoch, revision, basis, SessionAction::Mute(true), Some(target), window, cx);
            })));
        tile = tile.child(Label::new("Audio sessions"));
        for (index, label) in process_labels(&card.processes).into_iter().enumerate() {
            tile = tile.child(Label::new(label).id(("dashboard-volume-process", index)));
        }
        if let Ok(rows) = &card.processes {
            for (index, row) in rows.rows.iter().enumerate() {
                let mut controls = div().id(("dashboard-volume-session", index)).flex().flex_row().gap_1()
                    .child(Label::new(format!("{} (PID {})", row.name, row.pid())));
                if let Some(slider) = card.sliders.iter().find(|slider| slider.basis == SliderBasis::Session(row.clone())) {
                    controls = controls.child(render_slider(slider, !card.busy && card.lease.load(Ordering::Acquire), &format!("{} audio session level", row.name), cx))
                        .child(Label::new(format!("{}%", slider.draft.0.unwrap_or(row.value))));
                }
                let actions = [("−5", SessionAction::Level(row.value.saturating_sub(5))), ("−1", SessionAction::Level(row.value.saturating_sub(1))), ("+1", SessionAction::Level(row.value.saturating_add(1).min(100))), ("+5", SessionAction::Level(row.value.saturating_add(5).min(100)))];
                for (label, action) in actions.into_iter().chain(row.muted.map(|muted| (if muted { "Unmute" } else { "Mute" }, SessionAction::Mute(!muted)))) {
                    let id = id.clone();
                    let basis = row.clone();
                    controls = controls.child(Button::new(SharedString::from(format!("{widget_id}-session-{index}-{label}"))).small().label(label).disabled(card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || matches!(action, SessionAction::Level(value) if value == row.value))
                        .on_click(cx.listener(move |root, _, window, cx| root.set_dashboard_session(&id, generation, epoch, revision, &basis, action, None, window, cx))));
                }
                tile = tile.child(controls);
            }
        }
        tile.into_any_element()
    }

    pub(super) fn dashboard_system_controls_tile(&mut self, slot: &Slot, valid: bool, generation: u64, epoch: u64, revision: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = slot.identity.clone();
        let widget_id = format!("dashboard-system-controls-{id:?}");
        if !valid { return Label::new("Invalid System Controls settings.").into_any_element(); }
        self.prepare_volume_sliders(&id, (generation, epoch, revision), window, cx);
        let card = self.dashboard_ui.volume.slots.get(&id);
        let refresh_id = id.clone();
        let mut tile = div().id(SharedString::from(widget_id.clone())).flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)))
            .child(Button::new(SharedString::from(format!("{widget_id}-refresh"))).small().label("Refresh")
                .disabled(card.is_none_or(|card| card.busy || card.editing()))
                .on_click(cx.listener(move |root, _, window, cx| {
                    if window.has_active_dialog(cx) || !root.dashboard_action_current(generation, &refresh_id, epoch, revision, window, cx) { return; }
                    if let Some(card) = root.dashboard_ui.volume.slots.get_mut(&refresh_id) { card.pending = true; }
                    root.dashboard_ui.volume.brightness_mut().request(&refresh_id);
                    if let Some(snapshot) = root.dashboard_source.snapshot() { root.drive_dashboard_volume(&snapshot, true, cx); }
                    root.dashboard_tick(cx);
                    cx.notify();
                })));
        let Some(card) = card else { return tile.child(Label::new("System controls unavailable.")).into_any_element(); };
        let enabled = !card.busy && card.lease.load(Ordering::Acquire);
        let brightness = self.dashboard_ui.volume.brightness().display(&id);
        tile = tile.child(Label::new(format!("Brightness · {brightness}")));
        if let Some(basis) = self.dashboard_ui.volume.brightness().basis(&id) {
            let authoritative = self.brightness.inventory_is_authoritative(&basis);
            if let Some(slider) = card.sliders.iter().find(|slider| matches!(&slider.basis, SliderBasis::Brightness(live) if Arc::ptr_eq(live, &basis))) {
                tile = tile.child(render_slider(slider, enabled && authoritative && self.brightness.dashboard_idle(), "All monitor brightness", cx))
                    .child(Label::new(format!("{}%", slider.draft.0.unwrap_or_else(|| slider.basis.value()))));
            }
            if !authoritative { tile = tile.child(Label::new("Refresh required to change brightness.")); }
        }
        if let Some(notice) = self.brightness.batch_notice() { tile = tile.child(Label::new(notice.to_owned())); }
        if let Some(data) = &card.controls_data {
            tile = tile
                .child(Label::new(format!("Power plan · {}", system_controls::plan_label(&data.plans))));
            if let Ok(plans) = &data.plans {
                for (index, plan) in plans.iter().enumerate() {
                    let selectable = multi_launcher::actions::system::power_plan_request(plans, &plan.guid).is_ok();
                    let basis = plans.clone();
                    let plan_id = plan.guid.clone();
                    let target = id.clone();
                    tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-plan-{index}"))).small()
                        .label(if plan.active { format!("✓ {}", plan.name) } else { plan.name.clone() })
                        .disabled(!enabled || card.editing() || !selectable)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.set_dashboard_power_plan(&target, generation, epoch, revision, &basis, &plan_id, window, cx);
                        })));
                }
            }
        }
        if let Some(error) = &card.error { tile = tile.child(Label::new(error.clone())); }
        if let Some(master) = &card.master {
            let percent = master.percent();
            tile = tile.child(Label::new(format!("Volume · {percent}%")));
            if let Some(slider) = card.sliders.iter().find(|slider| slider.basis == SliderBasis::Master(master.clone())) {
                tile = tile.child(render_slider(slider, enabled, "System volume level", cx));
            }
            let mute_id = id.clone();
            let basis = master.clone();
            let desired = master.muted().map(|muted| !muted);
            tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-mute"))).small()
                .label(if master.muted() == Some(true) { "Unmute" } else { "Mute" })
                .disabled(!enabled || card.editing() || desired.is_none())
                .on_click(cx.listener(move |root, _, window, cx| {
                    if let Some(desired) = desired { root.set_dashboard_mute(&mute_id, generation, epoch, revision, &basis, desired, window, cx); }
                })));
            if desired.is_none() { tile = tile.child(Label::new("Mute status unavailable.")); }
        }
        tile.into_any_element()
    }

    fn set_dashboard_power_plan(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64,
        plans: &[multi_launcher::actions::system::PowerPlan], guid: &str, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.dashboard_action_current(generation, id, epoch, revision, window, cx)
            || self.dashboard_ui.volume.write_flight.is_some()
            || self.dashboard_ui.volume.slots.values().any(|card| card.busy) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if !card.controls || card.editing() || !card.lease.load(Ordering::Acquire)
            || !card.controls_data.as_ref().is_some_and(|data| data.plans.as_ref().is_ok_and(|live| live == plans)) { return; }
        let Ok(request) = multi_launcher::actions::system::power_plan_request(plans, guid) else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let flight = Arc::new(());
        self.dashboard_ui.volume.write_flight = Some(flight.clone());
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
        let completed_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            multi_launcher::actions::system::set_power_plan_checked(&request, || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| audio_slot(snapshot, generation, &target, true)))
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.dashboard_ui.volume.finish_write(&flight, &completed, &completed_lease) {
                    root.dashboard_tick(cx); cx.notify(); return;
                }
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                match outcome {
                    Ok(plans) => {
                        if let Some(data) = &mut card.controls_data { data.plans = Ok(plans); }
                        card.error = None;
                    }
                    Err(error) => {
                        card.error = Some(error);
                        card.lease.store(false, Ordering::Release);
                        card.pending = true;
                    }
                }
                root.retire_other_audio_bases(&completed);
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }

    fn set_dashboard_volume(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, master: &MasterSnapshot, percent: u8, absolute: bool, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt() || !self.dashboard_audio_enabled(id) || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        if self.dashboard_ui.volume.write_flight.is_some() || self.dashboard_ui.volume.slots.values().any(|card| card.busy) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || card.master.as_ref() != Some(master) { return; }
        let controls = card.controls;
        let request = if absolute { master.request(percent) } else { master.relative_request(percent) };
        let Ok(request) = request else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let flight = Arc::new(());
        self.dashboard_ui.volume.write_flight = Some(flight.clone());
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
        let completed_id = target.clone();
        let completed_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            master_volume::set_checked(&request, || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| audio_slot(snapshot, generation, &target, controls)))
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.dashboard_ui.volume.finish_write(&flight, &completed, &completed_lease) {
                    root.dashboard_tick(cx); cx.notify(); return;
                }
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                match outcome {
                    Ok(ack) => { card.master = Some(ack.observed); card.error = None; }
                    Err(error) => { card.master = None; card.error = Some(error.to_string()); card.pending = true; }
                }
                root.retire_other_audio_bases(&completed_id);
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }

    fn set_dashboard_mute(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, master: &MasterSnapshot, desired: bool, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt() || !self.dashboard_audio_enabled(id)
            || !self.dashboard_action_current(generation, id, epoch, revision, window, cx)
            || self.dashboard_ui.volume.write_flight.is_some()
            || self.dashboard_ui.volume.slots.values().any(|card| card.busy) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if !card.controls || card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || card.master.as_ref() != Some(master) { return; }
        let Ok(request) = master.mute_request(desired) else { return; };
        if master.muted() == Some(desired) { return; }
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let flight = Arc::new(());
        self.dashboard_ui.volume.write_flight = Some(flight.clone());
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
        let completed_lease = lease.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            master_volume::set_mute_checked(&request, || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| audio_slot(snapshot, generation, &target, true)))
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.dashboard_ui.volume.finish_write(&flight, &completed, &completed_lease) {
                    root.dashboard_tick(cx); cx.notify(); return;
                }
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                match outcome {
                    Ok(observed) => { card.master = Some(observed); card.error = None; }
                    Err(error) => { card.master = None; card.error = Some(error.to_string()); card.pending = true; }
                }
                root.retire_other_audio_bases(&completed);
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }

    fn set_dashboard_session(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, basis: &SessionSnapshot, action: SessionAction, active: Option<ForegroundTarget>, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt() || !self.dashboard_volume_enabled() || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        if self.dashboard_ui.volume.write_flight.is_some() || self.dashboard_ui.volume.slots.values().any(|card| card.busy) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || card.editing() || !card.lease.load(Ordering::Acquire) || card.controls || !card.processes.as_ref().is_ok_and(|rows| rows.rows.iter().filter(|row| *row == basis).count() == 1) { return; }
        let Ok(request) = basis.request(action) else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let flight = Arc::new(());
        self.dashboard_ui.volume.write_flight = Some(flight.clone());
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
        let completed_id = target.clone();
        let completed_lease = lease.clone();
        let selected_basis = basis.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let claim = || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| current_slot(snapshot, generation, &target));
            match active {
                Some(target) => session_volume::mute_active_checked(&request, target, claim),
                None => session_volume::set_checked(&request, claim),
            }
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.dashboard_ui.volume.finish_write(&flight, &completed, &completed_lease) {
                    root.dashboard_tick(cx); cx.notify(); return;
                }
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                match outcome {
                    Ok(observed) => { if let Ok(rows) = &mut card.processes { if let Some(row) = rows.rows.iter_mut().find(|row| **row == selected_basis) { *row = observed; } } card.error = None; }
                    Err(error) => { card.processes = Err(error.clone()); card.error = Some(error); card.pending = true; }
                }
                root.retire_other_audio_bases(&completed_id);
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{wait, process_labels, mute_label, SessionScan, Draft, State, Card, SlotIdentity};

    use multi_launcher::dashboard::widgets::{VolumeConfig, RefreshMode};
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use std::time::{Duration, Instant};

    #[test]
    fn slider_changes_are_drafts_and_release_is_one_shot() {
        let mut draft = Draft::default();
        assert_eq!(draft.release(20.0, 10), None);
        draft.change(20.0);
        draft.change(21.0);
        assert_eq!(draft.release(21.0, 10), Some(21));
        assert_eq!(draft.release(21.0, 10), None);
        // Keyboard emits Change and Release for each step.
        draft.change(22.0); assert_eq!(draft.release(22.0, 21), Some(22));
        draft.change(f32::NAN); assert_eq!(draft.release(22.0, 21), None);
        draft.change(101.0); assert_eq!(draft.release(101.0, 21), None);
        draft.change(23.0); draft.retire(); assert_eq!(draft.release(23.0, 22), None);
        draft.change(25.0); assert_eq!(draft.release(25.0, 22), None);
        let mut draft = Draft::default();
        draft.change(22.0); assert_eq!(draft.release(22.0, 22), None);
        draft.change(24.0); assert_eq!(draft.release(25.0, 22), None);
    }

    #[test]
    fn process_read_error_empty_and_unknown_mute_remain_distinct() {
        assert_eq!(process_labels(&Err("failed".into())), vec!["Audio sessions unavailable: failed"]);
        assert_eq!(process_labels(&Ok(SessionScan::default())), vec!["No audio sessions found."]);
        assert_eq!(process_labels(&Ok(SessionScan { rows: vec![], unavailable: 2 })), vec!["2 audio sessions unavailable"]);
        assert_eq!(mute_label(None), " · mute unavailable");
        assert_eq!(mute_label(Some(false)), "");

    }

    #[test]
    fn initial_manual_and_throttled_refresh() {
        let now = Instant::now();
        let mut config = VolumeConfig { manual_refresh_only: true, ..Default::default() };
        assert_eq!(wait(&config, None, false, now), Some(Duration::ZERO));
        assert_eq!(wait(&config, Some(now), false, now), None);
        assert_eq!(wait(&config, Some(now), true, now), Some(Duration::ZERO));
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_throttle_secs = 10.0;
        assert_eq!(wait(&config, Some(now), true, now), Some(Duration::from_secs(10)));
    }

    #[test]
    fn shared_read_only_publishes_to_due_cards() {
        let now = Instant::now();
        let auto = VolumeConfig { refresh_interval_secs: 5.0, ..Default::default() };
        let manual = VolumeConfig { refresh_mode: RefreshMode::Manual, ..Default::default() };
        let throttled = VolumeConfig { refresh_mode: RefreshMode::Throttled, refresh_throttle_secs: 20.0, ..Default::default() };
        let last = now - Duration::from_secs(6);
        assert!(super::due(&auto, Some(last), false, now));
        assert!(!super::due(&manual, Some(last), false, now));
        assert!(!super::due(&throttled, Some(last), true, now));
        assert!(super::due(&manual, Some(last), true, now));
        assert!(super::due(&manual, None, false, now));
    }

    #[::core::prelude::v1::test]
    fn write_lane_survives_hide_and_only_exact_completion_releases_it() {
        let id = SlotIdentity::Id { id: "audio".into(), widget: "volume".into(), occurrence: 0 };
        let flight = Arc::new(());
        let lease = Arc::new(AtomicBool::new(true));
        let mut state = State { write_flight: Some(flight.clone()), ..Default::default() };
        state.slots.insert(id.clone(), Card {
            lease: lease.clone(), last: None, pending: false, busy: true,
            config: VolumeConfig::default(), controls: false, controls_data: None,
            master: None, processes: Err("not loaded".into()), error: None, guard: None, sliders: vec![],
        });
        state.revoke_effects();
        assert!(!lease.load(Ordering::Acquire));
        assert!(state.slots[&id].pending);
        state.clear();
        assert!(state.write_flight.is_some());
        assert!(!state.finish_write(&Arc::new(()), &id, &lease));
        assert!(state.write_flight.is_some());
        assert!(!state.finish_write(&flight, &id, &lease));
        assert!(state.write_flight.is_none());
    }

    #[::core::prelude::v1::test]
    fn revoked_write_cannot_publish_to_retained_card() {
        let id = SlotIdentity::Id { id: "audio".into(), widget: "volume".into(), occurrence: 0 };
        let flight = Arc::new(());
        let lease = Arc::new(AtomicBool::new(true));
        let mut state = State { write_flight: Some(flight.clone()), ..Default::default() };
        state.slots.insert(id.clone(), Card {
            lease: lease.clone(), last: None, pending: false, busy: true,
            config: VolumeConfig::default(), controls: true, controls_data: None,
            master: None, processes: Err("not loaded".into()), error: None, guard: None, sliders: vec![],
        });
        state.revoke_effects();
        assert!(!state.finish_write(&flight, &id, &lease));
        assert!(!state.slots[&id].busy);
        assert!(state.slots[&id].pending);
        assert!(state.write_flight.is_none());
    }
}
