//! One Settings save across retained sections, including collapsed sections.
use super::*;
use multi_launcher::plugins::{
    omni_search::OmniSearchSettings, screenshot::ScreenshotPluginSettings,
};
use multi_launcher::settings::{
    MainPreferencesAcknowledgement as MainAck, MainRouteEdit, MainRouteSnapshot,
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement as Ack, ScopedSettingsError as SaveError,
    SettingsBooleanSaveToken,
};
use multi_launcher::{LauncherHotkeySaveEvent, LauncherHotkeySaveTicket, MainRouteReceipt};
use std::path::PathBuf;
#[cfg(windows)]
mod playback;

type Outcome = Result<Ack, SaveError>;
type Freeze = Box<dyn FnOnce(&SettingsBooleanSaveToken, &mut App)>;
type Current = Box<dyn Fn(u64, &App) -> bool>;
type Settle = Box<dyn FnOnce(Outcome, &mut App, Option<PathBuf>)>;
type Readback = Box<dyn Fn(&multi_launcher::settings::Settings) -> Result<(), String>>;
type SettleSnapshot<S> = Box<dyn FnOnce(u64, Result<S, SaveError>, &mut App)>;

type VerifyRoute = Box<dyn Fn(&MainRouteSnapshot, u64, &App) -> bool>;
type ReconcileRoute = Box<dyn Fn(&str, &mut App)>;

pub(super) struct RoutePlan {
    pub edit: MainRouteEdit,
    pub freeze: Freeze,
    pub current: Current,
    pub verify: VerifyRoute,
    pub reconcile: ReconcileRoute,
    pub settle: SettleSnapshot<MainRouteSnapshot>,
}

struct RouteCallbacks {
    current: Current,
    verify: VerifyRoute,
    reconcile: ReconcileRoute,
    settle: SettleSnapshot<MainRouteSnapshot>,
}

impl RoutePlan {
    fn freeze(self, token: &SettingsBooleanSaveToken, app: &mut App) -> RouteCallbacks {
        (self.freeze)(token, app);
        RouteCallbacks {
            current: self.current,
            verify: self.verify,
            reconcile: self.reconcile,
            settle: self.settle,
        }
    }
}

enum Writer {
    Preferences(Receiver<Result<MainAck, SaveError>>),
    #[cfg(windows)]
    Playback(playback::Pending),
    Route {
        ticket: LauncherHotkeySaveTicket<MainRouteReceipt>,
        wake: Arc<HashWakeSignal>,
        #[cfg(windows)]
        playback: Option<playback::RouteLease>,
    },
}

struct Written {
    preferences: MainAck,
    route: Option<(MainRouteSnapshot, u64)>,
}

impl Writer {
    async fn receive(
        self,
        route: Option<&RouteCallbacks>,
        cx: &mut AsyncApp,
    ) -> Result<Written, SaveError> {
        let disconnected = || {
            SaveError::CommittedUnverified(
                "The Settings writer ended without an acknowledgement.".into(),
            )
        };
        match self {
            #[cfg(windows)]
            Self::Playback(pending) => pending.receive(cx).await,
            Self::Preferences(receiver) => loop {
                match receiver.try_recv() {
                    Ok(result) => {
                        return result.map(|preferences| Written {
                            preferences,
                            route: None,
                        });
                    }
                    Err(TryRecvError::Disconnected) => return Err(disconnected()),
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            },
            Self::Route {
                ticket,
                wake,
                #[cfg(windows)]
                playback,
            } => {
                // The listener can report uncertainty before the authoritative
                // terminal result. Every wake drains all events in order.
                let (result, reconciliation_required) = 'events: {
                    while wake.wait().await {
                        loop {
                            match ticket.try_recv() {
                                Ok(LauncherHotkeySaveEvent::ReconciliationRequired(message)) => {
                                    if let Some(route) = route {
                                        cx.update(|app| (route.reconcile)(&message, app));
                                    }
                                }
                                Ok(LauncherHotkeySaveEvent::Completed {
                                    result,
                                    reconciliation_required,
                                }) => {
                                    break 'events (result, reconciliation_required);
                                }
                                Err(TryRecvError::Empty) => break,
                                Err(TryRecvError::Disconnected) => {
                                    break 'events (Err("The Settings writer ended without an acknowledgement.".into()), true);
                                }
                            }
                        }
                    }
                    (Err("The Settings writer ended without an acknowledgement.".into()), true)
                };
                #[cfg(windows)]
                if let Some(playback) = playback {
                    playback.finish(&result, reconciliation_required, cx)?;
                }
                terminal_route(result, reconciliation_required)
            }
        }
    }
}

fn terminal_route(
    result: Result<multi_launcher::LauncherHotkeySaveAcknowledgement<MainRouteReceipt>, String>,
    reconciliation_required: bool,
) -> Result<Written, SaveError> {
    if reconciliation_required {
        return Err(SaveError::CommittedUnverified(result.err().unwrap_or_else(
            || "The active shortcut installation could not be verified.".into(),
        )));
    }
    result
        .map(|ack| Written {
            preferences: ack.snapshot.preferences,
            route: Some((ack.snapshot.route, ack.applied.generation.0)),
        })
        .map_err(SaveError::Store)
}

fn select_route(
    shortcut: Option<RoutePlan>,
    jump: Option<RoutePlan>,
) -> Result<Option<RoutePlan>, String> {
    let (shortcut, jump) = match (shortcut, jump) {
        (Some(shortcut), Some(jump)) => (shortcut, jump),
        (shortcut, jump) => return Ok(shortcut.or(jump)),
    };
    let (MainRouteEdit::Shortcut(row, value), MainRouteEdit::Jump(before, desired)) =
        (shortcut.edit, jump.edit)
    else {
        return Err("The shortcut editors no longer match this Save.".into());
    };
    // One ticket owns both sections. Verify both projections before delivering
    // either terminal callback, including when only one section lost its mount.
    Ok(Some(RoutePlan {
        edit: MainRouteEdit::ShortcutAndJump {
            shortcut: (row, value),
            jump: (before, desired),
        },
        freeze: Box::new(move |token, app| {
            (shortcut.freeze)(token, app);
            (jump.freeze)(token, app);
        }),
        current: Box::new(move |id, app| {
            (shortcut.current)(id, app) && (jump.current)(id, app)
        }),
        verify: Box::new(move |snapshot, generation, app| {
            let MainRouteSnapshot::ShortcutAndJump(row, preferences) = snapshot else {
                return false;
            };
            (shortcut.verify)(&MainRouteSnapshot::Shortcut(row.clone()), generation, app)
                && (jump.verify)(&MainRouteSnapshot::Jump(preferences.clone()), generation, app)
        }),
        reconcile: Box::new(move |message, app| {
            (shortcut.reconcile)(message, app);
            (jump.reconcile)(message, app);
        }),
        settle: Box::new(move |id, result, app| {
            let (row, preferences) = match result {
                Ok(MainRouteSnapshot::ShortcutAndJump(row, preferences)) => (
                    Ok(MainRouteSnapshot::Shortcut(row)),
                    Ok(MainRouteSnapshot::Jump(preferences)),
                ),
                other => {
                    let error = other.err().unwrap_or_else(|| {
                        SaveError::CommittedUnverified("Incomplete shortcut and Jump receipt.".into())
                    });
                    (Err(error.clone()), Err(error))
                }
            };
            (shortcut.settle)(id, row, app);
            (jump.settle)(id, preferences, app);
        }),
    }))
}

/// These editors retain raw baseline information that cannot be reconstructed
/// from individual Settings leaves. The worker returns a new snapshot for each.
pub(super) struct Specialized<S, D> {
    pub baseline: S,
    pub desired: D,
    pub freeze: Freeze,
    pub current: Current,
    pub settle: SettleSnapshot<S>,
}

struct FrozenSnapshot<S, D> {
    request: u64,
    desired: D,
    current: Current,
    settle: SettleSnapshot<S>,
}

impl<S: Clone, D: Clone> Specialized<S, D> {
    fn request(&self) -> (S, D) {
        (self.baseline.clone(), self.desired.clone())
    }

    fn frozen(self, token: &SettingsBooleanSaveToken, app: &mut App) -> FrozenSnapshot<S, D> {
        (self.freeze)(token, app);
        FrozenSnapshot {
            request: token.id(),
            desired: self.desired,
            current: self.current,
            settle: self.settle,
        }
    }
}

impl<S, D> FrozenSnapshot<S, D> {
    fn finish(self, outcome: &Outcome, snapshot: Option<S>, app: &mut App) {
        let result = match outcome {
            Ok(_) => snapshot
                .ok_or_else(|| SaveError::CommittedUnverified("Missing Settings snapshot.".into())),
            Err(error) => Err(error.clone()),
        };
        (self.settle)(self.request, result, app);
    }
}

/// Each owner freezes its own typed plan. Only the sparse changes cross
/// the worker boundary. All callbacks run on the UI thread outside root.update.
pub(super) struct Participant {
    pub changes: Vec<Change>,
    pub freeze: Freeze,
    pub current: Current,
    pub readback: Option<Readback>,
    pub settle: Settle,
    pub abort: Box<dyn FnOnce(&mut App)>,
}

struct FrozenSection {
    changes: Vec<Change>,
    current: Current,
    readback: Option<Readback>,
    settle: Settle,
}

#[derive(Default)]
pub(super) struct FooterState {
    pending: Option<SettingsBooleanSaveToken>,
    feedback: std::cell::RefCell<Option<Feedback>>,
}

struct Feedback {
    message: String,
    _subscriptions: Vec<Subscription>,
}

impl FooterState {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn pending_token(&self) -> Option<SettingsBooleanSaveToken> {
        self.pending.clone()
    }

    fn owns(&self, id: u64) -> bool {
        self.pending.as_ref().is_some_and(|token| token.id() == id)
    }

    pub(super) fn message(&self) -> Option<String> {
        self.feedback
            .borrow()
            .as_ref()
            .map(|feedback| feedback.message.clone())
    }

    pub(super) fn retire_feedback(&self) {
        self.feedback.take();
    }
}

// Observe only section owners while feedback is visible. Focus, scrolling,
// disclosure and Settings search do not change the draft or dismiss an error.
fn observe_draft<V: 'static, D: PartialEq + 'static>(
    subscriptions: &mut Vec<Subscription>,
    owner: &Option<Entity<V>>,
    draft: impl Fn(&V, &App) -> D + 'static,
    cx: &mut Context<RootWindow>,
) {
    let Some(owner) = owner else {
        return;
    };
    let before = draft(owner.read(cx), cx);
    subscriptions.push(cx.observe(owner, move |root, view, cx| {
        if draft(view.read(cx), cx) != before {
            root.settings_footer.retire_feedback();
            cx.notify();
        }
    }));
}

fn publish(root: &RootWindow, message: String, cx: &mut Context<RootWindow>) {
    let mut watches = Vec::new();
    macro_rules! watch {
        ($field:ident, $method:ident, app) => {
            observe_draft(
                &mut watches,
                &root.$field,
                |view, app| (view.busy(), view.$method(app)),
                cx,
            );
        };
        ($field:ident, $method:ident) => {
            observe_draft(
                &mut watches,
                &root.$field,
                |view, _| (view.busy(), view.$method()),
                cx,
            );
        };
    }
    watch!(settings_search, restart_draft, app);
    watch!(settings_actions, restart_draft, app);
    observe_draft(
        &mut watches,
        &root.settings_hotkey,
        |view, app| {
            (
                view.busy(),
                view.restart_draft(app).filter(|draft| draft.dirty()),
            )
        },
        cx,
    );
    watch!(settings_omni, restart_draft);
    watch!(settings_screenshot, restart_draft);
    watch!(settings_dashboard, restart_draft);
    watch!(settings_shell, restart_draft);
    watch!(settings_mkmacro, restart_draft);
    watch!(settings_history, restart_draft);
    watch!(settings_color_picker, restart_draft, app);
    watch!(settings_browser_tabs, restart_draft);
    watch!(settings_calculator, restart_draft);
    watch!(settings_stopwatch, restart_draft, app);
    watch!(settings_diff, restart_draft);
    watch!(settings_radial, dirty, app);
    macro_rules! watch_inputs {
        ($field:ident) => {
            observe_draft(
                &mut watches,
                &root.$field,
                |view, app| {
                    let inputs = view.dirty().then(|| {
                        view.transfer_controls(app)
                            .into_iter()
                            .map(|control| control.input.read(app).value().to_string())
                            .collect::<Vec<_>>()
                    });
                    (view.busy(), inputs)
                },
                cx,
            );
        };
    }
    watch_inputs!(settings_virtual_desktop);
    watch_inputs!(settings_network);
    watch_inputs!(settings_file_search);
    root.settings_footer.feedback.replace(Some(Feedback {
        message,
        _subscriptions: watches,
    }));
}

fn combined_changes<'a>(
    sections: impl Iterator<Item = &'a [Change]>,
) -> Result<Vec<Change>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut changes = Vec::new();
    for section in sections {
        for change in section {
            if !seen.insert(change.field) {
                return Err(format!(
                    "Multiple sections attempted to save {:?}. No settings were saved.",
                    change.field
                ));
            }
            changes.push(change.clone());
        }
    }
    Ok(changes)
}

fn checked_result(changes: &[Change], result: Outcome) -> Outcome {
    result.and_then(|ack| {
        if settings_actions::ack_matches(changes, &ack) {
            Ok(ack)
        } else {
            Err(SaveError::CommittedUnverified(
                "The saved fields did not match the requested values.".into(),
            ))
        }
    })
}

fn checked_main_result(
    changes: &[Change],
    omni: Option<&OmniSearchSettings>,
    screenshot: Option<&ScreenshotPluginSettings>,
    ack: &MainAck,
) -> Outcome {
    if ack.omni.as_ref().map(|s| &s.values) != omni
        || ack.screenshot.as_ref().map(|s| &s.values) != screenshot
    {
        return Err(SaveError::CommittedUnverified(
            "The Omni Search or Screenshot snapshot did not match the request.".into(),
        ));
    }
    checked_result(changes, Ok(ack.scoped.clone()))
}

fn for_current_editor(result: Outcome, current: bool) -> Outcome {
    if result.is_ok() && !current {
        Err(SaveError::CommittedUnverified(
            "The Settings editor changed during the save.".into(),
        ))
    } else {
        result
    }
}

fn section_result(changes: &[Change], result: &Outcome) -> Outcome {
    match result {
        Ok(ack) => Ok(Ack {
            values: ack
                .values
                .iter()
                .filter(|(field, _)| changes.iter().any(|change| change.field == *field))
                .cloned()
                .collect(),
            persisted: ack.persisted,
        }),
        Err(error) => Err(error.clone()),
    }
}

fn status(changes: &[Change], result: &Outcome, recovery_error: Option<String>) -> String {
    match result {
        Ok(ack) => {
            let mut message = String::from("Settings saved.");
            if changes
                .iter()
                .any(|change| change.field == Field::DebugLogging)
            {
                message.push_str(" Restart to apply debug logging.");
            }
            if !ack.persisted
                && changes
                    .iter()
                    .any(|change| change.field == Field::PasteSequencesEscapeCancelEnabled)
            {
                message
                    .push_str(" Escape already matched on disk. Restart to apply it to playback.");
            }
            if let Some(error) = recovery_error {
                message.push_str(&format!(" Calculation Pad recovery failed. {error}"));
            }
            message
        }
        Err(SaveError::CommittedUnverified(error)) => format!(
            "Settings may have been written. {error} Close Settings and restart Multi Launcher to check the saved values."
        ),
        Err(error) => format!("Could not save Settings. {error}"),
    }
}

pub(super) fn save(
    owner: &WeakEntity<RootWindow>,
    mount: floating_workspace::MountIdentity,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(root) = owner.upgrade() else {
        return;
    };
    if !window.is_window_active() || window.has_active_dialog(cx) {
        return;
    }
    let state = root.read(cx);
    let Some(shell) = state.settings_editor.shell_receipt() else {
        return;
    };
    if !state.settings_editor.is_current(mount)
        || state.settings_editor.showing_theme()
        || state.settings_transition_busy(cx)
        || !state.settings_interaction_current(window, cx)
    {
        return;
    }
    let Some(permit) = state.restart_admission.admit() else {
        return;
    };
    let workers = state.settings_save_workers.clone();
    let path = state.settings_path.clone();
    let mut plans = Vec::<Participant>::new();
    let prepared = (|| {
        if let Some(message) = root.read(cx).settings_footer_blocker(cx) {
            return Err(message);
        }
        macro_rules! prepare {
            ($field:ident) => {
                if let Some(view) = root.read(cx).$field.clone() {
                    if let Some(plan) =
                        view.update(cx, |view, cx| view.prepare_footer(window, cx))?
                    {
                        plans.push(plan);
                    }
                }
            };
        }
        prepare!(settings_search);
        let actions = root
            .read(cx)
            .settings_actions
            .clone()
            .map(|view| view.update(cx, |view, cx| view.prepare_footer(window, cx)))
            .transpose()?
            .flatten();
        let playback = actions.and_then(|(plan, playback)| {
            plans.push(plan);
            playback
        });
        prepare!(settings_dashboard);
        prepare!(settings_shell);
        prepare!(settings_mkmacro);
        prepare!(settings_history);
        prepare!(settings_color_picker);
        prepare!(settings_virtual_desktop);
        prepare!(settings_network);
        prepare!(settings_browser_tabs);
        prepare!(settings_calculator);
        prepare!(settings_stopwatch);
        prepare!(settings_diff);
        prepare!(settings_file_search);
        let omni = root
            .read(cx)
            .settings_omni
            .clone()
            .map(|view| view.update(cx, |view, cx| view.prepare_footer(window, cx)))
            .transpose()?
            .flatten();
        let screenshot = root
            .read(cx)
            .settings_screenshot
            .clone()
            .map(|view| view.update(cx, |view, cx| view.prepare_footer(window, cx)))
            .transpose()?
            .flatten();
        let shortcut = root
            .read(cx)
            .settings_hotkey
            .clone()
            .map(|view| view.update(cx, |view, cx| view.prepare_footer(window, cx)))
            .transpose()?
            .flatten();
        let jump = root
            .read(cx)
            .settings_search
            .clone()
            .map(|view| view.update(cx, |view, cx| view.prepare_footer_jump(window, cx)))
            .transpose()?
            .flatten();
        let route = select_route(shortcut, jump)?;
        let changes = combined_changes(plans.iter().map(|plan| plan.changes.as_slice()))?;
        if changes.is_empty()
            && omni.is_none()
            && screenshot.is_none()
            && route.is_none()
            && playback.is_none()
        {
            return Err("No Settings changes to save.".into());
        }
        let controls = root
            .read(cx)
            .settings_transfer_controls(cx)
            .ok_or("Settings controls are not ready. Reopen Settings.")?;
        let pad = settings_actions::pad_preference_change(&changes)
            .map(|desired| {
                calculation_pad::recovery::SettingsPreference::reserve(&root, desired, cx)
            })
            .transpose()?;
        let categories = omni.as_ref().map(Specialized::request);
        let capture = screenshot.as_ref().map(Specialized::request);
        let dispatched = if let (Some(plan), Some(chords)) = (&route, playback.as_ref()) {
            #[cfg(windows)]
            {
                playback::begin_route(
                    &root,
                    (chords.0.clone(), chords.1.clone()),
                    changes.clone(),
                    categories,
                    capture,
                    plan.edit.clone(),
                    cx,
                )
            }
            #[cfg(not(windows))]
            {
                let _ = (plan, chords);
                Err("Playback shortcut editing requires Windows.".into())
            }
        } else if let Some(plan) = &route {
            let wake = Arc::new(HashWakeSignal::default());
            let notify = wake.clone();
            workers
                .begin_main_route_save(
                    path.clone(),
                    changes.clone(),
                    categories,
                    capture,
                    plan.edit.clone(),
                    Arc::new(move || notify.notify()),
                )
                .map(|ticket| {
                    let token = ticket.token();
                    (Writer::Route {
                        ticket,
                        wake,
                        #[cfg(windows)]
                        playback: None,
                    }, token)
                })
        } else if let Some(chords) = playback {
            #[cfg(windows)]
            {
                playback::begin(&root, chords, changes.clone(), categories, capture, cx)
            }
            #[cfg(not(windows))]
            {
                let _ = chords;
                Err("Playback shortcut editing requires Windows.".into())
            }
        } else {
            workers
                .begin_main_preferences_save(path.clone(), changes.clone(), categories, capture)
                .map(|(receiver, token)| (Writer::Preferences(receiver), token))
        };
        match dispatched {
            Ok((writer, token)) => Ok((
                changes, controls, pad, writer, token, omni, screenshot, route,
            )),
            Err(error) => {
                if let Some(pad) = pad {
                    pad.cancel(cx);
                }
                Err(error)
            }
        }
    })();
    let (changes, controls, pad, writer, token, omni, screenshot, route) = match prepared {
        Ok(values) => values,
        Err(message) => {
            for plan in plans {
                (plan.abort)(cx);
            }
            root.update(cx, |state, cx| {
                publish(state, message, cx);
                cx.notify();
            });
            return;
        }
    };
    root.update(cx, |state, cx| {
        state.settings_footer.pending = Some(token.clone());
        state.settings_footer.retire_feedback();
        state.set_settings_transfer_controls_readonly(&controls, true, cx);
        cx.notify();
    });
    let omni = omni.map(|plan| plan.frozen(&token, cx));
    let screenshot = screenshot.map(|plan| plan.frozen(&token, cx));
    let frozen = plans
        .into_iter()
        .map(|plan| {
            (plan.freeze)(&token, cx);
            FrozenSection {
                changes: plan.changes,
                current: plan.current,
                readback: plan.readback,
                settle: plan.settle,
            }
        })
        .collect::<Vec<_>>();
    let route = route.map(|plan| plan.freeze(&token, cx));
    cx.spawn(async move |cx| {
        let _permit = permit;
        let plain = matches!(&writer, Writer::Preferences(_));
        let receipt = writer.receive(route.as_ref(), cx).await;
        if plain || !matches!(&receipt, Err(SaveError::CommittedUnverified(_))) {
            workers.acknowledge_boolean_preference_save(token.id());
        }
        let mut result = match &receipt {
            Ok(ack) => checked_main_result(
                &changes,
                omni.as_ref().map(|plan| &plan.desired),
                screenshot.as_ref().map(|plan| &plan.desired),
                &ack.preferences,
            ),
            Err(error) => Err(error.clone()),
        };
        // Some runtime projections need the complete canonical object, including
        // unchanged siblings. Verify all of them against one read before adoption.
        if result.is_ok() && frozen.iter().any(|plan| plan.readback.is_some()) {
            let read = workers.begin_scoped_preferences_read(path.clone());
            let snapshot = cx
                .background_executor()
                .spawn(async move {
                    read.and_then(|reader| reader.recv().map_err(|error| error.to_string())?)
                })
                .await;
            let verified = snapshot.and_then(|settings| {
                frozen
                    .iter()
                    .filter_map(|plan| plan.readback.as_ref())
                    .try_for_each(|verify| verify(&settings))
            });
            if let Err(error) = verified {
                result = Err(SaveError::CommittedUnverified(error));
            }
        }
        // A committed recovery preference still owns its ordered snapshot or
        // clear if the editing host has retired before the worker replies.
        let mut recovery_error = None;
        if let Some(pad) = pad {
            match &result {
                Ok(_) => recovery_error = pad.committed(cx).await.err(),
                Err(SaveError::CommittedUnverified(_)) => pad.unverified(cx).await,
                Err(_) => cx.update(|app| pad.cancel(app)),
            }
        }
        let dashboard_path = result.as_ref().ok().and_then(|ack| {
            ack.values
                .iter()
                .find_map(|(field, value)| match (field, value) {
                    (Field::DashboardConfigPath, Value::OptionalText(path)) => Some(path.clone()),
                    _ => None,
                })
        });
        let resolved = if let Some(path) = dashboard_path {
            Some(
                cx.background_executor()
                    .spawn(async move {
                        multi_launcher::dashboard::config::DashboardConfig::path_for(
                            path.as_deref().unwrap_or("dashboard.json"),
                        )
                    })
                    .await,
            )
        } else {
            None
        };
        cx.update(|app| {
            let state = root.read(app);
            let current = state.settings_footer.owns(token.id())
                && state.settings_path == path
                && shell.is_current(&state.settings_editor)
                && state
                    .settings_editor
                    .shell_receipt()
                    .is_some_and(|actual| actual.matches_exact(&shell))
                && frozen.iter().all(|plan| (plan.current)(token.id(), app))
                && omni
                    .as_ref()
                    .is_none_or(|plan| (plan.current)(token.id(), app))
                && screenshot
                    .as_ref()
                    .is_none_or(|plan| (plan.current)(token.id(), app))
                && route
                    .as_ref()
                    .is_none_or(|plan| (plan.current)(token.id(), app));
            if let Ok(written) = &receipt {
                let route_verified =
                    match (&route, &written.route) {
                        (None, None) => true,
                        (Some(plan), Some((snapshot, generation))) => {
                            state.invocation.turn().is_some_and(|turn| {
                                turn.current() && turn.generation() == *generation
                            }) && (plan.verify)(snapshot, *generation, app)
                        }
                        _ => false,
                    };
                if !route_verified {
                    result = Err(SaveError::CommittedUnverified(
                        "The saved shortcut could not be confirmed active.".into(),
                    ));
                }
            }
            let result = for_current_editor(result, current);
            root.update(app, |state, cx| {
                if state.settings_footer.owns(token.id()) {
                    state.restore_settings_transfer_controls_readonly(&controls, cx);
                }
            });
            let (omni_ack, screenshot_ack, route_ack) = receipt
                .map(|ack| (ack.preferences.omni, ack.preferences.screenshot, ack.route))
                .unwrap_or_default();
            if let Some(plan) = route {
                let terminal = match &result {
                    Ok(_) => route_ack.map(|(snapshot, _)| snapshot).ok_or_else(|| {
                        SaveError::CommittedUnverified("Missing shortcut receipt.".into())
                    }),
                    Err(error) => Err(error.clone()),
                };
                (plan.settle)(token.id(), terminal, app);
            }
            if let Some(plan) = omni {
                plan.finish(&result, omni_ack, app);
            }
            if let Some(plan) = screenshot {
                plan.finish(&result, screenshot_ack, app);
            }
            for plan in frozen {
                (plan.settle)(
                    section_result(&plan.changes, &result),
                    app,
                    resolved.clone(),
                );
            }
            root.update(app, |state, cx| {
                if !state.settings_footer.owns(token.id()) {
                    return;
                }
                state.settings_footer.pending = None;
                publish(state, status(&changes, &result, recovery_error), cx);
                for message in [
                    &mut state.restart_status,
                    &mut state.settings_editor.status,
                    &mut state.settings_editor.restart_status,
                ] {
                    if message.as_deref() == Some(SETTINGS_FOOTER_WAIT) {
                        *message = None;
                    }
                }
                state.finish_deferred_preference_close(
                    !matches!(result, Ok(_) | Err(SaveError::Cancelled)),
                    cx,
                );
                cx.notify();
            });
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{
        Ack, Change, Field, SaveError, Value, checked_result, combined_changes, for_current_editor,
        section_result, status,
    };

    #[test]
    fn settings_footer_route_requires_one_listener_and_preserves_uncertainty() {
        use super::{MainRouteEdit, MainRouteSnapshot, RoutePlan, select_route};
        use multi_launcher::settings::{JumpPreferences, Settings};
        use std::{cell::Cell, rc::Rc};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"hotkey":"F2","paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let row = Settings::shortcut_edit_snapshots(&path).unwrap()[0].clone();
        let preferences = Settings::jump_preferences_snapshot(&path).unwrap();
        let shortcut = MainRouteEdit::Shortcut(row.clone(), Some("Ctrl+F9".into()));
        let jump = MainRouteEdit::Jump(preferences.clone(),
            JumpPreferences::parse(true, "Shift+Space", "QWER").unwrap());
        let delivered = Rc::new(Cell::new(0_u8));
        let plan = |edit, bit| {
            let delivered = delivered.clone();
            RoutePlan {
                edit,
                freeze: Box::new(|_, _| {}),
                current: Box::new(move |id, _| id == 11 || bit == 1),
                verify: Box::new(move |snapshot, generation, _| generation == 5 && matches!(
                    (bit, snapshot), (1, MainRouteSnapshot::Shortcut(_)) | (2, MainRouteSnapshot::Jump(_))
                )),
                reconcile: Box::new(|_, _| {}),
                settle: Box::new(move |id, result, _| {
                    assert_eq!(id, 11);
                    assert!(matches!(result, Err(SaveError::CommittedUnverified(_))));
                    delivered.set(delivered.get() | bit);
                }),
            }
        };
        assert!(select_route(Some(plan(jump.clone(), 2)), Some(plan(shortcut.clone(), 1))).is_err());
        assert!(matches!(select_route(None, Some(plan(jump.clone(), 2))).unwrap().unwrap().edit,
            MainRouteEdit::Jump(..)));
        let combined = select_route(Some(plan(shortcut, 1)), Some(plan(jump, 2))).unwrap().unwrap();
        assert!(matches!(combined.edit, MainRouteEdit::ShortcutAndJump { .. }));
        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            assert!((combined.current)(11, cx));
            assert!(!(combined.current)(12, cx));
            let both = MainRouteSnapshot::ShortcutAndJump(row.clone(), preferences);
            assert!((combined.verify)(&both, 5, cx));
            assert!(!(combined.verify)(&both, 4, cx));
            let incomplete = MainRouteSnapshot::Shortcut(row);
            assert!(!(combined.verify)(&incomplete, 5, cx));
            (combined.settle)(11, Ok(incomplete), cx);
        });
        assert_eq!(delivered.get(), 3);
        assert!(matches!(
            super::terminal_route(Err("rejected".into()), false),
            Err(SaveError::Store(message)) if message == "rejected"
        ));
        assert!(matches!(
            super::terminal_route(Err("unconfirmed".into()), true),
            Err(SaveError::CommittedUnverified(message)) if message == "unconfirmed"
        ));
    }

    fn edit(field: Field) -> Change {
        Change {
            field,
            baseline: Value::Bool(false),
            desired: Value::Bool(true),
        }
    }

    #[test]
    fn settings_footer_checks_all_requested_snapshots_before_projecting_ordinary_fields() {
        use multi_launcher::settings::Settings;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let omni = Settings::omni_preferences_snapshot(&path).unwrap();
        let screenshot = Settings::screenshot_preferences_snapshot(&path).unwrap();
        let changes = [edit(Field::QueryAutocomplete)];
        let mut ack = super::MainAck {
            scoped: Ack {
                values: vec![(Field::QueryAutocomplete, Value::Bool(true))],
                persisted: true,
            },
            omni: Some(omni.clone()),
            screenshot: Some(screenshot.clone()),
        };
        let check = |ack: &super::MainAck| {
            super::checked_main_result(&changes, Some(&omni.values), Some(&screenshot.values), ack)
        };
        assert!(check(&ack).is_ok());
        assert!(super::checked_main_result(&changes, None, None, &ack).is_err());
        ack.omni = None;
        assert!(matches!(
            check(&ack),
            Err(SaveError::CommittedUnverified(_))
        ));
        ack.omni = Some(omni.clone());
        ack.screenshot = None;
        assert!(check(&ack).is_err());
        ack.screenshot = Some(screenshot.clone());
        ack.screenshot.as_mut().unwrap().values.screenshot_dir = "different".into();
        assert!(check(&ack).is_err());
        ack.screenshot = Some(screenshot.clone());
        ack.omni.as_mut().unwrap().values.include_apps = !omni.values.include_apps;
        assert!(check(&ack).is_err());
        ack.omni = Some(omni.clone());
        ack.scoped.values.clear();
        assert!(check(&ack).is_err());
        assert!(
            super::checked_main_result(&[], Some(&omni.values), Some(&screenshot.values), &ack)
                .is_ok()
        );
    }

    #[test]
    fn settings_footer_feedback_survives_inspection_and_retires_on_local_save() {
        let state = super::FooterState::default();
        state.feedback.replace(Some(super::Feedback {
            message: "Recheck the requested value.".into(),
            _subscriptions: Vec::new(),
        }));
        assert_eq!(
            state.message().as_deref(),
            Some("Recheck the requested value.")
        );
        assert!(state.message().is_some());
        state.retire_feedback();
        state.retire_feedback();
        assert!(state.message().is_none());
        assert!(!state.busy());
    }

    #[test]
    fn settings_footer_rejects_overlapping_owners_before_dispatch() {
        let search = [edit(Field::QueryAutocomplete)];
        let other = [edit(Field::EnableToasts), edit(Field::QueryAutocomplete)];
        let error = combined_changes([&search[..], &other[..]].into_iter()).unwrap_err();
        assert!(error.contains("QueryAutocomplete"));
    }

    #[test]
    fn settings_footer_projects_only_complete_acknowledgements_to_each_owner() {
        let search = [edit(Field::QueryAutocomplete)];
        let actions = [
            edit(Field::DebugLogging),
            edit(Field::PasteSequencesEscapeCancelEnabled),
        ];
        let combined = combined_changes([&search[..], &actions[..]].into_iter()).unwrap();
        let ack = Ack {
            values: combined
                .iter()
                .rev()
                .map(|edit| (edit.field, edit.desired.clone()))
                .collect(),
            persisted: false,
        };
        let result = checked_result(&combined, Ok(ack.clone()));
        for changes in [&search[..], &actions[..]] {
            let subset = section_result(changes, &result).unwrap();
            assert!(!subset.persisted);
            assert!(super::settings_actions::ack_matches(changes, &subset));
        }
        let message = status(&combined, &result, None);
        assert!(message.contains("debug logging") && message.contains("playback"));
        let mut incomplete = ack.clone();
        incomplete.values.pop();
        let mut wrong = ack.clone();
        wrong.values[0].1 = Value::Bool(false);
        let mut duplicate = ack.clone();
        duplicate.values[0] = ack.values[1].clone();
        for broken in [incomplete, wrong, duplicate] {
            let result = checked_result(&combined, Ok(broken));
            for changes in [&search[..], &actions[..]] {
                assert!(matches!(
                    section_result(changes, &result),
                    Err(SaveError::CommittedUnverified(_))
                ));
            }
        }
    }

    #[test]
    fn settings_footer_stale_owner_blocks_all_projections_but_preserves_worker_errors() {
        let ack = Ack {
            values: vec![(Field::EnableToasts, Value::Bool(true))],
            persisted: true,
        };
        assert_eq!(for_current_editor(Ok(ack.clone()), true), Ok(ack.clone()));
        assert!(matches!(
            for_current_editor(Ok(ack), false),
            Err(SaveError::CommittedUnverified(_))
        ));
        for error in [
            SaveError::Conflict(Field::EnableToasts),
            SaveError::Cancelled,
        ] {
            assert_eq!(for_current_editor(Err(error.clone()), false), Err(error));
        }
    }
}
