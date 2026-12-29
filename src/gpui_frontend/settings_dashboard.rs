//! Dashboard preferences in the retained Settings editor.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use settings_editor::{MainSection, jump};
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Dashboard Settings to finish.";

const FIELDS: [(Field, &str); 4] = [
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
    (
        Field::ShowDashboardDiagnostics,
        "Show dashboard diagnostics (dev)",
    ),
];

fn field_index(field: Field) -> Option<usize> {
    FIELDS.iter().position(|(candidate, _)| *candidate == field)
}

fn values_from_settings(settings: &Settings) -> Option<[bool; 4]> {
    let mut values = [false; 4];
    for (index, (field, _)) in FIELDS.iter().enumerate() {
        let Value::Bool(value) = field.value(settings) else {
            return None;
        };
        values[index] = value;
    }
    Some(values)
}

fn changes(baseline: [bool; 4], draft: [bool; 4]) -> Vec<Change> {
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

fn text_change(field: Field, baseline: &Option<String>, text: &str) -> Option<Change> {
    if text == baseline.as_deref().unwrap_or("") {
        return None;
    }
    let desired = (!text.trim().is_empty()).then(|| text.to_owned());
    (desired != *baseline).then(|| Change {
        field,
        baseline: Value::OptionalText(baseline.clone()),
        desired: Value::OptionalText(desired),
    })
}

fn location_change(baseline: &Option<String>, text: &str) -> Option<Change> {
    text_change(Field::DashboardDefaultLocation, baseline, text)
}

fn path_change(baseline: &Option<String>, text: &str) -> Option<Change> {
    if text == baseline.as_deref().unwrap_or("dashboard.json") {
        return None;
    }
    text_change(Field::DashboardConfigPath, baseline, text)
}

fn dashboard_diagnostics_available(debug_logging: bool) -> bool {
    debug_logging || cfg!(debug_assertions)
}

fn acknowledgement_matches(changes: &[Change], ack: &ScopedSettingsAcknowledgement) -> bool {
    !changes.is_empty()
        && changes.len() == ack.values.len()
        && changes
            .iter()
            .zip(&ack.values)
            .all(|(change, (field, value))| change.field == *field && change.desired == *value)
}

// An explicit clear and an untouched setting have different runtime effects.
fn changed_text(changes: &[Change], field: Field) -> Option<Option<String>> {
    changes.iter().find_map(|change| match &change.desired {
        Value::OptionalText(value) if change.field == field => Some(value.clone()),
        _ => None,
    })
}

fn reserve_path(
    root: &RootWindow,
    changes: &[Change],
    cx: &App,
) -> Result<Option<dashboard_editor::PathChange>, String> {
    if !changes.iter().any(|change| change.field == Field::DashboardConfigPath) {
        return Ok(None);
    }
    root.reserve_dashboard_path_change(cx).map(Some).ok_or_else(||
        "Close the Dashboard editor and wait for its operations before changing the config path.".into()
    )
}

fn apply_acknowledged(
    root: &mut RootWindow,
    changes: &[Change],
    resolved_path: Option<std::path::PathBuf>,
    cx: &mut Context<RootWindow>,
) {
    let (enabled, show, reduce) = merge_acknowledged(root.dashboard_source.visibility(), changes);
    let location = changed_text(changes, Field::DashboardDefaultLocation)
        .unwrap_or_else(|| root.dashboard_source.default_location());
    if let Some(value) = changes.iter().find_map(|change| match (&change.field, &change.desired) {
        (Field::ShowDashboardDiagnostics, Value::Bool(value)) => Some(*value),
        _ => None,
    }) {
        root.show_dashboard_diagnostics = value;
        cx.notify();
    }
    root.apply_dashboard_preferences(enabled, show, reduce, location, resolved_path, cx);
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
    baseline: Option<[bool; 4]>,
    draft: Option<[bool; 4]>,
    diagnostics_available: bool,
    baseline_path: Option<String>,
    path_text: String,
    path_input: Entity<InputState>,
    pending_path_text: Option<String>,
    _path_subscription: Subscription,
    baseline_location: Option<String>,
    location_text: String,
    location_input: Entity<InputState>,
    pending_location_text: Option<String>,
    _location_subscription: Subscription,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
    focus: [FocusHandle; 4],
    save_focus: FocusHandle,
    retry_focus: FocusHandle,
}

impl DashboardSettingsView {
    fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let path_input = cx.new(|cx| InputState::new(window, cx));
        let path_subscription = Self::subscribe_path(&path_input, cx);
        let location_input = cx.new(|cx| InputState::new(window, cx));
        let location_subscription = Self::subscribe_location(&location_input, cx);
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            baseline: None,
            draft: None,
            diagnostics_available: cfg!(debug_assertions),
            baseline_path: None,
            path_text: String::new(),
            path_input,
            pending_path_text: None,
            _path_subscription: path_subscription,
            baseline_location: None,
            location_text: String::new(),
            location_input,
            pending_location_text: None,
            _location_subscription: location_subscription,
            reading: true,
            pending: None,
            status: None,
            focus: std::array::from_fn(|_| cx.focus_handle()),
            save_focus: cx.focus_handle(),
            retry_focus: cx.focus_handle(),
        }
    }

    fn subscribe_path(input: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(input, |view: &mut Self, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) || view.busy() || !view.mount.is_current()
                || view.path_input.entity_id() != input.entity_id() || view.draft.is_none()
            {
                return;
            }
            view.path_text = input.read(cx).value().to_string();
            view.status = None;
            cx.notify();
        })
    }

    fn subscribe_location(input: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(input, |view: &mut Self, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) || view.busy() || !view.mount.is_current()
                || view.location_input.entity_id() != input.entity_id() || view.draft.is_none()
            {
                return;
            }
            view.location_text = input.read(cx).value().to_string();
            view.status = None;
            cx.notify();
        })
    }

    pub(super) fn native_transfer_controls(&self, cx: &App) -> [settings_host::InputControl; 2] {
        [
            (&self.path_input, settings_host::InputSlot::DashboardPath),
            (&self.location_input, settings_host::InputSlot::DashboardLocation),
        ].map(|(input, slot)| settings_host::InputControl {
            slot,
            input: input.clone(),
            readonly: input.read(cx).presentation().is_readonly(),
        })
    }

    pub(super) fn stage_native_transfer_controls(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [settings_host::InputControl; 2] {
        self.native_transfer_controls(cx).map(|control| {
            let value = control.input.read(cx).value().to_string();
            let input = cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(value, window, cx);
                input.set_readonly(true, cx);
                input
            });
            settings_host::InputControl { input, ..control }
        })
    }

    pub(super) fn install_native_transfer_controls(
        &mut self,
        inputs: &[settings_host::InputControl],
        cx: &mut Context<Self>,
    ) {
        let [path, location] = inputs else { return; };
        if path.slot != settings_host::InputSlot::DashboardPath
            || location.slot != settings_host::InputSlot::DashboardLocation
        {
            return;
        }
        self.path_input = path.input.clone();
        self._path_subscription = Self::subscribe_path(&self.path_input, cx);
        self.location_input = location.input.clone();
        self._location_subscription = Self::subscribe_location(&self.location_input, cx);
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .zip(self.draft)
            .is_some_and(|(baseline, draft)| baseline != draft)
            || (self.draft.is_some() && (
                path_change(&self.baseline_path, &self.path_text).is_some()
                || location_change(&self.baseline_location, &self.location_text).is_some()
            ))
    }

    pub(super) fn restart_draft(&self) -> Option<Vec<Change>> {
        let mut changes = self.baseline
            .zip(self.draft)
            .map(|(baseline, draft)| changes(baseline, draft))
            ?;
        changes.extend(path_change(&self.baseline_path, &self.path_text));
        changes.extend(location_change(&self.baseline_location, &self.location_text));
        (!changes.is_empty()).then_some(changes)
    }

    pub(super) fn can_focus(&self, field: Field) -> bool {
        self.mount.is_current()
            && !self.reading
            && self.draft.is_some()
            && (field_index(field).is_some_and(|index| index != 3 || self.diagnostics_available)
                || matches!(field, Field::DashboardConfigPath | Field::DashboardDefaultLocation))
    }

    pub(super) fn focus_control(&self, field: Field, window: &mut Window, cx: &mut App) -> bool {
        if !self.can_focus(field) {
            return false;
        }
        if matches!(field, Field::DashboardConfigPath | Field::DashboardDefaultLocation) {
            let input = if field == Field::DashboardConfigPath { &self.path_input } else { &self.location_input };
            input.read(cx).focus_handle(cx).focus(window, cx);
            return true;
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
                    Ok(settings) => match (
                        values_from_settings(&settings),
                        Field::DashboardConfigPath.value(&settings),
                        Field::DashboardDefaultLocation.value(&settings),
                    ) {
                        (Some(values), Value::OptionalText(path), Value::OptionalText(location)) => {
                            view.baseline = Some(values);
                            view.draft = Some(values);
                            view.diagnostics_available = dashboard_diagnostics_available(settings.debug_logging);
                            view.baseline_path = path.clone();
                            view.path_text = path.unwrap_or_else(|| "dashboard.json".into());
                            view.pending_path_text = Some(view.path_text.clone());
                            view.baseline_location = location.clone();
                            view.location_text = location.unwrap_or_default();
                            view.pending_location_text = Some(view.location_text.clone());
                        }
                        _ => {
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
        if self.busy() || !self.mount.is_current() || index >= FIELDS.len()
            || (index == 3 && !self.diagnostics_available)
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
        if self.retry_focus.is_focused(window) {
            state.settings_owner_focus_handle.clone().focus(window, cx);
        }
        self.read(path, workers, permit, revision, window, cx);
        cx.notify();
    }

    fn accept_save(
        &mut self,
        desired: [bool; 4],
        changes: &[Change],
        result: Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut saved = false;
        match result {
            Ok(ack) if acknowledgement_matches(changes, &ack) => {
                self.baseline = Some(desired);
                if let Some(path) = changed_text(changes, Field::DashboardConfigPath) {
                    self.baseline_path = path;
                }
                if let Some(location) = changed_text(changes, Field::DashboardDefaultLocation) {
                    self.baseline_location = location;
                }
                self.status = Some("Dashboard Settings saved.".into());
                saved = true;
            }
            Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                self.status = Some("Dashboard Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into());
            }
            Err(error) => self.status = Some(format!("Could not save Dashboard Settings: {error}")),
        }
        let _ = self.root.update(cx, |_, cx| cx.notify());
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
        let (Some(desired), Some(changes)) = (self.draft, self.restart_draft()) else {
            return Ok(None);
        };
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_dashboard.as_ref().is_none_or(|view| view.entity_id() != section) {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            section, self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(WAIT)?;
        let path_guard = reserve_path(state, &changes, cx)?;
        let path = state.settings_path.clone();
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let owner = root.clone();
        Ok(Some(settings_footer::Participant {
            changes: changes.clone(),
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
                    && state.settings_dashboard.as_ref().is_some_and(|view| view.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, resolved_path| {
                // Retain the reservation through both path resolution and watcher replacement.
                let _path_guard = path_guard;
                let saved = settle.update(cx, |view, cx| {
                    if view.attempt != attempt || view.pending.take().is_none() {
                        return false;
                    }
                    view.accept_save(desired, &changes, result, cx)
                });
                if saved {
                    root.update(cx, |root, cx| apply_acknowledged(root, &changes, resolved_path, cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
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
        let (Some(desired), Some(changes)) = (self.draft, self.restart_draft()) else {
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
                .settings_dashboard
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return;
        }
        let path_guard = match reserve_path(state, &changes, cx) {
            Ok(guard) => guard,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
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
            let _path_guard = path_guard;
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
                let resolved_path = if let Some(path) = changed_text(&changes, Field::DashboardConfigPath) {
                    Some(cx.background_executor().spawn(async move {
                        multi_launcher::dashboard::config::DashboardConfig::path_for(
                            path.as_deref().unwrap_or("dashboard.json"),
                        )
                    }).await)
                } else {
                    None
                };
                let _ = root.update(cx, |root, cx| {
                    if root.settings_path == path {
                        apply_acknowledged(root, &changes, resolved_path, cx);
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
                view.accept_save(desired, &changes, result, cx);
            });
        }).detach();
        cx.notify();
    }
}

// Path and location follow the master switch. Diagnostics retains its own slot
// even on builds where the control is hidden.
const CHECKBOX_ORDER: [u16; FIELDS.len()] = [1, 4, 5, 6];

impl Render for DashboardSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(text) = self.pending_path_text.take() {
            self.path_input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        if let Some(text) = self.pending_location_text.take() {
            self.location_input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        let enabled = !self.busy() && self.mount.is_current() && self.draft.is_some();
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let editable = jump.as_ref().filter(|_| enabled);
        let section = MainSection::Dashboard;
        let mut panel = div().id("settings-dashboard").flex().flex_col().items_start().gap_2();
        for (index, (_, label)) in FIELDS.iter().enumerate() {
            if index == 3 && !self.diagnostics_available {
                continue;
            }
            let owner = cx.weak_entity();
            let checked = self.draft.is_some_and(|draft| draft[index]);
            panel = panel.child(jump::field(
                editable, section, CHECKBOX_ORDER[index], TargetKind::Checkbox, self.focus[index].clone(),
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
                    .child(settings_editor::checkbox_content(label, checked, cx)), cx,
            ));
            if index == 0 {
                panel = panel.child(div().flex().flex_wrap().items_center().gap_2().max_w_full()
                    .child(Label::new("Dashboard config path"))
                    .child(div().w(px(280.0)).max_w_full().child(
                        jump::field(editable, section, 2, TargetKind::TextEntry, self.path_input.focus_handle(cx),
                            Input::new(&self.path_input).aria_label("Dashboard config path").disabled(!enabled), cx),
                    )));
                panel = panel.child(div().flex().flex_wrap().items_center().gap_2().max_w_full()
                    .child(Label::new("Default location"))
                    .child(div().w(px(280.0)).max_w_full().child(
                        jump::field(editable, section, 3, TargetKind::TextEntry, self.location_input.focus_handle(cx),
                            Input::new(&self.location_input).aria_label("Default location").disabled(!enabled), cx),
                    )));
            }
        }
        let can_save = enabled && self.dirty();
        panel = panel.child(jump::field(
            jump.as_ref().filter(|_| can_save), section, 7, TargetKind::Button, self.save_focus.clone(),
            Button::new("dashboard-settings-save")
                .label("Save Dashboard Settings")
                .track_focus(&self.save_focus)
                .disabled(!can_save)
                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))), cx,
        ));
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        if !self.busy() && self.draft.is_none() && self.mount.is_current() {
            panel = panel.child(jump::field(
                jump.as_ref(), section, 8, TargetKind::Button, self.retry_focus.clone(),
                Button::new("dashboard-settings-retry-read")
                    .label("Retry reading Dashboard Settings")
                    .track_focus(&self.retry_focus)
                    .on_click(cx.listener(|view, _, window, cx| view.retry_read(window, cx))), cx,
            ));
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
        let view = cx.new(|cx| DashboardSettingsView::new(root, host, window, cx));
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
    #[test]
    fn dashboard_jump_reserves_input_slots_before_optional_diagnostics() {
        use super::{CHECKBOX_ORDER, FIELDS};
        use multi_launcher::settings::ScopedSetting::*;
        assert_eq!(FIELDS.map(|(field, _)| field).into_iter().zip(CHECKBOX_ORDER).collect::<Vec<_>>(),
            vec![(DashboardEnabled, 1), (DashboardShowWhenEmpty, 4),
                (ReduceDashboardWorkWhenUnfocused, 5), (ShowDashboardDiagnostics, 6)]);
    }

    use super::{
        Field, ScopedSettingsAcknowledgement, Value, acknowledgement_matches, changes,
        dashboard_diagnostics_available, field_index, location_change, merge_acknowledged, path_change, text_change,
    };

    #[test]
    fn settings_footer_dashboard_distinguishes_reset_path_from_unchanged_location() {
        let mut edits = changes([true, false, true, false], [true, true, true, false]);
        edits.extend(path_change(&Some("old-layout.json".into()), "  "));
        edits.extend(location_change(&Some("Berlin".into()), "Berlin"));
        assert_eq!(super::changed_text(&edits, Field::DashboardConfigPath), Some(None));
        assert_eq!(super::changed_text(&edits, Field::DashboardDefaultLocation), None);
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![
                (Field::DashboardShowWhenEmpty, Value::Bool(true)),
                (Field::DashboardConfigPath, Value::OptionalText(None)),
            ],
            persisted: true,
        };
        assert!(acknowledgement_matches(&edits, &ack));
        ack.values[1].1 = Value::OptionalText(Some("old-layout.json".into()));
        assert!(!acknowledgement_matches(&edits, &ack));
    }

    #[test]
    fn dashboard_path_preserves_nonblank_text_and_clears_whitespace() {
        let baseline = Some("dashboard.json".to_owned());
        assert!(text_change(Field::DashboardConfigPath, &baseline, "dashboard.json").is_none());
        let changed = text_change(Field::DashboardConfigPath, &baseline, "  custom.json  ").unwrap();
        assert_eq!(changed.field, Field::DashboardConfigPath);
        assert_eq!(changed.baseline, Value::OptionalText(baseline.clone()));
        assert_eq!(changed.desired, Value::OptionalText(Some("  custom.json  ".into())));
        assert_eq!(text_change(Field::DashboardConfigPath, &baseline, " \t ").unwrap().desired,
            Value::OptionalText(None));
        assert!(text_change(Field::DashboardConfigPath, &None, " ").is_none());
        assert!(path_change(&None, "dashboard.json").is_none());
        assert!(path_change(&None, " ").is_none());
        assert_eq!(path_change(&Some("custom.json".into()), " ").unwrap().desired,
            Value::OptionalText(None));
    }

    #[test]
    fn dashboard_diagnostics_is_gated_and_persists_only_when_changed() {
        assert_eq!(dashboard_diagnostics_available(false), cfg!(debug_assertions));
        assert!(dashboard_diagnostics_available(true));
        let changes = changes([true, true, false, false], [true, true, false, true]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::ShowDashboardDiagnostics);
        assert_eq!(changes[0].desired, Value::Bool(true));
        assert_eq!(merge_acknowledged((true, true, false), &changes), (true, true, false));
    }

    #[test]
    fn dashboard_default_location_preserves_nonblank_text_and_clears_whitespace() {
        let baseline = Some("Berlin".to_owned());
        assert!(location_change(&baseline, "Berlin").is_none());
        let changed = location_change(&baseline, "  Paris  ").unwrap();
        assert_eq!(changed.field, Field::DashboardDefaultLocation);
        assert_eq!(changed.baseline, Value::OptionalText(baseline.clone()));
        assert_eq!(changed.desired, Value::OptionalText(Some("  Paris  ".into())));
        let cleared = location_change(&baseline, " \t ").unwrap();
        assert_eq!(cleared.desired, Value::OptionalText(None));
        assert!(location_change(&None, " \t ").is_none());
        assert!(location_change(&Some("  ".into()), "  ").is_none());
    }

    #[test]
    fn dashboard_changes_acknowledge_only_exact_dirty_fields() {
        let changes = changes([true, false, true, false], [false, false, false, false]);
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
        let changes = changes([true, false, true, false], [false, false, false, false]);
        assert_eq!(
            merge_acknowledged((true, true, true), &changes),
            (false, true, false)
        );
        assert_eq!(field_index(Field::DashboardShowWhenEmpty), Some(1));
        assert_eq!(field_index(Field::ShellOpenInWezTerm), None);
    }
}
