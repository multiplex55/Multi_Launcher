//! Inline Browser Tabs Settings mounted in the common Settings window.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Browser Tabs Settings to finish.";

pub(super) struct BrowserTabsSettings {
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

impl BrowserTabsSettings {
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
                        break Err("Browser Tabs Settings reader ended without a snapshot.".into());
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
                            .settings_browser_tabs
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(settings) => {
                        let Value::Bool(value) = Field::BrowserTabsRecalculate.value(&settings)
                        else {
                            unreachable!()
                        };
                        view.baseline = Some(value);
                        view.draft = Some(value);
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Browser Tabs Settings: {error}"))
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
                    .settings_browser_tabs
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

    fn prepare_save(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(bool, Change, u64, settings_editor::SettingsOperationReceipt)> {
        if self.busy() || !self.mount.is_current() || window.has_active_dialog(cx) {
            return None;
        }
        let (baseline, desired) = self.restart_draft()?;
        let root = self.root.upgrade()?;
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
                .settings_browser_tabs
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
        {
            return None;
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window_id,
            cx,
        )?;
        let change = Change {
            field: Field::BrowserTabsRecalculate,
            baseline: Value::Bool(baseline),
            desired: Value::Bool(desired),
        };
        Some((desired, change, attempt, receipt))
    }

    fn settle_save(
        &mut self,
        desired: bool,
        result: Result<serde_json::Value, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value> {
        self.pending = None;
        self.status = Some(match &result {
            Ok(_) => {
                self.baseline = Some(desired);
                "Browser Tabs Settings saved.".into()
            }
            Err(ScopedSettingsError::CommittedUnverified(_)) => "Browser Tabs Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.".into(),
            Err(error) => format!("Could not save Browser Tabs Settings: {error}"),
        });
        cx.notify();
        result.ok()
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if !self.dirty() { return Ok(None); }
        let (desired, change, attempt, receipt) = self.prepare_save(window, cx).ok_or(WAIT)?;
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let checking = receipt.clone();
        let root = self.root.clone();
        let canonical = std::rc::Rc::new(std::cell::Cell::new(None));
        let readback = canonical.clone();
        Ok(Some(settings_footer::Participant {
            changes: vec![change],
            readback: Some(Box::new(move |settings| {
                readback.set(Some(verified_browser_settings(settings, desired)?));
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
                let view = current.read(cx);
                view.pending.as_ref().is_some_and(|token| token.id() == id)
                    && view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_operation_session_current(&checking, current.entity_id(), &view.mount, view.attempt)
                            && root.settings_browser_tabs.as_ref().is_some_and(|owner| owner.entity_id() == current.entity_id())
                    })
            }),
            settle: Box::new(move |result, cx, _| {
                let settings = settle.update(cx, |view, cx| {
                    if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt) || view.pending.is_none() {
                        return None;
                    }
                    let result = result.and_then(|ack| {
                        canonical.take().filter(|_| acknowledgement_matches(desired, &ack))
                            .ok_or_else(|| ScopedSettingsError::CommittedUnverified("Browser Tabs Settings did not match.".into()))
                    });
                    view.settle_save(desired, result, cx)
                });
                if let Some(settings) = settings {
                    let _ = root.update(cx, |root, cx| root.apply_browser_tabs_settings(Some(&settings), cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((desired, change, attempt, receipt)) = self.prepare_save(window, cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else { return; };
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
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
            let result = match result {
                Ok(ack) if acknowledgement_matches(desired, &ack) => {
                    match workers_done.begin_scoped_preferences_read(path.clone()) {
                        Ok(receiver) => {
                            let snapshot = loop {
                                match receiver.try_recv() {
                                    Ok(result) => break result,
                                    Err(TryRecvError::Disconnected) => break Err("Browser Tabs Settings reader ended without a snapshot.".into()),
                                    Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                                }
                            };
                            match snapshot {
                                Ok(settings) => verified_browser_settings(&settings, desired)
                                    .map_err(ScopedSettingsError::CommittedUnverified),
                                Err(error) => Err(ScopedSettingsError::CommittedUnverified(error)),
                            }
                        }
                        Err(error) => Err(ScopedSettingsError::CommittedUnverified(error)),
                    }
                }
                Ok(_) => Err(ScopedSettingsError::CommittedUnverified("Unexpected Browser Tabs Settings acknowledgement.".into())),
                Err(error) => Err(error),
            };
            workers_done.acknowledge_boolean_preference_save(token.id());
            let Some(entity) = weak.upgrade() else { return; };
            let mut saved = None;
            let _ = update_kit_window_content(host_window, &entity, cx, |view, _, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || view.pending.as_ref().is_none_or(|pending| pending.id() != token.id()) { return; }
                view.pending = None;
                let valid = root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(&receipt, cx.entity_id(), &view.mount, view.attempt)
                        && root.settings_browser_tabs.as_ref().is_some_and(|current| current.entity_id() == section)
                });
                if !valid { return; }
                saved = view.settle_save(desired, result, cx);
            });
            if let Some(settings) = saved {
                if let Some(root) = root.upgrade() {
                    let _ = root.update(cx, |root, cx| {
                        root.apply_browser_tabs_settings(Some(&settings), cx);
                    });
                }
            }
        }).detach();
        cx.notify();
    }
}

fn acknowledgement_matches(expected: bool, actual: &ScopedSettingsAcknowledgement) -> bool {
    actual.values.len() == 1 && actual.values.iter().any(|(field, value)| {
        *field == Field::BrowserTabsRecalculate && *value == Value::Bool(expected)
    })
}

fn verified_browser_settings(
    settings: &multi_launcher::settings::Settings,
    desired: bool,
) -> Result<serde_json::Value, String> {
    settings.plugin_settings.get("browser_tabs")
        .filter(|value| canonical_recalculate_matches(Some(value), desired))
        .cloned()
        .ok_or_else(|| "Browser Tabs Settings changed after saving.".into())
}

fn canonical_recalculate_matches(settings: Option<&serde_json::Value>, expected: bool) -> bool {
    settings
        .and_then(|settings| settings.get("recalc_each_query"))
        .and_then(serde_json::Value::as_bool)
        == Some(expected)
}

#[cfg(test)]
mod tests {
    use super::canonical_recalculate_matches;

    #[::core::prelude::v1::test]
    fn settings_footer_browser_requires_exact_ack_and_retains_concurrent_siblings() {
        use super::{Field, ScopedSettingsAcknowledgement, Value, acknowledgement_matches, verified_browser_settings};
        let mut settings = multi_launcher::settings::Settings::default();
        settings.plugin_settings.remove("browser_tabs");
        assert!(verified_browser_settings(&settings, false).is_err());
        let raw = serde_json::json!({"recalc_each_query": false, "future": "retained"});
        settings.plugin_settings.insert("browser_tabs".into(), raw.clone());
        assert_eq!(verified_browser_settings(&settings, false).unwrap(), raw);
        assert!(verified_browser_settings(&settings, true).is_err());
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::BrowserTabsRecalculate, Value::Bool(false))],
            persisted: true,
        };
        assert!(acknowledgement_matches(false, &ack));
        ack.values.push((Field::QueryAutocomplete, Value::Bool(false)));
        assert!(!acknowledgement_matches(false, &ack));
    }

    #[::core::prelude::v1::test]
    fn canonical_recalculate_requires_explicit_boolean() {
        assert!(!canonical_recalculate_matches(None, false));
        assert!(!canonical_recalculate_matches(Some(&serde_json::json!({})), false));
        assert!(!canonical_recalculate_matches(Some(&serde_json::json!({"recalc_each_query": "false"})), false));
        assert!(canonical_recalculate_matches(Some(&serde_json::json!({"recalc_each_query": false})), false));
        assert!(!canonical_recalculate_matches(Some(&serde_json::json!({"recalc_each_query": true})), false));
    }
}

impl Render for BrowserTabsSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.can_focus();
        let save_enabled = enabled && self.dirty();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let section = settings_editor::MainSection::BrowserTabs;
        let ring = appearance::to_hsla(appearance::current(cx).palette.focus);
        let checked = self.draft.unwrap_or(false);
        let owner = cx.weak_entity();
        let mut panel = div()
            .id("settings-browser-tabs")
            .flex()
            .flex_col()
            .gap_2()
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| enabled), section, 1, TargetKind::Checkbox, self.focus.clone(),
                Checkbox::new("browser-tabs-recalculate")
                    .accessibility_label("Recalculate each query")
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
                    .child(settings_editor::checkbox_content("Recalculate each query", checked, cx)),
                cx,
            ))
            .child(Label::new(
                "Refresh browser tab results for each query. Simulated clicks may activate browser tabs.",
            ))
            .child(settings_editor::jump::field(
                frame.as_ref().filter(|_| save_enabled), section, 2, TargetKind::Button, self.save_focus.clone(),
                Button::new("browser-tabs-settings-save")
                    .track_focus(&self.save_focus)
                    .label("Save Browser Tabs Settings")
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
    pub(super) fn open_settings_browser_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_browser_tabs.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| BrowserTabsSettings::new(root, host, window, cx));
        self.settings_browser_tabs = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        view.update(cx, |view, cx| view.read(path, workers, permit, revision, window, cx));
    }

    pub(super) fn apply_browser_tabs_settings(&mut self, settings: Option<&serde_json::Value>, cx: &mut Context<Self>) {
        if !self.search_catalog.providers.browser_tabs.adopt_settings(settings) {
            return;
        }
        self.radial_runtime.invalidate_query_configuration();
        let query = self.query.read(cx).value().to_string();
        if browser_tabs::Owner::eligible_query(&query) {
            self.refresh_launcher_results(query, cx);
        }
        cx.notify();
    }
}
