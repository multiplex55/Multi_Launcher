//! Dashboard preferences in the retained Settings editor.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Dashboard Settings to finish.";

const FIELDS: [(Field, &str); 3] = [
    (
        Field::DashboardEnabled,
        "Enable dashboard when query is empty",
    ),
    (
        Field::DashboardShowWhenEmpty,
        "Show dashboard when the search box is blank",
    ),
    (
        Field::ReduceDashboardWorkWhenUnfocused,
        "Reduce dashboard work when not focused",
    ),
];

fn field_index(field: Field) -> Option<usize> {
    FIELDS.iter().position(|(candidate, _)| *candidate == field)
}

fn values_from_settings(settings: &Settings) -> Option<[bool; 3]> {
    let mut values = [false; 3];
    for (index, (field, _)) in FIELDS.iter().enumerate() {
        let Value::Bool(value) = field.value(settings) else {
            return None;
        };
        values[index] = value;
    }
    Some(values)
}

fn changes(baseline: [bool; 3], draft: [bool; 3]) -> Vec<Change> {
    FIELDS
        .iter()
        .enumerate()
        .filter_map(|(index, (field, _))| {
            (baseline[index] != draft[index]).then_some(Change {
                field: *field,
                baseline: Value::Bool(baseline[index]),
                desired: Value::Bool(draft[index]),
            })
        })
        .collect()
}

fn acknowledgement_matches(changes: &[Change], ack: &ScopedSettingsAcknowledgement) -> bool {
    !changes.is_empty()
        && changes.len() == ack.values.len()
        && changes
            .iter()
            .zip(&ack.values)
            .all(|(change, (field, value))| change.field == *field && change.desired == *value)
}

// Merge only the acknowledged leaves into the live dashboard configuration.
fn merge_acknowledged(mut live: (bool, bool, bool), changes: &[Change]) -> (bool, bool, bool) {
    for change in changes {
        let Value::Bool(value) = change.desired else {
            continue;
        };
        match change.field {
            Field::DashboardEnabled => live.0 = value,
            Field::DashboardShowWhenEmpty => live.1 = value,
            Field::ReduceDashboardWorkWhenUnfocused => live.2 = value,
            _ => {}
        }
    }
    live
}

pub(super) struct DashboardSettingsView {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<[bool; 3]>,
    draft: Option<[bool; 3]>,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
    focus: [FocusHandle; 3],
}

impl DashboardSettingsView {
    fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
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
            focus: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .zip(self.draft)
            .is_some_and(|(baseline, draft)| baseline != draft)
    }

    pub(super) fn restart_draft(&self) -> Option<Vec<Change>> {
        self.baseline
            .zip(self.draft)
            .map(|(baseline, draft)| changes(baseline, draft))
            .filter(|changes| !changes.is_empty())
    }

    pub(super) fn can_focus(&self, field: Field) -> bool {
        self.mount.is_current()
            && !self.reading
            && self.draft.is_some()
            && field_index(field).is_some()
    }

    pub(super) fn focus_control(&self, field: Field, window: &mut Window, cx: &mut App) -> bool {
        if !self.can_focus(field) {
            return false;
        }
        let Some(index) = field_index(field) else {
            return false;
        };
        self.focus[index].focus(window, cx);
        true
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    fn read(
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
                        break Err("Dashboard Settings reader ended without a snapshot.".into());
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
                    ) && root.settings_path == path
                        && root
                            .settings_dashboard
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => match values_from_settings(&settings) {
                        Some(values) => {
                            view.baseline = Some(values);
                            view.draft = Some(values);
                        }
                        None => {
                            view.status = Some("Could not read Dashboard Settings values.".into())
                        }
                    },
                    Err(error) => {
                        view.status = Some(format!("Could not read Dashboard Settings: {error}"))
                    }
                }
                let _ = view.root.update(cx, |_, cx| cx.notify());
                cx.notify();
            });
        })
        .detach();
    }

    fn preview(&mut self, index: usize, value: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() || index >= FIELDS.len() {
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
                .settings_dashboard
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft[index] = value;
            self.status = None;
            cx.notify();
        }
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
            || state.restart_admission.is_fenced()
            || !state.settings_interaction_current(window, cx)
            || state
                .settings_dashboard
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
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
        self.read(path, workers, permit, revision, window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.mount.is_current()
            || !self.dirty()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
        {
            return;
        }
        let (Some(baseline), Some(desired)) = (self.baseline, self.draft) else {
            return;
        };
        let changes = changes(baseline, desired);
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
                .settings_dashboard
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
        let (receiver, token) =
            match workers.begin_scoped_preferences_save(path.clone(), changes.clone()) {
                Ok(result) => result,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.status = None;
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
            workers.acknowledge_boolean_preference_save(token.id());
            let accepted = result.as_ref().is_ok_and(|ack| acknowledgement_matches(&changes, ack));
            if accepted {
                let _ = root.update(cx, |root, cx| {
                    if root.settings_path == path {
                        let (enabled, show, reduce) = merge_acknowledged(root.dashboard_source.visibility(), &changes);
                        root.apply_dashboard_visibility(enabled, show, reduce, cx);
                    }
                });
            }
            let _ = weak.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id())
                { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_dashboard.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                match result {
                    Ok(_) if accepted => {
                        view.baseline = Some(desired);
                        view.status = Some("Dashboard Settings saved.".into());
                    }
                    Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                        view.status = Some("Dashboard Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into());
                    }
                    Err(error) => view.status = Some(format!("Could not save Dashboard Settings: {error}")),
                }
                let _ = view.root.update(cx, |_, cx| cx.notify());
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

impl Render for DashboardSettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = !self.busy() && self.mount.is_current() && self.draft.is_some();
        let mut panel = div().id("settings-dashboard").flex().flex_col().items_start().gap_2();
        for (index, (_, label)) in FIELDS.iter().enumerate() {
            let owner = cx.weak_entity();
            let checked = self.draft.is_some_and(|draft| draft[index]);
            panel = panel.child(
                Checkbox::new(("dashboard-setting", index))
                    .checked(checked)
                    .accessibility_label(*label)
                    .disabled(!enabled)
                    .track_focus(&self.focus[index])
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.preview(index, state == CheckboxState::Checked, window, cx)
                        });
                    })
                    .child(settings_editor::checkbox_content(label, checked, cx)),
            );
        }
        panel = panel.child(
            Button::new("dashboard-settings-save")
                .label("Save Dashboard Settings")
                .disabled(!enabled || !self.dirty())
                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
        );
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if !self.busy() && self.draft.is_none() && self.mount.is_current() {
            panel = panel.child(
                Button::new("dashboard-settings-retry-read")
                    .label("Retry reading Dashboard Settings")
                    .on_click(cx.listener(|view, _, window, cx| view.retry_read(window, cx))),
            );
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_dashboard.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| DashboardSettingsView::new(root, host, cx));
        self.settings_dashboard = Some(view.clone());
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
    use super::{
        Field, ScopedSettingsAcknowledgement, Value, acknowledgement_matches, changes, field_index,
        merge_acknowledged,
    };

    #[test]
    fn dashboard_changes_acknowledge_only_exact_dirty_fields() {
        let changes = changes([true, false, true], [false, false, false]);
        assert_eq!(changes.len(), 2);
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![
                (Field::DashboardEnabled, Value::Bool(false)),
                (Field::ReduceDashboardWorkWhenUnfocused, Value::Bool(false)),
            ],
            persisted: false,
        };
        assert!(acknowledgement_matches(&changes, &ack));
        ack.values.reverse();
        assert!(!acknowledgement_matches(&changes, &ack));
        ack.values.reverse();
        ack.values
            .push((Field::DashboardShowWhenEmpty, Value::Bool(false)));
        assert!(!acknowledgement_matches(&changes, &ack));
        assert!(!acknowledgement_matches(
            &[],
            &ScopedSettingsAcknowledgement {
                values: vec![],
                persisted: false
            }
        ));
    }

    #[test]
    fn dashboard_acknowledgement_preserves_untouched_live_values() {
        let changes = changes([true, false, true], [false, false, false]);
        assert_eq!(
            merge_acknowledged((true, true, true), &changes),
            (false, true, false)
        );
        assert_eq!(field_index(Field::DashboardShowWhenEmpty), Some(1));
        assert_eq!(field_index(Field::ShellOpenInWezTerm), None);
    }
}
