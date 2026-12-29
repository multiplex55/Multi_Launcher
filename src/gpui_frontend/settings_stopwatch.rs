//! Retained Stopwatch preferences for both Settings hosts.
use super::*;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::plugins::stopwatch::StopwatchPluginSettings;
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};
use settings_navigation::Target;

pub(super) const WAIT: &str = "Wait for Stopwatch Settings to finish.";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Preferences {
    precision: u32,
    refresh: f32,
}

impl Preferences {
    fn load(settings: &Settings) -> Result<Self, String> {
        let value = match settings.plugin_settings.get("stopwatch") {
            Some(raw) => {
                serde_json::from_value::<StopwatchPluginSettings>(raw.clone()).map_err(|_| {
                    "Malformed Stopwatch preferences. The original settings were preserved."
                        .to_owned()
                })?
            }
            None => StopwatchPluginSettings::default(),
        };
        Self::checked(value.precision, value.refresh_rate)
    }

    fn checked(precision: u32, refresh: f32) -> Result<Self, String> {
        if precision > 9 || !(0.0..=5.0).contains(&refresh) {
            return Err("Precision must be 0–9 and refresh must be 0–5 seconds.".into());
        }
        Ok(Self { precision, refresh })
    }

    fn from_text(precision: u32, text: &str) -> Result<Self, String> {
        text.trim()
            .parse::<f32>()
            .ok()
            .and_then(|value| Self::checked(precision, value).ok())
            .ok_or_else(|| "Refresh must be a number from 0 to 5 seconds.".into())
    }

    fn changes(self, desired: Self) -> Vec<Change> {
        [
            Change {
                field: Field::StopwatchPrecision,
                baseline: Value::Count(self.precision as usize),
                desired: Value::Count(desired.precision as usize),
            },
            Change {
                field: Field::StopwatchRefreshRate,
                baseline: Value::Float(self.refresh),
                desired: Value::Float(desired.refresh),
            },
        ]
        .into_iter()
        .filter(|c| c.baseline != c.desired)
        .collect()
    }
}

fn verified_snapshot(settings: &Settings, changes: &[Change]) -> Result<Preferences, String> {
    let pair = Preferences::load(settings)?;
    if changes
        .iter()
        .any(|change| change.field.value(settings) != change.desired)
    {
        return Err("Stopwatch preferences changed again after saving.".into());
    }
    Ok(pair)
}

async fn receive<T>(receiver: Receiver<T>, cx: &mut AsyncApp) -> Option<T> {
    loop {
        match receiver.try_recv() {
            Ok(result) => return Some(result),
            Err(TryRecvError::Disconnected) => return None,
            Err(TryRecvError::Empty) => {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await
            }
        }
    }
}

struct PrecisionSlider {
    state: Entity<SliderState>,
    _subscription: Subscription,
}

pub(super) struct StopwatchSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<Preferences>,
    precision: u32,
    slider: Option<PrecisionSlider>,
    focus: FocusHandle,
    save_focus: FocusHandle,
    input: Entity<InputState>,
    _subscription: Subscription,
    window: AnyWindowHandle,
    pending_text: Option<String>,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
}

impl StopwatchSettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let input = cx.new(|cx| InputState::new(window, cx));
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            precision: 0,
            slider: None,
            focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            _subscription: Self::subscribe(&input, cx),
            input,
            window: window.window_handle(),
            pending_text: None,
            reading: true,
            pending: None,
            status: None,
        }
    }

    fn subscribe(input: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(input, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if view.can_focus() {
                    view.status = None;
                }
                cx.notify();
            }
        })
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }
    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.busy() && self.baseline.is_some()
    }
    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    fn text(&self, cx: &App) -> String {
        self.pending_text
            .clone()
            .unwrap_or_else(|| self.input.read(cx).value().to_string())
    }

    pub(super) fn restart_draft(&self, cx: &App) -> Option<(u32, String, u32, String)> {
        let baseline = self.baseline?;
        let text = self.text(cx);
        let initial = baseline.refresh.to_string();
        (baseline.precision != self.precision || initial != text).then_some((
            baseline.precision,
            initial,
            self.precision,
            text,
        ))
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.restart_draft(cx).is_some()
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.save_focus.is_focused(window)
            || self.input.focus_handle(cx).is_focused(window)
    }

    pub(super) fn composing(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
            && self.input.read(cx).has_active_composition()
    }

    pub(super) fn focus_control(
        &self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_focus() || self.window.window_id() != window.window_handle().window_id() {
            return false;
        }
        match target {
            Target::StopwatchPrecision => self.focus.focus(window, cx),
            Target::StopwatchRefreshRate => self.input.focus_handle(cx).focus(window, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn native_transfer_control(&self, cx: &App) -> settings_host::InputControl {
        settings_host::InputControl {
            slot: settings_host::InputSlot::StopwatchRefresh,
            input: self.input.clone(),
            readonly: !self.can_focus() || self.input.read(cx).presentation().is_readonly(),
        }
    }
    pub(super) fn stage_native_transfer_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> settings_host::InputControl {
        let mut control = self.native_transfer_control(cx);
        let text = self.input.read(cx).value().to_string();
        control.input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(text, window, cx);
            input.set_readonly(true, cx);
            input
        });
        control
    }
    pub(super) fn install_native_transfer_control(
        &mut self,
        input: Entity<InputState>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.window = window;
        self._subscription = Self::subscribe(&input, cx);
        self.input = input;
        self.slider = None;
    }

    fn adopt(&mut self, values: Preferences) {
        self.baseline = Some(values);
        self.precision = values.precision;
        self.pending_text = Some(values.refresh.to_string());
        self.slider = None;
    }

    fn current(
        &self,
        receipt: &settings_editor::SettingsOperationReceipt,
        path: &str,
        cx: &Context<Self>,
    ) -> bool {
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.settings_path == path
                && root.settings_operation_session_current(
                    receipt,
                    cx.entity_id(),
                    &self.mount,
                    self.attempt,
                )
                && root
                    .settings_stopwatch
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
        })
    }

    fn clear_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
            if root.settings_editor.status.as_deref() == Some(WAIT) {
                root.settings_editor.status = None;
            }
            cx.notify();
        });
    }

    pub(super) fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            visibility_revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        self.reading = true;
        let receiver = match workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = receive(receiver, cx)
                .await
                .unwrap_or_else(
                    || Err("Stopwatch Settings reader ended without a snapshot.".into()),
                )
                .and_then(|settings| Preferences::load(&settings));
            let _ = weak.update(cx, |view, cx| {
                if !view.reading || !view.current(&receipt, &path, cx) {
                    return;
                }
                view.reading = false;
                view.clear_wait(cx);
                match result {
                    Ok(values) => {
                        view.adopt(values);
                        view.status = None;
                    }
                    Err(error) => view.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn interactive(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.can_focus()
            && self.window.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.settings_interaction_current(window, cx)
                    && root
                        .settings_stopwatch
                        .as_ref()
                        .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && root
                        .settings_editor
                        .section_expanded(settings_editor::MainSection::Stopwatch)
            })
    }

    fn settle_save(
        &mut self,
        verified: Result<Preferences, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> Option<Preferences> {
        self.pending = None;
        self.clear_wait(cx);
        let values = match verified {
            Ok(values) => {
                self.adopt(values);
                self.status = Some("Stopwatch Settings saved.".into());
                Some(values)
            }
            Err(ScopedSettingsError::CommittedUnverified(error)) => {
                self.baseline = None;
                self.status = Some(format!("Stopwatch save could not be verified. {error} Reopen Settings and restart to reconcile live preferences."));
                None
            }
            Err(error) => {
                self.status = Some(format!("Could not save Stopwatch Settings: {error}"));
                None
            }
        };
        let readonly = !self.can_focus();
        self.input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        cx.notify();
        values
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        if self.composing(window, cx) {
            return Err("Finish editing the Stopwatch refresh value before saving.".into());
        }
        let Some(baseline) = self.baseline.filter(|_| self.dirty(cx)) else {
            return Ok(None);
        };
        let desired = Preferences::from_text(self.precision, &self.text(cx))
            .map_err(|error| format!("Stopwatch Settings. {error}"))?;
        let changes = baseline.changes(desired);
        if changes.is_empty() {
            self.adopt(baseline);
            self.status = None;
            cx.notify();
            return Ok(None);
        }
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_stopwatch.as_ref().is_none_or(|view| view.entity_id() != section) {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            section, self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(WAIT)?;
        let path = state.settings_path.clone();
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let owner = root.clone();
        // Preserve concurrent edits to untouched leaves in the live configuration.
        let snapshot = std::rc::Rc::new(std::cell::Cell::new(None));
        let readback = snapshot.clone();
        Ok(Some(settings_footer::Participant {
            changes: changes.clone(),
            readback: Some(Box::new(move |settings| {
                readback.set(Some(verified_snapshot(settings, &changes)?));
                Ok(())
            })),
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.pending = Some(token.clone());
                    view.status = None;
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let state = owner.read(cx);
                let view = current.read(cx);
                view.pending.as_ref().is_some_and(|token| token.id() == id)
                    && state.settings_path == path
                    && state.settings_stopwatch.as_ref().is_some_and(|view| view.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, _| {
                let verified = result.and_then(|_| snapshot.take().ok_or_else(|| {
                    ScopedSettingsError::CommittedUnverified("Missing Stopwatch snapshot.".into())
                }));
                let applied = settle.update(cx, |view, cx| {
                    if view.attempt != attempt || view.pending.is_none() {
                        return None;
                    }
                    view.settle_save(verified, cx)
                });
                if let Some(values) = applied {
                    root.update(cx, |root, cx| root.apply_stopwatch_preferences(values.precision, values.refresh, cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(window, cx) || self.composing(window, cx) || !self.dirty(cx) {
            return;
        }
        let Some(baseline) = self.baseline else {
            return;
        };
        let desired = match Preferences::from_text(self.precision, &self.text(cx)) {
            Ok(desired) => desired,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let changes = baseline.changes(desired);
        if changes.is_empty() {
            self.adopt(baseline);
            self.status = None;
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else {
            return;
        };
        let path = state.settings_path.clone();
        let workers = state.settings_save_workers.clone();
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
                Ok(pair) => pair,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.status = None;
        self.input
            .update(cx, |input, cx| input.set_readonly(true, cx));
        let root = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = receive(receiver, cx).await.unwrap_or_else(|| {
                Err(ScopedSettingsError::CommittedUnverified("Writer closed without a receipt.".into()))
            });
            // A sparse save may retain a concurrent update to the other field.
            // Only publish a complete, verified pair to the runtime.
            let verified = match result {
                Ok(ack) if settings_actions::ack_matches(&changes, &ack) => {
                    let snapshot = match workers.begin_scoped_preferences_read(path.clone()) {
                        Ok(receiver) => receive(receiver, cx).await
                            .unwrap_or_else(|| Err("Reader closed without a snapshot.".into())),
                        Err(error) => Err(error),
                    };
                    snapshot.and_then(|settings| verified_snapshot(&settings, &changes))
                        .map_err(ScopedSettingsError::CommittedUnverified)
                }
                Ok(_) => Err(ScopedSettingsError::CommittedUnverified("Unexpected Stopwatch acknowledgement.".into())),
                Err(error) => Err(error),
            };
            workers.acknowledge_boolean_preference_save(token.id());
            let applied = weak.update(cx, |view, cx| {
                if view.pending.as_ref().is_none_or(|pending| pending.id() != token.id())
                    || !view.current(&receipt, &path, cx) {
                    return None;
                }
                view.settle_save(verified, cx)
            }).ok().flatten();
            if let Some(values) = applied {
                let _ = root.update(cx, |root, cx| root.apply_stopwatch_preferences(values.precision, values.refresh, cx));
            }
        }).detach();
        cx.notify();
    }

    fn mount_slider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(9.)
                .step(1.)
                .default_value(self.precision as f32)
        });
        let subscription = cx.subscribe_in(
            &state,
            window,
            |view, source, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                if !(0.0..=9.0).contains(value)
                    || !view.interactive(window, cx)
                    || view.slider.as_ref().is_none_or(|s| s.state != *source)
                {
                    return;
                }
                view.precision = value.round() as u32;
                view.status = None;
                cx.notify();
            },
        );
        self.slider = Some(PrecisionSlider {
            state,
            _subscription: subscription,
        });
    }
}

impl Render for StopwatchSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("settings-stopwatch").flex().flex_col().gap_2();
        if self.window.window_id() != window.window_handle().window_id() {
            return panel;
        }
        if self.baseline.is_some() {
            if let Some(text) = self.pending_text.take() {
                self.input
                    .update(cx, |input, cx| input.set_value(text, window, cx));
            }
            if self.slider.is_none() {
                self.mount_slider(window, cx);
            }
            let enabled = self.can_focus();
            let frame = self
                .root
                .upgrade()
                .and_then(|r| r.read(cx).settings_editor.panel_jump());
            let jump = frame.as_ref().filter(|_| enabled);
            let section = settings_editor::MainSection::Stopwatch;
            if let Some(slider) = &self.slider {
                let state = &slider.state;
                let palette = appearance::current(cx).palette;
                let fill = appearance::to_hsla(palette.control_fill);
                let outline = appearance::to_hsla(palette.primary_text);
                let progress = gpui::relative(state.read(cx).percentage().end);
                let control = Slider::new(state)
                    .track_focus(&self.focus)
                    .accessibility_label("Precision")
                    .disabled(!enabled)
                    .w(px(150.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(
                        SliderTrack::new(state)
                            .disabled(!enabled)
                            .w_full()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .child(
                                SliderIndicator::new(state)
                                    .relative()
                                    .w_full()
                                    .h(px(8.))
                                    .bg(fill)
                                    .rounded(px(4.))
                                    .child(
                                        SliderThumb::new(state)
                                            .disabled(!enabled)
                                            .absolute()
                                            .left(progress)
                                            .top(px(-7.))
                                            .ml(px(-8.))
                                            .w(px(16.))
                                            .h(px(22.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(outline)
                                            .bg(fill),
                                    ),
                            ),
                    );
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Precision"))
                        .child(settings_editor::jump::field(
                            jump,
                            section,
                            1,
                            TargetKind::Slider,
                            self.focus.clone(),
                            control,
                            cx,
                        ))
                        .child(Label::new(self.precision.to_string())),
                );
            }
            let save_enabled = enabled && self.dirty(cx);
            panel = panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Refresh (s)"))
                        .child(
                            div().w(px(92.)).child(settings_editor::jump::field(
                                jump,
                                section,
                                2,
                                TargetKind::TextEntry,
                                self.input.focus_handle(cx),
                                Input::new(&self.input)
                                    .aria_label("Refresh (s)")
                                    .readonly(!enabled),
                                cx,
                            )),
                        ),
                )
                .child(settings_editor::jump::field(
                    jump.filter(|_| save_enabled),
                    section,
                    3,
                    TargetKind::Button,
                    self.save_focus.clone(),
                    Button::new("stopwatch-settings-save")
                        .label("Save Stopwatch Settings")
                        .track_focus(&self.save_focus)
                        .disabled(!save_enabled)
                        .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    cx,
                ));
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        } else if self.reading {
            panel = panel.child(Label::new("Reading Stopwatch Settings…"));
        }
        panel
    }
}
impl RootWindow {
    pub(super) fn open_settings_stopwatch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_stopwatch.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| StopwatchSettings::new(root, host, window, cx));
        self.settings_stopwatch = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        view.update(cx, |view, cx| {
            view.read(path, workers, permit, revision, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn settings_footer_stopwatch_validates_hidden_refresh_and_ignores_equivalent_formatting() {
        let baseline = Preferences::checked(2, 1.).unwrap();
        for invalid in ["", "6", "NaN", "not a number"] {
            assert!(Preferences::from_text(4, invalid).is_err());
        }
        assert!(baseline.changes(Preferences::from_text(2, " 1.00 ").unwrap()).is_empty());
        assert_eq!(baseline.changes(Preferences::from_text(4, "0").unwrap()).len(), 2);
    }

    #[::core::prelude::v1::test]
    fn stopwatch_bounds_allow_zero_and_reject_nonfinite_refresh() {
        assert!(Preferences::checked(0, 0.).is_ok());
        assert!(Preferences::checked(9, 5.).is_ok());
        assert!(Preferences::checked(10, 1.).is_err());
        for invalid in [f32::NAN, f32::INFINITY, -0.01, 5.01] {
            assert!(Preferences::checked(2, invalid).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn stopwatch_sparse_save_verifies_the_pair_and_preserves_concurrent_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let before = Preferences::load(&Settings::default()).unwrap();
        assert_eq!(
            before,
            Preferences {
                precision: 2,
                refresh: 1.
            }
        );
        let changes = before.changes(Preferences {
            precision: 0,
            ..before
        });
        assert_eq!(changes.len(), 1);
        std::fs::write(
            &path,
            br#"{"plugin_settings":{"stopwatch":{"precision":2,"refresh_rate":0.25,"opaque":7}}}"#,
        )
        .unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(settings_actions::ack_matches(&changes, &ack));
        let mut current = Settings::read_current(&path).unwrap();
        assert_eq!(
            verified_snapshot(&current, &changes).unwrap(),
            Preferences {
                precision: 0,
                refresh: 0.25
            }
        );
        assert_eq!(current.plugin_settings["stopwatch"]["opaque"], 7);
        current.plugin_settings.get_mut("stopwatch").unwrap()["precision"] = serde_json::json!(4);
        assert!(verified_snapshot(&current, &changes).is_err());
        current
            .plugin_settings
            .insert("stopwatch".into(), serde_json::json!({"precision":2}));
        assert!(Preferences::load(&current).is_err());
    }
}
