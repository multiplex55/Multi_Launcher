//! Inline Radial Settings mounted in the common Settings window.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::radial::model::TooltipScope;
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Values {
    enabled: bool,
    scope: TooltipScope,
    delay: u64,
    diagnostics: bool,
}
impl Values {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            enabled: settings.radial.enabled,
            scope: settings.radial.tooltip_scope,
            delay: settings.radial.tooltip_delay_ms,
            diagnostics: settings.radial.show_expected_layout_diagnostics,
        }
    }
    fn with_delay_text(mut self, text: &str, baseline: Self) -> Option<Self> {
        self.delay = text.trim().parse().ok()?;
        (self.delay <= multi_launcher::radial::settings::MAX_TOOLTIP_DELAY_MS
            || (!self.enabled && self.delay == baseline.delay))
            .then_some(self)
    }
    fn differs_from(self, baseline: Self, delay_text: &str) -> bool {
        self.scope != baseline.scope
            || self.diagnostics != baseline.diagnostics
            || delay_text.trim().parse::<u64>().ok() != Some(baseline.delay)
    }
    fn changes(self, desired: Self) -> Vec<Change> {
        [
            (
                Field::RadialTooltipScope,
                Value::TooltipScope(self.scope),
                Value::TooltipScope(desired.scope),
            ),
            (
                Field::RadialTooltipDelay,
                Value::Milliseconds(self.delay),
                Value::Milliseconds(desired.delay),
            ),
            (
                Field::RadialExpectedLayoutDiagnostics,
                Value::Bool(self.diagnostics),
                Value::Bool(desired.diagnostics),
            ),
        ]
        .into_iter()
        .filter(|(_, baseline, desired)| baseline != desired)
        .map(|(field, baseline, desired)| Change {
            field,
            baseline,
            desired,
        })
        .collect()
    }
}
pub(super) const WAIT: &str = "Wait for Radial Settings to finish.";

pub(super) struct RadialSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<Values>,
    draft: Option<Values>,
    reading: bool,
    unverified: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
    focus: [FocusHandle; 3],
    delay_input: Entity<InputState>,
    _delay_subscription: Subscription,
}

impl RadialSettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let delay_input = cx.new(|cx| InputState::new(window, cx).placeholder("0–5000"));
        let subscription = cx.subscribe(&delay_input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            reading: true,
            unverified: false,
            pending: None,
            status: None,
            focus: std::array::from_fn(|_| cx.focus_handle()),
            delay_input,
            _delay_subscription: subscription,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }

    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.reading
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.baseline
            .zip(self.draft)
            .is_some_and(|(baseline, draft)| {
                draft.differs_from(baseline, &self.delay_input.read(cx).value())
            })
    }

    pub(super) fn focus_control(
        &self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.can_focus() {
            return false;
        }
        let index = match target {
            settings_navigation::Target::RadialScope => 0,
            settings_navigation::Target::RadialDelay => 1,
            settings_navigation::Target::RadialDiagnostics => 2,
            _ => return false,
        };
        if index == 1 {
            self.delay_input.focus_handle(cx).focus(window, cx);
        } else {
            self.focus[index].focus(window, cx);
        }
        true
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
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
        let receiver = match workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                return;
            }
        };
        self.reading = true;
        self.status = None;
        let host_window = window.window_handle();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Radial Settings reader ended without a snapshot.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !view.reading
                {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    ) && root
                        .root_window
                        .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                        && root.settings_path == path
                        && root
                            .settings_radial
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let value = Values::from_settings(&settings);
                        view.baseline = Some(value);
                        view.draft = Some(value);
                        view.delay_input.update(cx, |input, cx| {
                            input.set_value(value.delay.to_string(), window, cx)
                        });
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Radial Settings: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(
        &mut self,
        update: impl FnOnce(&mut Values),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.unverified
            || !self.mount.is_current()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if !state.settings_interaction_current(window, cx)
            || state.restart_admission.is_fenced()
            || state
                .settings_radial
                .as_ref()
                .is_none_or(|current| current.entity_id() != cx.entity_id())
            || !state
                .settings_editor
                .section_expanded(settings_editor::MainSection::Radial)
        {
            return;
        }
        if let Some(draft) = &mut self.draft {
            update(draft);
        }
        self.status = None;
        cx.notify();
    }

    fn desired(&self, cx: &App) -> Option<Values> {
        self.draft?
            .with_delay_text(&self.delay_input.read(cx).value(), self.baseline?)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.unverified
            || !self.mount.is_current()
            || !self.dirty(cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let (Some(baseline), Some(desired)) = (self.baseline, self.desired(cx)) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_editor.open
            || state.restart_admission.is_fenced()
            || !window.is_window_active()
            || !state.settings_interaction_current(window, cx)
            || !state
                .settings_editor
                .shell_receipt()
                .is_some_and(|shell| state.settings_shell_host_current(&shell, window_id, cx))
            || state
                .settings_radial
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return;
        }
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window_id,
            cx,
        ) else {
            return;
        };
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
        let changes = baseline.changes(desired);
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
                Ok(value) => value,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.status = None;
        let expected = changes
            .iter()
            .map(|change| (change.field, change.desired.clone()))
            .collect::<Vec<_>>();
        let workers_done = workers.clone();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        let section = cx.entity_id();
        let host_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::CommittedUnverified("Settings writer ended without an acknowledgement.".into())),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            workers_done.acknowledge_boolean_preference_save(token.id());
            let Some(entity) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id()) { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_radial.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                match result {
                    Ok(ack) if ack.values == expected => {
                        view.baseline = Some(desired);
                        view.delay_input.update(cx, |input, cx| input.set_value(desired.delay.to_string(), window, cx));
                        view.status = Some("Radial Settings saved. Restart to apply changes.".into());

                    }
                    Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                        view.unverified = true;
                        view.status = Some("Radial Settings may have been written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into());
                    }
                    Err(error) => view.status = Some(format!("Could not save Radial Settings: {error}")),
                }
                cx.notify();
            });

        }).detach();
        cx.notify();
    }
}

impl Render for RadialSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled =
            !self.busy() && !self.unverified && self.mount.is_current() && self.draft.is_some();
        let mut panel = div().id("settings-radial").flex().flex_col().gap_2();
        if let Some(draft) = self.draft {
            panel = panel.child(Label::new("Full-label tooltip scope"));
            for (index, (scope, label)) in [
                (TooltipScope::Off, "Off"),
                (TooltipScope::TruncatedOnly, "Truncated labels only"),
                (TooltipScope::AllCells, "All cells"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut button = Button::new(("radial-tooltip-scope", index))
                    .small()
                    .label(if draft.scope == scope {
                        format!("✓ {label}")
                    } else {
                        label.to_owned()
                    })
                    .disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.preview(|draft| draft.scope = scope, window, cx)
                    }));
                if scope == draft.scope {
                    button = button.track_focus(&self.focus[0]);
                }
                panel = panel.child(button);
            }
            panel = panel.child(Label::new("Tooltip delay (ms)"))
                .child(Input::new(&self.delay_input).disabled(!enabled).aria_label("Tooltip delay (ms)"))
                .child(Label::new("Tooltip delay is independent of the launcher hold threshold and item dwell delay."));
            let owner = cx.weak_entity();
            panel = panel.child(
                Checkbox::new("radial-expected-diagnostics")
                    .checked(draft.diagnostics)
                    .disabled(!enabled)
                    .track_focus(&self.focus[2])
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.preview(
                                |draft| draft.diagnostics = state == CheckboxState::Checked,
                                window,
                                cx,
                            )
                        });
                    })
                    .child(Label::new("Show expected label-layout diagnostics")),
            );
        }
        panel = panel.child(
            Button::new("radial-settings-save")
                .label("Save Radial Settings")
                .disabled(!enabled || !self.dirty(cx) || self.desired(cx).is_none())
                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
        );
        if self.draft.is_some() && self.desired(cx).is_none() {
            panel = panel.child(Label::new("Enter a tooltip delay between 0 and 5000 ms."));
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_radial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_radial.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| RadialSettings::new(root, host, window, cx));
        self.settings_radial = Some(view.clone());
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
    fn delay_text_compares_semantically_and_preserves_disabled_legacy_values() {
        let baseline = Values {
            enabled: false,
            scope: TooltipScope::AllCells,
            delay: 7000,
            diagnostics: false,
        };
        assert!(!baseline.differs_from(baseline, " 07000 "));
        assert!(baseline.differs_from(baseline, "invalid"));
        let draft = Values {
            diagnostics: true,
            ..baseline
        };
        let desired = draft.with_delay_text("07000", baseline).unwrap();
        assert_eq!(desired.delay, 7000);
        assert_eq!(baseline.changes(desired).len(), 1);
        assert!(
            Values {
                enabled: true,
                ..draft
            }
            .with_delay_text("7000", baseline)
            .is_none()
        );
        assert!(draft.with_delay_text("7001", baseline).is_none());
        let normal = Values {
            enabled: true,
            delay: 300,
            ..baseline
        };
        assert!(!normal.differs_from(normal, "00300"));
        assert!(normal.with_delay_text("5000", normal).is_some());
        assert!(normal.with_delay_text("5001", normal).is_none());
    }
}
