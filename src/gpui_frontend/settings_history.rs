//! Retained History preferences for both Settings hosts.
use super::*;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, SettingsBooleanSaveToken,
};
pub(super) const WAIT: &str = "Wait for History Settings to finish.";

const MIN_LIMIT: usize = 10;
const MAX_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Snapshot {
    limit: usize,
    plugin: Option<usize>,
}

impl Snapshot {
    fn from_value(value: Value) -> Result<Self, String> {
        match value {
            Value::HistoryLimit { limit, plugin } => Ok(Self { limit, plugin }),
            _ => Err("Unexpected History settings value.".into()),
        }
    }

    fn displayed(self) -> usize {
        self.plugin.unwrap_or(self.limit)
    }

    fn change(self, desired: usize) -> Option<Change> {
        (desired != self.displayed() && (MIN_LIMIT..=MAX_LIMIT).contains(&desired)).then_some(
            Change {
                field: Field::HistoryLimit,
                baseline: Value::HistoryLimit {
                    limit: self.limit,
                    plugin: self.plugin,
                },
                desired: Value::HistoryLimit {
                    limit: desired,
                    plugin: Some(desired),
                },
            },
        )
    }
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

struct LimitSlider {
    window: WindowId,
    state: Entity<SliderState>,
    _subscription: Subscription,
}

pub(super) struct HistorySettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<Snapshot>,
    draft: Option<usize>,
    retry_focus: FocusHandle,
    slider: Option<LimitSlider>,
    focus: FocusHandle,
    save_focus: FocusHandle,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
}

impl HistorySettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            slider: None,
            focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            retry_focus: cx.focus_handle(),
            reading: true,
            pending: None,
            status: None,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }
    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.busy() && self.baseline.is_some()
    }
    pub(super) fn retire(&mut self) {
        self.slider = None;
        self.owner.retire();
    }

    pub(super) fn dirty(&self) -> bool {
        self.restart_draft().is_some()
    }
    pub(super) fn restart_draft(&self) -> Option<(usize, usize)> {
        let baseline = self.baseline?.displayed();
        let draft = self.draft?;
        (draft != baseline).then_some((baseline, draft))
    }

    pub(super) fn owns_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
            || self.save_focus.is_focused(window)
            || self.retry_focus.is_focused(window)
    }

    pub(super) fn focus_control(&self, window: &mut Window, cx: &mut App) -> bool {
        if !self.can_focus() {
            return false;
        }
        self.focus.focus(window, cx);
        true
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
                    .settings_history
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
        self.status = None;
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
                .unwrap_or_else(|| Err("History Settings reader ended without a snapshot.".into()))
                .and_then(|settings| settings.history_limit_preferences())
                .and_then(Snapshot::from_value);
            let _ = weak.update(cx, |view, cx| {
                if !view.reading || !view.current(&receipt, &path, cx) {
                    return;
                }
                view.reading = false;
                view.clear_wait(cx);
                match result {
                    Ok(values) => {
                        view.baseline = Some(values);
                        view.draft = Some(values.displayed());
                        view.slider = None;
                        view.status = None;
                    }
                    Err(error) => view.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.draft.is_some()
            || !self.mount.is_current()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if !state.settings_editor.open
            || !state
                .settings_editor
                .section_expanded(settings_editor::MainSection::History)
            || state.restart_admission.is_fenced()
            || !state.settings_interaction_current(window, cx)
            || state
                .settings_history
                .as_ref()
                .is_none_or(|current| current.entity_id() != cx.entity_id())
        {
            return;
        }
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let path = state.settings_path.clone();
        let workers = state.settings_save_workers.clone();
        let revision = state
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        // Retry unmounts as soon as reading starts. Keep keyboard ownership in
        // this Settings host without moving focus on asynchronous completion.
        if self.retry_focus.is_focused(window) {
            state.settings_owner_focus_handle.clone().focus(window, cx);
        }
        self.read(path, workers, permit, revision, window, cx);
        cx.notify();
    }

    fn interactive(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.can_focus()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.settings_interaction_current(window, cx)
                    && root
                        .settings_history
                        .as_ref()
                        .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && root
                        .settings_editor
                        .section_expanded(settings_editor::MainSection::History)
            })
    }

    fn settle_save(
        &mut self,
        change: &Change,
        desired: usize,
        result: Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) {
        self.pending = None;
        self.clear_wait(cx);
        match result {
            Ok(ack) if settings_actions::ack_matches(std::slice::from_ref(change), &ack) => {
                self.baseline = Some(Snapshot { limit: desired, plugin: Some(desired) });
                self.status = Some("History Settings saved.".into());
                let _ = self.root.update(cx, |root, cx| {
                    root.external_launch_preferences.history_limit = desired;
                    root.screenshot_history_limit = desired;
                    cx.notify();
                });
            }
            Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                self.status = Some("Could not verify History Settings. Cancel Settings and restart Multi Launcher to reconcile the saved limit.".into());
            }
            Err(error) => self.status = Some(format!("Could not save History Settings: {error}")),
        }
        cx.notify();
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        let Some((_, desired)) = self.restart_draft() else { return Ok(None) };
        let change = self.baseline.and_then(|baseline| baseline.change(desired))
            .ok_or("History limit must be between 10 and 500.")?;
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_history.as_ref().is_none_or(|view| view.entity_id() != section) {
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
        Ok(Some(settings_footer::Participant {
            readback: None,
            changes: vec![change.clone()],
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.pending = Some(token.clone());
                    view.status = None;
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let state = root.read(cx);
                let view = current.read(cx);
                view.pending.as_ref().is_some_and(|token| token.id() == id)
                    && state.settings_path == path
                    && state.settings_history.as_ref().is_some_and(|owner| owner.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, _| {
                settle.update(cx, |view, cx| {
                    if view.attempt == attempt && view.pending.is_some() {
                        view.settle_save(&change, desired, result, cx);
                    }
                });
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(window, cx) {
            return;
        }
        let Some((baseline, desired)) = self.baseline.zip(self.draft) else {
            return;
        };
        let Some(change) = baseline.change(desired) else {
            return;
        };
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
            match workers.begin_scoped_preferences_save(path.clone(), vec![change.clone()]) {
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

        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = receive(receiver, cx).await.unwrap_or_else(|| {
                Err(ScopedSettingsError::CommittedUnverified("History writer closed without a receipt.".into()))
            });
            workers.acknowledge_boolean_preference_save(token.id());
            let _ = weak.update(cx, |view, cx| {
                if view.pending.as_ref().is_none_or(|pending| pending.id() != token.id())
                    || !view.current(&receipt, &path, cx) {
                    return;
                }
                view.settle_save(&change, desired, result, cx);
            });
        }).detach();
        cx.notify();
    }

    fn mount_slider(&mut self, limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|_| {
            SliderState::new()
                .min(MIN_LIMIT as f32)
                .max(MAX_LIMIT as f32)
                .step(1.)
                .default_value(limit.clamp(MIN_LIMIT, MAX_LIMIT) as f32)
        });
        let subscription = cx.subscribe_in(
            &state,
            window,
            |view, source, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                if view.slider.as_ref().is_none_or(|s| {
                    s.state != *source || s.window != window.window_handle().window_id()
                }) {
                    return;
                }
                let Some(draft) = view.draft else {
                    return;
                };
                if !(MIN_LIMIT as f32..=MAX_LIMIT as f32).contains(value)
                    || !view.interactive(window, cx)
                {
                    // The slider moves before emitting Change. Restore the retained
                    // draft without sending another user edit.
                    source.update(cx, |state, cx| {
                        state.set_value(draft.clamp(MIN_LIMIT, MAX_LIMIT) as f32, window, cx);
                    });
                    cx.notify();
                    return;
                }
                view.draft = Some(value.round() as usize);
                view.status = None;
                cx.notify();
            },
        );
        self.slider = Some(LimitSlider {
            window: window.window_handle().window_id(),
            state,
            _subscription: subscription,
        });
    }
}

impl Render for HistorySettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("settings-history").flex().flex_col().gap_2();
        if let Some(limit) = self.draft {
            if self
                .slider
                .as_ref()
                .is_none_or(|s| s.window != window.window_handle().window_id())
            {
                self.mount_slider(limit, window, cx);
            }
            let enabled = self.can_focus();
            let frame = self
                .root
                .upgrade()
                .and_then(|r| r.read(cx).settings_editor.panel_jump());
            let section = settings_editor::MainSection::History;
            let jump = frame.as_ref().filter(|_| enabled);
            if let Some(slider) = &self.slider {
                let state = &slider.state;
                let palette = appearance::current(cx).palette;
                let fill = appearance::to_hsla(palette.control_fill);
                let outline = appearance::to_hsla(if self.focus.is_focused(window) {
                    palette.focus
                } else {
                    palette.primary_text
                });
                let progress = gpui::relative(state.read(cx).percentage().end);
                let focus = self.focus.clone().tab_stop(enabled);
                let control = Slider::new(state)
                    .track_focus(&focus)
                    .accessibility_label("History limit")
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
                        .child(Label::new("History limit"))
                        .child(settings_editor::jump::field(
                            jump,
                            section,
                            1,
                            TargetKind::Slider,
                            focus,
                            control,
                            cx,
                        ))
                        .child(Label::new(limit.to_string())),
                );
            }
            let save_enabled = enabled && self.dirty();
            panel = panel.child(settings_editor::jump::field(
                jump.filter(|_| save_enabled),
                section,
                2,
                TargetKind::Button,
                self.save_focus.clone(),
                Button::new("history-settings-save")
                    .label("Save History Settings")
                    .track_focus(&self.save_focus)
                    .disabled(!save_enabled)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                cx,
            ));
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        } else if self.reading {
            panel = panel.child(Label::new("Reading History Settings…"));
        }
        if !self.busy() && self.draft.is_none() && self.mount.is_current() {
            let frame = self
                .root
                .upgrade()
                .and_then(|root| root.read(cx).settings_editor.panel_jump());
            panel = panel.child(settings_editor::jump::field(
                frame.as_ref(),
                settings_editor::MainSection::History,
                3,
                TargetKind::Button,
                self.retry_focus.clone(),
                Button::new("history-settings-retry-read")
                    .track_focus(&self.retry_focus)
                    .label("Retry reading History Settings")
                    .on_click(cx.listener(|view, _, window, cx| view.retry_read(window, cx))),
                cx,
            ));
        }
        panel
    }
}
impl RootWindow {
    pub(super) fn open_settings_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_history.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| HistorySettings::new(root, host, window, cx));
        self.settings_history = Some(view.clone());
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
    use super::{Field, Snapshot, Value, settings_actions};
    use multi_launcher::settings::ScopedSettingsAcknowledgement;

    #[::core::prelude::v1::test]
    fn history_slider_reads_the_stock_override_and_preserves_both_original_values() {
        let baseline = Value::HistoryLimit {
            limit: 40,
            plugin: Some(80),
        };
        let snapshot = Snapshot::from_value(baseline.clone()).unwrap();
        assert_eq!(snapshot.displayed(), 80);
        assert!(snapshot.change(80).is_none());
        assert!(snapshot.change(9).is_none());
        assert!(snapshot.change(501).is_none());
        for desired in [10, 500] {
            let change = snapshot.change(desired).unwrap();
            assert_eq!(change.field, Field::HistoryLimit);
            assert_eq!(change.baseline, baseline);
            assert_eq!(
                change.desired,
                Value::HistoryLimit {
                    limit: desired,
                    plugin: Some(desired)
                }
            );
        }
        let legacy = Snapshot::from_value(Value::HistoryLimit {
            limit: 20,
            plugin: None,
        })
        .unwrap();
        assert_eq!(legacy.displayed(), 20);
        assert!(legacy.change(20).is_none());
        assert!(Snapshot::from_value(Value::Bool(true)).is_err());
    }

    #[::core::prelude::v1::test]
    fn history_runtime_requires_an_acknowledgement_for_both_limits() {
        let snapshot = Snapshot {
            limit: 100,
            plugin: None,
        };
        let changes = [snapshot.change(11).unwrap()];
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(
                Field::HistoryLimit,
                Value::HistoryLimit {
                    limit: 11,
                    plugin: None,
                },
            )],
            persisted: true,
        };
        assert!(!settings_actions::ack_matches(&changes, &ack));
        ack.values[0].1 = Value::HistoryLimit {
            limit: 100,
            plugin: Some(11),
        };
        assert!(!settings_actions::ack_matches(&changes, &ack));
        ack.values[0].1 = changes[0].desired.clone();
        assert!(settings_actions::ack_matches(&changes, &ack));
        ack.persisted = false;
        assert!(settings_actions::ack_matches(&changes, &ack));
    }
}
