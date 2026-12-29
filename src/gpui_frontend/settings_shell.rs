//! The retained single-checkbox editor shared by Shell and MkMacro.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Shell Settings to finish.";

pub(super) trait BooleanPreference: Sized + 'static {
    const SECTION: settings_editor::MainSection;
    const FIELD: Field;
    const TITLE: &'static str;
    const LABEL: &'static str;
    const PANEL_ID: &'static str;
    const CONTROL_ID: &'static str;
    const SAVE_ID: &'static str;
    const RETRY_ID: &'static str;
    const WAIT: &'static str;
    const HELP: Option<&'static str> = None;

    fn owner(root: &RootWindow) -> Option<&Entity<BooleanSettings<Self>>>;
    fn read(settings: &multi_launcher::settings::Settings) -> Result<bool, String>;
    fn apply(root: &mut RootWindow, enabled: bool, cx: &mut Context<RootWindow>);
}

pub(super) struct Shell;
pub(super) type ShellSettings = BooleanSettings<Shell>;

impl BooleanPreference for Shell {
    const SECTION: settings_editor::MainSection = settings_editor::MainSection::Shell;
    const FIELD: Field = Field::ShellOpenInWezTerm;
    const TITLE: &'static str = "Shell Settings";
    const LABEL: &'static str = "Open shell commands in WezTerm";
    const PANEL_ID: &'static str = "settings-shell";
    const CONTROL_ID: &'static str = "shell-open-in-wezterm";
    const SAVE_ID: &'static str = "shell-settings-save";
    const RETRY_ID: &'static str = "shell-settings-retry-read";
    const WAIT: &'static str = self::WAIT;

    fn owner(root: &RootWindow) -> Option<&Entity<ShellSettings>> {
        root.settings_shell.as_ref()
    }

    fn read(settings: &multi_launcher::settings::Settings) -> Result<bool, String> {
        match Self::FIELD.value(settings) {
            Value::Bool(value) => Ok(value),
            _ => Err("Unexpected Shell preference type.".into()),
        }
    }

    fn apply(_: &mut RootWindow, enabled: bool, _: &mut Context<RootWindow>) {
        apply_shell_setting(enabled);
    }
}

pub(super) struct BooleanSettings<P> {
    preference: std::marker::PhantomData<P>,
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

impl<P: BooleanPreference> BooleanSettings<P> {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        Self {
            preference: std::marker::PhantomData,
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

    fn installed(root: &RootWindow, section: gpui::EntityId) -> bool {
        P::owner(root).is_some_and(|current| current.entity_id() == section)
    }

    fn settle_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(P::WAIT) {
                root.restart_status = None;
            }
            if root.settings_editor.status.as_deref() == Some(P::WAIT) {
                root.settings_editor.status = None;
            }
            cx.notify();
        });
    }

    pub(super) fn acknowledgement_matches(expected: bool, actual: &ScopedSettingsAcknowledgement) -> bool {
        actual.values.as_slice() == [(P::FIELD, Value::Bool(expected))]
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
                        break Err(format!("{} reader ended without a snapshot.", P::TITLE));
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
                        && Self::installed(root, cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result.and_then(|settings| P::read(&settings)) {
                    Ok(value) => {
                        view.baseline = Some(value);
                        view.draft = Some(value);
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read {}: {error}", P::TITLE))
                    }
                }
                view.settle_wait(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(&mut self, value: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_focus() || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt() {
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
                || !root.settings_editor.section_expanded(P::SECTION)
                || !Self::installed(root, section)
            {
                return;
            }
            self.draft = Some(value);
            self.status = None;
            cx.notify();
        });
        cx.notify();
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
            || !window.is_window_active()
            || !state.settings_editor.section_expanded(P::SECTION)
            || !Self::installed(state, cx.entity_id())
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
        if self.busy() || !self.mount.is_current() || !self.dirty() || window.has_active_dialog(cx) || window.has_active_prompt()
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
            || !state.settings_editor.section_expanded(P::SECTION)
            || !Self::installed(state, cx.entity_id())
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
            field: P::FIELD,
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
                        && root.settings_path == path && Self::installed(root, section)
                });
                if !valid { return; }
                match result {
                    Ok(ack) if Self::acknowledgement_matches(desired, &ack) => {
                        view.baseline = Some(desired);
                        view.status = Some(format!("{} saved.", P::TITLE));
                        saved = true;
                    }
                    Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => view.status = Some(format!("{} were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.", P::TITLE)),
                    Err(error) => view.status = Some(format!("Could not save {}: {error}", P::TITLE)),
                }
                view.settle_wait(cx);
                cx.notify();
            });
            // Release the section borrow before publishing to Search.
            if saved {
                let _ = root.update(cx, |root, cx| {
                    if Self::installed(root, section) {
                        P::apply(root, desired, cx);
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }
}

impl<P: BooleanPreference> Render for BooleanSettings<P> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.can_focus();
        let save_enabled = enabled && self.dirty();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = P::SECTION;
        let ring = appearance::to_hsla(appearance::current(cx).palette.focus);
        let checked = self.draft.unwrap_or(false);
        let owner = cx.weak_entity();
        let mut panel = div()
            .id(P::PANEL_ID)
            .flex()
            .flex_col()
            .gap_2()
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| enabled), section, 1, TargetKind::Checkbox, self.focus.clone(),
                Checkbox::new(P::CONTROL_ID)
                    .accessibility_label(P::LABEL)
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
                    .child(settings_editor::checkbox_content(P::LABEL, checked, cx)),
                cx,
            ))
            .when_some(P::HELP, |panel, help| panel.child(Label::new(help).whitespace_normal()))
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| save_enabled), section, 2, TargetKind::Button, self.save_focus.clone(),
                Button::new(P::SAVE_ID)
                    .track_focus(&self.save_focus)
                    .label(format!("Save {}", P::TITLE))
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
                Button::new(P::RETRY_ID)
                    .track_focus(&self.retry_focus)
                    .label(format!("Retry reading {}", P::TITLE))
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
    use super::{ShellSettings, apply_shell_setting, Field, ScopedSettingsAcknowledgement, Value};

    #[test]
    fn shell_acknowledgement_requires_the_exact_leaf_and_value() {
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::ShellOpenInWezTerm, Value::Bool(true))],
            persisted: true,
        };
        assert!(ShellSettings::acknowledgement_matches(true, &ack));
        assert!(!ShellSettings::acknowledgement_matches(false, &ack));
        // The store can verify an already matching value without writing again.
        ack.persisted = false;
        assert!(ShellSettings::acknowledgement_matches(true, &ack));
        ack.values.push((Field::CalculatorSaveOnEnter, Value::Bool(true)));
        assert!(!ShellSettings::acknowledgement_matches(true, &ack));
        ack.values = vec![(Field::CalculatorSaveOnEnter, Value::Bool(true))];
        assert!(!ShellSettings::acknowledgement_matches(true, &ack));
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
