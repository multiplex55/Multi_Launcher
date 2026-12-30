use super::*;
use gpui_kit::base::Selectable as _;
use multi_launcher::plugins::timer_session::{
    InboxRecord, InboxWindowsAccess, InboxWindowsAction, InboxWindowsActionReceipt, InboxWindowsFlag,
};

pub(super) fn windows_access(snapshot: &InboxSnapshot, consent: &InboxWindowsConsent) -> InboxWindowsAccess {
    match (snapshot.windows_access(), consent.access()) {
        (InboxWindowsAccess::PermissionNotGranted, access @ (InboxWindowsAccess::Requesting | InboxWindowsAccess::Denied | InboxWindowsAccess::Allowed)) => access,
        (access, _) => access,
    }
}

fn can_request_windows_access(draft_enabled: bool, saved_enabled: bool, access: InboxWindowsAccess) -> bool {
    draft_enabled && saved_enabled && access == InboxWindowsAccess::PermissionNotGranted
}

pub(super) struct SettingsEditor {
    pub(super) draft: InboxPreferences,
    pub(super) days: Entity<InputState>,
    pub(super) maximum: Entity<InputState>,
}

impl SettingsEditor {
    pub(super) fn new(draft: InboxPreferences, window: &mut Window, cx: &mut Context<InboxView>) -> Self {
        let days = cx.new(|cx| InputState::new(window, cx).default_value(draft.days().to_string()));
        let maximum =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.maximum().to_string()));
        Self {
            draft,
            days,
            maximum,
        }
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.days.read(cx).has_active_composition()
            || self.maximum.read(cx).has_active_composition()
    }
}

// Labels default to a call-site ID. All source rows share the same call site.
fn source_control_ids(source: InboxSource) -> [String; 3] {
    let name = source.label();
    [
        format!("inbox-settings-label-{name}"),
        format!("inbox-mute-{name}"),
        format!("inbox-exclude-{name}"),
    ]
}

pub(super) fn write_notice(outcome: InboxWriteOutcome) -> Option<&'static str> {
    Some(match outcome {
        InboxWriteOutcome::Local(outcome) => return notice(outcome),
        InboxWriteOutcome::Rejected => {
            "This action is unavailable. Check for an earlier action or a limit below the pinned count."
        }
        InboxWriteOutcome::TodoCreated => "Todo created.",
        InboxWriteOutcome::TodoFailed => "Could not create the Todo.",
        InboxWriteOutcome::Snoozed => "Reminder snoozed.",
        InboxWriteOutcome::SnoozeFailed => "The reminder could not be snoozed.",
        InboxWriteOutcome::SourceOpened => "Windows opened the source app.",
        InboxWriteOutcome::SourceDismissRequested => "Windows accepted the request to dismiss this notification.",
        InboxWriteOutcome::SourceUnavailable => "The source action is unavailable. Windows may have removed the notification or revoked access.",
    })
}

#[derive(Clone)]
enum Edit {
    Start,
    Cancel,
    Source(InboxSource, bool),
    App(InboxFactId, String, bool),
    Windows(InboxWindowsFlag),
    Apply,
}

fn editor_current(expected: u64, revision: u64, editing: bool, starting: bool) -> bool {
    expected == revision && editing != starting
}

impl InboxView {
    fn request_windows_access(&mut self, mount: MountIdentity, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.clear_action_current(mount, window, cx) || self.clear.is_some()
            || self.settings_revision != revision
        { return; }
        let Some(editor) = &self.settings else { return; };
        let Some(snapshot) = self.session.try_inbox_snapshot() else { return; };
        if !editor.draft.current(&snapshot)
            || !can_request_windows_access(editor.draft.windows_flags().0, snapshot.windows_capture_enabled(),
                windows_access(&snapshot, &self.windows_consent))
        { return; }

        // This listener runs on the foreground UI thread. Only an explicit click requests consent.
        match self.windows_consent.request(snapshot.windows_capture_enabled(), || {}) {
            Ok(()) => {
                self.notice = None;
                cx.spawn(async move |view, cx| {
                    let mut delay = std::time::Duration::from_millis(100);
                    loop {
                        cx.background_executor().timer(delay).await;
                        let Ok(Some(next)) = view.update(cx, |view, cx| {
                            if !view.is_current(mount) { return None; }
                            let Some(snapshot) = view.session.try_inbox_snapshot() else { return Some(delay); };
                            let next = view.windows_consent.tick(snapshot.windows_capture_enabled());
                            cx.notify();
                            next
                        }) else { break; };
                        delay = next;
                    }
                }).detach();
            }
            Err(error) => self.notice = Some(error.into()),
        }
        cx.notify();
    }

    pub(super) fn write_busy(&self) -> bool {
        self.write_pending.is_some() || self.pending.is_some() || self.clear.is_some()
    }

    fn submit_change(
        &mut self,
        submit: impl FnOnce(&TimerSession) -> Result<InboxWriteRequest, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let admission = &root.read(cx).restart_admission;
        let Some(_permit) = admission.admit() else {
            return false;
        };
        match admission.claim_if_unfenced(|| submit(&self.session)) {
            Some(Ok(request)) => {
                self.notice = None;
                self.write_pending = Some(request);
                true
            }
            Some(Err(error)) => {
                self.notice = Some(error);
                false
            }
            None => false,
        }
    }

    fn run_record_action(
        &mut self,
        mount: MountIdentity,
        action: &InboxAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.clear_action_current(mount, window, cx)
            || self.clear.is_some()
            || !action.matches_selection(self.selected.as_ref())
        {
            return;
        }
        self.submit_change(|session| session.submit_inbox_action(action), cx);
        cx.notify();
    }

    fn run_windows_action(
        &mut self,
        mount: MountIdentity,
        action: &InboxWindowsActionReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.clear_action_current(mount, window, cx) || self.clear.is_some()
            || !action.matches_selection(self.selected.as_ref())
        { return; }
        self.submit_change(|session| session.submit_inbox_windows_action(action), cx);
        cx.notify();
    }

    pub(super) fn record_commands(&self, row: InboxRecord<'_>, cx: &Context<Self>) -> AnyElement {
        let mount = self.mount;
        let busy = self.write_busy();
        let todo = row.create_todo();
        let mut controls = div().flex().flex_wrap().gap_1().flex_shrink_0().child(
            self.jump.button(Button::new("inbox-create-todo")
                .small()
                .label("Create Todo")
                .disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.run_record_action(mount, &todo, window, cx)
                })), "create-todo", "Create Todo", !busy, cx),
        );
        let related = row.open_related();
        let can_open_related = related.is_some();
        controls = controls.child(
            self.jump.button(Button::new("inbox-open-related")
                .small()
                .label("Open related")
                .disabled(busy || related.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(receipt) = &related {
                        view.run_related(mount, receipt, window, cx);
                    }
                })), "open-related", "Open related", !busy && can_open_related, cx),
        );
        if let Some(snapshot) = &self.snapshot {
            let id = row.id();
            for (action, key, label) in [
                (InboxWindowsAction::Open, "windows/open", "Open source app"),
                (InboxWindowsAction::Dismiss, "windows/dismiss", "Dismiss from Windows"),
            ] {
                if let Some(receipt) = snapshot.windows_action(&id, action) {
                    controls = controls.child(self.jump.button(
                        Button::new(SharedString::from(format!("inbox-{key}"))).small().label(label).disabled(busy)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.run_windows_action(mount, &receipt, window, cx)
                            })), key, label, !busy, cx,
                    ));
                }
            }
        }
        for minutes in [5, 10, 15] {
            if let Some(action) = row.snooze(minutes) {
                controls = controls.child(
                    self.jump.button(Button::new(SharedString::from(format!("inbox-snooze-{minutes}")))
                        .small()
                        .label(format!("Snooze {minutes} min"))
                        .disabled(busy)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.run_record_action(mount, &action, window, cx)
                        })), &format!("snooze-{minutes}"), &format!("Snooze {minutes} min"), !busy, cx),
                );
            }
        }
        controls.into_any_element()
    }

    fn edit_settings(
        &mut self,
        mount: MountIdentity,
        revision: u64,
        edit: &Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.clear_action_current(mount, window, cx)
            || self.clear.is_some()
            || !editor_current(
                revision,
                self.settings_revision,
                self.settings.is_some(),
                matches!(edit, Edit::Start),
            )
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        match edit {
            Edit::Start => {
                if snapshot.persistence() == InboxPersistence::Loading {
                    return;
                }
                self.settings = Some(SettingsEditor::new(snapshot.preferences(), window, cx));
            }
            Edit::Cancel => {
                self.settings = None;
                self.notice = None;
                self.focus.focus(window, cx);
            }
            Edit::Source(source, exclude) => {
                if let Some(editor) = &mut self.settings {
                    editor.draft.toggle_source(*source, *exclude);
                }
            }
            Edit::App(id, app, exclude) => {
                if self.selected.as_ref() != Some(id)
                    || snapshot.record(id).and_then(|r| r.app()) != Some(app.as_str())
                {
                    return;
                }
                if let Some(editor) = &mut self.settings {
                    editor.draft.toggle_app(app, *exclude);
                }
            }
            Edit::Windows(flag) => {
                if let Some(editor) = &mut self.settings {
                    editor.draft.toggle_windows_flag(*flag);
                }
            }
            Edit::Apply => {
                let Some(editor) = &self.settings else {
                    return;
                };
                let mut draft = editor.draft.clone();
                let days = editor
                    .days
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .unwrap_or_default();
                let maximum = editor
                    .maximum
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .unwrap_or_default();
                if !draft.set_limits(days, maximum) {
                    self.notice =
                        Some("Use 1–90 days, 1–5000 records and at most 256 apps per list.".into());
                } else if self.submit_change(|session| session.apply_inbox_preferences(&draft), cx)
                {
                    self.settings = None;
                    self.focus.focus(window, cx);
                }
            }
        }
        self.settings_revision = self.settings_revision.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn settings_controls(
        &self,
        snapshot: &InboxSnapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mount = self.mount;
        let revision = self.settings_revision;
        let busy = self.write_busy() || snapshot.persistence() == InboxPersistence::Loading;
        let button = |key: String, label: &'static str, selected: bool, edit: Edit| {
            let selectable = matches!(edit, Edit::Source(..) | Edit::App(..) | Edit::Windows(..));
            let control = Button::new(SharedString::from(key.clone()))
                .small()
                .label(label)
                .selected(selected)
                .disabled(busy)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.edit_settings(mount, revision, &edit, window, cx)
                }));
            if selectable {
                self.jump.choice(control, &key, label, !busy, cx)
            } else {
                self.jump.button(control, &key, label, !busy, cx)
            }
        };
        let Some(editor) = &self.settings else {
            return button(
                "inbox-settings".into(),
                "Inbox settings",
                false,
                Edit::Start,
            )
            .into_any_element();
        };
        let line = || {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .flex_shrink_0()
        };
        let mut controls = div().flex().flex_col().gap_1().flex_shrink_0()
            .child(Label::new("Inbox settings").id("inbox-settings-heading"))
            .child(Label::new("Pins prevent expiry and count toward the limit. New items may be omitted when pins fill it.").id("inbox-settings-pin-help"))
            .child(line().child(Label::new("Keep days (1–90)").id("inbox-settings-days-label"))
                .child(self.jump.input(Input::new(&editor.days).small().aria_label("Retention days").w(px(80.)),
                    "settings/days", "Retention days", &editor.days, cx))
                .child(Label::new("Maximum records (1–5000)").id("inbox-settings-maximum-label"))
                .child(self.jump.input(Input::new(&editor.maximum).small().aria_label("Maximum records").w(px(90.)),
                    "settings/maximum", "Maximum records", &editor.maximum, cx)))
            .child(Label::new("Mute hides the unread indicator. Exclude stops new notifications and keeps existing records.").id("inbox-settings-source-help"));
        for source in InboxSource::ALL {
            let (muted, excluded) = editor.draft.source_flags(source);
            let [label_id, mute_id, exclude_id] = source_control_ids(source);
            controls = controls.child(
                line()
                    .child(Label::new(source.label()).id(SharedString::from(label_id)))
                    .child(button(
                        mute_id,
                        "Mute unread indicator",
                        muted,
                        Edit::Source(source, false),
                    ))
                    .child(button(
                        exclude_id,
                        "Exclude new",
                        excluded,
                        Edit::Source(source, true),
                    )),
            );
        }
        if let Some(id) = &self.selected
            && let Some(app) = snapshot.record(id).and_then(|row| row.app())
        {
            let (muted, excluded) = editor.draft.app_flags(app);
            controls = controls.child(
                line()
                    .child(Label::new(format!("App: {app}")).id("inbox-settings-app-label"))
                    .child(button(
                        "inbox-mute-app".into(),
                        "Mute app unread indicator",
                        muted,
                        Edit::App(id.clone(), app.into(), false),
                    ))
                    .child(button(
                        "inbox-exclude-app".into(),
                        "Exclude app",
                        excluded,
                        Edit::App(id.clone(), app.into(), true),
                    )),
            );
        }
        let (capture, text, persist) = editor.draft.windows_flags();
        let access = windows_access(snapshot, &self.windows_consent);
        let request_enabled = !busy && editor.draft.current(snapshot)
            && can_request_windows_access(capture, snapshot.windows_capture_enabled(), access);
        controls = controls
            .child(Label::new("Windows notifications").id("inbox-settings-windows-heading"))
            .child(Label::new("Coverage includes current toasts exposed by Windows and changes observed during collection.").id("inbox-settings-windows-help"))
            .child(button("settings/windows/capture".into(), "Capture Windows notifications", capture, Edit::Windows(InboxWindowsFlag::Capture)))
            .child(button("settings/windows/text".into(), "Keep notification title and body in this session", text, Edit::Windows(InboxWindowsFlag::RetainText)))
            .child(button("settings/windows/persist".into(), "Keep Windows records across restarts", persist, Edit::Windows(InboxWindowsFlag::Persist)));
        if text && persist {
            controls = controls.child(Label::new("Windows notification text can be saved to this profile.").id("inbox-settings-windows-privacy"));
        }
        if matches!(access, InboxWindowsAccess::Off | InboxWindowsAccess::SetupRequired | InboxWindowsAccess::Unsupported) {
            controls = controls.child(Label::new("Windows capture setup is documented in docs/notification-inbox-windows.md.").id("inbox-settings-windows-setup"));
        }
        if access == InboxWindowsAccess::Denied {
            controls = controls.child(Label::new("You can review notification access in Windows privacy settings.").id("inbox-settings-windows-denied"));
        }
        controls = controls
            .child(Label::new(format!("Windows access · {}", access.label())).id("inbox-settings-windows-access"))
            .child(self.jump.button(
                Button::new("inbox-request-windows-access").small().label("Request Windows access")
                    .disabled(!request_enabled)
                    .on_click(cx.listener(move |view, _, window, cx| view.request_windows_access(mount, revision, window, cx))),
                "settings/windows/request", "Request Windows access", request_enabled, cx,
            ));
        controls
            .child(
                line()
                    .child(button(
                        "inbox-apply-settings".into(),
                        "Apply Inbox settings",
                        false,
                        Edit::Apply,
                    ))
                    .child(button(
                        "inbox-cancel-settings".into(),
                        "Cancel",
                        false,
                        Edit::Cancel,
                    )),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_access_requires_saved_opt_in_and_an_ungranted_permission() {
        use super::{can_request_windows_access, InboxWindowsAccess as Access};

        assert!(can_request_windows_access(true, true, Access::PermissionNotGranted));
        assert!(!can_request_windows_access(false, true, Access::PermissionNotGranted));
        assert!(!can_request_windows_access(true, false, Access::PermissionNotGranted));
        for access in [Access::Off, Access::SetupRequired, Access::Requesting, Access::Denied,
            Access::Allowed, Access::Active, Access::Disconnected, Access::Unsupported, Access::Error] {
            assert!(!can_request_windows_access(true, true, access));
        }
    }

    #[::core::prelude::v1::test]
    fn inbox_settings_source_rows_have_unique_stable_node_ids() {
        use super::{InboxSource, source_control_ids};
        let mut ids = std::collections::HashSet::new();
        for source in InboxSource::ALL {
            let controls = source_control_ids(source);
            assert_eq!(controls, source_control_ids(source));
            for id in controls {
                assert!(ids.insert(id.clone()), "duplicate Inbox settings ID {id}");
            }
        }
        assert_eq!(ids.len(), 3 * InboxSource::ALL.len());
    }

    #[::core::prelude::v1::test]
    fn inbox_settings_expanded_panel_draws_every_source_after_edits() {
        use super::*;
        use multi_launcher::platform::app_data::AppDataRoot;
        let directory = tempfile::tempdir().unwrap();
        let profile =
            AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let session = Arc::new(TimerSession::start(profile, Arc::new(|| {})).unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let snapshot = loop {
            if let Some(snapshot) = session.try_inbox_snapshot()
                && snapshot.persistence() != InboxPersistence::Loading
            {
                break snapshot;
            }
            assert!(std::time::Instant::now() < deadline, "Inbox did not load");
            std::thread::yield_now();
        };
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, view) = app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| InboxView::new(WeakEntity::new_invalid(), session.clone(), window, cx,
                    Arc::new(RestartAdmission::default()),
                    JumpModeController::new(false, Default::default(), Default::default())))
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                assert!(view.is_current(view.mount));
                assert!(!view.write_busy());
                view.clear = Some(ClearConfirmation { generation: 1, target: snapshot.clear_all() });
                assert!(view.write_busy());
                view.clear = None;
                view.settings = Some(SettingsEditor::new(snapshot.preferences(), window, cx));
                view.snapshot = Some(snapshot);
                cx.notify();
            });
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                let editor = view.settings.as_mut().unwrap();
                for source in InboxSource::ALL {
                    editor.draft.toggle_source(source, false);
                }
                for flag in [InboxWindowsFlag::Capture, InboxWindowsFlag::RetainText, InboxWindowsFlag::Persist] {
                    editor.draft.toggle_windows_flag(flag);
                }
                assert_eq!(editor.draft.windows_flags(), (true, true, true));
                cx.notify();
            });
            window.draw(cx).clear(cx);
            view.update(cx, |view, _| {
                let mount = view.mount;
                view.lifetime.retire();
                assert!(!view.is_current(mount));
            });
        });
        session.shutdown().unwrap();
    }

    #[::core::prelude::v1::test]
    fn inbox_cancel_and_reopen_reject_old_apply() {
        use super::editor_current;
        assert!(editor_current(1, 1, true, false));
        assert!(!editor_current(1, 2, false, false));
        assert!(editor_current(2, 2, false, true));
        assert!(!editor_current(1, 3, true, false));
        assert!(!editor_current(3, 3, true, true));
    }
}
