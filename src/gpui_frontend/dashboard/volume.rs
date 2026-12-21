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
}

struct Card {
    lease: Arc<AtomicBool>,
    last: Option<Instant>,
    pending: bool,
    busy: bool,
    config: VolumeConfig,
    master: Option<MasterSnapshot>,
    processes: Result<SessionScan, String>,
    error: Option<String>,
    guard: Option<Subscription>,
    sliders: Vec<VolumeSlider>,
}

#[derive(Clone, PartialEq, Eq)]
enum SliderBasis { Master(MasterSnapshot), Session(SessionSnapshot) }
impl SliderBasis {
    fn value(&self) -> u8 { match self { Self::Master(value) => value.percent(), Self::Session(value) => value.value } }
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Master(a), Self::Master(b)) => a.same_endpoint(b),
            (Self::Session(a), Self::Session(b)) => a.same_session(b),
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

impl State {
    pub(super) fn clear(&mut self) { self.generation = None; self.slots.clear(); }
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

impl RootWindow {
    fn dashboard_volume_enabled(&self) -> bool {
        self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("volume"))
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "volume")
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "volume")
    }

    pub(super) fn drive_dashboard_volume(&mut self, snapshot: &Snapshot, visible: bool, cx: &mut Context<Self>) {
        let enabled = self.dashboard_volume_enabled();
        let state = &mut self.dashboard_ui.volume;
        if !visible || !enabled { state.clear(); return; }
        if state.generation != Some(snapshot.generation) { state.clear(); state.generation = Some(snapshot.generation); }
        state.slots.retain(|id, _| snapshot.slots.iter().any(|slot| slot.identity == *id && matches!(slot.widget, Widget::Volume(_))));
        for slot in &snapshot.slots {
            let Widget::Volume(config) = &slot.widget else { continue; };
            let card = state.slots.entry(slot.identity.clone()).or_insert_with(|| Card {
                config: config.clone(), lease: Arc::new(AtomicBool::new(true)), last: None, pending: false,
                busy: false, master: None, processes: Err("Audio sessions not loaded.".into()), error: None, guard: None, sliders: vec![],
            });
            let now = Instant::now();
            if card.busy || card.editing() || !wait(config, card.last, card.pending, now).is_some_and(|delay| delay.is_zero()) { continue; }
            card.busy = true;
            card.last = Some(now);
            card.pending = false;
            let lease = card.lease.clone();
            let id = slot.identity.clone();
            let generation = snapshot.generation;
            let task = cx.background_executor().spawn(async move {
                let master = master_volume::read_default();
                let mut processes = session_volume::read_default();
                if let Ok(scan) = &mut processes { scan.rows.sort_by(|a,b| a.name.cmp(&b.name).then(a.pid().cmp(&b.pid()))); }
                (master, processes)
            });
            cx.spawn(async move |root, cx| {
                let (master, processes) = task.await;
                let _ = root.update(cx, |root, cx| {
                    if !root.dashboard_body_owned(cx) || !root.root_visibility.visible.load(Ordering::Acquire) || !root.dashboard_volume_enabled()
                        || !root.dashboard_source.claim(|snapshot| current_slot(snapshot, generation, &id)) {
                        if root.dashboard_ui.volume.slots.get(&id).is_some_and(|card| Arc::ptr_eq(&card.lease, &lease)) {
                            root.dashboard_ui.volume.slots.remove(&id);
                        }
                        return;
                    }
                    let Some(card) = root.dashboard_ui.volume.slots.get_mut(&id) else { return; };
                    if !Arc::ptr_eq(&card.lease, &lease) || !lease.load(Ordering::Acquire) { return; }
                    card.busy = false;
                    card.processes = processes;
                    match master {
                        Ok(master) => { card.master = Some(master); card.error = None; }
                        Err(error) => { card.master = None; card.error = Some(error.to_string()); }
                    }
                    root.dashboard_tick(cx);
                    cx.notify();
                });
            }).detach();
        }
    }

    fn prepare_volume_sliders(&mut self, id: &SlotIdentity, stamp: (u64, u64, u64), window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        let mut bases: Vec<_> = card.master.iter().cloned().map(SliderBasis::Master).collect();
        if let Ok(scan) = &card.processes { bases.extend(scan.rows.iter().cloned().map(SliderBasis::Session)); }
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
        if window.has_active_dialog(cx) || !self.dashboard_volume_enabled() || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) {
            self.cancel_volume_draft(id, state, cx);
            return;
        }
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
        let mut tile = div().flex().flex_col().gap_1().child(Label::new("System volume"))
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
                tile = tile.child(render_slider(slider, !card.busy, "Master output level slider", cx))
                    .child(Label::new(format!("{}%", slider.draft.0.unwrap_or(percent))));
            }
            for (label, value) in [("−5", percent.saturating_sub(5)), ("−1", percent.saturating_sub(1)), ("+1", percent.saturating_add(1).min(100)), ("+5", percent.saturating_add(5).min(100))] {
                let id = id.clone();
                let master = master.clone();
                tile = tile.child(Button::new(SharedString::from(format!("{widget_id}-{label}"))).small().label(label).disabled(card.busy || card.editing() || percent == value)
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
            .disabled(card.busy || card.editing() || foreground_basis.is_none())
            .on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx) || !root.dashboard_action_current(generation, &active_id, epoch, revision, window, cx) { return; }
                let Some(basis) = foreground_basis.as_ref() else { return; };
                let Some(native) = root.native_window else { return; };
                let identity = native.identity;
                let Ok(target) = ForegroundTarget::capture(identity.hwnd, identity.process_id, identity.thread_id) else { return; };
                root.set_dashboard_session(&active_id, generation, epoch, revision, basis, SessionAction::Mute(true), Some(target), window, cx);
            })));
        tile = tile.child(Label::new("Audio sessions"));
        for label in process_labels(&card.processes) { tile = tile.child(Label::new(label)); }
        if let Ok(rows) = &card.processes {
            for (index, row) in rows.rows.iter().enumerate() {
                let mut controls = div().flex().flex_row().gap_1().child(Label::new(format!("{} (PID {})", row.name, row.pid())));
                if let Some(slider) = card.sliders.iter().find(|slider| slider.basis == SliderBasis::Session(row.clone())) {
                    controls = controls.child(render_slider(slider, !card.busy, &format!("{} audio session level", row.name), cx))
                        .child(Label::new(format!("{}%", slider.draft.0.unwrap_or(row.value))));
                }
                let actions = [("−5", SessionAction::Level(row.value.saturating_sub(5))), ("−1", SessionAction::Level(row.value.saturating_sub(1))), ("+1", SessionAction::Level(row.value.saturating_add(1).min(100))), ("+5", SessionAction::Level(row.value.saturating_add(5).min(100)))];
                for (label, action) in actions.into_iter().chain(row.muted.map(|muted| (if muted { "Unmute" } else { "Mute" }, SessionAction::Mute(!muted)))) {
                    let id = id.clone();
                    let basis = row.clone();
                    controls = controls.child(Button::new(SharedString::from(format!("{widget_id}-session-{index}-{label}"))).small().label(label).disabled(card.busy || card.editing() || matches!(action, SessionAction::Level(value) if value == row.value))
                        .on_click(cx.listener(move |root, _, window, cx| root.set_dashboard_session(&id, generation, epoch, revision, &basis, action, None, window, cx))));
                }
                tile = tile.child(controls);
            }
        }
        tile.into_any_element()
    }

    fn set_dashboard_volume(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, master: &MasterSnapshot, percent: u8, absolute: bool, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !self.dashboard_volume_enabled() || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || card.editing() || card.master.as_ref() != Some(master) { return; }
        let request = if absolute { master.request(percent) } else { master.relative_request(percent) };
        let Ok(request) = request else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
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
            master_volume::set_checked(&request, || operation.swap(false, Ordering::AcqRel)
                && lease.load(Ordering::Acquire) && !admission.is_fenced()
                && command_epoch.load(Ordering::Acquire) == expected_epoch
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && source.claim(|snapshot| current_slot(snapshot, generation, &target)))
        });
        cx.spawn(async move |root, cx| {
            let outcome = task.await;
            let _ = root.update(cx, |root, cx| {
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                if !Arc::ptr_eq(&card.lease, &completed_lease) { return; }
                card.guard = None;
                card.busy = false;
                match outcome {
                    Ok(ack) => { card.master = Some(ack.observed); card.error = None; }
                    Err(error) => { card.master = None; card.error = Some(error.to_string()); card.pending = true; }
                }
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }

    fn set_dashboard_session(&mut self, id: &SlotIdentity, generation: u64, epoch: u64, revision: u64, basis: &SessionSnapshot, action: SessionAction, active: Option<ForegroundTarget>, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !self.dashboard_volume_enabled() || !self.dashboard_action_current(generation, id, epoch, revision, window, cx) { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.volume.slots.get_mut(id) else { return; };
        if card.busy || card.editing() || !card.processes.as_ref().is_ok_and(|rows| rows.rows.iter().filter(|row| *row == basis).count() == 1) { return; }
        let Ok(request) = basis.request(action) else { return; };
        card.busy = true;
        let lease = card.lease.clone();
        let operation = Arc::new(AtomicBool::new(true));
        let blur = operation.clone();
        let inactive = operation.clone();
        card.guard = Some(Subscription::join(cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release)),
            cx.observe_window_activation(window, move |_, window, _| { if !window.is_window_active() { inactive.store(false, Ordering::Release); } })));
        let source = self.dashboard_source.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let command_epoch = self.search_command_epoch_signal.clone();
        let expected_epoch = command_epoch.load(Ordering::Acquire);
        let target = id.clone();
        let completed = target.clone();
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
                let Some(card) = root.dashboard_ui.volume.slots.get_mut(&completed) else { return; };
                if !Arc::ptr_eq(&card.lease, &completed_lease) { return; }
                card.guard = None;
                card.busy = false;
                match outcome {
                    Ok(observed) => { if let Ok(rows) = &mut card.processes { if let Some(row) = rows.rows.iter_mut().find(|row| **row == selected_basis) { *row = observed; } } card.error = None; }
                    Err(error) => { card.processes = Err(error.clone()); card.error = Some(error); card.pending = true; }
                }
                root.dashboard_tick(cx);
                cx.notify();
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{wait, process_labels, mute_label, SessionScan, Draft};

    use multi_launcher::dashboard::widgets::{VolumeConfig, RefreshMode};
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
}
