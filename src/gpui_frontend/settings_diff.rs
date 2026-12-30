//! Retained Diff preferences for both Settings hosts.
use super::*;
use gpui_kit::base::{Checkbox, CheckboxState};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::diff::settings::{DIFF_CONFIG_VERSION, DiffConfigV1};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};
use settings_navigation::Target;

pub(super) const WAIT: &str = "Wait for Diff Settings to finish.";

pub(super) fn preferences(settings: &Settings) -> Result<DiffConfigV1, String> {
    let Some(raw) = settings.plugin_settings.get("diff") else {
        return Ok(DiffConfigV1::default());
    };
    if !raw.is_object() {
        return Err("Stored Diff preferences must be an object.".into());
    }
    let config: DiffConfigV1 = serde_json::from_value(raw.clone())
        .map_err(|error| format!("Could not read Diff preferences: {error}"))?;
    if config.version != DIFF_CONFIG_VERSION {
        return Err(format!(
            "Unsupported Diff settings version {}.",
            config.version
        ));
    }
    if !(0.1..=0.9).contains(&config.pane_split) {
        return Err("Diff pane split must be between 0.1 and 0.9.".into());
    }
    Ok(config)
}

const CHECKBOXES: [(Target, Field, &str, &str); 4] = [
    (
        Target::DiffWrapText,
        Field::DiffWrapText,
        "plugin.diff.wrap_text",
        "Wrap text",
    ),
    (
        Target::DiffSyntaxHighlighting,
        Field::DiffSyntaxHighlighting,
        "plugin.diff.syntax_highlighting",
        "Syntax highlighting",
    ),
    (
        Target::DiffIgnoreWhitespace,
        Field::DiffIgnoreWhitespace,
        "plugin.diff.ignore_whitespace",
        "Ignore whitespace by default",
    ),
    (
        Target::DiffCaseSensitive,
        Field::DiffCaseSensitive,
        "plugin.diff.case_sensitive",
        "Case sensitive",
    ),
];

fn checks(config: &DiffConfigV1) -> [bool; 4] {
    [
        config.wrap_text,
        config.syntax_highlighting,
        config.ignore_whitespace,
        config.case_sensitive,
    ]
}

fn changes(before: &DiffConfigV1, after: &DiffConfigV1) -> Vec<Change> {
    let mut changes = Vec::new();
    for (((_, field, _, _), old), new) in CHECKBOXES
        .into_iter()
        .zip(checks(before))
        .zip(checks(after))
    {
        if old != new {
            changes.push(Change {
                field,
                baseline: Value::Bool(old),
                desired: Value::Bool(new),
            });
        }
    }
    if before.pane_split != after.pane_split {
        changes.push(Change {
            field: Field::DiffPaneSplit,
            baseline: Value::Float(before.pane_split),
            desired: Value::Float(after.pane_split),
        });
    }
    changes
}

fn verified_snapshot(settings: &Settings, changes: &[Change]) -> Result<DiffConfigV1, String> {
    let config = preferences(settings)?;
    if changes
        .iter()
        .any(|change| change.field.value(settings) != change.desired)
    {
        return Err("Diff preferences changed again after saving.".into());
    }
    Ok(config)
}

pub(super) async fn receive<T>(receiver: Receiver<T>, cx: &mut AsyncApp) -> Option<T> {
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

struct SplitSlider {
    window: WindowId,
    state: Entity<SliderState>,
    _subscription: Subscription,
}

pub(super) struct DiffSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    baseline: Option<DiffConfigV1>,
    draft: Option<DiffConfigV1>,
    checks: [FocusHandle; 4],
    search_rows: settings_navigation::measured::SearchRows,
    slider: Option<SplitSlider>,
    focus: FocusHandle,
    save_focus: FocusHandle,
    reading: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
}

impl DiffSettings {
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
            checks: std::array::from_fn(|_| cx.focus_handle()),
            search_rows: Default::default(),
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
        self.owner.retire();
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .as_ref()
            .zip(self.draft.as_ref())
            .is_some_and(|(baseline, draft)| baseline != draft)
    }

    pub(super) fn restart_draft(&self) -> Option<(DiffConfigV1, DiffConfigV1)> {
        let pair = self.baseline.as_ref().zip(self.draft.as_ref())?;
        (pair.0 != pair.1).then(|| (pair.0.clone(), pair.1.clone()))
    }

    pub(super) fn owns_focus(&self, window: &Window, _cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.save_focus.is_focused(window)
            || self.checks.iter().any(|focus| focus.is_focused(window))
    }

    fn search_focus(&self, target: Target) -> Option<&FocusHandle> {
        if !self.can_focus() {
            return None;
        }
        if target == Target::DiffPaneSplit {
            return Some(&self.focus);
        }
        let index = CHECKBOXES.iter().position(|(row, ..)| *row == target)?;
        self.checks.get(index)
    }

    pub(super) fn focused_search_row(&self, target: Target, window: &Window, _: &App) -> Option<Bounds<Pixels>> {
        self.search_rows.focused(self.search_focus(target)?, window)
    }

    pub(super) fn focus_control(
        &self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(focus) = self.search_focus(target) else { return false; };
        focus.focus(window, cx);
        true
    }

    fn adopt(&mut self, config: DiffConfigV1) {
        self.baseline = Some(config.clone());
        self.draft = Some(config);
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
                    .settings_diff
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
                .unwrap_or_else(|| Err("Diff Settings reader ended without a snapshot.".into()))
                .and_then(|settings| preferences(&settings));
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
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.settings_interaction_current(window, cx)
                    && root
                        .settings_diff
                        .as_ref()
                        .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && root
                        .settings_editor
                        .section_expanded(settings_editor::MainSection::Diff)
            })
    }

    fn settle_save(
        &mut self,
        verified: Result<DiffConfigV1, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) -> Option<DiffConfigV1> {
        self.pending = None;
        self.clear_wait(cx);
        let values = match verified {
            Ok(values) => {
                self.adopt(values.clone());
                self.status = Some("Diff Settings saved.".into());
                Some(values)
            }
            Err(ScopedSettingsError::CommittedUnverified(error)) => {
                self.baseline = None;
                self.status = Some(format!("Diff save could not be verified. {error} Reopen Settings and restart to reconcile live preferences."));
                None
            }
            Err(error) => {
                self.status = Some(format!("Could not save Diff Settings: {error}"));
                None
            }
        };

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
        let Some((baseline, draft)) = self.restart_draft() else {
            return Ok(None);
        };
        let changes = changes(&baseline, &draft);
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_diff.as_ref().is_none_or(|view| view.entity_id() != section) {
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
                    && state.settings_diff.as_ref().is_some_and(|view| view.entity_id() == section)
                    && state.settings_operation_session_current(&receipt, section, &view.mount, view.attempt)
            }),
            settle: Box::new(move |result, cx, _| {
                let verified = result.and_then(|_| snapshot.take().ok_or_else(|| {
                    ScopedSettingsError::CommittedUnverified("Missing Diff snapshot.".into())
                }));
                let applied = settle.update(cx, |view, cx| {
                    if view.attempt != attempt || view.pending.is_none() {
                        return None;
                    }
                    view.settle_save(verified, cx)
                });
                if let Some(values) = applied {
                    root.update(cx, |root, cx| root.apply_diff_preferences(values, cx));
                }
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(window, cx) {
            return;
        }
        let (Some(baseline), Some(draft)) = (&self.baseline, &self.draft) else {
            return;
        };
        let changes = changes(baseline, draft);
        if changes.is_empty() {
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

        let root = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = receive(receiver, cx).await.unwrap_or_else(|| {
                Err(ScopedSettingsError::CommittedUnverified("Writer closed without a receipt.".into()))
            });
            // A sparse save may retain a concurrent update to other fields.
            // Only publish a complete, verified configuration to the runtime.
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
                Ok(_) => Err(ScopedSettingsError::CommittedUnverified("Unexpected Diff acknowledgement.".into())),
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
                let _ = root.update(cx, |root, cx| root.apply_diff_preferences(values, cx));
            }
        }).detach();
        cx.notify();
    }

    fn mount_slider(&mut self, split: f32, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|_| {
            SliderState::new()
                .min(0.1)
                .max(0.9)
                .step(0.01)
                .default_value(split)
        });
        let subscription = cx.subscribe_in(
            &state,
            window,
            |view, source, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                if !(0.1..=0.9).contains(value)
                    || !view.interactive(window, cx)
                    || view.slider.as_ref().is_none_or(|s| {
                        s.state != *source || s.window != window.window_handle().window_id()
                    })
                {
                    return;
                }
                let Some(draft) = &mut view.draft else {
                    return;
                };
                draft.pane_split = *value;
                view.status = None;
                cx.notify();
            },
        );
        self.slider = Some(SplitSlider {
            window: window.window_handle().window_id(),
            state,
            _subscription: subscription,
        });
    }
}

impl Render for DiffSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("settings-diff").flex().flex_col().gap_2();
        self.search_rows = Default::default();
        if let Some(draft) = &self.draft {
            panel = panel.child(
                Label::new("Diff")
                    .id("diff-settings-heading")
                    .font_weight(FontWeight::SEMIBOLD),
            );
            let split = draft.pane_split;
            let values = checks(draft);
            if self
                .slider
                .as_ref()
                .is_none_or(|s| s.window != window.window_handle().window_id())
            {
                self.mount_slider(split, window, cx);
            }
            let enabled = self.can_focus();
            let frame = self
                .root
                .upgrade()
                .and_then(|r| r.read(cx).settings_editor.panel_jump());
            let jump = frame.as_ref().filter(|_| enabled);
            let section = settings_editor::MainSection::Diff;
            for (index, ((target, _, id, label), checked)) in
                CHECKBOXES.into_iter().zip(values).enumerate()
            {
                let focus = self.checks[index].clone();
                let mount = self.mount.clone();
                let owner = cx.weak_entity();
                let checkbox = Checkbox::new(id)
                    .track_focus(&focus)
                    .disabled(!enabled)
                    .checked(checked)
                    .accessibility_label(label)
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if !view.mount.matches(&mount) || !view.interactive(window, cx) {
                                return;
                            }
                            let Some(draft) = &mut view.draft else {
                                return;
                            };
                            let next = state == CheckboxState::Checked;
                            match target {
                                Target::DiffWrapText => draft.wrap_text = next,
                                Target::DiffSyntaxHighlighting => draft.syntax_highlighting = next,
                                Target::DiffIgnoreWhitespace => draft.ignore_whitespace = next,
                                Target::DiffCaseSensitive => draft.case_sensitive = next,
                                _ => return,
                            }
                            view.status = None;
                            cx.notify();
                        });
                    })
                    .child(
                        settings_editor::checkbox_content(label, checked, cx)
                            .id(("diff-checkbox-content", index)),
                    );
                let field = settings_editor::jump::field(
                    jump,
                    section,
                    index as u16 + 1,
                    TargetKind::Checkbox,
                    focus,
                    checkbox,
                    cx,
                );
                panel = panel.child(self.search_rows.track(self.checks[index].clone(), field));
            }
            if let Some(slider) = &self.slider {
                let state = &slider.state;
                let palette = appearance::current(cx).palette;
                let fill = appearance::to_hsla(palette.control_fill);
                let outline = appearance::to_hsla(palette.primary_text);
                let progress = gpui::relative(state.read(cx).percentage().end);
                let control = Slider::new(state)
                    .track_focus(&self.focus)
                    .accessibility_label("Pane split")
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
                panel = panel.child(self.search_rows.track(self.focus.clone(),
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Pane split"))
                        .child(settings_editor::jump::field(
                            jump,
                            section,
                            5,
                            TargetKind::Slider,
                            self.focus.clone(),
                            control,
                            cx,
                        ))
                        .child(Label::new(format!("{split:.2}"))),
                ));
            }
            let save_enabled = enabled && self.dirty();
            panel = panel.child(settings_editor::jump::field(
                jump.filter(|_| save_enabled),
                section,
                6,
                TargetKind::Button,
                self.save_focus.clone(),
                Button::new("diff-settings-save")
                    .label("Save Diff Settings")
                    .track_focus(&self.save_focus)
                    .disabled(!save_enabled)
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                cx,
            ));
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        } else if self.reading {
            panel = panel.child(Label::new("Reading Diff Settings…"));
        }
        panel
    }
}
impl RootWindow {
    pub(super) fn open_settings_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_diff.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| DiffSettings::new(root, host, window, cx));
        self.settings_diff = Some(view.clone());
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
    fn settings_footer_diff_verifies_only_its_fields_in_a_shared_snapshot() {
        let before = DiffConfigV1::default();
        let mut draft = before.clone();
        draft.wrap_text = !before.wrap_text;
        let edits = changes(&before, &draft);
        let mut settings = Settings::default();
        settings.plugin_settings.insert("calculator".into(), serde_json::json!({"save_on_enter":true}));
        settings.plugin_settings.insert("diff".into(), serde_json::json!({
            "wrap_text": draft.wrap_text,
            "pane_split": 0.7,
        }));
        let verified = verified_snapshot(&settings, &edits).unwrap();
        assert_eq!(verified.pane_split, 0.7);
        assert_eq!(verified.wrap_text, draft.wrap_text);
        settings.plugin_settings.get_mut("diff").unwrap()["wrap_text"] = before.wrap_text.into();
        assert!(verified_snapshot(&settings, &edits).is_err());
    }

    #[::core::prelude::v1::test]
    fn diff_controls_have_distinct_ids_and_patch_only_the_selected_flag() {
        let baseline = DiffConfigV1::default();
        let mut ids = std::collections::HashSet::new();
        for (target, field, id, _) in CHECKBOXES {
            assert!(ids.insert(id));
            let mut draft = baseline.clone();
            let flag = match target {
                Target::DiffWrapText => &mut draft.wrap_text,
                Target::DiffSyntaxHighlighting => &mut draft.syntax_highlighting,
                Target::DiffIgnoreWhitespace => &mut draft.ignore_whitespace,
                Target::DiffCaseSensitive => &mut draft.case_sensitive,
                _ => panic!("unexpected checkbox {id}"),
            };
            *flag = !*flag;
            let edits = changes(&baseline, &draft);
            assert_eq!(edits.len(), 1);
            assert_eq!(edits[0].field, field);
        }
    }

    #[::core::prelude::v1::test]
    fn diff_preferences_reject_unknown_versions_malformed_values_and_invalid_split() {
        let mut settings = Settings::default();
        assert_eq!(preferences(&settings).unwrap(), DiffConfigV1::default());
        for raw in [
            serde_json::json!({"version":2}),
            serde_json::json!({"pane_split":0.91}),
            serde_json::json!({"pane_split":0.09}),
            serde_json::json!({"case_sensitive":"bad"}),
            serde_json::json!([]),
        ] {
            settings.plugin_settings.insert("diff".into(), raw);
            assert!(preferences(&settings).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn diff_checked_save_merges_concurrent_preferences_and_rejects_stale_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let before = DiffConfigV1::default();
        let desired = DiffConfigV1 {
            wrap_text: true,
            pane_split: 0.9,
            ..before.clone()
        };
        let edits = changes(&before, &desired);
        assert_eq!(edits.len(), 2);
        std::fs::write(
            &path,
            br#"{"plugin_settings":{"diff":{"case_sensitive":false,"opaque":7}}}"#,
        )
        .unwrap();
        let ack = Settings::save_scoped_preferences_checked(&path, &edits).unwrap();
        assert!(settings_actions::ack_matches(&edits, &ack));
        let current = Settings::read_current(&path).unwrap();
        let merged = verified_snapshot(&current, &edits).unwrap();
        assert!(merged.wrap_text && !merged.case_sensitive);
        assert_eq!(merged.pane_split, 0.9);
        assert_eq!(current.plugin_settings["diff"]["opaque"], 7);
        assert!(verified_snapshot(&Settings::default(), &edits).is_err());
    }
}
