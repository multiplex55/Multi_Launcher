//! Inline Calculator Settings mounted in the common Settings window.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Calculator Settings to finish.";

pub(super) struct CalculatorSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<bool>,
    draft: Option<bool>,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
    focus: FocusHandle,
    save_focus: FocusHandle,
}

impl CalculatorSettings {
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
            reading: true,
            pending: None,
            status: None,
            focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }

    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current() && !self.busy() && self.draft.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .zip(self.draft)
            .is_some_and(|(baseline, draft)| baseline != draft)
    }

    pub(super) fn restart_draft(&self) -> Option<(bool, bool)> {
        self.dirty()
            .then(|| self.baseline.zip(self.draft))
            .flatten()
    }

    pub(super) fn owns_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || self.save_focus.is_focused(window)
    }

    pub(super) fn focus_control(&self, window: &mut Window, cx: &mut App) -> bool {
        if !self.can_focus() {
            return false;
        }
        self.focus.focus(window, cx);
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
                        break Err("Calculator Settings reader ended without a snapshot.".into());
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
                            .settings_calculator
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let Value::Bool(value) = Field::CalculatorSaveOnEnter.value(&settings)
                        else {
                            unreachable!()
                        };
                        view.baseline = Some(value);
                        view.draft = Some(value);
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Calculator Settings: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(&mut self, value: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let section = cx.entity_id();
        let _ = root.update(cx, |root, cx| {
            if !root.settings_editor.open
                || root.restart_admission.is_fenced()
                || !root.settings_interaction_current(window, cx)
                || root
                    .settings_calculator
                    .as_ref()
                    .is_none_or(|current| current.entity_id() != section)
            {
                return;
            }
            self.draft = Some(value);
            root.apply_calculator_preview(value, cx);
            self.status = None;
            cx.notify();
        });
    }

    fn accept_save(
        &mut self,
        desired: bool,
        result: Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut saved = false;
        match result {
            Ok(ack) if acknowledgement_matches(desired, &ack) => {
                self.baseline = Some(desired);
                self.status = Some("Calculator Settings saved.".into());
                saved = true;
            }
            Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => self.status = Some("Calculator Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into()),
            Err(error) => self.status = Some(format!("Could not save Calculator Settings: {error}")),
        }
        cx.notify();
        saved
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        let Some((baseline, desired)) = self.restart_draft() else {
            return Ok(None);
        };
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_calculator.as_ref().is_none_or(|view| view.entity_id() != section) {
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
        Ok(Some(settings_footer::Participant {
            changes: vec![change(baseline, desired)],
            readback: None,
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
                    && state.settings_calculator.as_ref().is_some_and(|view| view.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, _| {
                let saved = settle.update(cx, |view, cx| {
                    if view.attempt != attempt || view.pending.take().is_none() {
                        return false;
                    }
                    view.accept_save(desired, result, cx)
                });
                if saved {
                    root.update(cx, |root, cx| root.apply_calculator_preview(desired, cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() || !self.dirty() || window.has_active_dialog(cx)
        {
            return;
        }
        let (Some(baseline), Some(desired)) = (self.baseline, self.draft) else {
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
                .settings_calculator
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
        let change = change(baseline, desired);
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), vec![change]) {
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
                    Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::Store("Settings writer ended without an acknowledgement.".into())),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                }
            };
            workers_done.acknowledge_boolean_preference_save(token.id());
            let Some(entity) = weak.upgrade() else { return; };
            let mut saved = false;
            let _ = update_kit_window_content(host_window, &entity, cx, |view, _, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id()) { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_calculator.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                saved = view.accept_save(desired, result, cx);
            });
            if saved {
                if let Some(root) = root.upgrade() {
                    let _ = root.update(cx, |root, cx| {
                        root.apply_calculator_preview(desired, cx);
                    });
                }
            }
        }).detach();
        cx.notify();
    }
}

fn change(baseline: bool, desired: bool) -> Change {
    Change {
        field: Field::CalculatorSaveOnEnter,
        baseline: Value::Bool(baseline),
        desired: Value::Bool(desired),
    }
}

fn acknowledgement_matches(expected: bool, actual: &ScopedSettingsAcknowledgement) -> bool {
    actual.values.as_slice() == [(Field::CalculatorSaveOnEnter, Value::Bool(expected))]
}

#[cfg(test)]
mod tests {
    use super::{Field, ScopedSettingsAcknowledgement, Value, acknowledgement_matches, change};

    #[test]
    fn settings_footer_calculator_requires_only_the_requested_leaf() {
        let edit = change(false, true);
        assert_eq!(edit.baseline, Value::Bool(false));
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(edit.field, edit.desired)],
            persisted: false,
        };
        assert!(acknowledgement_matches(true, &ack));
        assert!(!acknowledgement_matches(false, &ack));
        ack.values.push((Field::ShellOpenInWezTerm, Value::Bool(true)));
        assert!(!acknowledgement_matches(true, &ack));
    }
}

impl Render for CalculatorSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.can_focus();
        let save_enabled = enabled && self.dirty();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = settings_editor::MainSection::Calculator;
        let ring = appearance::to_hsla(appearance::current(cx).palette.focus);
        let checked = self.draft.unwrap_or(false);
        let owner = cx.weak_entity();
        let mut panel = div()
            .id("settings-calculator")
            .flex()
            .flex_col()
            .gap_2()
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| enabled), section, 1, TargetKind::Checkbox, self.focus.clone(),
                Checkbox::new("calculator-save-on-enter")
                    .accessibility_label("Save on Enter")
                    .checked(checked)
                    .disabled(!enabled)
                    .track_focus(&self.focus)
                    .border_1()
                    .rounded(px(3.0))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |style| style.border_color(ring))
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.preview(state == CheckboxState::Checked, window, cx);
                        });
                    })
                    .child(settings_editor::checkbox_content("Save on Enter", checked, cx)),
                cx,
            ))
            .child(Label::new(
                "Record an inline calculation in Calculator history when Enter runs it.",
            ))
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| save_enabled), section, 2, TargetKind::Button, self.save_focus.clone(),
                Button::new("calculator-settings-save")
                    .track_focus(&self.save_focus)
                    .label("Save Calculator Settings")
                    .disabled(!save_enabled)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                cx,
            ));
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_calculator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_calculator.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| CalculatorSettings::new(root, host, window, cx));
        self.settings_calculator = Some(view.clone());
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

    pub(super) fn apply_calculator_preview(&mut self, save_on_enter: bool, cx: &mut Context<Self>) {
        if self.search_catalog.calculator_settings.as_ref().and_then(|value| value.get("save_on_enter")).and_then(serde_json::Value::as_bool).unwrap_or(false) != save_on_enter {
            // A dashboard result can outlive a preview and its rollback. Revoke
            // its pending history and copy permissions even if the mode returns.
            self.favorite_effect_settings_epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.radial_runtime.invalidate_query_configuration();
        }
        self.search_catalog.calculator_settings =
            Some(serde_json::json!({"save_on_enter":save_on_enter}));
        self.search_catalog
            .providers
            .apply_calculator_save_on_enter(save_on_enter);
        let query = self.query.read(cx).value().to_string();
        if calculator_search::eligible_query(&query) {
            // Replacing the current result generation also fences any in-flight
            // Calculator result carrying the previous Save on Enter mode.
            self.refresh_launcher_results(query, cx);
        }
        cx.notify();
    }
}
