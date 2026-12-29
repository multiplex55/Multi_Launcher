//! Retained Screenshot plugin preferences inside the common Settings host.
use super::*;
use multi_launcher::plugins::screenshot::ScreenshotPluginSettings;
use multi_launcher::settings::{
    ScopedSettingsError, ScreenshotPreferencesError,
    ScreenshotPreferencesSnapshot, SettingsBooleanSaveToken,
};

pub(super) const WAIT: &str = "Wait for Screenshot Settings to finish.";
const RECONCILE: &str = "Screenshot Settings were written but could not be verified. Cancel Settings, close Multi Launcher, then manually relaunch from the canonical Settings file.";

#[derive(Debug, PartialEq, Eq)]
enum SaveFailure {
    Ordinary(String),
    CommittedUnverified,
}

fn classify_save_error(error: ScreenshotPreferencesError) -> SaveFailure {
    match error {
        ScreenshotPreferencesError::CommittedUnverified(_) => SaveFailure::CommittedUnverified,
        other => SaveFailure::Ordinary(other.to_string()),
    }
}

fn requested_values(
    baseline: &ScreenshotPluginSettings,
    mut draft: ScreenshotPluginSettings,
    directory: &str,
) -> ScreenshotPluginSettings {
    // A changed blank directory means the default location. Preserve untouched
    // legacy spellings so a checkbox edit cannot rewrite the directory.
    draft.screenshot_dir = if directory != baseline.screenshot_dir && directory.trim().is_empty() {
        String::new()
    } else {
        directory.to_owned()
    };
    draft
}

fn verified_snapshot(
    desired: &ScreenshotPluginSettings,
    snapshot: ScreenshotPreferencesSnapshot,
) -> Result<ScreenshotPreferencesSnapshot, SaveFailure> {
    if snapshot.values == *desired {
        Ok(snapshot)
    } else {
        Err(SaveFailure::CommittedUnverified)
    }
}

struct ScreenshotSave {
    baseline: ScreenshotPreferencesSnapshot,
    desired: ScreenshotPluginSettings,
    attempt: u64,
    receipt: settings_editor::SettingsOperationReceipt,
    path: String,
    directory: gpui::EntityId,
}

pub(super) struct ScreenshotSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    picker_attempt: u64,
    baseline: Option<ScreenshotPreferencesSnapshot>,
    draft: Option<ScreenshotPluginSettings>,
    directory: Entity<InputState>,
    _directory_subscription: Subscription,
    focus: [FocusHandle; 3],
    search_rows: settings_navigation::measured::SearchRows,
    browse_focus: FocusHandle,
    save_focus: FocusHandle,
    discard_focus: FocusHandle,
    reading: bool,
    picker: bool,
    reconciliation: bool,
    pending: Option<SettingsBooleanSaveToken>,
    status: Option<String>,
}

impl ScreenshotSettings {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        reconciliation: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let directory =
            cx.new(|cx| InputState::new(window, cx).placeholder("Screenshot save directory"));
        let directory_subscription = cx.subscribe(
            &directory,
            |view: &mut Self, input, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                if let Some(draft) = view.draft.as_mut() {
                    draft.screenshot_dir = input.read(cx).value().to_string();
                }
                cx.notify();
            },
        );
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            picker_attempt: 0,
            baseline: None,
            draft: None,
            directory,
            _directory_subscription: directory_subscription,
            focus: std::array::from_fn(|_| cx.focus_handle()),
            search_rows: Default::default(),
            browse_focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            discard_focus: cx.focus_handle(),
            reading: false,
            picker: false,
            reconciliation,
            pending: None,
            status: reconciliation.then(|| RECONCILE.to_owned()),
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.picker || self.pending.is_some()
    }

    fn input_enabled(&self) -> bool {
        !self.busy() && !self.reconciliation && self.mount.is_current() && self.draft.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .as_ref()
            .zip(self.draft.as_ref())
            .is_some_and(|(baseline, draft)| baseline.values != *draft)
    }

    pub(super) fn restart_draft(
        &self,
    ) -> Option<(ScreenshotPluginSettings, ScreenshotPluginSettings)> {
        self.baseline
            .as_ref()
            .zip(self.draft.as_ref())
            .map(|(baseline, draft)| (baseline.values.clone(), draft.clone()))
    }

    pub(super) fn retire(&mut self) {
        self.owner.retire();
    }

    pub(super) fn native_transfer_control(&self, cx: &App) -> settings_host::InputControl {
        settings_host::InputControl {
            slot: settings_host::InputSlot::ScreenshotDirectory,
            input: self.directory.clone(),
            readonly: self.directory.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn stage_native_transfer_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> settings_host::InputControl {
        let value = self.directory.read(cx).value().to_string();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Screenshot save directory");
            input.set_value(value, window, cx);
            input.set_readonly(true, cx);
            input
        });
        settings_host::InputControl {
            slot: settings_host::InputSlot::ScreenshotDirectory,
            input,
            readonly: self.directory.read(cx).presentation().is_readonly(),
        }
    }

    pub(super) fn install_native_transfer_control(
        &mut self,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        self.directory = input;
        self._directory_subscription = cx.subscribe(
            &self.directory,
            |view: &mut Self, input, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                if let Some(draft) = view.draft.as_mut() {
                    draft.screenshot_dir = input.read(cx).value().to_string();
                }
                cx.notify();
            },
        );
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.directory.focus_handle(cx).is_focused(window)
            || self.focus.iter().any(|focus| focus.is_focused(window))
            || self.browse_focus.is_focused(window)
            || self.save_focus.is_focused(window)
            || self.discard_focus.is_focused(window)
    }

    pub(super) fn can_focus(&self, target: settings_navigation::Target) -> bool {
        self.input_enabled()
            && matches!(
                target,
                settings_navigation::Target::ScreenshotDirectory
                    | settings_navigation::Target::ScreenshotSaveFile
                    | settings_navigation::Target::ScreenshotUseEditor
                    | settings_navigation::Target::ScreenshotAutoSave
            )
    }

    fn search_focus(&self, target: settings_navigation::Target, cx: &App) -> Option<FocusHandle> {
        use settings_navigation::Target;
        if !self.can_focus(target) {
            return None;
        }
        Some(match target {
            Target::ScreenshotDirectory => self.directory.focus_handle(cx),
            Target::ScreenshotSaveFile => self.focus[0].clone(),
            Target::ScreenshotUseEditor => self.focus[1].clone(),
            Target::ScreenshotAutoSave => self.focus[2].clone(),
            _ => return None,
        })
    }

    pub(super) fn focused_search_row(
        &self,
        target: settings_navigation::Target,
        window: &Window,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        self.search_rows.focused(&self.search_focus(target, cx)?, window)
    }

    pub(super) fn focus_control(
        &self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(focus) = self.search_focus(target, cx) else { return false; };
        focus.focus(window, cx);
        true
    }

    fn clear_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.settings_editor.status.as_deref() == Some(WAIT) {
                root.settings_editor.status = None;
            }
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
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
        let receiver = match workers.begin_screenshot_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.status = Some(error);
                return;
            }
        };
        self.reading = true;
        self.status = None;
        let host_window = window.window_handle();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err(ScreenshotPreferencesError::Store(
                            "Screenshot Settings reader ended without a snapshot.".into(),
                        ));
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
                let valid = root.upgrade().is_some_and(|root| {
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
                            .settings_screenshot
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok(snapshot) => {
                        view.directory.update(cx, |input, cx| {
                            input.set_value(snapshot.values.screenshot_dir.clone(), window, cx)
                        });
                        view.draft = Some(snapshot.values.clone());
                        view.baseline = Some(snapshot);
                        if view.reconciliation {
                            view.status = Some(RECONCILE.into());
                        }
                    }
                    Err(error) => {
                        view.status = Some(format!("Could not read Screenshot Settings: {error}"))
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.reconciliation {
            return;
        }
        let Some(baseline) = self.baseline.as_ref() else {
            return;
        };
        let values = baseline.values.clone();
        self.directory.update(cx, |input, cx| {
            input.set_value(values.screenshot_dir.clone(), window, cx)
        });
        self.draft = Some(values);
        self.status = Some("Screenshot Settings draft discarded.".into());
        cx.notify();
    }

    fn prepare_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<ScreenshotSave>, String> {
        if self.reconciliation {
            return Err(RECONCILE.into());
        }
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        let (Some(baseline), Some(draft)) = (self.baseline.clone(), self.draft.clone()) else {
            return Ok(None);
        };
        let directory = self.directory.read(cx).value();
        let desired = requested_values(&baseline.values, draft, directory.as_str());
        if desired.screenshot_dir != directory.as_str() {
            self.directory.update(cx, |input, cx| {
                input.set_value(desired.screenshot_dir.clone(), window, cx);
            });
        }
        self.draft = Some(desired.clone());
        if baseline.values == desired {
            return Ok(None);
        }
        let root = self.root.upgrade().ok_or(WAIT)?;
        let active_dialog = window.has_active_dialog(cx);
        let state = root.read(cx);
        if state.restart_admission.is_fenced()
            || !window.is_window_active()
            || active_dialog
            || !state.settings_interaction_current(window, cx)
            || state
                .settings_screenshot
                .as_ref()
                .is_none_or(|v| v.entity_id() != cx.entity_id())
        {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state
            .capture_settings_operation(
                cx.entity_id(),
                self.mount.clone(),
                attempt,
                window.window_handle().window_id(),
                cx,
            )
            .ok_or(WAIT)?;
        Ok(Some(ScreenshotSave {
            baseline,
            desired,
            attempt,
            receipt,
            path: state.settings_path.clone(),
            directory: self.directory.entity_id(),
        }))
    }

    fn freeze_save(
        &mut self,
        attempt: u64,
        token: &SettingsBooleanSaveToken,
        cx: &mut Context<Self>,
    ) {
        self.attempt = attempt;
        self.pending = Some(token.clone());
        self.status = None;
        cx.notify();
    }

    fn save_current(
        &self,
        plan: &ScreenshotSave,
        section: gpui::EntityId,
        id: u64,
        cx: &App,
    ) -> bool {
        self.pending.as_ref().is_some_and(|token| token.id() == id)
            && self.directory.entity_id() == plan.directory
            && self.directory.read(cx).value().as_str() == plan.desired.screenshot_dir
            && self.baseline.as_ref() == Some(&plan.baseline)
            && self.draft.as_ref() == Some(&plan.desired)
            && self.root.upgrade().is_some_and(|root| {
                let state = root.read(cx);
                state.settings_path == plan.path
                    && state.settings_operation_session_current(
                        &plan.receipt,
                        section,
                        &self.mount,
                        self.attempt,
                    )
                    && state
                        .settings_screenshot
                        .as_ref()
                        .is_some_and(|v| v.entity_id() == section)
            })
    }

    fn settle_save(
        &mut self,
        plan: &ScreenshotSave,
        id: u64,
        result: Result<ScreenshotPreferencesSnapshot, SaveFailure>,
        cx: &mut Context<Self>,
    ) {
        if self.attempt != plan.attempt
            || self.pending.as_ref().is_none_or(|token| token.id() != id)
        {
            return;
        }
        self.pending = None;
        let section = cx.entity_id();
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        if state.settings_path != plan.path
            || !state.settings_operation_session_current(
                &plan.receipt,
                section,
                &self.mount,
                self.attempt,
            )
            || state
                .settings_screenshot
                .as_ref()
                .is_none_or(|v| v.entity_id() != section)
        {
            cx.notify();
            return;
        }
        match result.and_then(|snapshot| verified_snapshot(&plan.desired, snapshot)) {
            Ok(snapshot) => {
                self.draft = Some(snapshot.values.clone());
                self.baseline = Some(snapshot);
                self.status = Some("Screenshot Settings saved.".into());
                root.update(cx, |root, cx| {
                    root.apply_screenshot_preferences(&plan.desired, cx)
                });
            }
            Err(SaveFailure::CommittedUnverified) => {
                self.reconciliation = true;
                self.status = Some(RECONCILE.into());
                root.update(cx, |root, cx| {
                    root.screenshot_reconciliation = true;
                    cx.notify();
                });
            }
            Err(SaveFailure::Ordinary(error)) => {
                self.status = Some(format!("Could not save Screenshot Settings: {error}"));
            }
        }
        self.clear_wait(cx);
        cx.notify();
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<
        Option<
            settings_footer::Specialized<ScreenshotPreferencesSnapshot, ScreenshotPluginSettings>,
        >,
        String,
    > {
        let Some(plan) = self.prepare_save(window, cx)? else {
            return Ok(None);
        };
        let plan = std::rc::Rc::new(plan);
        let attempt = plan.attempt;
        let checking = plan.clone();
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        Ok(Some(settings_footer::Specialized {
            baseline: plan.baseline.clone(),
            desired: plan.desired.clone(),
            freeze: Box::new(move |token, cx| {
                freeze.update(cx, |view, cx| view.freeze_save(attempt, token, cx));
            }),
            current: Box::new(move |id, cx| {
                current
                    .read(cx)
                    .save_current(&checking, current.entity_id(), id, cx)
            }),
            settle: Box::new(move |id, result, cx| {
                settle.update(cx, |view, cx| {
                    view.settle_save(
                        &plan,
                        id,
                        result.map_err(|error| match error {
                            ScopedSettingsError::CommittedUnverified(_) => {
                                SaveFailure::CommittedUnverified
                            }
                            other => SaveFailure::Ordinary(other.to_string()),
                        }),
                        cx,
                    );
                });
            }),
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() {
            return;
        }
        let plan = match self.prepare_save(window, cx) {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                self.status = Some("No Screenshot Settings changes to save.".into());
                cx.notify();
                return;
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let workers = state.settings_save_workers.clone();
        let (receiver, token) = match workers.begin_screenshot_preferences_save(
            plan.path.clone(),
            plan.baseline.clone(),
            plan.desired.clone(),
        ) {
            Ok(value) => value,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.directory
            .update(cx, |input, cx| input.set_readonly(true, cx));
        self.freeze_save(plan.attempt, &token, cx);
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => {
                        break result.map(|ack| ack.snapshot).map_err(classify_save_error);
                    }
                    Err(TryRecvError::Disconnected) => break Err(SaveFailure::CommittedUnverified),
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            workers.acknowledge_boolean_preference_save(token.id());
            // Losing a popout must not strand its pending token during rehosting.
            let _ = weak.update(cx, |view, cx| {
                if view.attempt != plan.attempt
                    || view.pending.as_ref().is_none_or(|p| p.id() != token.id())
                {
                    return;
                }
                view.directory
                    .update(cx, |input, cx| input.set_readonly(false, cx));
                let current = view.save_current(&plan, cx.entity_id(), token.id(), cx)
                    && root.read(cx).settings_operation_visible_current(
                        &plan.receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                        plan.receipt.shell_receipt().window,
                        cx,
                    );
                let result = result.and_then(|snapshot| {
                    current
                        .then_some(snapshot)
                        .ok_or(SaveFailure::CommittedUnverified)
                });
                view.settle_save(&plan, token.id(), result, cx);
            });
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_enabled() {
            return;
        }
        let Some(root_entity) = self.root.upgrade() else {
            return;
        };
        let root = root_entity.read(cx);
        let window_id = window.window_handle().window_id();
        if !root.settings_interaction_current(window, cx)
            || !root
                .settings_editor
                .shell_receipt()
                .is_some_and(|shell| root.settings_shell_host_current(&shell, window_id, cx))
        {
            return;
        }
        let revision = root
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let visibility = root.root_visibility.clone();
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let path = root.settings_path.clone();
        let attempt = self.attempt.wrapping_add(1).max(1);
        let picker_attempt = self.picker_attempt.wrapping_add(1).max(1);
        let section = cx.entity_id();
        let mount = self.mount.clone();
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            revision,
            window_id,
        ) else {
            return;
        };
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let worker_receipt = receipt.clone();
        let worker_mount = mount.clone();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_receipt.visible_current(
                &worker_visibility,
                section,
                &worker_mount,
                attempt,
                window_id,
            ) {
                return None;
            }
            Some(picker.pick_folder())
        });
        let host_window = window.window_handle();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        self.attempt = attempt;
        self.picker_attempt = picker_attempt;
        self.picker = true;
        self.status = None;
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await.flatten();
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host_window, &entity, cx, |view, window, cx| {
                if view.picker_attempt != picker_attempt {
                    return;
                }
                view.picker = false;
                let valid = receipt.session_current(section, &view.mount, attempt)
                    && root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_operation_visible_current(
                            &receipt,
                            section,
                            &mount,
                            attempt,
                            window.window_handle().window_id(),
                            cx,
                        ) && root
                            .settings_screenshot
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == section)
                            && root.settings_path == path
                    });
                if valid {
                    if let Some(path) = selected {
                        let value = path.display().to_string();
                        view.directory
                            .update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                        if let Some(draft) = view.draft.as_mut() {
                            draft.screenshot_dir = value;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for ScreenshotSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::current(cx).palette;
        let mut panel = div().id("settings-screenshot").flex().flex_col().gap_2();
        self.search_rows = Default::default();
        let enabled = self.input_enabled();
        let frame = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let jump = frame.as_ref().filter(|_| enabled);
        let section = settings_editor::MainSection::Screenshot;
        panel = panel.child(Label::new("Screenshot save directory")).child(self.search_rows.track(
            self.directory.focus_handle(cx),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(settings_editor::jump::field(
                    jump, section, 1, TargetKind::TextEntry, self.directory.focus_handle(cx),
                    Input::new(&self.directory)
                        .aria_label("Screenshot save directory")
                        .disabled(!enabled)
                        .w_full(),
                    cx,
                )))
                .child(settings_editor::jump::field(
                    jump, section, 2, TargetKind::Button, self.browse_focus.clone(),
                    Button::new("screenshot-settings-browse")
                        .track_focus(&self.browse_focus)
                        .label("Browse")
                        .disabled(!enabled)
                        .on_click(cx.listener(|view, _, window, cx| view.browse(window, cx))),
                    cx,
                )),
        ));
        if let Some(draft) = self.draft.as_ref() {
            let fields = [
                draft.screenshot_save_file,
                draft.screenshot_use_editor,
                draft.screenshot_auto_save,
            ];
            for (index, label) in [
                "Save file when copying screenshot",
                "Enable screenshot editor",
                "Auto-save after editing",
            ]
            .into_iter()
            .enumerate()
            {
                let mount = self.mount.clone();
                let weak = cx.entity().downgrade();
                let focused = self.focus[index].is_focused(window);
                let field = settings_editor::jump::field(
                    jump, section, index as u16 + 3, TargetKind::Checkbox, self.focus[index].clone(),
                    Checkbox::new(SharedString::from(format!("screenshot-setting-{index}")))
                        .checked(fields[index])
                        .disabled(!enabled)
                        .accessibility_label(label)
                        .track_focus(&self.focus[index])
                        .on_change(move |state, _, _, app| {
                            let _ = weak.update(app, |view, cx| {
                                if !mount.is_current()
                                    || !mount.matches(&view.mount)
                                    || !view.input_enabled()
                                {
                                    return;
                                }
                                if let Some(draft) = &mut view.draft {
                                    let value = state == CheckboxState::Checked;
                                    match index {
                                        0 => draft.screenshot_save_file = value,
                                        1 => draft.screenshot_use_editor = value,
                                        _ => draft.screenshot_auto_save = value,
                                    }
                                }
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    CheckboxIndicator::new()
                                        .checked(fields[index])
                                        .size(px(18.0))
                                        .rounded(px(3.0))
                                        .border_1()
                                        .border_color(appearance::to_hsla(if focused {
                                            palette.focus
                                        } else {
                                            palette.control_border
                                        }))
                                        .when(fields[index], |indicator| {
                                            indicator
                                                .bg(appearance::to_hsla(palette.accent))
                                                .text_color(appearance::to_hsla(
                                                    palette.primary_text,
                                                ))
                                        })
                                        .items_center()
                                        .justify_center()
                                        .child(if fields[index] { "✓" } else { "" }),
                                )
                                .child(Label::new(label).id(("screenshot-setting-label", index))),
                        ),
                    cx,
                );
                panel = panel.child(self.search_rows.track(self.focus[index].clone(), field));
            }
        }
        let can_commit = enabled && self.dirty();
        let commit_jump = jump.filter(|_| can_commit);
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(settings_editor::jump::field(
                    commit_jump, section, 6, TargetKind::Button, self.save_focus.clone(),
                    Button::new("screenshot-settings-save")
                        .track_focus(&self.save_focus)
                        .label("Save Screenshot Settings")
                        .disabled(!can_commit)
                        .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    cx,
                ))
                .child(settings_editor::jump::field(
                    commit_jump, section, 7, TargetKind::Button, self.discard_focus.clone(),
                    Button::new("screenshot-settings-discard")
                        .track_focus(&self.discard_focus)
                        .label("Discard")
                        .disabled(!can_commit)
                        .on_click(cx.listener(|view, _, window, cx| view.discard(window, cx))),
                    cx,
                )),
        );
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()));
        }
        panel
    }
}

impl RootWindow {
    pub(super) fn open_settings_screenshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_screenshot.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let reconciliation = self.screenshot_reconciliation;
        let view = cx.new(|cx| ScreenshotSettings::new(root, host, reconciliation, window, cx));
        self.settings_screenshot = Some(view.clone());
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

    pub(super) fn apply_screenshot_preferences(
        &mut self,
        preferences: &ScreenshotPluginSettings,
        cx: &mut Context<Self>,
    ) {
        self.screenshot_editor_enabled = preferences.screenshot_use_editor;
        self.screenshot_output_dir = if preferences.screenshot_dir.trim().is_empty() {
            self.app_data_root.path().join("MultiLauncher_Screenshots")
        } else {
            std::path::PathBuf::from(&preferences.screenshot_dir)
        };
        self.screenshot_auto_save = preferences.screenshot_auto_save;
        self.screenshot_save_file = preferences.screenshot_save_file;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{SaveFailure, ScreenshotPluginSettings, requested_values, verified_snapshot};
    use multi_launcher::settings::Settings;

    fn preferences(directory: &str) -> ScreenshotPluginSettings {
        ScreenshotPluginSettings {
            screenshot_dir: directory.to_owned(),
            screenshot_save_file: false,
            screenshot_auto_save: false,
            screenshot_use_editor: true,
        }
    }

    #[test]
    fn settings_footer_screenshot_uses_current_directory_and_only_normalizes_changed_blanks() {
        let baseline = preferences("old");
        let mut draft = preferences("stale");
        draft.screenshot_auto_save = true;
        let edited = requested_values(&baseline, draft.clone(), "new folder ");
        assert_eq!(edited.screenshot_dir, "new folder ");
        assert!(edited.screenshot_auto_save);
        let cleared = requested_values(&baseline, draft.clone(), " \t ");
        assert!(cleared.screenshot_dir.is_empty());
        assert!(cleared.screenshot_auto_save);
        let legacy = preferences(" ");
        let preserved = requested_values(&legacy, draft, " ");
        assert_eq!(preserved.screenshot_dir, " ");
        assert!(preserved.screenshot_auto_save);
    }

    #[test]
    fn settings_footer_screenshot_requires_the_entire_verified_snapshot() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("settings.json");
        std::fs::write(&path, br#"{"screenshot_dir":null,"screenshot_use_editor":true,"screenshot_save_file":false,"screenshot_auto_save":false}"#).unwrap();
        let snapshot = Settings::screenshot_preferences_snapshot(&path).unwrap();
        let expected = preferences("");
        assert_eq!(
            verified_snapshot(&expected, snapshot.clone()),
            Ok(snapshot.clone())
        );
        let mut wrong = expected.clone();
        wrong.screenshot_save_file = true;
        assert_eq!(
            verified_snapshot(&wrong, snapshot.clone()),
            Err(SaveFailure::CommittedUnverified)
        );
        assert_eq!(
            verified_snapshot(&preferences("another"), snapshot),
            Err(SaveFailure::CommittedUnverified)
        );
    }
}
