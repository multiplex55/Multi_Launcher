//! Inline Shell Settings mounted in the common Settings window.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Shell Settings to finish.";

pub(super) struct ShellSettings {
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
    retry_focus: FocusHandle,
}

impl ShellSettings {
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
            retry_focus: cx.focus_handle(),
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
            || self.retry_focus.is_focused(window)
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
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Shell Settings reader ended without a snapshot.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            // A retained read can settle after the issuing popup has closed.
            let _ = weak.update(cx, |view, cx| {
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
                    )
                        && root.settings_path == path
                        && root
                            .settings_shell
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let Value::Bool(value) = Field::ShellOpenInWezTerm.value(&settings)
                        else {
                            unreachable!()
                        };
                        view.baseline = Some(value);
                        view.draft = Some(value);
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Shell Settings: {error}"))
                    }
                }
                let _ = view.root.update(cx, |_, cx| cx.notify());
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
                    .settings_shell
                    .as_ref()
                    .is_none_or(|current| current.entity_id() != section)
            {
                return;
            }
            self.draft = Some(value);
            self.status = None;
            cx.notify();
        });
    }

    fn retry_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.draft.is_some() || !self.mount.is_current()
            || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if !state.settings_editor.open
            || state.restart_admission.is_fenced()
            || !state.settings_interaction_current(window, cx)
            || state
                .settings_shell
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
        let revision = state.root_visibility.request_revision.load(Ordering::Acquire);
        // Retry unmounts as soon as reading starts. Keep keyboard ownership in
        // this Settings host without moving focus on asynchronous completion.
        if self.retry_focus.is_focused(window) {
            state.settings_owner_focus_handle.clone().focus(window, cx);
        }
        self.read(path, workers, permit, revision, window, cx);
        cx.notify();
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
                .settings_shell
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
        let change = Change {
            field: Field::ShellOpenInWezTerm,
            baseline: Value::Bool(baseline),
            desired: Value::Bool(desired),
        };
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
            let mut saved = false;
            let _ = weak.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id()) { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_shell.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                match result {
                    Ok(ack) if acknowledgement_matches(desired, &ack) => {
                        view.baseline = Some(desired);
                        view.status = Some("Shell Settings saved.".into());
                        saved = true;
                    }
                    Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => view.status = Some("Shell Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into()),
                    Err(error) => view.status = Some(format!("Could not save Shell Settings: {error}")),
                }
                let _ = view.root.update(cx, |_, cx| cx.notify());
                cx.notify();
            });
            if saved { apply_shell_setting(desired); }
        }).detach();
        cx.notify();
    }
}

fn acknowledgement_matches(expected: bool, actual: &ScopedSettingsAcknowledgement) -> bool {
    actual.values.as_slice() == [(Field::ShellOpenInWezTerm, Value::Bool(expected))]
}

impl Render for ShellSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.can_focus();
        let save_enabled = enabled && self.dirty();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = settings_editor::MainSection::Shell;
        let ring = appearance::to_hsla(appearance::current(cx).palette.focus);
        let checked = self.draft.unwrap_or(false);
        let owner = cx.weak_entity();
        let mut panel = div()
            .id("settings-shell")
            .flex()
            .flex_col()
            .gap_2()
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| enabled), section, 1, TargetKind::Checkbox, self.focus.clone(),
                Checkbox::new("shell-open-in-wezterm")
                    .accessibility_label("Open shell commands in WezTerm")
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
                    .child(settings_editor::checkbox_content("Open shell commands in WezTerm", checked, cx)),
                cx,
            ))
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| save_enabled), section, 2, TargetKind::Button, self.save_focus.clone(),
                Button::new("shell-settings-save")
                    .track_focus(&self.save_focus)
                    .label("Save Shell Settings")
                    .disabled(!save_enabled)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                cx,
            ));
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if !self.busy() && self.draft.is_none() && self.mount.is_current() {
            panel = panel.child(settings_editor::jump::field(
                frame.as_ref(), section, 3, TargetKind::Button, self.retry_focus.clone(),
                Button::new("shell-settings-retry-read")
                    .track_focus(&self.retry_focus)
                    .label("Retry reading Shell Settings")
                    .on_click(cx.listener(|view, _, window, cx| view.retry_read(window, cx))),
                cx,
            ));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_shell.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| ShellSettings::new(root, host, window, cx));
        self.settings_shell = Some(view.clone());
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

fn apply_shell_setting(open_in_wezterm: bool) {
    use multi_launcher::plugin::Plugin;
    let mut plugin = multi_launcher::plugins::shell::ShellPlugin;
    plugin.apply_settings(&serde_json::json!({"open_in_wezterm": open_in_wezterm}));
}
#[cfg(test)]
mod tests {
    use super::{acknowledgement_matches, apply_shell_setting, Field, ScopedSettingsAcknowledgement, Value};

    #[test]
    fn shell_acknowledgement_requires_the_exact_leaf_and_value() {
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::ShellOpenInWezTerm, Value::Bool(true))],
            persisted: true,
        };
        assert!(acknowledgement_matches(true, &ack));
        assert!(!acknowledgement_matches(false, &ack));
        // The store can verify an already matching value without writing again.
        ack.persisted = false;
        assert!(acknowledgement_matches(true, &ack));
        ack.values.push((Field::CalculatorSaveOnEnter, Value::Bool(true)));
        assert!(!acknowledgement_matches(true, &ack));
        ack.values = vec![(Field::CalculatorSaveOnEnter, Value::Bool(true))];
        assert!(!acknowledgement_matches(true, &ack));
    }

    #[test]
    fn shell_live_apply_updates_the_existing_plugin_preference() {
        let previous = multi_launcher::plugins::shell::use_wezterm();
        apply_shell_setting(true);
        let enabled = multi_launcher::plugins::shell::use_wezterm();
        apply_shell_setting(false);
        let disabled = multi_launcher::plugins::shell::use_wezterm();
        apply_shell_setting(previous);
        assert!(enabled);
        assert!(!disabled);
    }
}
