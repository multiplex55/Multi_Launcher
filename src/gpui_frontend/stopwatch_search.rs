//! Search projections for the stock Stopwatch provider.
//!
//! The stopwatch plugin remains the source of query syntax and action labels.
//! This adapter adds the live watch identity needed to reject stale Search rows.

use super::{LauncherResultOrigin, LauncherSearchResult, RootWindow, current_foreground_identity, search_providers};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Window};
use multi_launcher::{
    actions::Action,
    commands::{ActivationSource, Command, TimerCommand, parse_action},
    plugin::Plugin,
    plugins::stopwatch::{STOPWATCHES, StopwatchEntry},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct WatchIdentity {
    pub id: u64,
    pub generation: u64,
    pub paused: bool,
}

impl From<&StopwatchEntry> for WatchIdentity {
    fn from(watch: &StopwatchEntry) -> Self {
        Self {
            id: watch.id,
            generation: watch.generation,
            paused: watch.paused,
        }
    }
}

/// Capture one coherent read of watch identity and pause state.
pub(super) fn current_watches() -> Option<Vec<WatchIdentity>> {
    let watches = STOPWATCHES.lock().ok()?;
    let mut snapshot = watches
        .values()
        .map(WatchIdentity::from)
        .collect::<Vec<_>>();
    snapshot.sort_unstable_by_key(|watch| watch.id);
    Some(snapshot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Operation {
    Start,
    Show,
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    operation: Operation,
    id: Option<u64>,
    name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Start(String),
    Watch { operation: Operation, id: u64 },
}

/// A routed stock action and the exact stopwatch state that produced its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchRow {
    pub action: Action,
    pub watch: Option<WatchIdentity>,
    key: RowKey,
}

impl SearchRow {
    pub(super) fn command(&self) -> Option<TimerCommand> {
        let Command::Timer(command) = parse_action(&self.action).ok()? else {
            return None;
        };
        operation(&self.action).map(|_| command)
    }

    fn same_target(&self, other: &Self) -> bool {
        self.key == other.key
            && self.watch == other.watch
            && self.action.action == other.action.action
            && self.action.desc == other.action.desc
            && self.action.args == other.action.args
    }

    fn gesture_operation(&self, command: &TimerCommand) -> Option<GestureOperation> {
        if self.action.args.is_some() || self.command().as_ref() != Some(command) { return None; }
        let (operation, id) = operation(&self.action)?;
        match (operation, id, self.watch, command) {
            (Operation::Start, None, None, TimerCommand::StopwatchStart(name)) => Some(GestureOperation::Start(name.clone())),
            (Operation::Show, Some(id), Some(watch), TimerCommand::StopwatchShow(_)) if watch.id == id => Some(GestureOperation::Show(watch)),
            (Operation::Pause, Some(id), Some(watch), TimerCommand::StopwatchPause(_)) if watch.id == id && !watch.paused => Some(GestureOperation::Pause(watch)),
            (Operation::Resume, Some(id), Some(watch), TimerCommand::StopwatchResume(_)) if watch.id == id && watch.paused => Some(GestureOperation::Resume(watch)),
            (Operation::Stop, Some(id), Some(watch), TimerCommand::StopwatchStop(_)) if watch.id == id => Some(GestureOperation::Stop(watch)),
            _ => None,
        }
    }
}

/// The Show row and exact watch state retained while its action sheet is open.
#[derive(Clone)]
pub(super) struct SheetTarget {
    pub(super) watch: WatchIdentity,
    pub(super) entry: SearchRow,
}

impl SheetTarget {
    pub(super) fn membership_current(&self, root: &RootWindow) -> bool {
        !root.plugin_membership_uncertain
            && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "stopwatch")
            && enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
    }

    /// Only an elapsed-time label may differ from the captured Show row.
    pub(super) fn matches_result(&self, result: &LauncherSearchResult) -> bool {
        let LauncherResultOrigin::StopwatchSearch(entry) = &result.origin else { return false; };
        result.action == entry.action && entry.action.desc == "Stopwatch" && entry.action.args.is_none()
            && entry.command() == Some(TimerCommand::StopwatchShow(self.watch.id))
            && self.entry.same_target(entry)
            && same_show_label(&self.entry.action.label, &entry.action.label, self.watch)
    }

    pub(super) fn capture(
        root: &RootWindow, result: &LauncherSearchResult, query: &str,
        generation: u64, index: usize, cx: &App,
    ) -> Option<Self> {
        let LauncherResultOrigin::StopwatchSearch(entry) = &result.origin else { return None; };
        let watch = entry.watch?;
        if entry.action != result.action || entry.action.desc != "Stopwatch" || entry.action.args.is_some()
            || entry.command() != Some(TimerCommand::StopwatchShow(watch.id))
        {
            return None;
        }
        let target = Self { watch, entry: entry.clone() };
        target.current(root, query, generation, index, cx).then_some(target)
    }

    pub(super) fn current(
        &self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App,
    ) -> bool {
        let Some(result) = root.launcher_results.resolve_result(generation, index, query) else { return false; };
        let LauncherResultOrigin::StopwatchSearch(entry) = &result.origin else { return false; };
        self.membership_current(root)
            && self.entry.watch == Some(self.watch)
            && self.entry.command() == Some(TimerCommand::StopwatchShow(self.watch.id))
            && self.matches_result(&result)
            && root.query.read(cx).value().as_str() == query
            && matches!(root.live_stopwatch_search_rows(query), Some(live) if {
                let mut matches = live.iter().filter(|candidate| candidate.same_target(entry));
                matches.next().is_some_and(|candidate| {
                    same_show_label(&entry.action.label, &candidate.action.label, self.watch)
                }) && matches.next().is_none()
            })
            && Self::watch_current(self.watch)
    }

    pub(super) fn watch_current(watch: WatchIdentity) -> bool {
        current_watches().is_some_and(|watches| watch_in_snapshot(&watches, watch))
    }

    /// Bind the displayed elapsed value to the same locked watch occurrence.
    pub(super) fn copy_time(
        &self, clipboard: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
        current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool,
    ) -> anyhow::Result<String> {
        let watches = STOPWATCHES.lock().map_err(|_| anyhow::anyhow!("Stopwatch unavailable"))?;
        copy_time_from(&watches, self.watch, clipboard, current, claim)
    }
}

fn clock_text(text: &str) -> bool {
    let mut parts = text.split(':');
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (Some(hours), Some(minutes), Some(seconds), None) =
        (parts.next(), parts.next(), parts.next(), parts.next()) else { return false; };
    let (seconds, fraction) = seconds.split_once('.').map_or((seconds, None), |(s, f)| (s, Some(f)));
    hours.len() >= 2 && digits(hours) && minutes.len() == 2 && digits(minutes)
        && seconds.len() == 2 && digits(seconds) && fraction.is_none_or(digits)
}

// The stock Show labels contain either the watch name or an explicit ID
// followed by the elapsed clock. Preserve the non-clock portion verbatim.
fn show_label_subject(label: &str, watch: WatchIdentity) -> Option<(bool, &str)> {
    if let Some(inner) = label.strip_suffix(')')
        && let Some((name, time)) = inner.rsplit_once(" (")
    {
        let time = if watch.paused { time.strip_suffix(", paused")? } else { time };
        return clock_text(time).then_some((false, name));
    }
    let (prefix, time) = label.rsplit_once(": ")?;
    (prefix == format!("Stopwatch {}", watch.id) && clock_text(time)).then_some((true, prefix))
}

fn same_show_label(left: &str, right: &str, watch: WatchIdentity) -> bool {
    left == right || show_label_subject(left, watch).is_some_and(|subject| {
        show_label_subject(right, watch) == Some(subject)
    })
}

#[cfg(test)]
pub(super) fn sheet_test_target() -> SheetTarget {
    let watch = WatchIdentity { id: 7, generation: 3, paused: false };
    let action = Action {
        label: "Fixture".into(), desc: "Stopwatch".into(), action: "stopwatch:show:7".into(), args: None,
    };
    let entry = project("sw show", &[action], &[watch]).remove(0);
    SheetTarget { watch, entry }
}

fn watch_in_snapshot(watches: &[WatchIdentity], watch: WatchIdentity) -> bool {
    watches.iter().filter(|item| item.id == watch.id).copied().eq(std::iter::once(watch))
}

fn copy_time_from(
    watches: &HashMap<u64, StopwatchEntry>, expected: WatchIdentity,
    clipboard: &dyn multi_launcher::clipboard_modify::clipboard::ClipboardBackend,
    current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool,
) -> anyhow::Result<String> {
    let watch = watches.get(&expected.id).filter(|watch| WatchIdentity::from(*watch) == expected)
        .ok_or_else(|| anyhow::anyhow!("Stopwatch changed; choose the current result again."))?;
    let elapsed = if watch.paused { watch.elapsed } else {
        watch.elapsed + std::time::Instant::now().saturating_duration_since(watch.start)
    };
    let text = multi_launcher::plugins::stopwatch::format_duration(elapsed);
    let acquired = || current() && claim() && current();
    let written = clipboard.write_text_acquired_if(&text, &acquired).map_err(anyhow::Error::new)?;
    anyhow::ensure!(written, "Stopwatch copy was superseded.");
    Ok(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GestureOperation {
    Start(String),
    Show(WatchIdentity),
    Pause(WatchIdentity),
    Resume(WatchIdentity),
    Stop(WatchIdentity),
}

pub(super) fn gesture_ui_ready(active: bool, query_focused: bool, dialog: bool, prompt: bool, menu: bool) -> bool {
    active && query_focused && !dialog && !prompt && !menu
}

/// Keep the store lock, state check, and one-shot claim at the stopwatch owner.
pub(super) fn execute_gesture(
    entry: &SearchRow, command: &TimerCommand, current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool,
) -> anyhow::Result<()> {
    execute_gesture_with(entry, command, current, |operation| {
    use multi_launcher::plugins::stopwatch::{self, DashboardStopwatchAction, StopwatchMutation};
    match operation {
        GestureOperation::Start(name) => stopwatch::start_stopwatch_if(&name, current, claim),
        GestureOperation::Show(watch) => {
            anyhow::ensure!(stopwatch::confirm_stopwatch_if(watch.id, watch.generation, watch.paused, current, claim), "Stopwatch changed");
            Ok(())
        }
        op => {
            let (watch, action) = match op {
                GestureOperation::Pause(watch) => (watch, DashboardStopwatchAction::Pause),
                GestureOperation::Resume(watch) => (watch, DashboardStopwatchAction::Resume),
                GestureOperation::Stop(watch) => (watch, DashboardStopwatchAction::Stop),
                _ => anyhow::bail!("Invalid Stopwatch gesture"),
            };
            anyhow::ensure!(stopwatch::checked_stopwatch_action_if(watch.id, watch.generation, watch.paused, action, current, claim)
                == StopwatchMutation::Updated, "Stopwatch changed");
            Ok(())
        }
    }
    })
}

fn execute_gesture_with(
    entry: &SearchRow, command: &TimerCommand, current: &dyn Fn() -> bool,
    apply: impl FnOnce(GestureOperation) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let operation = entry.gesture_operation(command).ok_or_else(|| anyhow::anyhow!("Invalid Stopwatch gesture"))?;
    anyhow::ensure!(current(), "Stopwatch request changed");
    apply(operation)
}

/// Isolated Designer snapshot. Elapsed labels may advance while identities stay current.
pub(super) struct DesignerProjection {
    query: String,
    watches: Vec<WatchIdentity>,
    rows: Vec<SearchRow>,
    plugins: Option<HashSet<String>>,
    caps: Option<HashMap<String, Vec<String>>>,
}

impl DesignerProjection {
    pub(super) fn applies(query: &str) -> bool { request(query).is_some() }

    pub(super) fn capture(root: &RootWindow, query: &str) -> Result<Self, String> {
        if !Self::applies(query) || !enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
            || root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "stopwatch") {
            return Err("Stopwatch search is unavailable.".into());
        }
        let watches = current_watches().ok_or("Stopwatch source is busy.")?;
        let rows = routed_stock_rows(query, &root.search_catalog.providers.stopwatch, &watches,
            root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref());
        let projection = Self { query: query.into(), watches, rows, plugins: root.enabled_plugins.clone(), caps: root.enabled_capabilities.clone() };
        if !projection.current() { return Err("Stopwatch source changed.".into()); }
        Ok(projection)
    }

    pub(super) fn current(&self) -> bool {
        current_watches().is_some_and(|watches| watches == self.watches)
    }

    pub(super) fn root_current(&self, root: &RootWindow, query: &str) -> bool {
        self.query == query && self.plugins == root.enabled_plugins && self.caps == root.enabled_capabilities
            && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "stopwatch") && self.current()
    }

    pub(super) fn rows(&self) -> Vec<Action> { self.rows.iter().map(|row| row.action.clone()).collect() }

    pub(super) fn select(&self, row: &LauncherSearchResult) -> Option<SearchRow> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "stopwatch") { return None; }
        let mut matches = self.rows.iter().filter(|entry| entry.action == row.action);
        let first = matches.next()?.clone();
        matches.next().is_none().then_some(first)
    }
}

/// A pending one-shot refresh for the exact currently running Show rows.
#[derive(Default)]
pub(super) struct Refresh {
    serial: u64,
    pending: Option<(u64, String, Vec<WatchIdentity>)>,
}

impl Refresh {
    pub(super) fn arm(&mut self, query: &str, running: &[WatchIdentity]) -> Option<u64> {
        if running.is_empty() {
            self.cancel();
            return None;
        }
        let running = running.to_vec();
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, current_query, current)| {
                current_query == query && current == &running
            })
        {
            return None;
        }
        self.serial = self.serial.wrapping_add(1).max(1);
        let serial = self.serial;
        self.pending = Some((serial, query.to_owned(), running));
        Some(serial)
    }

    pub(super) fn is_current(&self, serial: u64, query: &str, running: &[WatchIdentity]) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(current, current_query, watches)| {
                *current == serial && current_query == query && watches == running
            })
    }

    pub(super) fn settle(&mut self, serial: u64) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(current, _, _)| *current == serial)
        {
            self.pending = None;
        }
    }

    pub(super) fn cancel(&mut self) {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.pending = None;
    }
}

/// Revalidate a resolved result by stable watch ID and state, not its changing
/// elapsed-time label. The caller still checks query text and result generation.
pub(super) fn selection_is_current(
    entry: &SearchRow,
    selected: &SearchRow,
    live: &[SearchRow],
) -> bool {
    entry.same_target(selected) && live.iter().any(|candidate| candidate.same_target(entry))
}

/// Preserve a selected Stopwatch row only across elapsed-label-only refreshes.
/// The old generation and resolved result bind the selection to what the user
/// saw; its target then carries the stable operation and watch identity forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RefreshSelection {
    pub(super) query: String,
    pub(super) generation: u64,
    row: SearchRow,
}

fn same_targets(left: &[SearchRow], right: &[SearchRow]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|row| right.iter().any(|candidate| candidate.same_target(row)))
}

pub(super) fn clock_only_refresh(previous: &[SearchRow], live: &[SearchRow]) -> bool {
    same_targets(previous, live)
        && previous.iter().any(|row| {
            live.iter()
                .find(|candidate| candidate.same_target(row))
                .is_some_and(|candidate| candidate.action.label != row.action.label)
        })
}

pub(super) fn capture_refresh_selection(
    query: &str,
    generation: u64,
    resolved_generation: u64,
    selected: &SearchRow,
    previous: &[SearchRow],
    live: &[SearchRow],
    admitted: bool,
) -> Option<RefreshSelection> {
    (generation == resolved_generation
        && admitted
        && clock_only_refresh(previous, live)
        && selection_is_current(selected, selected, previous)
        && selection_is_current(selected, selected, live))
    .then(|| RefreshSelection {
        query: query.to_owned(),
        generation,
        row: selected.clone(),
    })
}

pub(super) fn restored_selection_index(
    selection: &RefreshSelection,
    query: &str,
    generation: u64,
    rows: &[SearchRow],
    live: &[SearchRow],
    admitted: bool,
) -> Option<usize> {
    if selection.query != query
        || selection.generation == generation
        || !admitted
        || !selection_is_current(&selection.row, &selection.row, live)
    {
        return None;
    }
    let mut matching = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.same_target(&selection.row));
    let index = matching.next()?.0;
    matching.next().is_none().then_some(index)
}

pub(super) fn stopwatch_search_entry_for_origin(
    origin: &LauncherResultOrigin,
    action: &Action,
    entries: &HashMap<String, SearchRow>,
) -> Option<SearchRow> {
    if !matches!(origin, LauncherResultOrigin::Provider(provider) if provider == "stopwatch") {
        return None;
    }
    entries
        .get(&action.action)
        .filter(|entry| entry.action == *action)
        .cloned()
}

struct StopwatchRows<'a>(&'a [Action]);

impl Plugin for StopwatchRows<'_> {
    fn name(&self) -> &str {
        "stopwatch"
    }

    fn description(&self) -> &str {
        "Simple stopwatches (prefix: `sw`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn query_prefixes(&self) -> &[&str] {
        &["sw"]
    }

    fn search(&self, _query: &str) -> Vec<Action> {
        self.0.to_vec()
    }
}

fn operation(action: &Action) -> Option<(Operation, Option<u64>)> {
    let Ok(Command::Timer(command)) = parse_action(action) else {
        return None;
    };
    Some(match command {
        TimerCommand::StopwatchStart(_) => (Operation::Start, None),
        TimerCommand::StopwatchShow(id) => (Operation::Show, Some(id)),
        TimerCommand::StopwatchPause(id) => (Operation::Pause, Some(id)),
        TimerCommand::StopwatchResume(id) => (Operation::Resume, Some(id)),
        TimerCommand::StopwatchStop(id) => (Operation::Stop, Some(id)),
        _ => return None,
    })
}

fn request(query: &str) -> Option<Request> {
    let (query, _) = multi_launcher::common::query::split_action_filters(query);
    let rest = multi_launcher::common::strip_prefix_ci(query.trim(), "sw")?.trim();
    if rest.is_empty() || multi_launcher::common::strip_prefix_ci(rest, "list").is_some() {
        return Some(Request {
            operation: Operation::Show,
            id: None,
            name: None,
        });
    }
    if let Some(name) = multi_launcher::common::strip_prefix_ci(rest, "start") {
        return Some(Request {
            operation: Operation::Start,
            id: None,
            name: Some(name.trim().to_owned()),
        });
    }
    for (prefix, operation) in [
        ("show", Operation::Show),
        ("pause", Operation::Pause),
        ("resume", Operation::Resume),
        ("stop", Operation::Stop),
    ] {
        if let Some(tail) = multi_launcher::common::strip_prefix_ci(rest, prefix) {
            let tail = tail.trim();
            let id = if tail.is_empty() {
                None
            } else {
                Some(tail.parse::<u64>().ok()?)
            };
            return Some(Request {
                operation,
                id,
                name: None,
            });
        }
    }
    None
}

pub(super) fn typed_action_matches(query: &str, action: &Action) -> bool {
    let Some(request) = request(query) else {
        return false;
    };
    operation(action).is_some_and(|(operation, id)| {
        let name_matches = request.name.as_deref().is_none_or(|expected| {
            matches!(parse_action(action), Ok(Command::Timer(TimerCommand::StopwatchStart(name))) if name == expected)
        });
        request.operation == operation
            && request.id.is_none_or(|requested| id == Some(requested))
            && name_matches
    })
}

pub(super) fn restart_blocked(watches: &[WatchIdentity]) -> bool {
    !watches.is_empty()
}

pub(super) fn active_restart_blocker() -> Result<(), String> {
    let watches = current_watches().ok_or_else(|| {
        "Stopwatch state could not be checked. Stop active Stopwatches before restarting Multi Launcher.".to_owned()
    })?;
    if restart_blocked(&watches) {
        Err("Stop all active Stopwatches before restarting or changing frontends.".to_owned())
    } else {
        Ok(())
    }
}

pub(super) fn refresh_interval() -> Option<Duration> {
    interval_for(multi_launcher::plugins::stopwatch::refresh_rate())
}

fn interval_for(seconds: f32) -> Option<Duration> {
    (seconds.is_finite() && seconds > 0.0)
        .then(|| Duration::from_secs_f32(seconds.clamp(0.05, 5.0)))
}

pub(super) fn running_show_watches(rows: &[SearchRow]) -> Vec<WatchIdentity> {
    let mut watches: Vec<WatchIdentity> = rows
        .iter()
        .filter(|row| operation(&row.action).is_some_and(|(op, _)| op == Operation::Show))
        .filter_map(|row| row.watch.filter(|watch| !watch.paused))
        .collect();
    watches.sort_unstable_by_key(|watch| watch.id);
    watches
}

pub(super) fn row_is_current(
    entry: &SearchRow,
    query: &str,
    live_watches: &[WatchIdentity],
    plugins: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let live = routed_rows(
        query,
        std::slice::from_ref(&entry.action),
        live_watches,
        plugins,
        capabilities,
    );
    live.iter().any(|candidate| candidate.same_target(entry))
}

fn project(query: &str, actions: &[Action], watches: &[WatchIdentity]) -> Vec<SearchRow> {
    let Some(request) = request(query) else {
        return Vec::new();
    };
    actions
        .iter()
        .filter_map(|action| {
            let (operation, id) = operation(action)?;
            if request.operation != operation {
                return None;
            }
            let Some(id) = id else {
                let Operation::Start = operation else {
                    return None;
                };
                let name_matches = request.name.as_deref().is_some_and(|expected| {
                    matches!(parse_action(action), Ok(Command::Timer(TimerCommand::StopwatchStart(name))) if name == expected)
                });
                if !name_matches {
                    return None;
                }
                return Some(SearchRow {
                    key: RowKey::Start(action.action.clone()),
                    action: action.clone(),
                    watch: None,
                });
            };
            if request.id.is_some_and(|requested| requested != id) {
                return None;
            }

            let watch = watches.iter().find(|watch| watch.id == id).copied();
            let explicit_numeric_mutation = matches!(
                operation,
                Operation::Pause | Operation::Resume | Operation::Stop
            ) && request.id == Some(id);
            if watch.is_none() && !explicit_numeric_mutation {
                return None;
            }
            if let Some(watch) = watch
                && !explicit_numeric_mutation
                && matches!(
                    (operation, watch.paused),
                    (Operation::Pause, true) | (Operation::Resume, false)
                )
            {
                return None;
            }

            Some(SearchRow {
                key: RowKey::Watch { operation, id },
                action: action.clone(),
                watch,
            })
        })
        .collect()
}

fn enabled(
    plugins: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    plugins.is_none_or(|plugins| plugins.contains("stopwatch"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "stopwatch")
}

fn gesture_published_row(
    results: &super::LauncherSearchResults, query: &str, row: &LauncherSearchResult, generation: u64,
    plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<SearchRow> {
    if !enabled(plugins, caps) { return None; }
    let selected = results.resolve_result(generation, 0, query)?;
    if selected != *row { return None; }
    let LauncherResultOrigin::StopwatchSearch(entry) = &selected.origin else { return None; };
    if entry.action != selected.action || !typed_action_matches(query, &entry.action)
        || entry.gesture_operation(&entry.command()?).is_none() { return None; }
    Some(entry.clone())
}

/// Route stock actions only while Stopwatch Search is admitted, then bind each
/// row to the watch snapshot that makes its operation current.
pub(super) fn routed_rows(
    query: &str,
    actions: &[Action],
    watches: &[WatchIdentity],
    plugins: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Vec<SearchRow> {
    if !enabled(plugins, capabilities) {
        return Vec::new();
    }
    let rows = project(query, actions, watches);
    let projected_actions = rows
        .iter()
        .map(|row| row.action.clone())
        .collect::<Vec<_>>();
    let provider = StopwatchRows(&projected_actions);
    let routed =
        search_providers::search_routed([&provider as &dyn Plugin], query, plugins, capabilities);
    rows.into_iter()
        .filter(|row| {
            routed.iter().any(|(_, action)| {
                action.action == row.action.action && action.args == row.action.args
            })
        })
        .collect()
}

/// Search the stock provider with the launcher's routed query and filters,
/// then bind its admitted actions to the current live watch snapshot.
pub(super) fn routed_stock_rows(
    query: &str,
    provider: &dyn Plugin,
    watches: &[WatchIdentity],
    plugins: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Vec<SearchRow> {
    let actions = search_providers::search_routed([provider], query, plugins, capabilities)
        .into_iter()
        .filter_map(|(name, action)| (name == "stopwatch").then_some(action))
        .collect::<Vec<_>>();
    routed_rows(query, &actions, watches, plugins, capabilities)
}

impl RootWindow {
    pub(super) fn apply_stopwatch_preferences(&mut self, precision: u32, refresh_rate: f32, cx: &mut Context<Self>) {
        multi_launcher::plugin::Plugin::apply_settings(
            &mut self.search_catalog.providers.stopwatch,
            &serde_json::json!({ "precision": precision, "refresh_rate": refresh_rate }),
        );
        // An outstanding timer carries the previous interval. Retire its serial
        // before republishing rows, even when the same watches are still running.
        self.stopwatch_search_refresh.cancel();
        let query = self.query.read(cx).value().to_string();
        if request(&query).is_some() {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
        cx.notify();
    }

    pub(super) fn gesture_stopwatch_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> Option<SearchRow> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "stopwatch")
            || self.query.read(cx).value().as_str() != query { return None; }
        let entry = gesture_published_row(&self.launcher_results, query, row, generation,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())?;
        if !self.stopwatch_search_selection_current(&entry, query, generation, 0, cx) { return None; }
        Some(entry)
    }

    pub(super) fn stopwatch_search_rows_for_publication(
        &self,
        query: &str,
        actions: &[Action],
    ) -> Vec<SearchRow> {
        if self
            .plugin_membership_pending
            .is_some_and(|plugin| plugin.id() == "stopwatch")
        {
            return Vec::new();
        }
        let Some(watches) = current_watches() else {
            return Vec::new();
        };
        routed_rows(
            query,
            actions,
            &watches,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        )
    }

    fn live_stopwatch_search_rows(&self, query: &str) -> Option<Vec<SearchRow>> {
        if self
            .plugin_membership_pending
            .is_some_and(|plugin| plugin.id() == "stopwatch")
        {
            return Some(Vec::new());
        }
        let watches = current_watches()?;
        Some(routed_stock_rows(
            query,
            &self.search_catalog.providers.stopwatch,
            &watches,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ))
    }

    pub(super) fn stopwatch_search_selection_current(
        &self,
        entry: &SearchRow,
        query: &str,
        generation: u64,
        index: usize,
        cx: &App,
    ) -> bool {
        if self.query.read(cx).value().as_str() != query
            || self.launcher_results.query != query
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "stopwatch")
        {
            return false;
        }
        let Some(selected) = self
            .launcher_results
            .resolve_result(generation, index, query)
        else {
            return false;
        };
        let LauncherResultOrigin::StopwatchSearch(selected_entry) = &selected.origin else {
            return false;
        };
        matches!(self.live_stopwatch_search_rows(query), Some(live)
            if selection_is_current(entry, selected_entry, &live))
    }

    pub(super) fn start_stopwatch_search_action(
        &mut self,
        entry: SearchRow,
        query: String,
        generation: u64,
        index: usize,
        input_epoch: u64,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        if !self.stopwatch_search_selection_current(&entry, &query, generation, index, cx) {
            self.launcher_search_error =
                Some("Stopwatch result changed; choose the current result again.".to_owned());
            self.refresh_launcher_results_with_viewport(query, false, cx);
            cx.notify();
            return;
        }
        let Some(command) = entry.command() else {
            return;
        };
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return;
        };
        let guard = super::external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(super::external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        self.start_stopwatch_search_run(
            entry,
            command,
            query,
            generation,
            index,
            input_epoch,
            source,
            guard,
            window,
            cx,
        );
    }

    pub(super) fn arm_stopwatch_search_refresh(
        &mut self,
        query: &str,
        rows: &[SearchRow],
        cx: &mut Context<Self>,
    ) {
        if self.query.read(cx).value().as_str() != query || self.launcher_results.query != query {
            self.stopwatch_search_refresh.cancel();
            return;
        }
        let Some(interval) = refresh_interval() else {
            self.stopwatch_search_refresh.cancel();
            return;
        };
        let running = running_show_watches(rows);
        let Some(serial) = self.stopwatch_search_refresh.arm(query, &running) else {
            return;
        };
        let query = query.to_owned();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(interval).await;
            let _ = root.update(cx, move |root, cx| {
                if !root
                    .stopwatch_search_refresh
                    .is_current(serial, &query, &running)
                {
                    return;
                }
                if root.query.read(cx).value().as_str() != query
                    || root.launcher_results.query != query
                {
                    root.stopwatch_search_refresh.settle(serial);
                    return;
                }
                let Some(live) = root.live_stopwatch_search_rows(&query) else {
                    root.stopwatch_search_refresh.settle(serial);
                    return;
                };
                let live_running = running_show_watches(&live);
                let published = root
                    .launcher_results
                    .actions
                    .iter()
                    .filter_map(|result| match &result.origin {
                        LauncherResultOrigin::StopwatchSearch(entry) => Some(entry.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let clock_only = clock_only_refresh(&published, &live);
                let labels_or_rows_changed = !same_targets(&published, &live) || clock_only;
                let preserve = if clock_only
                    && root.query.read(cx).value().as_str() == query
                    && root.launcher_results.query == query
                    && root.plugin_membership_pending.is_none()
                    && enabled(
                        root.enabled_plugins.as_ref(),
                        root.enabled_capabilities.as_ref(),
                    ) {
                    root.launcher_results.selected.and_then(|index| {
                        let generation = root.launcher_results.generation;
                        let result = root
                            .launcher_results
                            .resolve_result(generation, index, &query)?;
                        let LauncherResultOrigin::StopwatchSearch(selected) = result.origin else {
                            return None;
                        };
                        capture_refresh_selection(
                            &query, generation, generation, &selected, &published, &live, true,
                        )
                    })
                } else {
                    None
                };
                root.stopwatch_search_refresh.settle(serial);
                if live_running != running || labels_or_rows_changed {
                    root.refresh_launcher_results_with_viewport(query.clone(), false, cx);
                    if let Some(preserve) = preserve
                        && root.query.read(cx).value().as_str() == query
                        && root.launcher_results.query == query
                        && root.plugin_membership_pending.is_none()
                        && enabled(
                            root.enabled_plugins.as_ref(),
                            root.enabled_capabilities.as_ref(),
                        )
                        && let Some(live) = root.live_stopwatch_search_rows(&query)
                    {
                        let refreshed_with_indices = root
                            .launcher_results
                            .actions
                            .iter()
                            .enumerate()
                            .filter_map(|(index, result)| match &result.origin {
                                LauncherResultOrigin::StopwatchSearch(entry) => {
                                    Some((index, entry.clone()))
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        let refreshed = refreshed_with_indices
                            .iter()
                            .map(|(_, entry)| entry.clone())
                            .collect::<Vec<_>>();
                        if let Some(row_index) = restored_selection_index(
                            &preserve,
                            &query,
                            root.launcher_results.generation,
                            &refreshed,
                            &live,
                            true,
                        ) && let Some((result_index, _)) = refreshed_with_indices.get(row_index)
                        {
                            root.launcher_results.selected = Some(*result_index);
                            cx.notify();
                        }
                    }
                } else {
                    root.arm_stopwatch_search_refresh(&query, &live, cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SearchRow, WatchIdentity, project, routed_rows, row_is_current, running_show_watches,
        selection_is_current,
    };
    use multi_launcher::actions::Action;
    use std::{
        collections::{HashMap, HashSet},
        time::Duration,
    };

    #[test]
    fn sheet_watch_copy_rejects_stale_and_claims_only_at_the_writer() {
        use super::{copy_time_from, watch_in_snapshot, StopwatchEntry};
        use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
        use std::sync::Mutex;

        #[derive(Default)]
        struct Clipboard(Mutex<Vec<String>>);
        impl ClipboardBackend for Clipboard {
            fn read_text(&self) -> Result<String, ClipboardError> { Ok(String::new()) }
            fn write_text(&self, _: &str) -> Result<(), ClipboardError> { panic!("unguarded write") }
            fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                if !current() { return Ok(false); }
                self.0.lock().unwrap().push(text.into());
                Ok(true)
            }
        }
        let entry = StopwatchEntry {
            id: 9, generation: 3, paused: true, label: "Fixture".into(),
            start: std::time::Instant::now(), elapsed: Duration::from_secs(12),
        };
        let expected = WatchIdentity::from(&entry);
        let stale = WatchIdentity { generation: 2, ..expected };
        assert!(watch_in_snapshot(&[expected], expected));
        assert!(!watch_in_snapshot(&[expected], stale));
        assert!(!watch_in_snapshot(&[expected, expected], expected));
        let watches = HashMap::from([(entry.id, entry)]);
        let clipboard = Clipboard::default();
        let claims = std::cell::Cell::new(0);
        let claim = || { claims.set(claims.get() + 1); true };
        assert!(copy_time_from(&watches, stale, &clipboard, &|| true, &claim).is_err());
        assert!(copy_time_from(&watches, expected, &clipboard, &|| false, &claim).is_err());
        assert_eq!(claims.get(), 0);
        assert!(clipboard.0.lock().unwrap().is_empty());
        let text = copy_time_from(&watches, expected, &clipboard, &|| true, &claim).unwrap();
        assert_eq!(claims.get(), 1);
        assert_eq!(*clipboard.0.lock().unwrap(), [text]);
    }

    fn action(label: &str, command: &str) -> Action {
        Action {
            label: label.into(),
            desc: "Stopwatch".into(),
            action: command.into(),
            args: None,
        }
    }

    fn watch(id: u64, generation: u64, paused: bool) -> WatchIdentity {
        WatchIdentity {
            id,
            generation,
            paused,
        }
    }

    #[test]
    fn sheet_watch_rebind_accepts_only_elapsed_label_changes() {
        use super::{LauncherResultOrigin, LauncherSearchResult, SheetTarget};
        let original = watch(7, 3, false);
        let entry = project("sw show", &[action("Sprint (00:00:05.00)", "stopwatch:show:7")], &[original]).remove(0);
        let target = SheetTarget { watch: original, entry };
        let result = |label: &str, watch: WatchIdentity| {
            let entry = project("sw show", &[action(label, "stopwatch:show:7")], &[watch]).remove(0);
            LauncherSearchResult { action: entry.action.clone(), origin: LauncherResultOrigin::StopwatchSearch(entry),
                display_label: None, hide_description: false }
        };
        assert!(target.matches_result(&result("Sprint (00:00:06.01)", original)));
        assert!(!target.matches_result(&result("Relay (00:00:06.01)", original)));
        assert!(!target.matches_result(&result("Sprint (invalid)", original)));
        assert!(!target.matches_result(&result("Sprint (00:00:06.01)", watch(7, 4, false))));
        assert!(!target.matches_result(&result("Sprint (00:00:06.01, paused)", watch(7, 3, true))));
        let mut forged = result("Sprint (00:00:06.01)", original);
        forged.action.label.push('!');
        assert!(!target.matches_result(&forged));
        assert!(super::same_show_label("Stopwatch 7: 00:00:05.00", "Stopwatch 7: 00:00:06.01", original));
        assert!(!super::same_show_label("Stopwatch 7: 00:00:05.00", "Stopwatch 8: 00:00:06.01", original));
    }

    #[test]
    fn gesture_requires_exact_first_admitted_row_and_live_watch_state() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let watches = [watch(5, 3, false), watch(6, 4, true)];
        let entry = project("sw show", &[action("Sprint (00:00:05.00)", "stopwatch:show:5")], &watches).remove(0);
        let row = LauncherSearchResult { action: entry.action.clone(), origin: LauncherResultOrigin::StopwatchSearch(entry),
            display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        results.query = "sw show".into();
        results.generation = 4;
        results.actions = vec![row.clone(), row.clone()];
        assert!(super::gesture_published_row(&results, "sw show", &row, 4, None, None).is_some());
        assert!(super::gesture_published_row(&results, "sw show", &row, 3, None, None).is_none());
        assert!(super::gesture_published_row(&results, "sw pause", &row, 4, None, None).is_none());
        let mut changed = row.clone();
        changed.action.label.push('!');
        assert!(super::gesture_published_row(&results, "sw show", &changed, 4, None, None).is_none());
        changed.origin = LauncherResultOrigin::Saved;
        results.actions[0] = changed.clone();
        assert!(super::gesture_published_row(&results, "sw show", &row, 4, None, None).is_none());
        assert!(super::gesture_published_row(&results, "sw show", &changed, 4, None, None).is_none());
        results.actions[0] = row.clone();
        let denied = HashSet::new();
        let caps = HashMap::from([("stopwatch".to_owned(), Vec::new())]);
        assert!(super::gesture_published_row(&results, "sw show", &row, 4, Some(&denied), None).is_none());
        assert!(super::gesture_published_row(&results, "sw show", &row, 4, None, Some(&caps)).is_none());

        for (query, command) in [("sw pause 6", "stopwatch:pause:6"), ("sw resume 5", "stopwatch:resume:5"),
            ("sw stop 99", "stopwatch:stop:99")] {
            let entry = project(query, &[action("fixture", command)], &watches).remove(0);
            assert!(entry.gesture_operation(&entry.command().unwrap()).is_none());
        }
    }

    #[test]
    fn gesture_stopwatch_fake_owner_checks_each_exact_state_and_one_shot() {
        use super::{GestureOperation, TimerCommand};
        use std::cell::{Cell, RefCell};
        let store = RefCell::new(HashMap::<u64, WatchIdentity>::new());
        let current = Cell::new(true);
        let run = |query: &str, label: &str, payload: &str| {
            let watches = store.borrow().values().copied().collect::<Vec<_>>();
            let entry = project(query, &[action(label, payload)], &watches).remove(0);
            let command = entry.command().unwrap();
            let claimed = Cell::new(false);
            let invoke = || super::execute_gesture_with(&entry, &command, &|| current.get(), |op| {
                let mut watches = store.borrow_mut();
                let expected = match &op { GestureOperation::Start(_) => None,
                    GestureOperation::Show(w) | GestureOperation::Pause(w) | GestureOperation::Resume(w) | GestureOperation::Stop(w) => Some(*w) };
                anyhow::ensure!(expected.is_none_or(|w| watches.get(&w.id) == Some(&w)), "stale watch");
                anyhow::ensure!(!claimed.replace(true) && current.get(), "revoked");
                match op {
                    GestureOperation::Start(_) => { watches.insert(5, watch(5, 0, false)); }
                    GestureOperation::Show(_) => {}
                    GestureOperation::Pause(mut w) => { w.paused = true; w.generation += 1; watches.insert(w.id, w); }
                    GestureOperation::Resume(mut w) => { w.paused = false; w.generation += 1; watches.insert(w.id, w); }
                    GestureOperation::Stop(w) => { watches.remove(&w.id); }
                }
                Ok(())
            });
            assert!(invoke().is_ok());
            assert!(invoke().is_err());
        };
        run("sw start Sprint", "Start stopwatch Sprint", "stopwatch:start:Sprint");
        run("sw show 5", "Sprint (00:00:01.00)", "stopwatch:show:5");
        run("sw pause 5", "Pause stopwatch 5", "stopwatch:pause:5");
        run("sw resume 5", "Resume stopwatch 5", "stopwatch:resume:5");
        run("sw stop 5", "Stop stopwatch 5", "stopwatch:stop:5");
        assert!(store.borrow().is_empty());
        let entry = project("sw start Test", &[action("Start stopwatch Test", "stopwatch:start:Test")], &[]).remove(0);
        current.set(false);
        assert!(super::execute_gesture_with(&entry, &TimerCommand::StopwatchStart("Test".into()), &|| current.get(),
            |_| panic!("revoked request reached owner")).is_err());
    }

    #[test]
    fn gesture_stopwatch_rejects_late_focus_prompt_dialog_and_menu() {
        assert!(super::gesture_ui_ready(true, true, false, false, false));
        assert!(!super::gesture_ui_ready(false, true, false, false, false));
        assert!(!super::gesture_ui_ready(true, false, false, false, false));
        assert!(!super::gesture_ui_ready(true, true, true, false, false));
        assert!(!super::gesture_ui_ready(true, true, false, true, false));
        assert!(!super::gesture_ui_ready(true, true, false, false, true));
    }

    #[test]
    fn stopwatch_projection_keeps_stock_operations_and_excludes_unsupported_actions() {
        let watches = [watch(5, 3, false), watch(6, 4, true)];
        let start = project(
            "sw start Sprint",
            &[action("Start stopwatch Sprint", "stopwatch:start:Sprint")],
            &watches,
        );
        let show = project(
            "sw list",
            &[
                action("Sprint (00:00:05.00)", "stopwatch:show:5"),
                action("Long Run (00:00:08.00, paused)", "stopwatch:show:6"),
            ],
            &watches,
        );
        let pause = project(
            "sw pause",
            &[action("Pause Sprint", "stopwatch:pause:5")],
            &watches,
        );
        let resume = project(
            "sw resume",
            &[action("Resume Long Run", "stopwatch:resume:6")],
            &watches,
        );
        let stop = project(
            "sw stop",
            &[action("Stop Sprint", "stopwatch:stop:5")],
            &watches,
        );
        let unsupported = [
            action("Lap Sprint", "stopwatch:lap:5"),
            action("Reset Sprint", "stopwatch:reset:5"),
        ];

        assert_eq!(start[0].action.action, "stopwatch:start:Sprint");
        assert!(super::typed_action_matches(
            "sw start Sprint",
            &start[0].action
        ));
        assert!(!super::typed_action_matches(
            "sw start Other",
            &start[0].action
        ));
        assert_eq!(show.len(), 2);
        assert_eq!(pause[0].action.action, "stopwatch:pause:5");
        assert_eq!(resume[0].action.action, "stopwatch:resume:6");
        assert_eq!(stop[0].action.action, "stopwatch:stop:5");
        assert!(project("sw list", &unsupported, &watches).is_empty());
        assert!(
            project(
                "sw pause 5x",
                &[action("Pause Sprint", "stopwatch:pause:5")],
                &watches,
            )
            .is_empty()
        );
    }

    #[test]
    fn live_stock_routing_strips_filters_before_search_and_keeps_exact_action_filters() {
        let plugin = multi_launcher::plugins::stopwatch::StopwatchPlugin::default();
        let start =
            super::routed_stock_rows("sw start Sprint !id:unrelated", &plugin, &[], None, None);
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].action.action, "stopwatch:start:Sprint");
        assert!(super::typed_action_matches(
            "sw start Sprint !id:unrelated",
            &start[0].action,
        ));

        let id = multi_launcher::plugins::stopwatch::start_stopwatch_named(Some(
            "filtered mutation and show".into(),
        ));
        let watches = super::current_watches().expect("Stopwatch state is available");
        let pause_query = format!("sw pause {id} !id:unrelated");
        let pause = super::routed_stock_rows(&pause_query, &plugin, &watches, None, None);
        assert_eq!(pause.len(), 1);
        assert_eq!(pause[0].action.action, format!("stopwatch:pause:{id}"));
        assert_eq!(
            pause[0].watch,
            Some(super::WatchIdentity {
                id,
                generation: 0,
                paused: false
            })
        );

        let show_query = format!("sw show {id} !id:unrelated");
        let show = super::routed_stock_rows(&show_query, &plugin, &watches, None, None);
        assert_eq!(show.len(), 1);
        assert_eq!(show[0].action.action, format!("stopwatch:show:{id}"));
        assert_eq!(
            show[0].watch,
            Some(super::WatchIdentity {
                id,
                generation: 0,
                paused: false
            })
        );

        let excluded = format!("sw pause {id} id:stopwatch:resume:{id}");
        assert!(super::routed_stock_rows(&excluded, &plugin, &watches, None, None).is_empty());
        assert_eq!(
            multi_launcher::plugins::stopwatch::try_stop_stopwatch(id),
            multi_launcher::plugins::stopwatch::StopwatchMutation::Updated,
        );
    }

    #[test]
    fn explicit_numeric_mutations_preserve_checked_missing_and_state_errors() {
        let missing = action("Pause stopwatch 42", "stopwatch:pause:42");
        let rows = project("sw pause 42", &[missing.clone()], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].watch, None);

        let already_paused = project(
            "sw pause 6",
            &[action("Pause stopwatch 6", "stopwatch:pause:6")],
            &[watch(6, 8, true)],
        );
        assert_eq!(already_paused.len(), 1);
        assert_eq!(already_paused[0].watch, Some(watch(6, 8, true)));

        assert!(project("sw pause 42x", &[missing], &[]).is_empty());
        assert!(
            project(
                "sw resume",
                &[action("Resume Run", "stopwatch:resume:5")],
                &[watch(5, 1, false)]
            )
            .is_empty()
        );
    }

    #[test]
    fn elapsed_label_refresh_keeps_identity_without_transferring_watch_authority() {
        let watches = [watch(5, 3, false), watch(6, 4, false)];
        let before = project(
            "sw list",
            &[action("Run (00:00:05.01)", "stopwatch:show:5")],
            &watches,
        );
        let refreshed = project(
            "sw list",
            &[action("Run (00:00:05.22)", "stopwatch:show:5")],
            &watches,
        );
        assert!(selection_is_current(&before[0], &refreshed[0], &refreshed));
        assert!(!selection_is_current(
            &before[0],
            &refreshed[0],
            &project(
                "sw list",
                &[action("Other (00:00:05.22)", "stopwatch:show:6")],
                &watches,
            )
        ));

        let changed_state = project(
            "sw list",
            &[action("Run (00:00:05.22, paused)", "stopwatch:show:5")],
            &[watch(5, 4, true)],
        );
        assert!(!selection_is_current(
            &before[0],
            &changed_state[0],
            &changed_state
        ));
        assert!(rows_share_key_after_refresh(&before[0], &refreshed[0]));
    }

    #[test]
    fn clock_refresh_preserves_only_the_exact_current_generation_bound_selection() {
        let previous = project(
            "sw list",
            &[
                action("Run (00:00:05.01)", "stopwatch:show:5"),
                action("Other (00:00:07.01)", "stopwatch:show:7"),
            ],
            &[watch(5, 3, false), watch(7, 2, false)],
        );
        let live = project(
            "sw list",
            &[
                action("Run (00:00:05.22)", "stopwatch:show:5"),
                action("Other (00:00:07.22)", "stopwatch:show:7"),
            ],
            &[watch(5, 3, false), watch(7, 2, false)],
        );
        assert!(super::clock_only_refresh(&previous, &live));

        let selected = &previous[1];
        let carry =
            super::capture_refresh_selection("sw list", 42, 42, selected, &previous, &live, true)
                .expect("clock-only refresh retains the exact selected row");
        let reordered = project(
            "sw list",
            &[
                action("Other (00:00:07.22)", "stopwatch:show:7"),
                action("Run (00:00:05.22)", "stopwatch:show:5"),
            ],
            &[watch(5, 3, false), watch(7, 2, false)],
        );
        assert_eq!(
            super::restored_selection_index(&carry, "sw list", 43, &reordered, &live, true),
            Some(0),
        );

        assert!(
            super::capture_refresh_selection("sw list", 42, 41, selected, &previous, &live, true,)
                .is_none()
        );
        assert!(
            super::capture_refresh_selection("sw list", 42, 42, selected, &previous, &live, false,)
                .is_none()
        );
        assert!(
            super::restored_selection_index(&carry, "sw other", 43, &reordered, &live, true)
                .is_none()
        );
        assert!(
            super::restored_selection_index(&carry, "sw list", 42, &reordered, &live, true)
                .is_none()
        );
        assert!(
            super::restored_selection_index(&carry, "sw list", 43, &reordered, &live, false)
                .is_none()
        );

        let changed_target = project(
            "sw list",
            &[action("Other (00:00:07.22, paused)", "stopwatch:show:7")],
            &[watch(7, 3, true)],
        );
        assert!(!super::clock_only_refresh(
            &[selected.clone()],
            &changed_target
        ));
        assert!(
            super::restored_selection_index(
                &carry,
                "sw list",
                43,
                &changed_target,
                &changed_target,
                true,
            )
            .is_none()
        );
    }

    #[test]
    fn stopwatch_search_origin_is_restricted_to_its_provider_row() {
        let entry = project(
            "sw start Sprint",
            &[action("Start stopwatch Sprint", "stopwatch:start:Sprint")],
            &[],
        )
        .pop()
        .unwrap();
        let entries = HashMap::from([(entry.action.action.clone(), entry.clone())]);

        assert_eq!(
            super::stopwatch_search_entry_for_origin(
                &super::LauncherResultOrigin::Provider("stopwatch".into()),
                &entry.action,
                &entries,
            ),
            Some(entry.clone()),
        );
        assert!(
            super::stopwatch_search_entry_for_origin(
                &super::LauncherResultOrigin::Saved,
                &entry.action,
                &entries,
            )
            .is_none()
        );
        assert!(
            super::stopwatch_search_entry_for_origin(
                &super::LauncherResultOrigin::Provider("favorites".into()),
                &entry.action,
                &entries,
            )
            .is_none()
        );

        let different = action("Start stopwatch Sprint", "stopwatch:start:Different");
        assert!(
            super::stopwatch_search_entry_for_origin(
                &super::LauncherResultOrigin::Provider("stopwatch".into()),
                &different,
                &entries,
            )
            .is_none()
        );
    }

    fn rows_share_key_after_refresh(left: &SearchRow, right: &SearchRow) -> bool {
        left.key == right.key && left.watch == right.watch
    }

    #[test]
    fn stopwatch_rows_obey_provider_and_search_capability_admission() {
        let query = "sw start Parity stopwatch";
        let actions = [action(
            "Start stopwatch Parity stopwatch",
            "stopwatch:start:Parity stopwatch",
        )];
        let enabled = HashSet::from(["stopwatch".to_owned()]);
        assert_eq!(
            routed_rows(query, &actions, &[], Some(&enabled), None),
            project(query, &actions, &[])
        );
        assert!(routed_rows(query, &actions, &[], Some(&HashSet::new()), None).is_empty());
        let caps = HashMap::from([("stopwatch".into(), vec!["settings_ui".into()])]);
        assert!(routed_rows(query, &actions, &[], None, Some(&caps)).is_empty());
    }

    #[test]
    fn start_row_does_not_claim_a_watch_until_the_checked_start_finishes() {
        let actions = [action("Start stopwatch Sprint", "stopwatch:start:Sprint")];
        let row = project("sw start Sprint", &actions, &[]).pop().unwrap();
        assert_eq!(row.watch, None);
        assert!(matches!(
            multi_launcher::commands::parse_action(&row.action),
            Ok(multi_launcher::commands::Command::Timer(
                multi_launcher::commands::TimerCommand::StopwatchStart(name)
            )) if name == "Sprint"
        ));
    }

    #[test]
    fn stopwatch_settings_apply_stock_precision_and_disable_or_resume_refresh() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::stopwatch::{StopwatchPlugin, format_duration};
        let mut plugin = StopwatchPlugin::default();
        let original = plugin.default_settings().unwrap();
        let elapsed = std::time::Duration::from_millis(1234);
        plugin.apply_settings(&serde_json::json!({"precision": 0, "refresh_rate": 0.0}));
        assert_eq!(format_duration(elapsed), "00:00:01");
        assert!(super::refresh_interval().is_none());
        plugin.apply_settings(&serde_json::json!({"precision": 3, "refresh_rate": 0.25}));
        assert_eq!(format_duration(elapsed), "00:00:01.234");
        assert_eq!(super::refresh_interval(), Some(std::time::Duration::from_millis(250)));
        plugin.apply_settings(&original);
    }

    #[test]
    fn stopwatch_live_refresh_is_scoped_to_running_show_rows() {
        let actions = [
            action("Run (00:00:05.01)", "stopwatch:show:5"),
            action("Paused (00:00:08.00, paused)", "stopwatch:show:6"),
        ];
        let rows = project(
            "sw list",
            &actions,
            &[watch(5, 3, false), watch(6, 4, true)],
        );
        assert_eq!(running_show_watches(&rows), vec![watch(5, 3, false)]);
        assert!(running_show_watches(&project("sw pause", &[], &[])).is_empty());
        assert!(super::interval_for(0.0).is_none());
        assert!(
            super::interval_for(0.05)
                .unwrap()
                .abs_diff(Duration::from_millis(50))
                <= Duration::from_micros(1)
        );
        assert!(super::interval_for(f32::NAN).is_none());
    }

    #[test]
    fn stopwatch_refresh_tokens_follow_query_and_exact_running_ids() {
        let mut refresh = super::Refresh::default();
        let one = [watch(5, 3, false)];
        let serial = refresh.arm("sw list", &one).unwrap();
        assert!(refresh.is_current(serial, "sw list", &one));
        assert!(refresh.arm("sw list", &one).is_none());
        assert!(!refresh.is_current(serial, "sw show", &one));
        let two = [watch(5, 3, false), watch(8, 0, false)];
        let next = refresh.arm("sw list", &two).unwrap();
        assert!(!refresh.is_current(serial, "sw list", &two));
        assert!(refresh.is_current(next, "sw list", &two));
        refresh.settle(next);
        assert!(!refresh.is_current(next, "sw list", &two));
        refresh.arm("sw list", &two);
        assert!(refresh.arm("sw list", &[]).is_none());
    }

    #[test]
    fn stopwatch_restart_is_blocked_for_running_or_paused_watches() {
        assert!(!super::restart_blocked(&[]));
        assert!(super::restart_blocked(&[watch(5, 3, false)]));
        assert!(super::restart_blocked(&[watch(6, 4, true)]));
    }

    #[test]
    fn exact_current_row_check_rejects_state_and_admission_changes() {
        let row = project(
            "sw list",
            &[action("Run (00:00:05.01)", "stopwatch:show:5")],
            &[watch(5, 3, false)],
        )[0]
        .clone();
        assert!(row_is_current(
            &row,
            "sw list",
            &[watch(5, 3, false)],
            None,
            None
        ));
        assert!(!row_is_current(
            &row,
            "sw list",
            &[watch(5, 4, true)],
            None,
            None
        ));
        let disabled = HashSet::new();
        assert!(!row_is_current(
            &row,
            "sw list",
            &[watch(5, 3, false)],
            Some(&disabled),
            None
        ));
        assert!(!row_is_current(
            &row,
            "sw pause",
            &[watch(5, 3, false)],
            None,
            None
        ));
    }

    #[test]
    fn stopwatch_real_store_snapshot_rejects_a_pause_row_after_state_changes() {
        use multi_launcher::plugins::stopwatch::{
            StopwatchMutation, start_stopwatch_named, try_pause_stopwatch, try_stop_stopwatch,
        };

        let id = start_stopwatch_named(Some("GPUI stale selection test".into()));
        let action = action(
            "Pause GPUI stale selection test",
            &format!("stopwatch:pause:{id}"),
        );
        let before = super::current_watches().expect("stopwatch snapshot is available");
        let entry = project("sw pause", &[action], &before)
            .pop()
            .expect("a running stock Stopwatch has a Pause row");
        assert!(super::row_is_current(
            &entry, "sw pause", &before, None, None
        ));

        assert_eq!(try_pause_stopwatch(id), StopwatchMutation::Updated);
        let after = super::current_watches().expect("stopwatch snapshot is available");
        assert!(!super::row_is_current(
            &entry, "sw pause", &after, None, None
        ));
        assert_eq!(try_stop_stopwatch(id), StopwatchMutation::Updated);
    }
}
