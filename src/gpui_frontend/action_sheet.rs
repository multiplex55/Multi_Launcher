use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::gui::action_sheet::ActionSheetChoices;
use multi_launcher::history::{self, HistoryPin};
use multi_launcher::universal_actions::{PinCapability, UniversalAction};

mod secondary;

#[derive(Clone)]
pub(super) enum SheetTimerWatch {
    Timer(timer_search::SheetTarget),
    Stopwatch(stopwatch_search::SheetTarget),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum SheetTimerWatchOperation {
    Timer(multi_launcher::commands::TimerCommand),
    Stopwatch(multi_launcher::commands::TimerCommand),
    CopyStopwatch,
}

impl SheetTimerWatch {
    pub(super) fn capture(root: &RootWindow, result: &LauncherSearchResult, query: &str,
        generation: u64, index: usize, cx: &App) -> Option<Self>
    {
        let target = timer_search::SheetTarget::capture(root, result, query, generation, index, cx).map(Self::Timer)
            .or_else(|| stopwatch_search::SheetTarget::capture(root, result, query, generation, index, cx).map(Self::Stopwatch))?;
        target.current(root, query, generation, index, cx).then_some(target)
    }

    pub(super) fn current(&self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App) -> bool {
        if !unique_sheet_row(&root.launcher_results, |result| self.matches_result(result))
            .is_some_and(|(row, _)| row == index)
        {
            return false;
        }
        match self {
            Self::Timer(target) => target.current(root, query, generation, index, cx),
            Self::Stopwatch(target) => target.current(root, query, generation, index, cx),
        }
    }

    fn matches_result(&self, result: &LauncherSearchResult) -> bool {
        match self {
            Self::Timer(target) => target.matches_result(result),
            Self::Stopwatch(target) => target.matches_result(result),
        }
    }

    pub(super) fn membership_current(&self, root: &RootWindow) -> bool {
        match self {
            Self::Timer(target) => target.membership_current(root),
            Self::Stopwatch(target) => target.membership_current(root),
        }
    }

    fn presentation_current(&self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App) -> bool {
        let Some((row, _)) = unique_sheet_row(&root.launcher_results, |result| self.matches_result(result)) else { return false; };
        if row != index || root.launcher_results.resolve_result(generation, index, query).is_none() { return false; }
        match self {
            Self::Timer(target) => target.presentation_current(root, query),
            Self::Stopwatch(target) => target.current(root, query, generation, index, cx),
        }
    }

    fn captured_action(&self) -> &Action {
        match self {
            Self::Timer(target) => &target.entry.action,
            Self::Stopwatch(target) => &target.entry.action,
        }
    }

    // A command may reach deferred preflight after a clock publication.
    pub(super) fn current_published(&self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App) -> bool {
        self.published_position(root, query, generation, index, cx).is_some()
    }

    pub(super) fn published_position(&self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App)
        -> Option<(u64, usize)>
    {
        if root.launcher_results.query != query { return None; }
        if root.launcher_results.generation == generation {
            return self.current(root, query, generation, index, cx).then_some((generation, index));
        }
        let (row, _) = unique_sheet_row(&root.launcher_results, |result| self.matches_result(result))?;
        let generation = root.launcher_results.generation;
        self.current(root, query, generation, row, cx).then_some((generation, row))
    }

    pub(super) fn set_resolution_state(&self, context: &mut ActionResolutionContext<'_>) {
        match self {
            Self::Timer(target) => context.timer_paused = Some(target.occurrence.paused),
            Self::Stopwatch(target) => context.stopwatch_paused = Some(target.watch.paused),
        }
    }

    /// Include stock disabled pause/resume choices while keeping their commands
    /// unavailable. The opposite state is used only to validate their identity.
    pub(super) fn context_recognizes(&self, choice: &UniversalAction) -> bool {
        let (target, paused, action) = match self {
            Self::Timer(target) => (multi_launcher::universal_actions::ActionTarget::Timer { id: target.occurrence.id },
                target.occurrence.paused, &target.entry.action),
            Self::Stopwatch(target) => (multi_launcher::universal_actions::ActionTarget::Stopwatch { id: target.watch.id },
                target.watch.paused, &target.entry.action),
        };
        sheet_timer_watch_context_recognizes(&target, paused, action, choice)
    }

    pub(super) fn operation(&self, choice: &UniversalAction) -> Option<SheetTimerWatchOperation> {
        use multi_launcher::universal_actions::ActionTarget;
        match self {
            Self::Timer(target) => sheet_timer_watch_operation(
                &ActionTarget::Timer { id: target.occurrence.id }, target.occurrence.paused, &target.entry.action, choice),
            Self::Stopwatch(target) => sheet_timer_watch_operation(
                &ActionTarget::Stopwatch { id: target.watch.id }, target.watch.paused, &target.entry.action, choice),
        }
    }

    pub(super) fn action(&self, operation: &SheetTimerWatchOperation) -> Option<Action> {
        use multi_launcher::commands::TimerCommand;
        let (desc, verb, id) = match (self, operation) {
            (Self::Timer(target), SheetTimerWatchOperation::Timer(command)) => match command {
                TimerCommand::Pause(id) if *id == target.occurrence.id && !target.occurrence.paused => ("Timer", "pause", *id),
                TimerCommand::Resume(id) if *id == target.occurrence.id && target.occurrence.paused => ("Timer", "resume", *id),
                TimerCommand::Cancel(id) if *id == target.occurrence.id => ("Timer", "cancel", *id),
                _ => return None,
            },
            (Self::Stopwatch(target), SheetTimerWatchOperation::Stopwatch(command)) => match command {
                TimerCommand::StopwatchPause(id) if *id == target.watch.id && !target.watch.paused => ("Stopwatch", "pause", *id),
                TimerCommand::StopwatchResume(id) if *id == target.watch.id && target.watch.paused => ("Stopwatch", "resume", *id),
                TimerCommand::StopwatchStop(id) if *id == target.watch.id => ("Stopwatch", "stop", *id),
                _ => return None,
            },
            (Self::Stopwatch(target), SheetTimerWatchOperation::CopyStopwatch) => {
                let mut action = target.entry.action.clone();
                action.label = "Copy Time".into();
                return Some(action);
            }
            _ => return None,
        };
        Some(Action { label: format!("{} {desc} {id}", match verb {
            "pause" => "Pause", "resume" => "Resume", "cancel" => "Remove", _ => "Stop",
        }), desc: desc.into(), action: format!("{}:{verb}:{id}", desc.to_ascii_lowercase()), args: None })
    }
}

fn sheet_timer_watch_context_recognizes(
    target: &multi_launcher::universal_actions::ActionTarget, paused: bool, action: &Action, choice: &UniversalAction,
) -> bool {
    use multi_launcher::universal_actions::{ActionAvailability, ActionSafety, action_ids};
    if !choice.effective_presentation(ActionSurface::ContextMenu).visible { return false; }
    let destructive = choice.id == action_ids::TIMER_CANCEL || choice.id == action_ids::STOPWATCH_STOP;
    if choice.safety != if destructive { ActionSafety::Destructive } else { ActionSafety::Normal } {
        return false;
    }
    let mut candidate = choice.clone();
    candidate.availability = ActionAvailability::Available;
    sheet_timer_watch_operation(target, paused, action, &candidate).is_some()
        || (!choice.is_available() && sheet_timer_watch_operation(target, !paused, action, &candidate).is_some())
}

fn unique_sheet_row(
    results: &LauncherSearchResults, mut matches: impl FnMut(&LauncherSearchResult) -> bool,
) -> Option<(usize, &LauncherSearchResult)> {
    let mut matching = results.actions.iter().enumerate().filter(|(_, result)| matches(result));
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

// Generic actions also carry the captured label. Update only those that
// explicitly refer to the verified Show action; typed mutations keep their
// original receipt and are checked by their owner.
fn rebind_timer_watch_operation(operation: &mut UniversalActionOperation, captured: &Action, current: &Action) {
    let action = match operation {
        UniversalActionOperation::InvokePrimary(action)
        | UniversalActionOperation::UiIntent(UniversalUiIntent::AddFavorite { action })
        | UniversalActionOperation::UiIntent(UniversalUiIntent::PinResult { action, .. })
        | UniversalActionOperation::UiIntent(UniversalUiIntent::ReplacePin { action, .. })
        | UniversalActionOperation::UiIntent(UniversalUiIntent::UnpinResult { action }) => action,
        _ => return,
    };
    if action == captured { *action = current.clone(); }
}

fn sheet_timer_watch_operation(
    target: &multi_launcher::universal_actions::ActionTarget, paused: bool, original: &Action,
    choice: &UniversalAction,
) -> Option<SheetTimerWatchOperation> {
    use multi_launcher::commands::TimerCommand;
    use multi_launcher::universal_actions::{ActionTarget, action_ids};
    if !choice.is_available() || &choice.target != target { return None; }
    match (target, &choice.operation) {
        (ActionTarget::Timer { id },
            UniversalActionOperation::Command { command: Command::Timer(command), original_action })
            if original_action == original => {
            let expected = if paused {
                (action_ids::TIMER_RESUME, TimerCommand::Resume(*id))
            } else {
                (action_ids::TIMER_PAUSE, TimerCommand::Pause(*id))
            };
            if (choice.id == expected.0 && command == &expected.1)
                || (choice.id == action_ids::TIMER_CANCEL && command == &TimerCommand::Cancel(*id)) {
                Some(SheetTimerWatchOperation::Timer(command.clone()))
            } else { None }
        }
        (ActionTarget::Stopwatch { id },
            UniversalActionOperation::Command { command: Command::Timer(command), original_action })
            if original_action == original => {
            let expected = if paused {
                (action_ids::STOPWATCH_RESUME, TimerCommand::StopwatchResume(*id))
            } else {
                (action_ids::STOPWATCH_PAUSE, TimerCommand::StopwatchPause(*id))
            };
            if (choice.id == expected.0 && command == &expected.1)
                || (choice.id == action_ids::STOPWATCH_STOP && command == &TimerCommand::StopwatchStop(*id)) {
                Some(SheetTimerWatchOperation::Stopwatch(command.clone()))
            } else { None }
        }
        (ActionTarget::Stopwatch { id },
            UniversalActionOperation::UiIntent(UniversalUiIntent::CopyStopwatchTime { id: copy_id }))
            if id == copy_id && choice.id == action_ids::STOPWATCH_COPY_TIME =>
                Some(SheetTimerWatchOperation::CopyStopwatch),
        _ => None,
    }
}

impl RootWindow {
    pub(super) fn queue_radial_missing(
        &mut self, binding: multi_launcher::radial::dynamic::FrozenBinding,
        projection: Arc<missing_search::RadialProjection>, index: usize,
        current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
        config: multi_launcher::radial::model::ConfigRevision, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use multi_launcher::radial::dynamic::FrozenBinding;
        let FrozenBinding::Runtime { selected_action, action_id, .. } = &binding else {
            anyhow::bail!("The radial Missing target changed.");
        };
        anyhow::ensure!(current() && *action_id == multi_launcher::universal_actions::action_ids::RESULT_EXECUTE
            && projection.root_matches(self, selected_action, index), "The radial Missing target changed.");
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && window.is_window_active() {
            return self.dispatch_radial_missing(&binding, projection, index, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let command = missing_search::edit_command(selected_action).ok_or_else(|| anyhow::anyhow!("The Missing target cannot be edited."))?;
        let reveal = radial_saved_actions::Reveal {
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), config, foreground,
            keyboard_target: None, binding, command, snippet: None, window_close: None,
            file_search: None, note_history: None, mention: None, todo: None,
            tempfile_ui: None, missing: Some((projection, index)), current, _permit: permit,
        };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)),
            "The launcher could not accept the radial Missing target.");
        Ok(())
    }

    pub(super) fn dispatch_radial_missing(
        &mut self, binding: &multi_launcher::radial::dynamic::FrozenBinding,
        projection: Arc<missing_search::RadialProjection>, index: usize,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use multi_launcher::radial::dynamic::FrozenBinding;
        let FrozenBinding::Runtime { selected_action: action, action_id, .. } = binding else {
            anyhow::bail!("The radial Missing target changed.");
        };
        let action = action.clone();
        let native = self.native_window.ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let focus = window.focused(cx).ok_or_else(|| anyhow::anyhow!("The launcher has no focus."))?;
        let host_current = |root: &RootWindow, window: &mut Window, cx: &mut Context<Self>| {
            current() && projection.root_matches(root, &action, index)
                && !root.restart_admission.is_fenced() && root.native_window == Some(native)
                && root.root_window == Some(window.window_handle()) && window.is_window_active()
                && !window.has_active_prompt() && !window.has_active_dialog(cx)
                && checked_native_window(window) == Ok(Some(native))
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                && focus.is_focused(window) && root.external_owner_is_current(Some(&focus), window, cx)
                && root.app_editor.accepts_external_drop() && root.app_editor.sheet_lease.is_none()
        };
        anyhow::ensure!(*action_id == multi_launcher::universal_actions::action_ids::RESULT_EXECUTE && host_current(self, window, cx),
            "The launcher cannot accept the radial Missing target.");
        let target = multi_launcher::actions::custom_action_row_target(&self.search_catalog.canonical_saved, index)
            .ok_or_else(|| anyhow::anyhow!("The saved target changed."))?;
        let permit = self.restart_admission.admit().ok_or_else(|| anyhow::anyhow!("The launcher is restarting."))?;
        let canonical = self.search_catalog.canonical_saved.clone();
        let canonical_revision = self.search_catalog.canonical_revision;
        let path = self.app_data_root.path().to_path_buf();
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let blur_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let inactive = lease.clone();
        let active_guard = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.store(false, Ordering::Release); }
        });
        self.app_editor.sheet_lease = Some(lease.clone());
        let worker_action = action.clone();
        let task = cx.background_executor().spawn(async move {
            anyhow::ensure!(matches!(multi_launcher::target_repair::inspect_target(&worker_action.action),
                multi_launcher::target_repair::TargetInspection::Missing), "Missing target changed; check again");
            add_action::load_canonical_app_catalog(&path).map(|(_, snapshot)| snapshot).map_err(anyhow::Error::msg)
        });
        let host = window.window_handle();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let _guards = (blur_guard, active_guard);
            let result = task.await;
            let fallback = root.clone();
            let fallback_lease = lease.clone();
            let delivered = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.app_editor.sheet_lease.as_ref().is_some_and(|value| Arc::ptr_eq(value, &lease)) { return; }
                    root.app_editor.sheet_lease = None;
                    let valid = lease.load(Ordering::Acquire) && current()
                        && root.search_catalog.canonical_revision == canonical_revision
                        && root.search_catalog.canonical_saved.as_ref() == canonical.as_ref()
                        && projection.root_matches(root, &action, index)
                        && !root.restart_admission.is_fenced() && root.native_window == Some(native)
                        && root.root_window == Some(window.window_handle()) && window.is_window_active()
                        && !window.has_active_prompt() && !window.has_active_dialog(cx)
                        && focus.is_focused(window) && root.external_owner_is_current(Some(&focus), window, cx)
                        && checked_native_window(window) == Ok(Some(native))
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                        && root.app_editor.accepts_external_drop();
                    if valid && lease.compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        match result {
                            Ok(snapshot) if snapshot.rows.as_slice() == canonical.as_ref() => {
                                root.install_saved_app_action(snapshot, index, action, target, false, focus, window, cx);
                            }
                            _ => {
                                projection.invalidate();
                                root.launcher_search_error = Some("Missing target changed; check again.".into());
                            }
                        }
                    }
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = fallback.update(cx, |root, cx| {
                    if root.app_editor.sheet_lease.as_ref().is_some_and(|value| Arc::ptr_eq(value, &fallback_lease)) {
                        root.app_editor.sheet_lease = None;
                        cx.notify();
                    }
                });
            }
        }).detach();
        Ok(())
    }
}

pub(super) struct Sheet {
    serial: u64,
    generation: u64,
    row: usize,
    query: String,
    result: LauncherSearchResult,
    favorite_version: Option<u64>,
    process_switch: Option<process_search::Authority>,
    saved_row: Option<(u64, usize, multi_launcher::actions::CustomActionRowTarget)>,
    saved_association: Option<context_authoring::SavedAssociation>,
    omni_child: Option<(multi_launcher::plugins::omni_search::OmniSource, Arc<omni_search::Projection>)>,
    revision: u64,
    return_focus: FocusHandle,
    owner: FocusHandle,
    filter_focus: FocusHandle,
    shell: Option<FocusHandle>,
    choices: ActionSheetChoices,
    secondary: Option<secondary::Targets>,
    window_target: Option<window_search::SheetWindow>,
    timer_watch: Option<SheetTimerWatch>,
    close_review: Option<(UniversalAction, ActivationSource)>,
    pin: Option<HistoryPin>,
    _subscription: Subscription,
    retirement_pending: bool,
}

enum SheetDecision {
    Dismiss,
    Choose(UniversalAction, ActivationSource),
    ConfirmClose,
}

fn capture_pin(path: &str, action: &Action) -> anyhow::Result<Option<HistoryPin>> {
    let mut matching = history::load_pins(path)?
        .into_iter()
        .filter(|pin| pin.matches_action(action));
    let pin = matching.next();
    anyhow::ensure!(matching.next().is_none(), "Multiple pins match this result");
    Ok(pin)
}

fn catalog_action_for_pin<'a>(
    pin: &HistoryPin,
    saved: &'a [Action],
    indexed: &'a [Action],
) -> Option<&'a Action> {
    saved.iter().chain(indexed).find(|action| pin.matches_action(action))
}

fn resolve_pin_metadata(pin: &HistoryPin, resolve: impl FnOnce() -> Option<Action>) -> Option<Action> {
    if history_search::is_window_operation_id(&pin.action_id) {
        return None;
    }
    // Dashboard fallbacks can resolve by ID alone. Never rewrite a sibling pin's arguments.
    resolve().filter(|action| pin.matches_action(action))
}

fn missing_pin_message(updated: usize, missing: usize) -> String {
    if updated == 0 {
        format!("{missing} pinned results missing.")
    } else {
        format!("Updated {updated} pinned results ({missing} missing).")
    }
}

pub(super) fn resolve_pin_capability(
    context: &mut ActionResolutionContext<'_>,
    result: &LauncherSearchResult,
) -> Option<HistoryPin> {
    if !context.can_add_favorite || matches!(result.origin, LauncherResultOrigin::Missing { .. }) {
        return None;
    }
    resolve_result_pin(context, &result.action, history::HISTORY_PINS_FILE)
}

fn resolve_result_pin(
    context: &mut ActionResolutionContext<'_>,
    action: &Action,
    path: &str,
) -> Option<HistoryPin> {
    match capture_pin(path, action) {
        Ok(current) => {
            context.pin = PinCapability::Writable { is_pinned: current.is_some() };
            current
        }
        Err(error) => {
            context.pin = PinCapability::ReadOnly {
                is_pinned: false,
                reason: format!("Pinned results are read-only: {error}"),
            };
            None
        }
    }
}

pub(super) fn pin_operation(
    operation: &UniversalActionOperation,
    action: &Action,
    query: &str,
) -> Option<bool> {
    match operation {
        UniversalActionOperation::UiIntent(
            UniversalUiIntent::PinResult { action: candidate, query: issued }
            | UniversalUiIntent::ReplacePin { action: candidate, query: issued },
        ) if candidate == action && issued == query => Some(false),
        UniversalActionOperation::UiIntent(UniversalUiIntent::UnpinResult { action: candidate })
            if candidate == action => Some(true),
        _ => None,
    }
}

fn result_pin(action: &Action, query: String) -> HistoryPin {
    HistoryPin {
        action_id: action.action.clone(),
        label: action.label.clone(),
        desc: action.desc.clone(),
        args: action.args.clone(),
        query,
        timestamp: chrono::Utc::now().timestamp(),
    }
}

fn commit_pin(
    path: &str,
    action: &Action,
    expected: Option<&HistoryPin>,
    replacement: Option<HistoryPin>,
) -> anyhow::Result<()> {
    history::update_pins(path, |pins| {
        let mut matching = pins.iter().enumerate().filter(|(_, pin)| pin.matches_action(action));
        let current = matching.next();
        let same = match (current, expected) {
            (Some((_, pin)), Some(expected)) => {
                pin.label == expected.label && pin.desc == expected.desc
                    && pin.query == expected.query && pin.timestamp == expected.timestamp
            }
            (None, None) => true,
            _ => false,
        };
        anyhow::ensure!(same && matching.next().is_none(), "The pin changed. Reopen the result actions and try again.");
        match (current.map(|(index, _)| index), replacement) {
            (Some(index), Some(pin)) => pins[index] = pin,
            (Some(index), None) => { pins.remove(index); }
            (None, Some(pin)) => pins.push(pin),
            (None, None) => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(())
}

fn saved_row_receipt(
    results: &LauncherSearchResults,
    row: usize,
    canonical: &[Action],
    revision: u64,
) -> Option<(u64, usize, multi_launcher::actions::CustomActionRowTarget)> {
    let selected = results.actions.get(row)?;
    if selected.origin != LauncherResultOrigin::Saved && !matches!(selected.origin, LauncherResultOrigin::Missing { index: Some(_), .. }) {
        return None;
    }
    let mut matches = canonical
        .iter()
        .enumerate()
        .filter(|(_, action)| **action == selected.action);
    let (index, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    if matches!(selected.origin, LauncherResultOrigin::Missing { index: Some(issued), .. } if issued != index) { return None; }
    Some((
        revision,
        index,
        multi_launcher::actions::custom_action_row_target(canonical, index)?,
    ))
}

fn saved_repair_matches(
    result: &LauncherSearchResult,
    saved: Option<&(u64, usize, multi_launcher::actions::CustomActionRowTarget)>,
    index: usize,
    action: &Action,
) -> bool {
    (result.origin == LauncherResultOrigin::Saved
        || matches!(result.origin, LauncherResultOrigin::Missing { index: Some(issued), .. } if issued == index))
        && &result.action == action
        && saved.is_some_and(|(_, expected, _)| *expected == index)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CheckedAppAction {
    Edit,
    Repair,
    Pin,
    Unpin,
    Favorite,
    Recompute,
}

impl CheckedAppAction {
    fn needs_editor(self) -> bool {
        matches!(self, Self::Edit | Self::Repair)
    }
}

fn missing_choice_allowed(
    result: &LauncherSearchResult,
    saved: Option<&(u64, usize, multi_launcher::actions::CustomActionRowTarget)>,
    query: &str,
    pinned: bool,
    operation: &UniversalActionOperation,
) -> Option<CheckedAppAction> {
    let (_, expected, row) = saved?;
    if !matches!(result.origin, LauncherResultOrigin::Missing { index: Some(issued), .. } if issued == *expected) {
        return None;
    }
    let UniversalActionOperation::UiIntent(intent) = operation else { return None; };
    match intent {
        UniversalUiIntent::EditCustomAction { index, action, row: Some(target) }
            if saved_repair_matches(result, saved, *index, action) && row == target => Some(CheckedAppAction::Edit),
        UniversalUiIntent::RepairCustomAction { index, action }
            if saved_repair_matches(result, saved, *index, action) => Some(CheckedAppAction::Repair),
        UniversalUiIntent::PinResult { .. } if !pinned && pin_operation(operation, &result.action, query) == Some(false) =>
            Some(CheckedAppAction::Pin),
        UniversalUiIntent::ReplacePin { .. } if pinned && pin_operation(operation, &result.action, query) == Some(false) =>
            Some(CheckedAppAction::Pin),
        UniversalUiIntent::UnpinResult { action } if pinned && action == &result.action => Some(CheckedAppAction::Unpin),
        UniversalUiIntent::AddFavorite { action } if action == &result.action => Some(CheckedAppAction::Favorite),
        UniversalUiIntent::RecomputePins => Some(CheckedAppAction::Recompute),
        _ => None,
    }
}

fn sheet_caption(origin: &LauncherResultOrigin, label: String, short: Option<String>) -> String {
    match (origin, short) {
        (LauncherResultOrigin::Missing { .. }, _) | (_, None) => label,
        (_, Some(short)) => format!("{label} ({short})"),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AppDelivery { Retired, RecheckMissing, Current }

enum AppRead<T> {
    TargetChanged,
    Catalog(Result<T, String>),
}

fn read_sheet_app<T>(
    inspection: Option<multi_launcher::target_repair::TargetInspection>,
    load: impl FnOnce() -> Result<T, String>,
) -> AppRead<T> {
    match inspection {
        None | Some(multi_launcher::target_repair::TargetInspection::Missing) => AppRead::Catalog(load()),
        Some(_) => AppRead::TargetChanged,
    }
}

fn app_delivery(current: bool, scan_current: impl FnOnce() -> bool) -> AppDelivery {
    if !current { AppDelivery::Retired }
    else if !scan_current() { AppDelivery::RecheckMissing }
    else { AppDelivery::Current }
}

fn alias_origin_matches(origin: &LauncherResultOrigin, source: multi_launcher::plugins::omni_search::OmniSource) -> bool {
    use multi_launcher::plugins::omni_search::OmniSource;
    match (origin, source) {
        (LauncherResultOrigin::Provider(name), OmniSource::Folder) => name == "folders",
        (LauncherResultOrigin::Provider(name), OmniSource::Bookmark) => name == "bookmarks",
        (LauncherResultOrigin::Omni(OmniSource::Folder), OmniSource::Folder) | (LauncherResultOrigin::Omni(OmniSource::Bookmark), OmniSource::Bookmark) => true,
        _ => false,
    }
}

pub(super) fn child_authoring_choice(operation: &UniversalActionOperation, action: &Action, folder: bool, bookmark: bool) -> bool {
    match operation {
        UniversalActionOperation::UiIntent(UniversalUiIntent::RepairFolderResult { action: candidate }) =>
            folder && candidate == action,
        UniversalActionOperation::UiIntent(UniversalUiIntent::OpenFolderAlias { path })
        | UniversalActionOperation::Command { command: Command::Storage(StorageCommand::FolderRemove(path)), .. } => folder && *path == action.action,
        UniversalActionOperation::UiIntent(UniversalUiIntent::OpenBookmarkAlias { url })
        | UniversalActionOperation::Command { command: Command::Storage(StorageCommand::BookmarkRemove(url)), .. } => bookmark && *url == action.action,
        _ => false,
    }
}

const APP_EDIT_CONFLICT: &str =
    "App catalog changed; open App Editor and refresh before trying again.";
const APP_EDIT_READ_ERROR: &str = "Could not read app catalog: ";

fn clear_sheet_edit_error(error: &mut Option<String>) {
    if error.as_deref().is_some_and(|message| {
        message == APP_EDIT_CONFLICT || message.starts_with(APP_EDIT_READ_ERROR)
    }) {
        *error = None;
    }
}

fn sheet_native_current(
    visibility: &RootVisibility,
    revision: u64,
    native: Option<NativeWindow>,
) -> bool {
    if !json_utility::native_host_current(visibility, revision, native, false) {
        return false;
    }
    #[cfg(windows)]
    {
        native.is_some_and(|window| current_foreground_identity() == Some(window.identity))
    }
    #[cfg(not(windows))]
    {
        true
    }
}

impl Sheet {
    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.owner.contains_focused(window, cx)
            || self
                .shell
                .as_ref()
                .is_some_and(|shell| shell.contains_focused(window, cx))
    }
}

fn snapshot_matches(
    results: &LauncherSearchResults,
    generation: u64,
    row: usize,
    query: &str,
    result: &LauncherSearchResult,
    revision: u64,
    current_revision: u64,
) -> bool {
    revision == current_revision
        && results.resolve_result(generation, row, query).is_some_and(|mut live| {
            // Timer ticks update only the display label in the same publication.
            // Keep the exact action, occurrence, and all other row fields bound.
            if let LauncherResultOrigin::TimerMutation(entry) = &result.origin
                && entry.show_command().is_some()
            {
                live.display_label.clone_from(&result.display_label);
            }
            &live == result
        })
}

fn favorite_launch(result: &LauncherSearchResult) -> bool {
    matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "favorites")
        && favorite_search::is_supported(&result.action)
}

fn favorite_receipt_current(
    version: u64,
    current_version: u64,
    membership_stable: bool,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    version == current_version
        && membership_stable
        && enabled.is_none_or(|enabled| enabled.contains("favorites"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "favorites")
}

fn sheet_primary_origin(source: ActivationSource) -> Option<LauncherResultActivationOrigin> {
    match source {
        ActivationSource::Click => Some(LauncherResultActivationOrigin::ResultWidget),
        ActivationSource::Enter => Some(LauncherResultActivationOrigin::DeferredSearchEnter),
        _ => None,
    }
}

fn saved_sheet_primary(
    result: &LauncherSearchResult,
    candidate: &Action,
    source: ActivationSource,
    saved: &[Action],
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<bool> {
    if result.origin != LauncherResultOrigin::Saved {
        return None;
    }
    saved_tool_provider(&parse_action(&result.action).ok()?)?;
    Some(candidate == &result.action && sheet_primary_origin(source).is_some_and(|origin| {
        current_saved_tool(result, origin, source, saved, enabled, capabilities).is_some()
    }))
}

fn process_primary(
    result: &LauncherSearchResult,
    candidate: &Action,
    task_manager_current: impl FnOnce() -> bool,
    switch_current: impl FnOnce(u32) -> bool,
) -> Option<bool> {
    use multi_launcher::commands::{ShellCommand, SystemCommand};
    let LauncherResultOrigin::Provider(provider) = &result.origin else { return None };
    if !matches!(provider.as_str(), "processes" | "task_manager") {
        return None;
    }
    Some(candidate == &result.action && candidate.args.is_none()
        && match (provider.as_str(), parse_action(candidate)) {
            ("task_manager", Ok(Command::Shell(ShellCommand::TaskManager))) => task_manager_current(),
            ("processes", Ok(Command::System(SystemCommand::ProcessSwitch(pid)))) => switch_current(pid),
            _ => false,
        })
}

fn primary_allowed(
    result: &LauncherSearchResult,
    candidate: &Action,
    indexed_current: bool,
    verified_folders: &[Action],
) -> bool {
    #[cfg(windows)]
    let saved_shortcut = result.saved_shortcut().is_some();
    #[cfg(not(windows))]
    let saved_shortcut = false;
    // Windows Execute requires the exact published identity held by SheetWindow.
    !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows")
        && !matches!(result.origin, LauncherResultOrigin::Missing { .. })
        && !matches!(parse_action(candidate), Ok(Command::Todo(multi_launcher::commands::TodoCommand::Done { .. }) | Command::Calendar(_)))
        && candidate == &result.action
        && (parse_installed_search_invocation(candidate.clone(), ActivationSource::Enter).is_ok()
            || favorite_launch(result)
            || matches!(&result.origin, LauncherResultOrigin::Omni(source) if super::omni_search::supported_child(source, candidate))
            || (matches!(&result.origin, LauncherResultOrigin::OmniNote { .. })
                && super::omni_search::supported_child(&multi_launcher::plugins::omni_search::OmniSource::Note, candidate))
            || result.saved_external().is_some()
            || saved_shortcut
            || result.saved_search_document(verified_folders).is_some()
            || result.saved_url().is_some()
            || matches!(
                super::external_launch::provider_association(&result.origin, candidate),
                Some((super::external_launch::AssociationKind::Folder | super::external_launch::AssociationKind::Bookmark, _))
            )
            || (result.origin == LauncherResultOrigin::Saved
                && verified_folders.contains(candidate)
                && saved_folder::candidate(candidate).is_some())
            || indexed_current)
}

fn sheet_key_owned(key: &str, modified: bool, nested_popup: bool, navigation_focus: bool) -> bool {
    matches!(key, "escape" | "up" | "down" | "enter")
        && !(key == "escape" && nested_popup)
        && !(key == "enter" && !modified && !navigation_focus)
}

impl RootWindow {
    fn sheet_process_primary(
        &self, query: &str, result: &LauncherSearchResult, candidate: &Action,
        issued: Option<&process_search::Authority>,
    ) -> Option<bool> {
        process_primary(result, candidate, || self.task_manager_direct_current(query, candidate), |pid| {
            let Some(issued) = issued else { return false };
            issued.live() && issued.identity().pid() == pid
                && self.search_catalog.providers.processes.identity(
                    query, candidate, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                ).is_some_and(|current| current.live() && current.identity() == issued.identity())
        }).map(|allowed| allowed && !self.plugin_membership_uncertain
            && !matches!(&result.origin, LauncherResultOrigin::Provider(name)
                if self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == name)))
    }

    fn sheet_favorite_current(&self, version: u64) -> bool {
        favorite_receipt_current(
            version,
            multi_launcher::plugins::fav::fav_version(),
            !self.plugin_membership_uncertain
                && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "favorites"),
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        )
    }

    fn sheet_owner_current(&self, sheet: &Sheet, window: &Window, cx: &Context<Self>) -> bool {
        if self.dashboard_body_owned(cx) || self.pending_search_save.blocks_result(&sheet.result) {
            return false;
        }
        #[cfg(windows)]
        if !self.native_window.is_some_and(|native| {
            self.root_visibility
                .is_current_visible_revision(sheet.revision, native)
        }) {
            return false;
        }
        self.action_sheet_serial == sheet.serial
            && sheet.saved_association.as_ref().is_none_or(|association| self.saved_association_current(association, &sheet.result))
            && sheet.favorite_version.is_none_or(|version| self.sheet_favorite_current(version))
            && self.root_visibility.visible.load(Ordering::Acquire)
            && self.root_visibility.active.load(Ordering::Acquire)
            && window.is_window_active()
            && self
                .root_window
                .is_some_and(|root| root.window_id() == window.window_handle().window_id())
            && !self.restart_admission.is_fenced()
            && !self.file_menu_open
            && !self.settings_menu_open
            && !self.help_menu_open
            && self.context_favorite_popup.is_none()
            && self.query.read(cx).value().as_str() == sheet.query
            && self.root_visibility.request_revision.load(Ordering::Acquire) == sheet.revision
    }

    fn sheet_receipt_current(&self, sheet: &Sheet, window: &Window, cx: &Context<Self>) -> bool {
        self.sheet_owner_current(sheet, window, cx)
            && snapshot_matches(
                &self.launcher_results,
                sheet.generation,
                sheet.row,
                &sheet.query,
                &sheet.result,
                sheet.revision,
                self.root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
            )
            && sheet.timer_watch.as_ref().is_none_or(|target| {
                target.current(self, &sheet.query, sheet.generation, sheet.row, cx)
            })
    }

    fn sheet_presentation_current(&self, sheet: &Sheet, window: &Window, cx: &Context<Self>) -> bool {
        self.sheet_owner_current(sheet, window, cx)
            && snapshot_matches(&self.launcher_results, sheet.generation, sheet.row, &sheet.query, &sheet.result,
                sheet.revision, self.root_visibility.request_revision.load(Ordering::Acquire))
            && sheet.timer_watch.as_ref().is_none_or(|target| {
                target.presentation_current(self, &sheet.query, sheet.generation, sheet.row, cx)
            })
    }

    // A clock refresh republishes the result list. Rebind only the exact
    // retained occurrence; choices, filter, selection and confirmation stay intact.
    fn timer_watch_sheet_rebind(
        &self, sheet: &Sheet, window: &Window, cx: &Context<Self>,
    ) -> Option<(u64, usize, LauncherSearchResult)> {
        let target = sheet.timer_watch.as_ref()?;
        if sheet.retirement_pending || sheet.generation == self.launcher_results.generation
            || !self.sheet_owner_current(sheet, window, cx)
            || self.launcher_results.query != sheet.query
        {
            return None;
        }
        let (row, result) = unique_sheet_row(&self.launcher_results, |result| target.matches_result(result))?;
        if !target.presentation_current(self, &sheet.query, self.launcher_results.generation, row, cx) {
            return None;
        }
        Some((self.launcher_results.generation, row, result.clone()))
    }

    fn rebind_open_timer_watch_sheet(&mut self, window: &Window, cx: &Context<Self>) {
        let proof = self.action_sheet.as_ref().and_then(|sheet| self.timer_watch_sheet_rebind(sheet, window, cx));
        if let Some((generation, row, result)) = proof {
            let sheet = self.action_sheet.as_mut().unwrap();
            sheet.generation = generation;
            sheet.row = row;
            sheet.result = result;
        }
    }

    fn sheet_missing_scan_current(&self, sheet: &Sheet) -> bool {
        match &sheet.result.origin {
            LauncherResultOrigin::Missing { index, epoch } => self.missing_row_current(&sheet.query, &sheet.result.action, *index, *epoch),
            _ => true,
        }
    }

    pub(super) fn retire_action_sheet_now(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        allow_unfocused: bool,
    ) {
        let Some(sheet) = self.action_sheet.as_ref() else {
            return;
        };
        if self.action_sheet_serial == sheet.serial {
            self.action_sheet_serial = self.action_sheet_serial.wrapping_add(1);
        }
        // Search admits this dialog only when no Kit dialog exists, and the
        // restart alert retires it before opening. Thus on hide it is the sole
        // active Kit dialog, even while its input popup owns focus.
        if (sheet.owns_focus(window, cx) || allow_unfocused)
            && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
        {
            self.action_sheet = None;
            window.close_dialog(cx);
        }
        cx.notify();
    }

    pub(super) fn retire_stale_action_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rebind_open_timer_watch_sheet(window, cx);
        let Some(sheet) = self.action_sheet.as_ref() else {
            return;
        };
        if self.sheet_presentation_current(sheet, window, cx) {
            return;
        }
        if self.action_sheet_serial == sheet.serial {
            self.action_sheet_serial = self.action_sheet_serial.wrapping_add(1);
        }
        if sheet.retirement_pending || !sheet.owns_focus(window, cx) {
            return;
        }
        let serial = sheet.serial;
        self.action_sheet.as_mut().unwrap().retirement_pending = true;
        let root = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| {
                let Some(sheet) = root
                    .action_sheet
                    .as_mut()
                    .filter(|sheet| sheet.serial == serial)
                else {
                    return;
                };
                sheet.retirement_pending = false;
                if !sheet.owns_focus(window, cx)
                    || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                {
                    return;
                }
                root.action_sheet = None;
                window.close_dialog(cx);
                cx.notify();
            });
        });
    }

    pub(super) fn open_action_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_body_owned(cx) { return; }
        if self.search_input_operation(window, cx).is_none()
            || self.action_sheet.is_some()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.context_favorite_popup.is_some()
            || self.file_menu_open
            || self.settings_menu_open
            || self.help_menu_open
        {
            return;
        }
        let query = self.query.read(cx).value().to_string();
        let Some((generation, row)) = self.launcher_results.enter_target(&query) else {
            return;
        };
        let Some(action) = self
            .launcher_results
            .resolve_result(generation, row, &query)
        else {
            return;
        };
        if self.pending_search_save.blocks_result(&action) {
            return;
        }
        // A favorite can change while the sheet owns focus, before the deferred
        // activation captures its own live store and effect checks.
        let favorite_version = favorite_launch(&action).then(multi_launcher::plugins::fav::fav_version);
        if favorite_version.is_some_and(|version| !self.sheet_favorite_current(version)) {
            return;
        }
        if let LauncherResultOrigin::Missing { index, epoch } = &action.origin {
            if index.is_none() { return; }
            if !self.missing_row_current(&query, &action.action, *index, *epoch) {
                self.recheck_expired_missing(&query, cx);
                return;
            }
        }
        if matches!(&action.origin, LauncherResultOrigin::Provider(name) if name != "folders" && name != "bookmarks" && super::external_launch::AssociationKind::from_provider_name(name).is_some())
        {
            return;
        }
        if matches!(&action.origin, LauncherResultOrigin::Provider(name) if name == "tempfile")
            && (!super::tempfile_alias::admitted(&action, &query, &action.action.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                || self.tempfile_search.receipt(generation, &query, &action.action).is_none()) { return; }
        let indexed = matches!(&action.origin, LauncherResultOrigin::Indexed { .. });
        let indexed_current = indexed_applications::admitted_result(
            &action,
            self.indexed_applications.snapshot.as_ref(),
            &self.search_catalog.actions[self.search_catalog.saved_count..],
        )
        .is_some();
        let result = action;
        let action = &result.action;
        // Preserve the birth identity across the sheet, even if the same PID and label recur.
        let process_switch = match &result.origin {
            LauncherResultOrigin::Provider(name) if name == "processes" =>
                self.search_catalog.providers.processes.identity(
                    &query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                ),
            _ => None,
        };
        let window_target = self.window_search.sheet_window(generation, row, &result);
        let window_provider = matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "windows");
        if window_provider && (window_target.is_none() || !self.window_search_membership_enabled()) {
            return;
        }
        let omni_child = match &result.origin {
            LauncherResultOrigin::Omni(source @ (multi_launcher::plugins::omni_search::OmniSource::Folder | multi_launcher::plugins::omni_search::OmniSource::Bookmark)) => self.search_catalog.providers.omni.projection(&query).filter(|projection| self.search_catalog.providers.omni.child_is_current(&query, action, source.clone(), projection, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())).map(|projection| (source.clone(), projection)),
            _ => None,
        };
        let folder_direct = matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "folders");
        let bookmark_direct = matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "bookmarks");
        let saved_association = self.saved_association(&result);
        let saved_folder = saved_association.as_ref().is_some_and(|target| target.is_folder());
        let saved_bookmark = saved_association.as_ref().is_some_and(|target| target.is_bookmark());
        let folder_provider = saved_folder || alias_origin_matches(&result.origin, multi_launcher::plugins::omni_search::OmniSource::Folder) && (folder_direct || omni_child.is_some());
        let bookmark_provider = saved_bookmark || alias_origin_matches(&result.origin, multi_launcher::plugins::omni_search::OmniSource::Bookmark) && (bookmark_direct || omni_child.is_some());
        if folder_direct && !self.search_catalog.providers.folder_row_is_current(&query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || bookmark_direct && !self.search_catalog.providers.bookmark_row_is_current(&query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) {
            return;
        }
        // Resolve only the exact live owner of a provider row or a uniquely
        // identified saved action. Foreign rows cannot acquire authoring rights.
        let targets = HashSet::from([action.action.as_str()]);
        let (live_folders, live_bookmarks) = self.search_catalog.providers.current_search_aliases(&targets);
        let empty = HashMap::new();
        let folder_aliases = if folder_direct || saved_folder { live_folders.as_ref().unwrap_or(&empty) }
            else if matches!(&result.origin, LauncherResultOrigin::Saved) { &empty }
            else if bookmark_direct { &empty } else { &self.search_catalog.folder_aliases_lc };
        let bookmark_aliases = if bookmark_direct || saved_bookmark { live_bookmarks.as_ref().unwrap_or(&empty) }
            else if matches!(&result.origin, LauncherResultOrigin::Saved) { &empty }
            else if folder_direct { &empty } else { &self.search_catalog.bookmark_aliases_lc };
        let missing_custom = matches!(result.origin, LauncherResultOrigin::Missing { index: Some(_), .. });
        let resolver = ActionTargetResolverContext::new(
            if missing_custom { &empty } else { folder_aliases },
            if missing_custom { &empty } else { bookmark_aliases },
            if indexed {
                &[]
            } else if missing_custom {
                &self.search_catalog.canonical_saved
            } else {
                self.search_catalog.saved_actions()
            },
        );
        let saved_row = saved_row_receipt(&self.launcher_results, row, &self.search_catalog.canonical_saved, self.search_catalog.canonical_revision);
        let mut target = ActionTargetResolver.resolve(action, &resolver);
        target.custom_action_index = saved_row.as_ref().map(|(_, index, _)| *index);
        let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, &query);
        let timer_watch = SheetTimerWatch::capture(self, &result, &query, generation, row, cx);
        match &timer_watch {
            Some(SheetTimerWatch::Timer(target)) => context.timer_paused = Some(target.occurrence.paused),
            Some(SheetTimerWatch::Stopwatch(target)) => context.stopwatch_paused = Some(target.watch.paused),
            None => {}
        }
        context.custom_action_row = saved_row.as_ref().map(|(_, _, target)| target.clone());
        context.can_add_favorite = !window_provider && target.target.persistent_ref().is_some();
        let missing_saved = matches!(result.origin, LauncherResultOrigin::Missing { index: Some(_), .. })
            && saved_row.is_some() && context.can_add_favorite
            && missing_search::edit_command(action).is_some();
        let pin = if window_provider || missing_saved {
            resolve_result_pin(&mut context, action, history::HISTORY_PINS_FILE)
        } else {
            resolve_pin_capability(&mut context, &result)
        };
        let mut actions = UniversalActionRegistry.resolve(&target, &context);
        if omni_child.is_some() {
            let child_resolver = ActionTargetResolverContext::new(
                if folder_provider { live_folders.as_ref().unwrap_or(&empty) } else { &empty },
                if bookmark_provider { live_bookmarks.as_ref().unwrap_or(&empty) } else { &empty },
                &[],
            );
            let child = ActionTargetResolver.resolve(action, &child_resolver);
            for choice in UniversalActionRegistry.resolve(&child, &context) {
                if child_authoring_choice(&choice.operation, action, folder_provider, bookmark_provider)
                    && !actions.iter().any(|current| current.id == choice.id) { actions.push(choice); }
            }
        }
        let secondary = secondary::Targets::capture(
            self, &actions, &result, generation, row, &query, window, cx,
        );
        actions.retain(|choice| match &choice.operation {
            _ if let Some(target) = &window_target => target.admits(choice)
                || target.matches_pin_choice(choice, &query, pin.is_some()),
            _ if timer_watch.as_ref().is_some_and(|target| target.operation(choice).is_some()) => true,
            operation if matches!(&result.origin, LauncherResultOrigin::Missing { .. }) =>
                missing_choice_allowed(&result, saved_row.as_ref(), &query, pin.is_some(), operation)
                    .is_some_and(|choice| choice.needs_editor() || missing_saved),
            UniversalActionOperation::InvokePrimary(candidate) => {
                self.sheet_process_primary(&query, &result, candidate, process_switch.as_ref())
                    .or_else(|| saved_sheet_primary(&result, candidate, ActivationSource::Enter,
                        self.search_catalog.saved_actions(), self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()))
                    .unwrap_or_else(|| primary_allowed(&result, candidate, indexed_current, &self.search_catalog.verified_folders))
            }
            UniversalActionOperation::UiIntent(UniversalUiIntent::AddFavorite {
                action: candidate,
            }) => candidate == action && context.can_add_favorite,
            operation if pin_operation(operation, action, &query).is_some() => true,
            UniversalActionOperation::UiIntent(UniversalUiIntent::RecomputePins) => true,
            UniversalActionOperation::UiIntent(UniversalUiIntent::EditCustomAction { index, action: candidate, row: Some(target) }) => saved_row.as_ref().is_some_and(|(_, expected, saved)| index == expected && candidate == action && target == saved),
            UniversalActionOperation::UiIntent(UniversalUiIntent::RepairCustomAction { index, action: candidate }) =>
                saved_repair_matches(&result, saved_row.as_ref(), *index, candidate),
            UniversalActionOperation::UiIntent(UniversalUiIntent::OpenTempfileAlias { path }) =>
                super::tempfile_alias::admitted(&result, &query, path, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
                    && self.tempfile_search.receipt(generation, &query, action).is_some(),
            UniversalActionOperation::UiIntent(UniversalUiIntent::OpenBookmarkAlias { url }) =>
                bookmark_provider && *url == action.action,
            UniversalActionOperation::Command { command: Command::Storage(StorageCommand::BookmarkRemove(url)), .. } =>
                bookmark_provider && *url == action.action,
            UniversalActionOperation::UiIntent(UniversalUiIntent::OpenFolderAlias { path }) =>
                folder_provider && *path == action.action,
            UniversalActionOperation::UiIntent(UniversalUiIntent::RepairFolderResult { action: candidate }) =>
                folder_provider && !saved_folder && candidate == action,
            UniversalActionOperation::Command { command: Command::Storage(StorageCommand::FolderRemove(path)), .. } =>
                folder_provider && *path == action.action,
            _ => secondary.as_ref().is_some_and(|targets| targets.get(choice).is_some()),
        });
        self.folder_authoring.revoke();
        self.bookmark_authoring.revoke();
        self.external_drop.revoke();
        let choices = ActionSheetChoices::new(actions, &self.search_catalog.matcher);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter actions"));
        let owner = cx.focus_handle();
        self.action_sheet_serial = self.action_sheet_serial.wrapping_add(1);
        let serial = self.action_sheet_serial;
        let subscription = cx.subscribe_in(
            &filter,
            window,
            move |root, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(sheet) = root
                        .action_sheet
                        .as_mut()
                        .filter(|sheet| sheet.serial == serial && sheet.close_review.is_none())
                    {
                        sheet.choices.set_filter(
                            input.read(cx).value().to_string(),
                            &root.search_catalog.matcher,
                        );
                        window.refresh();
                        cx.notify();
                    }
                }
            },
        );
        self.revoke_focus_bound_utility_operations(cx);
        let title = SharedString::from(format!("Actions for \"{}\"", result.label()));
        self.action_sheet = Some(Sheet {
            serial,
            generation,
            row,
            query,
            result,
            favorite_version,
            process_switch,
            saved_row,
            saved_association,
            omni_child,
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            return_focus: self.query.focus_handle(cx),
            owner: owner.clone(),
            filter_focus: filter.focus_handle(cx),
            shell: None,
            choices,
            secondary,
            window_target,
            timer_watch,
            close_review: None,
            pin,
            _subscription: subscription,
            retirement_pending: false,
        });
        self.fresh_search_enter = None;
        self.retire_search_jump_mode();
        let root = cx.entity().downgrade();
        let first = Cell::new(true);
        let review_focus = cx.focus_handle();
        let review_started = Cell::new(false);
        self.external_launch.retire_focus_bound_effects();
        self.external_launch.retire_omni();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                filter.focus_handle(cx).focus(window, cx);
            }
            let palette = appearance::current(cx).palette;
            let mut rows = div().flex().flex_col().gap_1();
            if let Some(root) = root.upgrade() {
                let root_state = root.read(cx);
                if let Some(sheet) = root_state
                    .action_sheet
                    .as_ref()
                    .filter(|sheet| sheet.serial == serial)
                {
                    if let Some((source, label)) = sheet.close_review.as_ref().map(|(choice, source)| {
                        let label = if sheet.timer_watch.as_ref().is_some_and(|target| target.operation(choice).is_some()) {
                            choice.presentation.label.clone()
                        } else { "Close window".to_owned() };
                        (*source, label)
                    }) {
                        if !review_started.replace(true) {
                            review_focus.focus(window, cx);
                        }
                        let confirm = root.downgrade();
                        let cancel = confirm.clone();
                        let dismiss = confirm.clone();
                        return dialog
                            .centered().width(px(340.)).overlay(false)
                            .keyboard(false).close_button(false).overlay_closable(false)
                            .title(div().flex().w_full().items_center().justify_between()
                                .child("Confirm destructive action")
                                .child(Button::new("window-close-dismiss").small().ghost()
                                    .accessibility_label("Close confirmation").label("×")
                                    .on_click(move |_, window, cx| {
                                        let _ = dismiss.update(cx, |root, cx| {
                                            root.finish_action_sheet(serial, SheetDecision::Dismiss, window, cx)
                                        });
                                    })))
                            .child(div().track_focus(&owner).key_context("ActionSheet")
                                .flex().flex_col().gap_1()
                                .capture_key_down(|event: &KeyDownEvent, window, cx| {
                                    if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                    }
                                })
                                .child(Label::new(label))
                                .child(Label::new(format!("Triggered by {}", source.label()))
                                    .text_color(appearance::to_hsla(palette.primary_text).opacity(0.65)))
                                .child(Label::new("• This action cannot be undone.")
                                    .text_color(appearance::to_hsla(palette.warning)))
                                .child(div().h(px(1.)).bg(appearance::to_hsla(palette.control_border)))
                                .child(div().flex().gap_2()
                                    .child(Button::new("window-close-confirm").small().label("Confirm")
                                        .on_click(move |_, window, cx| {
                                            let _ = confirm.update(cx, |root, cx| {
                                                root.finish_action_sheet(serial, SheetDecision::ConfirmClose, window, cx)
                                            });
                                        }))
                                    .child(Button::new("window-close-cancel").small().label("Cancel")
                                        .track_focus(&review_focus)
                                        .on_click(move |_, window, cx| {
                                            let _ = cancel.update(cx, |root, cx| {
                                                root.finish_action_sheet(serial, SheetDecision::Dismiss, window, cx)
                                            });
                                        }))));
                    }
                    if sheet.choices.filtered_actions().next().is_none() {
                        rows = rows.child(Label::new("No matching actions"));
                    }
                    let mut previous_group = None;
                    for (position, choice) in sheet.choices.filtered_actions().cloned().enumerate()
                    {
                        let presentation =
                            choice.effective_presentation(ActionSurface::ActionSheet);
                        if previous_group.is_some_and(|group| group != presentation.group) {
                            rows = rows.child(
                                div()
                                    .w_full()
                                    .h(px(1.))
                                    .bg(appearance::to_hsla(palette.control_border)),
                            );
                        }
                        previous_group = Some(presentation.group);
                        let selected = sheet.choices.selected_position() == Some(position);
                        let mut text = sheet_caption(&sheet.result.origin, presentation.label, presentation.short_label);
                        if let Some(description) = presentation.description {
                            text.push_str(&format!(" — {description}"));
                        }
                        if let Some(reason) = choice.availability.disabled_reason() {
                            text.push_str(&format!(" — {reason}"));
                        }
                        let weak = root.downgrade();
                        rows = rows.child(
                            Button::new(("sheet-choice", position))
                                .accessibility_label(text.clone())
                                .ghost()
                                .child(div().w_full().min_w(px(0.)).text_ellipsis().child(text))
                                .selected(selected)
                                .disabled(!choice.is_available())
                                .on_click(move |event, window, cx| {
                                    let choice = choice.clone();
                                    let source = result_click_source(event.is_keyboard());
                                    let _ = weak.update(cx, |root, cx| {
                                        root.finish_action_sheet(
                                            serial,
                                            SheetDecision::Choose(choice, source),
                                            window,
                                            cx,
                                        )
                                    });
                                }),
                        );
                    }
                }
            }
            let close_root = root.clone();
            let close =
                Button::new("close-action-sheet")
                    .label("Close")
                    .on_click(move |_, window, cx| {
                        let _ = close_root.update(cx, |root, cx| {
                            root.finish_action_sheet(serial, SheetDecision::Dismiss, window, cx)
                        });
                    });
            dialog
                .title(
                    div()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title.clone()),
                )
                .centered()
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .child(
                    div()
                        .track_focus(&owner)
                        .key_context("ActionSheet")
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Input::new(&filter).aria_label("Filter actions"))
                        .child(
                            div()
                                .id("action-sheet-rows")
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .child(rows),
                        )
                        .child(div().flex().child(close)),
                )
        });
        // Kit focuses a new, separate dialog shell synchronously before its
        // first content render. Capture it so hide can retire even that interval.
        if let Some(sheet) = self
            .action_sheet
            .as_mut()
            .filter(|sheet| sheet.serial == serial)
        {
            sheet.shell = window.focused(cx);
        }
        cx.notify();
    }

    pub(super) fn action_sheet_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sheet) = self.action_sheet.as_ref() else {
            return false;
        };
        if !sheet.owns_focus(window, cx) {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if sheet.close_review.is_some() && key != "escape" {
            return false;
        }
        // A nested popup owns Escape and must get the first opportunity to dismiss.
        if !sheet_key_owned(
            key,
            event.keystroke.modifiers != Modifiers::default(),
            context_stack_has_primary(&event.context_stack, "PopupMenu"),
            sheet.filter_focus.is_focused(window)
                || sheet.owner.is_focused(window)
                || sheet
                    .shell
                    .as_ref()
                    .is_some_and(|shell| shell.is_focused(window)),
        ) {
            return false;
        }
        if event.keystroke.modifiers != Modifiers::default() {
            return true;
        }
        let serial = sheet.serial;
        match key {
            "escape" => self.finish_action_sheet(serial, SheetDecision::Dismiss, window, cx),
            "enter" => {
                let selected = sheet.choices.selected_invocation(ActivationSource::Enter);
                if let Some((choice, source)) = selected {
                    self.finish_action_sheet(serial, SheetDecision::Choose(choice, source), window, cx);
                }
            }
            "up" | "down" => {
                if let Some(sheet) = self.action_sheet.as_mut() {
                    sheet
                        .choices
                        .move_selection(if key == "up" { -1 } else { 1 });
                }
                window.refresh();
                cx.notify();
            }
            _ => {}
        }
        true
    }

    fn finish_action_sheet(
        &mut self,
        serial: u64,
        decision: SheetDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rebind_open_timer_watch_sheet(window, cx);
        let Some(sheet) = self
            .action_sheet
            .as_ref()
            .filter(|sheet| sheet.serial == serial)
        else {
            return;
        };
        if !sheet.owns_focus(window, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || context_stack_has_primary(&window.context_stack(), "AlertDialog")
        {
            return;
        }
        let confirming = matches!(decision, SheetDecision::ConfirmClose);
        let selected = match decision {
            SheetDecision::Dismiss => None,
            SheetDecision::Choose(choice, source) if sheet.close_review.is_none() => Some((choice, source)),
            SheetDecision::ConfirmClose if sheet.close_review.is_some() => sheet.close_review.clone(),
            _ => return,
        };
        let current = self.sheet_receipt_current(sheet, window, cx);
        if selected.is_some() && (!current || !self.sheet_missing_scan_current(sheet)) {
            if current && matches!(&sheet.result.origin, LauncherResultOrigin::Missing { .. }) {
                let query = sheet.query.clone();
                let focus = sheet.return_focus.clone();
                self.retire_action_sheet_now(window, cx, false);
                if self.action_sheet.is_none() && focus == self.query.focus_handle(cx)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt() {
                    focus.focus(window, cx);
                    self.recheck_expired_missing(&query, cx);
                }
            }
            return;
        }
        if selected.as_ref().is_some_and(|(choice, _)| {
            !sheet
                .choices
                .filtered_actions()
                .any(|current| current == choice && current.is_available())
        }) {
            return;
        }
        if !confirming && self.require_confirm_destructive
            && selected.as_ref().is_some_and(|(choice, _)| {
                sheet.window_target.as_ref().is_some_and(|target| target.admits_secondary_close(choice))
                    || sheet.timer_watch.as_ref().is_some_and(|target| {
                        choice.safety == multi_launcher::universal_actions::ActionSafety::Destructive
                            && target.operation(choice).is_some()
                    })
            })
        {
            self.action_sheet.as_mut().unwrap().close_review = selected;
            window.refresh();
            cx.notify();
            return;
        }
        let sheet = self.action_sheet.take().unwrap();
        window.close_dialog(cx);
        if current {
            sheet.return_focus.focus(window, cx);
        }
        let Some((selected, source)) = selected else {
            cx.notify();
            return;
        };
        let root = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| {
                let mut sheet = sheet;
                if let Some((generation, row, result)) = root.timer_watch_sheet_rebind(&sheet, window, cx) {
                    sheet.generation = generation;
                    sheet.row = row;
                    sheet.result = result;
                }
                if root.action_sheet_serial != serial
                    || root.action_sheet.is_some()
                    || !root.sheet_receipt_current(&sheet, window, cx)
                    || !sheet.return_focus.is_focused(window)
                    || window.has_active_dialog(cx)
                {
                    return;
                }
                if !root.sheet_missing_scan_current(&sheet) {
                    root.action_sheet_serial = root.action_sheet_serial.wrapping_add(1);
                    root.recheck_expired_missing(&sheet.query, cx);
                    return;
                }
                root.action_sheet_serial = root.action_sheet_serial.wrapping_add(1);
                let mut selected = selected;
                if let Some(target) = &sheet.timer_watch {
                    rebind_timer_watch_operation(&mut selected.operation, target.captured_action(), &sheet.result.action);
                }
                if let Some(target) = &sheet.window_target {
                    if target.admits(&selected) {
                        root.activate_sheet_window(target, &selected, sheet.row, sheet.query, source, window, cx);
                        return;
                    }
                    if !root.window_search_membership_enabled()
                        || !root.window_search.sheet_pin_current(
                            target, sheet.generation, sheet.row, &selected, &sheet.query, sheet.pin.is_some(),
                        )
                    {
                        return;
                    }
                }
                if matches!(&sheet.result.origin, LauncherResultOrigin::Missing { .. }) {
                    if let Some(choice) = missing_choice_allowed(
                        &sheet.result, sheet.saved_row.as_ref(), &sheet.query, sheet.pin.is_some(), &selected.operation,
                    ) {
                        root.start_sheet_app_action(sheet, choice, window, cx);
                    }
                    return;
                }
                if let Some(target) = &sheet.timer_watch {
                    if target.operation(&selected).is_some() {
                        root.start_sheet_timer_watch(
                            target.clone(), selected, sheet.query.clone(), sheet.generation, sheet.row,
                            source, window, cx,
                        );
                        return;
                    }
                }
                if let Some(targets) = &sheet.secondary
                    && let Some(choice) = targets.get(&selected)
                {
                    targets.dispatch(root, &selected, choice, source, window, cx);
                    return;
                }
                match selected.operation {
                    UniversalActionOperation::UiIntent(UniversalUiIntent::RecomputePins) => {
                        root.recompute_result_pins(window, cx);
                    }
                    operation if let Some(remove) = pin_operation(&operation, &sheet.result.action, &sheet.query) => {
                        root.write_result_pin(sheet.result.action, sheet.query, sheet.pin, remove, window, cx);
                    }
                    UniversalActionOperation::InvokePrimary(action)
                        if action == sheet.result.action =>
                    {
                        let Some(origin) = sheet_primary_origin(source) else { return };
                        // ResultWidget normally accepts an unfocused click. Sheet dispatch
                        // must still own the restored Search focus after closing the dialog.
                        if !root.query.focus_handle(cx).is_focused(window)
                            || root.sheet_process_primary(&sheet.query, &sheet.result, &action, sheet.process_switch.as_ref()) == Some(false)
                            || saved_sheet_primary(&sheet.result, &action, source, root.search_catalog.saved_actions(),
                                root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()) == Some(false)
                        {
                            return;
                        }
                        root.activate_launcher_result(
                            sheet.generation,
                            sheet.row,
                            source,
                            origin,
                            window,
                            cx,
                        )
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::AddFavorite {
                        action,
                    }) if action == sheet.result.action => {
                        root.open_result_favorites(action, Some(sheet.return_focus), window, cx)
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::EditCustomAction { index, action, row: Some(target) })
                        if sheet.saved_row.as_ref().is_some_and(|(_, expected, expected_target)| *expected == index && *expected_target == target) && action == sheet.result.action => {
                        root.start_sheet_app_action(sheet, CheckedAppAction::Edit, window, cx);
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::RepairCustomAction { index, action })
                        if saved_repair_matches(&sheet.result, sheet.saved_row.as_ref(), index, &action) => {
                        root.start_sheet_app_action(sheet, CheckedAppAction::Repair, window, cx);
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::OpenTempfileAlias { path }) => {
                        root.open_tempfile_alias(sheet.generation, sheet.row, sheet.query.clone(), sheet.result.action.clone(), path, window, cx);
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::OpenBookmarkAlias { url })
                        if url == sheet.result.action.action => {
                        root.start_bookmark_sheet(sheet.generation, sheet.row, &sheet.query, sheet.result.action.clone(), false, source, sheet.omni_child.as_ref().and_then(|(kind, projection)| (*kind == multi_launcher::plugins::omni_search::OmniSource::Bookmark).then(|| projection.clone())), window, cx);
                    }
                    UniversalActionOperation::Command { command: Command::Storage(StorageCommand::BookmarkRemove(url)), .. }
                        if url == sheet.result.action.action => {
                        root.start_bookmark_sheet(sheet.generation, sheet.row, &sheet.query, sheet.result.action.clone(), true, source, sheet.omni_child.as_ref().and_then(|(kind, projection)| (*kind == multi_launcher::plugins::omni_search::OmniSource::Bookmark).then(|| projection.clone())), window, cx);
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::OpenFolderAlias { path })
                        if path == sheet.result.action.action => {
                        root.start_folder_sheet(sheet.generation, sheet.row, &sheet.query, sheet.result.action.clone(), false, source, sheet.omni_child.as_ref().and_then(|(kind, projection)| (*kind == multi_launcher::plugins::omni_search::OmniSource::Folder).then(|| projection.clone())), window, cx);
                    }
                    UniversalActionOperation::UiIntent(UniversalUiIntent::RepairFolderResult { action })
                        if action == sheet.result.action => {
                        let folder = multi_launcher::plugins::omni_search::OmniSource::Folder;
                        let current = match (&sheet.result.origin, sheet.omni_child.as_ref()) {
                            (LauncherResultOrigin::Provider(name), _) if name == "folders" =>
                                root.search_catalog.providers.folder_row_is_current(&sheet.query, &action, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()),
                            (LauncherResultOrigin::Omni(source), Some((projected, projection)))
                                if *source == folder && *projected == folder =>
                                    root.search_catalog.providers.omni.child_is_current(&sheet.query, &action, folder, projection, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()),
                            _ => false,
                        };
                        if current {
                            root.open_folder_repair(&action, sheet.return_focus, window, cx);
                        }
                    }
                    UniversalActionOperation::Command { command: Command::Storage(StorageCommand::FolderRemove(path)), .. }
                        if path == sheet.result.action.action => {
                        root.start_folder_sheet(sheet.generation, sheet.row, &sheet.query, sheet.result.action.clone(), true, source, sheet.omni_child.as_ref().and_then(|(kind, projection)| (*kind == multi_launcher::plugins::omni_search::OmniSource::Folder).then(|| projection.clone())), window, cx);
                    }
                    _ => {}
                }
            });
        });
        cx.notify();
    }

    pub(super) fn write_result_pin(
        &mut self,
        action: Action,
        query: String,
        expected: Option<HistoryPin>,
        remove: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.restart_admission.admit() else { return; };
        let replacement = (!remove).then(|| result_pin(&action, query));
        let label = action.label.clone();
        let replacing = expected.is_some();
        let task = cx.background_executor().spawn(async move {
            let result = commit_pin(history::HISTORY_PINS_FILE, &action, expected.as_ref(), replacement);
            drop(permit);
            result
        });
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            use gpui_kit::component::notification::{Notification, NotificationDelivery};
            let notification = match task.await {
                Ok(()) if remove => Notification::success(format!("Unpinned {label}")),
                Ok(()) if replacing => Notification::success(format!("Updated pin for {label}")),
                Ok(()) => Notification::success(format!("Pinned {label}")),
                Err(error) => Notification::error(format!("Could not update pin: {error}")),
            };
            let _ = host.update(cx, |_, window, app| {
                window.push_notification(notification.delivery(NotificationDelivery::InApp), app);
            });
        }).detach();
    }

    pub(super) fn recompute_result_pins(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(permit) = self.restart_admission.admit() else { return; };
        let saved = self.search_catalog.canonical_saved.clone();
        let projected = self.search_catalog.actions.clone();
        let saved_count = self.search_catalog.saved_count;
        let commands = self.search_catalog.commands.clone();
        let task = cx.background_executor().spawn(async move {
            let sources = multi_launcher::dashboard::data_cache::DashboardDataSnapshot::load_pin_sources()?;
            let result = history::recompute_pins(history::HISTORY_PINS_FILE, |pin| {
                resolve_pin_metadata(pin, || sources.resolve_pin_action(
                    pin,
                    || catalog_action_for_pin(pin, &saved, &projected[saved_count..]).cloned(),
                    || commands.iter().find(|action| pin.matches_action(action)).cloned(),
                ))
            });
            drop(permit);
            result
        });
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            use gpui_kit::component::notification::{Notification, NotificationDelivery};
            let notification = match task.await {
                Ok(report) if report.missing > 0 =>
                    Notification::warning(missing_pin_message(report.updated, report.missing)),
                Ok(report) if report.updated > 0 => Notification::success(format!(
                    "Updated {} pinned results.", report.updated
                )),
                Ok(_) => Notification::success("Pinned results are up to date."),
                Err(error) => Notification::error(format!("Could not recompute pins: {error}")),
            };
            let _ = host.update(cx, |_, window, app| {
                window.push_notification(notification.delivery(NotificationDelivery::InApp), app);
            });
        }).detach();
    }

    fn start_sheet_app_action(
        &mut self,
        sheet: Sheet,
        choice: CheckedAppAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((canonical_revision, index, target)) = sheet.saved_row.clone() else {
            return;
        };
        let action = sheet.result.action.clone();
        if canonical_revision != self.search_catalog.canonical_revision
            || saved_row_receipt(&self.launcher_results, sheet.row, &self.search_catalog.canonical_saved,
                canonical_revision).as_ref() != sheet.saved_row.as_ref()
            || (choice.needs_editor() && !self.app_editor.accepts_external_drop())
            || self.app_editor.sheet_lease.is_some()
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let canonical = self.search_catalog.canonical_saved.clone();
        let native = self.native_window;
        clear_sheet_edit_error(&mut self.launcher_search_error);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let blur_guard = cx.on_blur(&sheet.return_focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        });
        let inactive = lease.clone();
        let active_guard = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        });
        self.app_editor.sheet_lease = Some(lease.clone());
        let serial = self.action_sheet_serial;
        let missing_target = matches!(&sheet.result.origin, LauncherResultOrigin::Missing { .. }).then(|| action.action.clone());
        let app_data_root = self.app_data_root.path().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let inspection = missing_target.as_deref().map(multi_launcher::target_repair::inspect_target);
            read_sheet_app(inspection, || {
                add_action::load_canonical_app_catalog(&app_data_root).map(|(_, snapshot)| snapshot)
            })
        });
        let root = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let _guards = (blur_guard, active_guard);
            let result = task.await;
            let fallback = root.clone();
            let fallback_lease = lease.clone();
            let delivered = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root
                        .app_editor
                        .sheet_lease
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &lease))
                    {
                        return;
                    }
                    root.app_editor.sheet_lease = None;
                    if root.restart_status.as_deref() == Some(add_action::APP_EDIT_READ_STATUS) {
                        root.restart_status = None;
                    }
                    if root.launcher_search_error.as_deref()
                        == Some(add_action::APP_EDIT_READ_STATUS)
                    {
                        root.launcher_search_error = None;
                    }
                    let valid = lease.load(Ordering::Acquire)
                        && root.action_sheet_serial == serial
                        && root.action_sheet.is_none()
                        && root.search_catalog.canonical_revision == canonical_revision
                        && root.search_catalog.canonical_saved.as_ref() == canonical.as_ref()
                        && root.root_visibility.active.load(Ordering::Acquire)
                        && root.root_visibility.visible.load(Ordering::Acquire)
                        && root.root_window.is_some_and(|host| {
                            host.window_id() == window.window_handle().window_id()
                        })
                        && root.native_window == native
                        && root
                            .root_visibility
                            .request_revision
                            .load(Ordering::Acquire)
                            == sheet.revision
                        && !root.restart_admission.is_fenced()
                        && window.is_window_active()
                        && !window.has_active_dialog(cx)
                        && sheet.return_focus.is_focused(window)
                        && root.external_owner_is_current(Some(&sheet.return_focus), window, cx)
                        && sheet_native_current(&root.root_visibility, sheet.revision, native)
                        && root.query.read(cx).value().as_ref() == sheet.query
                        && snapshot_matches(
                            &root.launcher_results,
                            sheet.generation,
                            sheet.row,
                            &sheet.query,
                            &sheet.result,
                            sheet.revision,
                            root.root_visibility
                                .request_revision
                                .load(Ordering::Acquire),
                        )
                        && (!choice.needs_editor() || root.app_editor.accepts_external_drop());
                    match app_delivery(valid, || root.sheet_missing_scan_current(&sheet)) {
                        AppDelivery::Retired => {
                            cx.notify();
                            return;
                        }
                        AppDelivery::RecheckMissing => {
                            root.recheck_expired_missing(&sheet.query, cx);
                            cx.notify();
                            return;
                        }
                        AppDelivery::Current => {}
                    }
                    match result {
                        AppRead::TargetChanged => {
                            root.missing_search.invalidate(&sheet.query, canonical_revision, &sheet.result.action);
                            root.recheck_expired_missing(&sheet.query, cx);
                        }
                        AppRead::Catalog(Ok(snapshot)) if snapshot.rows.as_slice() == canonical.as_ref()
                            && (choice.needs_editor() || snapshot.actions_version == multi_launcher::actions::actions_version()) => {
                            clear_sheet_edit_error(&mut root.launcher_search_error);
                            match choice {
                                CheckedAppAction::Edit | CheckedAppAction::Repair => root.install_saved_app_action(
                                    snapshot, index, action, target, choice == CheckedAppAction::Repair,
                                    sheet.return_focus, window, cx,
                                ),
                                CheckedAppAction::Pin | CheckedAppAction::Unpin => root.write_result_pin(
                                    action, sheet.query, sheet.pin, choice == CheckedAppAction::Unpin, window, cx,
                                ),
                                CheckedAppAction::Favorite =>
                                    root.open_result_favorites(action, Some(sheet.return_focus), window, cx),
                                CheckedAppAction::Recompute => root.recompute_result_pins(window, cx),
                            }
                        }
                        AppRead::Catalog(Ok(_)) => {
                            root.launcher_search_error = Some(APP_EDIT_CONFLICT.into());
                            if matches!(&sheet.result.origin, LauncherResultOrigin::Missing { .. }) {
                                root.missing_search.invalidate(&sheet.query, canonical_revision, &sheet.result.action);
                                root.refresh_launcher_results_with_viewport(sheet.query.clone(), false, cx);
                            }
                        },
                        AppRead::Catalog(Err(error)) => {
                            root.launcher_search_error =
                                Some(format!("{APP_EDIT_READ_ERROR}{error:#}"));
                            if matches!(&sheet.result.origin, LauncherResultOrigin::Missing { .. }) {
                                root.missing_search.invalidate(&sheet.query, canonical_revision, &sheet.result.action);
                                root.refresh_launcher_results_with_viewport(sheet.query.clone(), false, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = fallback.update(cx, |root, cx| {
                    if root
                        .app_editor
                        .sheet_lease
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &fallback_lease))
                    {
                        root.app_editor.sheet_lease = None;
                        if root.restart_status.as_deref() == Some(add_action::APP_EDIT_READ_STATUS)
                        {
                            root.restart_status = None;
                        }
                        if root.launcher_search_error.as_deref()
                            == Some(add_action::APP_EDIT_READ_STATUS)
                        {
                            root.launcher_search_error = None;
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Action, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults,
        ResolvedQueryResultsLayout,
    };
    use super::{APP_EDIT_CONFLICT, alias_origin_matches, clear_sheet_edit_error, primary_allowed, saved_repair_matches, saved_row_receipt, sheet_key_owned, snapshot_matches};

    #[test]
    fn timer_watch_rebind_requires_one_published_target() {
        let result = |wire: &str| LauncherSearchResult {
            action: Action { label: "Fixture".into(), desc: "Timer".into(), action: wire.into(), args: None },
            origin: LauncherResultOrigin::Saved, display_label: None, hide_description: false,
        };
        let mut results = LauncherSearchResults::default();
        results.actions = vec![result("timer:show:8"), result("timer:show:7")];
        let matches = |row: &LauncherSearchResult| row.action.action == "timer:show:7";
        assert_eq!(super::unique_sheet_row(&results, matches).map(|(index, _)| index), Some(1));
        results.actions.push(result("timer:show:7"));
        assert!(super::unique_sheet_row(&results, matches).is_none());
        results.actions.clear();
        assert!(super::unique_sheet_row(&results, matches).is_none());
    }

    #[test]
    fn timer_watch_rebind_updates_only_the_captured_generic_action() {
        use super::{UniversalActionOperation as Op, UniversalUiIntent as Intent, rebind_timer_watch_operation};
        let captured = Action { label: "Sprint (00:00:05.00)".into(), desc: "Stopwatch".into(),
            action: "stopwatch:show:7".into(), args: None };
        let current = Action { label: "Sprint (00:00:06.00)".into(), ..captured.clone() };
        let other = Action { action: "stopwatch:show:8".into(), ..captured.clone() };
        let mut primary = Op::InvokePrimary(captured.clone());
        rebind_timer_watch_operation(&mut primary, &captured, &current);
        assert_eq!(primary, Op::InvokePrimary(current.clone()));
        let mut favorite = Op::UiIntent(Intent::AddFavorite { action: captured.clone() });
        rebind_timer_watch_operation(&mut favorite, &captured, &current);
        assert_eq!(favorite, Op::UiIntent(Intent::AddFavorite { action: current }));
        let mut foreign = Op::InvokePrimary(other.clone());
        rebind_timer_watch_operation(&mut foreign, &captured, &captured);
        assert_eq!(foreign, Op::InvokePrimary(other));
    }

    #[test]
    fn timer_watch_context_preserves_stock_disabled_and_destructive_actions() {
        use super::sheet_timer_watch_context_recognizes;
        use multi_launcher::universal_actions::{
            ActionPresentationOverride, ActionResolutionContext, ActionSurface, ActionTarget,
            ResolvedActionTarget, UniversalActionRegistry, action_ids,
        };
        for (target, desc, wire, pause, resume, destructive) in [
            (ActionTarget::Timer { id: 7 }, "Timer", "timer:show:7",
                action_ids::TIMER_PAUSE, action_ids::TIMER_RESUME, action_ids::TIMER_CANCEL),
            (ActionTarget::Stopwatch { id: 7 }, "Stopwatch", "stopwatch:show:7",
                action_ids::STOPWATCH_PAUSE, action_ids::STOPWATCH_RESUME, action_ids::STOPWATCH_STOP),
        ] {
            let row = Action { label: "Fixture".into(), desc: desc.into(), action: wire.into(), args: None };
            let resolved = ResolvedActionTarget { target: target.clone(), selected_action: row.clone(), custom_action_index: None };
            for paused in [false, true] {
                let mut context = ActionResolutionContext::new(ActionSurface::ContextMenu, "fixture");
                context.timer_paused = Some(paused);
                context.stopwatch_paused = Some(paused);
                let choices = UniversalActionRegistry.resolve(&resolved, &context);
                for choice in &choices {
                    if [pause.clone(), resume.clone(), destructive.clone(), action_ids::STOPWATCH_COPY_TIME].contains(&choice.id) {
                        assert!(sheet_timer_watch_context_recognizes(&target, paused, &row, choice));
                        if choice.id == pause { assert_eq!(choice.is_available(), !paused); }
                        if choice.id == resume { assert_eq!(choice.is_available(), paused); }
                        let mut hidden = choice.clone();
                        hidden.presentation.surface_overrides.insert(ActionSurface::ContextMenu,
                            ActionPresentationOverride { visible: Some(false), ..Default::default() });
                        assert!(!sheet_timer_watch_context_recognizes(&target, paused, &row, &hidden));
                        let mut wrong = choice.clone();
                        wrong.target = ActionTarget::Timer { id: 99 };
                        assert!(!sheet_timer_watch_context_recognizes(&target, paused, &row, &wrong));
                    }
                }
                assert!(choices.iter().any(|choice| choice.id == destructive));
            }
        }
    }

    #[test]
    fn timer_watch_sheet_only_accepts_matching_available_actions_and_state() {
        use super::{SheetTimerWatchOperation, sheet_timer_watch_operation};
        use multi_launcher::commands::TimerCommand;
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTarget, ResolvedActionTarget, UniversalActionRegistry, action_ids,
        };
        for (target, desc, wire, pause, resume, destructive) in [
            (ActionTarget::Timer { id: 7 }, "Timer", "timer:show:7",
                action_ids::TIMER_PAUSE, action_ids::TIMER_RESUME, action_ids::TIMER_CANCEL),
            (ActionTarget::Stopwatch { id: 7 }, "Stopwatch", "stopwatch:show:7",
                action_ids::STOPWATCH_PAUSE, action_ids::STOPWATCH_RESUME, action_ids::STOPWATCH_STOP),
        ] {
            let original = Action { label: "Fixture".into(), desc: desc.into(), action: wire.into(), args: None };
            let resolved = ResolvedActionTarget { target: target.clone(), selected_action: original.clone(), custom_action_index: None };
            for paused in [false, true] {
                let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, "fixture");
                context.timer_paused = Some(paused);
                context.stopwatch_paused = Some(paused);
                let choices = UniversalActionRegistry.resolve(&resolved, &context);
                for choice in &choices {
                    let operation = sheet_timer_watch_operation(&target, paused, &original, choice);
                    if choice.id == pause {
                        assert_eq!(operation.is_some(), !paused);
                    } else if choice.id == resume {
                        assert_eq!(operation.is_some(), paused);
                    } else if choice.id == destructive || choice.id == action_ids::STOPWATCH_COPY_TIME {
                        assert!(operation.is_some());
                    }
                    let mut wrong = choice.clone();
                    wrong.target = ActionTarget::Timer { id: 99 };
                    assert!(sheet_timer_watch_operation(&target, paused, &original, &wrong).is_none());
                    let mut changed = original.clone();
                    changed.action.push('0');
                    if !matches!(operation, Some(SheetTimerWatchOperation::CopyStopwatch)) {
                        assert!(sheet_timer_watch_operation(&target, paused, &changed, choice).is_none());
                    }
                }
                let cancel = choices.iter().find(|choice| choice.id == destructive).unwrap();
                assert_eq!(cancel.safety, multi_launcher::universal_actions::ActionSafety::Destructive);
                assert!(matches!(sheet_timer_watch_operation(&target, paused, &original, cancel),
                    Some(SheetTimerWatchOperation::Timer(TimerCommand::Cancel(7)))
                        | Some(SheetTimerWatchOperation::Stopwatch(TimerCommand::StopwatchStop(7)))));
            }
        }
    }

    #[test]
    fn omni_remove_choices_require_exact_kind_and_literal_target() {
        use std::collections::HashMap;
        use multi_launcher::commands::{Command, StorageCommand};
        use multi_launcher::universal_actions::{ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry};
        for (literal, folder) in [(r"C:\fixture", true), ("https://example.test/Path", false)] {
            let action = Action { label: "Fixture".into(), desc: "fixture".into(), action: literal.into(), args: None };
            let mut folders = HashMap::new(); let mut bookmarks = HashMap::new();
            if folder { folders.insert(literal.to_string(), None); } else { bookmarks.insert(literal.to_string(), None); }
            let resolver = ActionTargetResolverContext::new(&folders, &bookmarks, &[]);
            let resolved = ActionTargetResolver.resolve(&action, &resolver);
            let context = ActionResolutionContext::new(ActionSurface::ActionSheet, "o fixture");
            let choices = UniversalActionRegistry.resolve(&resolved, &context);
            let choice = choices.iter().find(|choice| matches!(&choice.operation,
                UniversalActionOperation::Command { command: Command::Storage(StorageCommand::FolderRemove(_) | StorageCommand::BookmarkRemove(_)), .. })).unwrap();
            assert!(super::child_authoring_choice(&choice.operation, &action, folder, !folder));
            assert!(!super::child_authoring_choice(&choice.operation, &action, !folder, folder));
            let mut changed = action.clone(); changed.action.push('x');
            assert!(!super::child_authoring_choice(&choice.operation, &changed, folder, !folder));
        }
    }

    #[test]
    fn recompute_rejects_id_only_fallback_for_argument_sibling_and_updates_exact_pin() {
        use multi_launcher::history;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pins.json");
        let path = path.to_str().unwrap();
        let plain = Action { label: "Original".into(), desc: "Old".into(), action: "todo:42".into(), args: None };
        let sibling = Action { label: "Sibling".into(), args: Some("--other".into()), ..plain.clone() };
        for action in [&plain, &sibling] {
            let pin = super::result_pin(action, action.label.clone());
            super::commit_pin(path, action, None, Some(pin)).unwrap();
        }
        let fallback = Action { label: "Updated".into(), desc: "New".into(), ..plain.clone() };
        let report = history::recompute_pins(path, |pin| {
            super::resolve_pin_metadata(pin, || Some(fallback.clone()))
        }).unwrap();
        assert_eq!((report.updated, report.missing), (1, 1));
        assert_eq!(history::load_pins(path).unwrap().len(), 2);
        let updated = super::capture_pin(path, &plain).unwrap().unwrap();
        assert_eq!((updated.label, updated.desc, updated.query), (fallback.label, fallback.desc, plain.label));
        let untouched = super::capture_pin(path, &sibling).unwrap().unwrap();
        assert_eq!(untouched.args, sibling.args);
        assert_eq!(untouched.label, sibling.label);
        assert_eq!(untouched.desc, sibling.desc);
        assert_eq!(untouched.query, sibling.label);
    }

    #[test]
    fn window_pin_metadata_round_trips_and_recompute_skips_catalog_collisions() {
        use multi_launcher::history;
        use multi_launcher::universal_actions::{ActionResolutionContext, ActionSurface, PinCapability};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pins.json");
        let path = path.to_str().unwrap();
        let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, "win Editor");
        for id in ["window:switch:42", "window:close:42"] {
            let action = Action { label: "Editor".into(), desc: "Windows".into(), action: id.into(), args: None };
            assert!(super::resolve_result_pin(&mut context, &action, path).is_none());
            assert_eq!(context.pin, PinCapability::Writable { is_pinned: false });
            assert!(!context.can_add_favorite);
            let pin = super::result_pin(&action, "win Editor".into());
            super::commit_pin(path, &action, None, Some(pin.clone())).unwrap();
            let saved = super::resolve_result_pin(&mut context, &action, path).unwrap();
            assert_eq!(context.pin, PinCapability::Writable { is_pinned: true });
            assert_eq!(saved.action_id, id);
            assert_eq!(saved.label, action.label);
            assert_eq!(saved.desc, action.desc);
            assert_eq!(saved.query, "win Editor");
            assert_eq!(saved.timestamp, pin.timestamp);
            let sibling = Action { args: Some("other".into()), ..action.clone() };
            super::commit_pin(path, &sibling, None, Some(super::result_pin(&sibling, "other".into()))).unwrap();
            let renamed = Action { label: "Changed".into(), ..action.clone() };
            super::commit_pin(path, &renamed, Some(&saved), Some(super::result_pin(&renamed, "new".into()))).unwrap();
            let current = super::capture_pin(path, &action).unwrap().unwrap();
            assert_eq!(current.label, "Changed");
            super::commit_pin(path, &action, Some(&current), None).unwrap();
            assert!(super::capture_pin(path, &sibling).unwrap().is_some());
        }
        let before = std::fs::read(path).unwrap();
        let report = history::recompute_pins(path, |pin| {
            super::resolve_pin_metadata(pin, || panic!("window ID reached catalog lookup"))
        }).unwrap();
        assert_eq!((report.updated, report.missing), (0, 2));
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert_eq!(super::missing_pin_message(0, 1), "1 pinned results missing.");
        assert_eq!(super::missing_pin_message(2, 1), "Updated 2 pinned results (1 missing).");
        std::fs::write(path, b"{broken").unwrap();
        let action = Action { label: "Editor".into(), desc: "Windows".into(), action: "window:close:42".into(), args: None };
        assert!(super::resolve_result_pin(&mut context, &action, path).is_none());
        assert!(matches!(context.pin, PinCapability::ReadOnly { .. }));
        assert_eq!(std::fs::read(path).unwrap(), b"{broken");
    }

    #[test]
    fn pin_recompute_prefers_exact_canonical_rows_even_when_hidden_from_search() {
        use multi_launcher::history::HistoryPin;

        let hidden = Action {
            label: "Renamed saved command".into(),
            desc: "Saved action".into(),
            action: "todo:done:99".into(),
            args: None,
        };
        let indexed = Action { label: "Indexed duplicate".into(), ..hidden.clone() };
        let other_args = Action { args: Some("--other".into()), ..hidden.clone() };
        let pin = HistoryPin {
            action_id: hidden.action.clone(),
            label: "Old saved command".into(),
            desc: String::new(),
            args: None,
            query: "owned query".into(),
            timestamp: 17,
        };
        let canonical = [other_args.clone(), hidden.clone()];
        assert_eq!(super::catalog_action_for_pin(&pin, &canonical, std::slice::from_ref(&indexed)), Some(&hidden));
        assert_eq!(super::catalog_action_for_pin(&pin, &[other_args], std::slice::from_ref(&indexed)), Some(&indexed));
    }

    #[test]
    fn pin_commit_refuses_changed_metadata_and_preserves_argument_siblings() {
        use multi_launcher::history::{HistoryPin, load_pins, save_pins};

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("pins.json");
        let path = path.to_str().unwrap();
        let action = Action {
            label: "Current".into(),
            desc: "Folder".into(),
            action: r"C:\fixture".into(),
            args: None,
        };
        let existing = HistoryPin {
            action_id: action.action.clone(),
            label: "Prior".into(),
            desc: action.desc.clone(),
            args: None,
            query: "f prior".into(),
            timestamp: 10,
        };
        let sibling = HistoryPin { args: Some("--other".into()), ..existing.clone() };
        super::commit_pin(path, &action, None, Some(existing.clone())).unwrap();
        let issued = super::capture_pin(path, &action).unwrap().unwrap();
        let newer = HistoryPin { label: "Newer".into(), ..existing.clone() };
        save_pins(path, &[newer.clone(), sibling]).unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert!(super::commit_pin(path, &action, Some(&issued), None).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        let replacement = HistoryPin { label: action.label.clone(), ..existing };
        super::commit_pin(path, &action, Some(&newer), Some(replacement)).unwrap();
        assert_eq!(load_pins(path).unwrap()[0].label, action.label);
        let current = super::capture_pin(path, &action).unwrap().unwrap();
        super::commit_pin(path, &action, Some(&current), None).unwrap();
        let surviving = load_pins(path).unwrap();
        assert_eq!(surviving.len(), 1);
        assert_eq!(surviving[0].args.as_deref(), Some("--other"));
    }

    #[test]
    fn direct_folder_and_bookmark_primary_actions_require_exact_provider_targets() {
        for (provider, target) in [
            ("folders", r"C:\fixture"),
            ("bookmarks", "https://example.test/fixture"),
        ] {
            let action = Action {
                label: "Fixture".into(),
                desc: target.into(),
                action: target.into(),
                args: None,
            };
            let result = LauncherSearchResult {
                action: action.clone(),
                origin: LauncherResultOrigin::Provider(provider.into()),
                display_label: None,
                hide_description: false,
            };
            assert!(primary_allowed(&result, &action, false, &[]));
            let mut changed = action.clone();
            changed.label.push_str(" changed");
            assert!(!primary_allowed(&result, &changed, false, &[]));
            let mut invalid = result;
            invalid.action.args = Some("--fixture".into());
            assert!(!primary_allowed(&invalid, &invalid.action, false, &[]));
        }
    }

    #[test]
    fn saved_document_primary_uses_search_extensions_and_preserves_folder_priority() {
        for path in [r"C:\fixtures\data.csv", r"C:\fixtures\data.tsv", r"C:\fixtures\README.md", r"C:\fixtures\guide.markdown"] {
            let action = Action { label: "Saved".into(), desc: "Custom".into(), action: path.into(), args: None };
            let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Saved,
                display_label: None, hide_description: false };
            assert!(primary_allowed(&result, &action, false, &[]));
            assert!(result.saved_search_document(std::slice::from_ref(&action)).is_none());
            let mut foreign = result.clone();
            foreign.origin = LauncherResultOrigin::Provider("other".into());
            assert!(!primary_allowed(&foreign, &action, false, &[]));
        }
    }

    #[test]
    fn folder_repair_choice_requires_the_exact_provider_row() {
        use multi_launcher::universal_actions::{UniversalActionOperation, UniversalUiIntent};

        let row = Action {
            label: "Projects".into(),
            desc: r"C:\missing".into(),
            action: r"C:\missing".into(),
            args: None,
        };
        let operation = UniversalActionOperation::UiIntent(UniversalUiIntent::RepairFolderResult {
            action: row.clone(),
        });
        assert!(super::child_authoring_choice(&operation, &row, true, false));
        assert!(!super::child_authoring_choice(&operation, &row, false, true));
        let mut replaced = row;
        replaced.label = "Another saved folder".into();
        assert!(!super::child_authoring_choice(&operation, &replaced, true, false));
    }

    #[test]
    fn alias_origins_reject_saved_and_wrong_omni_child() {
        use multi_launcher::plugins::omni_search::OmniSource;
        assert!(alias_origin_matches(&LauncherResultOrigin::Omni(OmniSource::Folder), OmniSource::Folder));
        assert!(alias_origin_matches(&LauncherResultOrigin::Omni(OmniSource::Bookmark), OmniSource::Bookmark));
        assert!(!alias_origin_matches(&LauncherResultOrigin::Omni(OmniSource::Folder), OmniSource::Bookmark));
        assert!(!alias_origin_matches(&LauncherResultOrigin::Saved, OmniSource::Folder));
    }

    #[test]
    fn missing_app_sheet_requires_exact_unique_custom_ordinal_and_never_executes() {
        let action = Action { label: "Missing".into(), desc: "App".into(), action: "C:\\fixture\\gone.exe".into(), args: Some("--kept exactly".into()) };
        let mut results = LauncherSearchResults::default();
        results.actions.push(LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Missing { index: Some(0), epoch: 0 }, display_label: None, hide_description: false });
        assert!(saved_row_receipt(&results, 0, std::slice::from_ref(&action), 4).is_some());
        assert!(!primary_allowed(&results.actions[0], &action, false, &[]));
        assert!(saved_row_receipt(&results, 0, &[action.clone(), action.clone()], 4).is_none());
        results.actions[0].origin = LauncherResultOrigin::Missing { index: Some(1), epoch: 0 };
        assert!(saved_row_receipt(&results, 0, std::slice::from_ref(&action), 4).is_none());
        results.actions[0].origin = LauncherResultOrigin::Missing { index: None, epoch: 0 };
        assert!(saved_row_receipt(&results, 0, std::slice::from_ref(&action), 4).is_none());
    }

    #[test]
    fn edit_retry_clears_only_its_own_diagnostic() {
        let mut owned = Some(APP_EDIT_CONFLICT.to_owned());
        clear_sheet_edit_error(&mut owned);
        assert_eq!(owned, None);
        let mut unrelated = Some("Other Search error".to_owned());
        clear_sheet_edit_error(&mut unrelated);
        assert_eq!(unrelated.as_deref(), Some("Other Search error"));
    }

    #[test]
    fn saved_edit_receipt_requires_unique_canonical_ordinal() {
        let hidden = Action { label: "hidden".into(), desc: "fixture".into(), action: "unsupported:command".into(), args: None };
        let selected = Action { label: "App".into(), desc: "fixture".into(), action: "C:\\App.exe".into(), args: None };
        let canonical = vec![hidden, selected.clone()];
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("app".into(), vec![selected.clone(), selected.clone()], ResolvedQueryResultsLayout::new(false, 1), 1);
        let first = saved_row_receipt(&results, 0, &canonical, 9).unwrap();
        assert_eq!((first.0, first.1), (9, 1));
        assert_eq!(first.2, multi_launcher::actions::custom_action_row_target(&canonical, 1).unwrap());
        let duplicate = vec![canonical[0].clone(), selected.clone(), selected.clone()];
        assert!(saved_row_receipt(&results, 0, &duplicate, 9).is_none());
        assert!(saved_row_receipt(&results, 1, &duplicate, 9).is_none());
        results.actions[0].origin = LauncherResultOrigin::Provider("foreign".into());
        assert!(saved_row_receipt(&results, 0, &canonical, 9).is_none());
    }

    #[test]
    fn saved_repair_sheet_requires_exact_saved_or_missing_ordinal_and_rejects_provider_rows() {
        let a = Action { label: "A".into(), desc: "App".into(), action: "C:\\App.exe".into(), args: Some("--first".into()) };
        let b = Action { label: "B".into(), desc: "App".into(), action: "C:\\App.exe".into(), args: Some("--second".into()) };
        let canonical = vec![a.clone(), b.clone()];
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("app".into(), vec![b.clone()], ResolvedQueryResultsLayout::new(false, 1), 1);
        let saved = saved_row_receipt(&results, 0, &canonical, 9).unwrap();
        let result = &mut results.actions[0];
        assert!(saved_repair_matches(result, Some(&saved), 1, &b));
        assert!(!saved_repair_matches(result, Some(&saved), 0, &a));
        assert!(!saved_repair_matches(result, Some(&saved), 1, &a));
        assert!(!saved_repair_matches(result, None, 1, &b));
        result.origin = LauncherResultOrigin::Missing { index: Some(1), epoch: 0 };
        assert!(saved_repair_matches(result, Some(&saved), 1, &b));
        let changed = Action { args: None, ..b.clone() };
        assert!(!saved_repair_matches(result, Some(&saved), 1, &changed));
        assert!(!saved_repair_matches(result, None, 1, &b));
        result.origin = LauncherResultOrigin::Missing { index: Some(0), epoch: 0 };
        assert!(!saved_repair_matches(result, Some(&saved), 1, &b));
        result.origin = LauncherResultOrigin::Missing { index: None, epoch: 0 };
        assert!(!saved_repair_matches(result, Some(&saved), 1, &b));
        result.origin = LauncherResultOrigin::Provider("foreign".into());
        assert!(!saved_repair_matches(result, Some(&saved), 1, &b));
    }

    #[test]
    fn missing_sheet_saved_documents_and_directories_offer_repair_without_execution() {
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext,
            UniversalActionRegistry,
        };
        let dir = tempfile::tempdir().unwrap();
        for leaf in ["gone.txt", "gone-directory"] {
            let action = Action {
                label: "Saved".into(), desc: "Missing".into(),
                action: dir.path().join(leaf).to_string_lossy().into_owned(), args: None,
            };
            let mut results = LauncherSearchResults::default();
            results.actions.push(LauncherSearchResult {
                action: action.clone(), origin: LauncherResultOrigin::Missing { index: Some(0), epoch: 2 },
                display_label: None, hide_description: false,
            });
            let canonical = std::slice::from_ref(&action);
            let saved = saved_row_receipt(&results, 0, canonical, 4).unwrap();
            let empty = std::collections::HashMap::new();
            let resolver = ActionTargetResolverContext::new(&empty, &empty, canonical);
            let target = ActionTargetResolver.resolve(&action, &resolver);
            let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, "check missing");
            context.custom_action_row = Some(saved.2.clone());
            let choices = UniversalActionRegistry.resolve(&target, &context);
            let result = &results.actions[0];
            assert!(choices.iter().any(|choice| super::missing_choice_allowed(
                result, Some(&saved), "check missing", false, &choice.operation,
            ) == Some(super::CheckedAppAction::Repair)));
            assert!(!primary_allowed(result, &action, false, &[]));
        }
    }

    #[test]
    fn missing_sheet_offers_checked_edit_repair_and_organization_in_stock_order() {
        use std::collections::HashMap;
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext,
            PinCapability, UniversalActionRegistry,
        };
        let action = Action { label: "Gone".into(), desc: "App".into(), action: r"C:\fixture\gone.exe".into(), args: None };
        let mut results = LauncherSearchResults::default();
        results.actions.push(LauncherSearchResult {
            action: action.clone(), origin: LauncherResultOrigin::Missing { index: Some(0), epoch: 1 },
            display_label: None, hide_description: false,
        });
        let canonical = std::slice::from_ref(&action);
        let saved = saved_row_receipt(&results, 0, canonical, 4).unwrap();
        let result = &results.actions[0];
        let empty = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&empty, &empty, canonical);
        let mut target = ActionTargetResolver.resolve(&action, &resolver);
        target.custom_action_index = Some(0);
        let mut context = ActionResolutionContext::new(ActionSurface::ActionSheet, "check missing");
        context.custom_action_row = Some(saved.2.clone());
        context.can_add_favorite = target.target.persistent_ref().is_some();
        assert!(context.can_add_favorite);
        assert!(super::resolve_pin_capability(&mut context, result).is_none());
        assert_eq!(context.pin, PinCapability::Unsupported);
        let mut stale = result.clone();
        stale.origin = LauncherResultOrigin::Missing { index: Some(1), epoch: 1 };
        let mut changed = result.clone();
        changed.action.args = Some("--changed".into());
        let duplicate = saved_row_receipt(&results, 0, &[action.clone(), action.clone()], 4);
        assert!(duplicate.is_none());
        for (pinned, read_only) in [(false, false), (true, false), (false, true)] {
            context.pin = if read_only {
                PinCapability::ReadOnly { is_pinned: false, reason: "pin conflict".into() }
            } else {
                PinCapability::Writable { is_pinned: pinned }
            };
            let mut captions = Vec::new();
            let mut expected = vec![("Edit App", "Edit"), ("Repair target…", "Repair")];
            expected.push(if pinned { ("Unpin Result", "Unpin") } else { ("Pin Current Query Result", "Pin") });
            expected.push(("Add to Favorites", "Favorite"));
            if pinned { expected.push(("Replace Pin with Current Result", "Replace Pin")); }
            expected.push(("Recompute Pinned Results", "Recompute"));
            for choice in UniversalActionRegistry.resolve(&target, &context) {
                let allowed = |row, receipt, query: &str| {
                    super::missing_choice_allowed(row, receipt, query, pinned, &choice.operation)
                };
                assert!(allowed(result, duplicate.as_ref(), "check missing").is_none());
                assert!(allowed(&stale, Some(&saved), "check missing").is_none());
                let Some(kind) = allowed(result, Some(&saved), "check missing") else {
                    assert!(matches!(choice.operation, super::UniversalActionOperation::InvokePrimary(_)));
                    continue;
                };
                if kind != super::CheckedAppAction::Recompute {
                    assert!(allowed(&changed, Some(&saved), "check missing").is_none());
                }
                if kind == super::CheckedAppAction::Pin {
                    assert!(allowed(result, Some(&saved), "check missing changed").is_none());
                }
                let disabled = read_only && matches!(kind, super::CheckedAppAction::Pin | super::CheckedAppAction::Recompute);
                assert_eq!(choice.availability.disabled_reason(), disabled.then_some("pin conflict"));
                let p = choice.effective_presentation(ActionSurface::ActionSheet);
                let short = p.short_label.clone().unwrap();
                captions.push((super::sheet_caption(&result.origin, p.label, p.short_label), short));
            }
            assert_eq!(captions, expected.into_iter().map(|(label, short)| (label.to_owned(), short.to_owned())).collect::<Vec<_>>());
        }
        assert_eq!(super::sheet_caption(&LauncherResultOrigin::Saved, "Edit App".into(), Some("Edit".into())), "Edit App (Edit)");
    }

    #[test]
    fn reappeared_missing_target_requests_rescan_without_a_catalog_error() {
        use super::{AppRead, read_sheet_app};
        use multi_launcher::target_repair::{FilesystemTargetKind, TargetInspection};
        for inspection in [
            TargetInspection::Available(FilesystemTargetKind::File),
            TargetInspection::UnknownUnavailable,
            TargetInspection::NotFilesystem,
        ] {
            let result = read_sheet_app::<()>(Some(inspection), || panic!("unexpected catalog read"));
            assert!(matches!(result, AppRead::TargetChanged));
        }
        for inspection in [None, Some(TargetInspection::Missing)] {
            let result = read_sheet_app::<()>(inspection, || Err("catalog unavailable".into()));
            assert!(matches!(result, AppRead::Catalog(Err(message)) if message == "catalog unavailable"));
        }
    }

    #[test]
    fn missing_scan_expiry_before_delivery_requires_a_new_action_only_for_current_owner() {
        use super::{AppDelivery, app_delivery};
        assert_eq!(app_delivery(true, || false), AppDelivery::RecheckMissing);
        assert_eq!(app_delivery(true, || true), AppDelivery::Current);
        assert_eq!(app_delivery(false, || panic!("retired owner checked scan")), AppDelivery::Retired);
    }

    #[test]
    fn saved_sheet_primary_preserves_click_and_enter_and_rejects_stale_tools() {
        use super::{ActivationSource, LauncherResultActivationOrigin as Origin, saved_sheet_primary, sheet_primary_origin};
        use std::collections::HashSet;
        assert_eq!(sheet_primary_origin(ActivationSource::Click), Some(Origin::ResultWidget));
        assert_eq!(sheet_primary_origin(ActivationSource::Enter), Some(Origin::DeferredSearchEnter));
        assert_eq!(sheet_primary_origin(ActivationSource::Gesture), None);
        for wire in ["rename:open", "replace:open", "regex:open",
            #[cfg(windows)] "file_operations:open",
        ] {
            let action = Action { label: "Fixture".into(), desc: String::new(), action: wire.into(), args: None };
            let mut result = LauncherSearchResult {
                action: action.clone(), origin: LauncherResultOrigin::Saved, display_label: None, hide_description: false,
            };
            let saved = std::slice::from_ref(&action);
            for source in [ActivationSource::Click, ActivationSource::Enter] {
                assert_eq!(saved_sheet_primary(&result, &action, source, saved, None, None), Some(true));
                assert_eq!(saved_sheet_primary(&result, &action, source, &[], None, None), Some(false));
                assert_eq!(saved_sheet_primary(&result, &action, source, saved, Some(&HashSet::new()), None), Some(false));
            }
            assert_eq!(saved_sheet_primary(&result, &action, ActivationSource::Macro, saved, None, None), Some(false));
            result.origin = LauncherResultOrigin::CachedCommand;
            assert_eq!(saved_sheet_primary(&result, &action, ActivationSource::Click, saved, None, None), None);
        }
    }

    #[test]
    fn process_sheet_execute_requires_current_typed_provider_and_exact_row() {
        use multi_launcher::{plugin::Plugin, plugins::task_manager::TaskManagerPlugin};
        let task = TaskManagerPlugin.search("tm").remove(0);
        let mut result = LauncherSearchResult {
            action: task.clone(), origin: LauncherResultOrigin::Provider("task_manager".into()),
            display_label: None, hide_description: false,
        };
        let accepts = |row: &LauncherSearchResult, action: &Action, current: bool| {
            super::process_primary(row, action,
                || current && super::task_manager_search::provider_is_current("tm", action, None, None),
                |pid| current && pid == 42)
        };
        assert_eq!(accepts(&result, &task, true), Some(true));
        assert_eq!(accepts(&result, &task, false), Some(false));
        result.origin = LauncherResultOrigin::Provider("processes".into());
        assert_eq!(accepts(&result, &task, true), Some(false));
        let switch = Action {
            label: "Switch to fixture.exe".into(), desc: "PID 42".into(),
            action: "process:switch:42".into(), args: None,
        };
        result.action = switch.clone();
        assert_eq!(accepts(&result, &switch, true), Some(true));
        assert_eq!(accepts(&result, &switch, false), Some(false));
        let mut changed = switch.clone();
        changed.label.push('!');
        assert_eq!(accepts(&result, &changed, true), Some(false));
        for target in ["process:kill:42", "process:switch:43", "shell:cmd", "system:shutdown"] {
            result.action.action = target.into();
            assert_eq!(accepts(&result, &result.action, true), Some(false));
        }
        result.action = switch.clone();
        result.origin = LauncherResultOrigin::Provider("task_manager".into());
        assert_eq!(accepts(&result, &switch, true), Some(false));
        result.origin = LauncherResultOrigin::Saved;
        for action in [switch, task] {
            result.action = action.clone();
            assert_eq!(accepts(&result, &action, true), None);
            assert!(!primary_allowed(&result, &action, false, &[]));
        }
    }

    #[test]
    fn window_sheet_execute_cannot_fall_back_to_generic_primary() {
        for command in ["window:switch:42", "window:close:42"] {
            let action = Action {
                label: "Editor".into(), desc: "Windows".into(), action: command.into(), args: None,
            };
            let result = LauncherSearchResult {
                action: action.clone(), origin: LauncherResultOrigin::Provider("windows".into()),
                display_label: None, hide_description: false,
            };
            assert!(!primary_allowed(&result, &action, false, &[]));
            assert!(!primary_allowed(&result, &action, true, &[]));
        }
    }

    #[test]
    fn todo_toggle_is_not_an_action_sheet_primary() {
        let action = Action { label: "[ ] task".into(), desc: "Todo".into(), action: "todo:done:0".into(), args: None };
        let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Omni(multi_launcher::plugins::omni_search::OmniSource::Todo), display_label: None, hide_description: false };
        assert!(!primary_allowed(&result, &action, false, &[]));
    }

    #[test]
    fn calendar_jump_is_not_an_action_sheet_primary() {
        let action = Action { label: "Meeting".into(), desc: "Calendar".into(), action: "calendar:jump:2026-09-06".into(), args: None };
        let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::CalendarJump { serial: 1, index: 0 }, display_label: None, hide_description: false };
        assert!(!primary_allowed(&result, &action, false, &[]));
    }

    #[test]
    fn sheet_timer_tick_keeps_the_same_publication_but_rejects_payload_changes() {
        let result = super::timer_search::sheet_countdown_fixture();
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("timer list".into(), vec![result.action.clone()],
            ResolvedQueryResultsLayout::new(false, 1), 1);
        let generation = results.generation;
        results.actions[0] = result.clone();
        results.actions[0].display_label = Some("Parity (00:00:19 left)".into());
        assert!(snapshot_matches(&results, generation, 0, "timer list", &result, 4, 4));
        assert!(!snapshot_matches(&results, generation, 0, "timer list", &result, 4, 5));
        results.actions[0].action.action = "timer:show:8".into();
        assert!(!snapshot_matches(&results, generation, 0, "timer list", &result, 4, 4));
    }

    #[test]
    fn receipt_rejects_changed_result_generation_payload_and_visibility() {
        let action = Action {
            label: "Hash".into(),
            desc: "fixture".into(),
            action: "hash".into(),
            args: None,
        };
        let mut results = LauncherSearchResults::default();
        let layout = ResolvedQueryResultsLayout::new(false, 1);
        results.replace_test_actions("hash".into(), vec![action.clone()], layout, 1);
        let generation = results.generation;
        let result = results.actions[0].clone();
        assert!(snapshot_matches(
            &results, generation, 0, "hash", &result, 4, 4
        ));
        assert!(!snapshot_matches(
            &results, generation, 0, "other", &result, 4, 4
        ));
        assert!(!snapshot_matches(
            &results, generation, 0, "hash", &result, 4, 5
        ));
        results.actions[0].origin = LauncherResultOrigin::Provider("forged".into());
        assert!(!snapshot_matches(
            &results, generation, 0, "hash", &result, 4, 4
        ));
        results.actions[0].origin = LauncherResultOrigin::Saved;
        results.actions[0].action.args = Some("changed".into());
        assert!(!snapshot_matches(
            &results, generation, 0, "hash", &result, 4, 4
        ));
        results.replace_test_actions("hash".into(), vec![action.clone()], layout, 1);
        assert!(!snapshot_matches(
            &results, generation, 0, "hash", &result, 4, 4
        ));
    }

    #[test]
    fn primary_execution_requires_saved_or_current_indexed_authority() {
        let action = Action {
            label: "App".into(),
            desc: "fixture".into(),
            action: r"C:\Apps\Tool.exe".into(),
            args: None,
        };
        let mut result = LauncherSearchResult {
            action: action.clone(),
            origin: LauncherResultOrigin::Saved,
            display_label: Some("app App".into()),
            hide_description: false,
        };
        assert!(primary_allowed(&result, &action, false, &[]));
        for target in [
            r"C:\Apps\Notes.txt",
            r"C:\Apps\Notes.rtf",
            r"C:\Apps\Notes.pdf",
            r"C:\Apps\Notes.docx",
            r"C:\Apps\Notes.xlsx",
            r"C:\Apps\Notes.pptx",
            "https://example.com",
            "http://example.com/path",
        ] {
            let admitted = Action {
                action: target.into(),
                ..action.clone()
            };
            result.action = admitted.clone();
            assert!(primary_allowed(&result, &admitted, false, &[]), "saved target: {target}");
            result.origin = LauncherResultOrigin::Provider("forged".into());
            assert!(!primary_allowed(&result, &admitted, false, &[]));
            result.origin = LauncherResultOrigin::Saved;
        }
        let shortcut = Action { action: r"C:\Apps\Link.lnk".into(), ..action.clone() };
        result.action = shortcut.clone();
        assert_eq!(primary_allowed(&result, &shortcut, false, &[]), cfg!(windows));
        let folder = Action { action: r"C:\Apps\Folder".into(), ..action.clone() };
        result.action = folder.clone();
        assert!(!primary_allowed(&result, &folder, false, &[]));
        assert_eq!(primary_allowed(&result, &folder, false, std::slice::from_ref(&folder)), cfg!(windows));
        result.origin = LauncherResultOrigin::Provider("forged".into());
        assert!(!primary_allowed(&result, &folder, false, std::slice::from_ref(&folder)));
        result.origin = LauncherResultOrigin::Saved;
        for target in [r"C:\Apps\Script.bat", "https://example.com/a b", "mailto:person@example.com"] {
            let unsupported = Action { action: target.into(), ..action.clone() };
            result.action = unsupported.clone();
            assert!(!primary_allowed(&result, &unsupported, false, &[]), "unsupported target: {target}");
        }
        let mut args = shortcut.clone();
        args.args = Some("--arg".into());
        result.action = args.clone();
        assert!(!primary_allowed(&result, &args, false, &[]));
        result.action = action.clone();
        result.origin = LauncherResultOrigin::Provider("forged".into());
        assert!(!primary_allowed(&result, &action, false, &[]));
        result.origin = LauncherResultOrigin::CachedCommand;
        assert!(!primary_allowed(&result, &action, false, &[]));
        let indexed_action = Action {
            label: "Tool.exe".into(),
            desc: r"\\?\C:\Apps\Tool.exe".into(),
            action: r"\\?\C:\Apps\Tool.exe".into(),
            args: None,
        };
        result.action = indexed_action.clone();
        result.origin = LauncherResultOrigin::Indexed {
            generation: 8,
            index: 0,
        };
        let identity = super::super::indexed_applications::Identity {
            generation: 8,
            roots: vec![std::path::PathBuf::from(r"C:\Apps")],
            raw_actions: std::sync::Arc::new(Vec::new()),
            authority: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        };
        #[cfg(windows)]
        assert!(super::super::indexed_applications::row_matches(&indexed_action, &identity.roots));
        let current = super::super::indexed_applications::admitted_result(
            &result,
            Some(&identity),
            std::slice::from_ref(&indexed_action),
        )
        .is_some();
        assert!(primary_allowed(&result, &indexed_action, current, &[]));
        assert!(!primary_allowed(&result, &indexed_action, false, &[]));
        result.origin = LauncherResultOrigin::Indexed {
            generation: 9,
            index: 0,
        };
        assert!(
            super::super::indexed_applications::admitted_result(
                &result,
                Some(&identity),
                std::slice::from_ref(&indexed_action),
            )
            .is_none()
        );
        let mut changed = indexed_action.clone();
        changed.args = Some("changed".into());
        assert!(!primary_allowed(&result, &changed, true, &[]));
        let installed = Action {
            label: "Hash".into(),
            desc: "".into(),
            action: "hash:open".into(),
            args: None,
        };
        result.action = installed.clone();
        result.origin = LauncherResultOrigin::CachedCommand;
        assert!(primary_allowed(&result, &installed, false, &[]));
    }

    #[test]
    fn favorite_sheet_rechecks_membership_and_store_before_deferred_execution() {
        use std::collections::{HashMap, HashSet};
        let enabled = HashSet::from(["favorites".to_owned()]);
        let search = HashMap::from([("favorites".to_owned(), vec!["search".to_owned()])]);
        let current = super::favorite_receipt_current;
        assert!(current(3, 3, true, None, None));
        assert!(current(3, 3, true, Some(&enabled), Some(&search)));
        assert!(!current(3, 4, true, Some(&enabled), Some(&search)));
        assert!(!current(3, 3, false, Some(&enabled), Some(&search)));
        assert!(!current(3, 3, true, Some(&HashSet::new()), Some(&search)));
        let disabled = HashMap::from([("favorites".to_owned(), vec![])]);
        assert!(!current(3, 3, true, Some(&enabled), Some(&disabled)));
    }

    #[test]
    fn favorite_query_requires_a_store_receipt_only_for_saved_provider_rows() {
        let mut result = LauncherSearchResult {
            action: Action {
                label: "Fixture".into(), desc: "Fav".into(), action: "query:timer".into(), args: None,
            },
            origin: LauncherResultOrigin::Provider("favorites".into()),
            display_label: None, hide_description: false,
        };
        assert!(super::favorite_launch(&result));
        assert!(primary_allowed(&result, &result.action, false, &[]));
        result.action.action = "queryexec:timer".into();
        assert!(!super::favorite_launch(&result));
        result.action.action = "query:timer".into();
        result.origin = LauncherResultOrigin::Saved;
        assert!(!super::favorite_launch(&result));
    }

    #[cfg(windows)]
    #[test]
    fn favorite_sheet_executes_only_exact_launchable_provider_rows() {
        use multi_launcher::universal_actions::{
            ActionResolutionContext, ActionSurface, ActionTargetResolver,
            ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry,
        };
        use std::collections::HashMap;

        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ActionSheet, "fav list");
        for target in [r"C:\Apps\Editor.exe", r"C:\Docs\Report.txt", r"C:\Docs", "https://example.test"] {
            let action = Action {
                label: "Fixture".into(), desc: "Fav".into(), action: target.into(), args: None,
            };
            let mut result = LauncherSearchResult {
                action: action.clone(), origin: LauncherResultOrigin::Provider("favorites".into()),
                display_label: None, hide_description: false,
            };
            let resolved = ActionTargetResolver.resolve(&action, &resolver);
            let choices = UniversalActionRegistry.resolve(&resolved, &context);
            assert!(choices.iter().any(|choice| {
                choice.is_available()
                    && choice.effective_presentation(ActionSurface::ActionSheet).visible
                    && matches!(&choice.operation, UniversalActionOperation::InvokePrimary(candidate)
                        if primary_allowed(&result, candidate, false, &[]))
            }), "{target}");
            let mut changed = action.clone();
            changed.label.push('!');
            assert!(!primary_allowed(&result, &changed, false, &[]));
            result.origin = LauncherResultOrigin::Provider("other".into());
            assert!(!primary_allowed(&result, &action, false, &[]));
            result.origin = LauncherResultOrigin::Provider("favorites".into());
            result.action.desc.clear();
            assert!(!primary_allowed(&result, &result.action, false, &[]));
        }
    }

    #[test]
    fn saved_associations_resolve_stock_execute_in_action_sheet() {
        use multi_launcher::universal_actions::{ActionResolutionContext, ActionSurface, ActionTargetResolver, ActionTargetResolverContext, UniversalActionOperation, UniversalActionRegistry};
        use std::collections::HashMap;

        for target in [r"C:\Apps\Link.lnk", r"C:\Apps\Notes.txt", "https://example.com", r"C:\Apps\Folder"] {
            let action = Action { label: "Saved".into(), desc: "fixture".into(), action: target.into(), args: None };
            let saved = vec![action.clone()];
            let folders = HashMap::new();
            let bookmarks = HashMap::new();
            let resolver = ActionTargetResolverContext::new(&folders, &bookmarks, &saved);
            let resolved = ActionTargetResolver.resolve(&action, &resolver);
            let context = ActionResolutionContext::new(ActionSurface::ActionSheet, "Saved");
            let execute = UniversalActionRegistry.resolve(&resolved, &context).into_iter().find(|choice| {
                matches!(&choice.operation, UniversalActionOperation::InvokePrimary(candidate) if candidate == &action)
                    && choice.is_available()
                    && choice.effective_presentation(ActionSurface::ActionSheet).visible
            }).expect("stock registry must expose Execute");
            let result = LauncherSearchResult { action: action.clone(), origin: LauncherResultOrigin::Saved, display_label: None, hide_description: false };
            let verified = if target.ends_with("Folder") { saved.as_slice() } else { &[] };
            let admitted = match &execute.operation {
                UniversalActionOperation::InvokePrimary(candidate) => primary_allowed(&result, candidate, false, verified),
                _ => false,
            };
            let expected = !target.ends_with(".lnk") && !target.ends_with("Folder") || cfg!(windows);
            assert_eq!(admitted, expected, "{target}");
        }
    }

    #[test]
    fn action_sheet_keeps_navigation_and_yields_tab_and_nested_escape() {
        for key in ["escape", "up", "down", "enter"] {
            assert!(sheet_key_owned(key, false, false, true));
        }
        assert!(!sheet_key_owned("tab", false, false, true));
        assert!(!sheet_key_owned("escape", false, true, true));
        // After Tab reaches an action or Close, Enter belongs to that button.
        assert!(!sheet_key_owned("enter", false, false, false));
        assert!(sheet_key_owned("enter", true, false, false));
        assert!(sheet_key_owned("enter", false, false, true));
    }
}
