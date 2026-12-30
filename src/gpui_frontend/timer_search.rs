//! Checked Search results projected from the retained Timer session.
use super::*;
use multi_launcher::commands::TimerCommand;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::timer_session::{TimerKind, TimerRow, TimerSession};
use multi_launcher::radial::dynamic::FrozenBinding;
use multi_launcher::universal_actions::{ActionTarget, action_ids};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Pause,
    Resume,
    List,
    Cancel,
    Remove,
}

impl Operation {
    fn expected_paused(self) -> bool {
        matches!(self, Self::Resume)
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::List => "Show",
            Self::Cancel => "Cancel",
            Self::Remove => "Remove",
        }
    }

    fn command(self, id: u64) -> TimerCommand {
        match self {
            Self::Pause => TimerCommand::Pause(id),
            Self::Resume => TimerCommand::Resume(id),
            Self::List => TimerCommand::TimerDialog,
            Self::Cancel | Self::Remove => TimerCommand::Cancel(id),
        }
    }

    fn action(self, id: u64, label: &str) -> Action {
        let wire = match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::List => "show",
            Self::Cancel | Self::Remove => "cancel",
        };
        Action {
            label: format!("{} {label}", self.verb()),
            desc: "Timer".into(),
            action: format!("timer:{wire}:{id}"),
            args: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Occurrence {
    pub id: u64,
    pub generation: u64,
    pub kind: TimerKind,
    pub paused: bool,
}

impl From<&TimerRow> for Occurrence {
    fn from(row: &TimerRow) -> Self {
        Self {
            id: row.id,
            generation: row.generation,
            kind: row.kind,
            paused: row.paused,
        }
    }
}

pub(super) fn occurrence_index(rows: &[TimerRow], occurrence: Occurrence) -> Option<usize> {
    let mut matches = rows.iter().enumerate().filter(|(_, row)| row.id == occurrence.id);
    let (index, row) = matches.next()?;
    (matches.next().is_none() && Occurrence::from(row) == occurrence).then_some(index)
}

pub(super) fn current_occurrence(session: &TimerSession, occurrence: Occurrence) -> Option<usize> {
    occurrence_index(&session.try_rows()?, occurrence)
}

/// A Show result retained by an action sheet. The session and occurrence both
/// have to remain current for any secondary action.
#[derive(Clone)]
pub(super) struct SheetTarget {
    pub(super) session: Arc<TimerSession>,
    pub(super) occurrence: Occurrence,
    pub(super) entry: SearchRow,
}

impl SheetTarget {
    pub(super) fn membership_current(&self, root: &RootWindow) -> bool {
        !root.plugin_membership_uncertain
            && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "timer")
            && enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
            && root.timer_session.as_ref().is_some_and(|session| Arc::ptr_eq(session, &self.session))
    }

    /// Only a changing countdown label may differ from the captured Show row.
    pub(super) fn matches_result(&self, result: &LauncherSearchResult) -> bool {
        sheet_result_matches(&self.entry, self.occurrence, result)
    }

    // A busy session cannot prove that the visible row changed. Keep the
    // presentation until the next publication, while action admission still
    // requires the strict current() check and the owner's locked mutation.
    pub(super) fn presentation_current(&self, root: &RootWindow, query: &str) -> bool {
        if !self.membership_current(root) { return false; }
        let Some(rows) = self.session.try_rows() else { return true; };
        let Some(index) = occurrence_index(&rows, self.occurrence) else { return false; };
        project(query, std::slice::from_ref(&rows[index])).iter().any(|row| self.entry.matches_live(row))
    }

    pub(super) fn capture(
        root: &RootWindow, result: &LauncherSearchResult, query: &str,
        generation: u64, index: usize, cx: &App,
    ) -> Option<Self> {
        let LauncherResultOrigin::TimerMutation(entry) = &result.origin else { return None; };
        let (occurrence, _) = entry.show_command()?;
        let session = root.timer_session.clone()?;
        let target = Self { session, occurrence, entry: entry.clone() };
        target.current(root, query, generation, index, cx).then_some(target)
    }

    pub(super) fn current(
        &self, root: &RootWindow, query: &str, generation: u64, index: usize, cx: &App,
    ) -> bool {
        let Some(result) = root.launcher_results.resolve_result(generation, index, query) else { return false; };
        let LauncherResultOrigin::TimerMutation(entry) = &result.origin else { return false; };
        self.membership_current(root)
            && self.entry.show_command().is_some_and(|(exact, _)| exact == self.occurrence)
            && self.matches_result(&result)
            && root.timer_search_selection_current(entry, query, generation, index, cx)
            && current_occurrence(&self.session, self.occurrence).is_some()
    }
}

fn sheet_result_matches(captured: &SearchRow, occurrence: Occurrence, result: &LauncherSearchResult) -> bool {
    let LauncherResultOrigin::TimerMutation(entry) = &result.origin else { return false; };
    result.action == entry.action
        && entry.show_command().is_some_and(|(exact, _)| exact == occurrence)
        && captured.matches_live(entry)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchRow {
    pub action: Action,
    pub occurrence: Option<Occurrence>,
    operation: Operation,
    id: u64,
    timed_label: Option<String>,
}

impl SearchRow {
    pub(super) fn occurrence(&self) -> Option<Occurrence> { self.occurrence }
    pub(super) fn command(&self) -> TimerCommand {
        self.operation.command(self.id)
    }

    // The painted label is checked exactly against the published result. A
    // fresh session read can cross a second boundary before activation.
    fn matches_live(&self, live: &Self) -> bool {
        if !matches!(self.operation, Operation::Remove | Operation::List) {
            return self == live;
        }
        self.operation == live.operation && self.id == live.id
            && self.occurrence.is_some() && self.occurrence == live.occurrence
            && self.action.action == live.action.action && self.action.args == live.action.args
            && self.action.desc == live.action.desc
            && self.timed_label.is_some() && self.timed_label == live.timed_label
    }

    pub(super) fn show_command(&self) -> Option<(Occurrence, multi_launcher::commands::ExternalCommand)> {
        let exact = self.occurrence?;
        if !self.is_show() || self.id != exact.id || self.action.args.is_some() || self.action.desc != "Timer" {
            return None;
        }
        let command = multi_launcher::commands::ExternalCommand {
            target: format!("timer:show:{}", exact.id), namespace: None, args: None,
        };
        (self.action.action == command.target).then_some((exact, command))
    }

    pub(super) fn show_label(&self, results: &LauncherSearchResults, generation: u64,
        index: usize, query: &str) -> Option<String> {
        self.show_command()?;
        let selected = results.resolve_result(generation, index, query)?;
        (selected.action == self.action && selected.origin == LauncherResultOrigin::TimerMutation(self.clone()))
            .then(|| selected.label().to_owned())
    }

    pub(super) fn mutation_occurrence(&self) -> Option<Occurrence> {
        if !self.is_cancel() { return self.gesture_occurrence(); }
        let occurrence = self.occurrence?;
        (occurrence.id == self.id && self.action.desc == "Timer" && self.action.args.is_none()
            && multi_launcher::commands::parse_action(&self.action).ok() == Some(Command::Timer(self.command())))
            .then_some(occurrence)
    }

    /// Only an exact live Pause or Resume occurrence can enter the Gesture lane.
    pub(super) fn gesture_occurrence(&self) -> Option<Occurrence> {
        if !matches!(self.operation, Operation::Pause | Operation::Resume)
            || self.action.args.is_some() || self.action.desc != "Timer" { return None; }
        let occurrence = self.occurrence?;
        (occurrence.id == self.id && occurrence.paused == self.operation.expected_paused()
            && multi_launcher::commands::parse_action(&self.action).ok() == Some(Command::Timer(self.command())))
            .then_some(occurrence)
    }
}

fn gesture_published_row(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<SearchRow> {
    if !enabled(plugins, caps) { return None; }
    let selected = results.resolve_result(generation, 0, query)?;
    if selected != *row { return None; }
    let LauncherResultOrigin::TimerMutation(entry) = &selected.origin else { return None; };
    if entry.action != selected.action || entry.gesture_occurrence().is_none() { return None; }
    Some(entry.clone())
}

/// The session owns the occurrence check and the one-shot claim under its lock.
pub(super) fn execute_gesture(entry: &SearchRow, current: &dyn Fn() -> bool, claim: &dyn Fn() -> bool,
    apply: impl FnOnce(Occurrence, &dyn Fn() -> bool, &dyn Fn() -> bool) -> anyhow::Result<bool>) -> anyhow::Result<()> {
    let occurrence = entry.gesture_occurrence().ok_or_else(|| anyhow::anyhow!("Invalid Timer gesture"))?;
    anyhow::ensure!(current(), "Timer gesture was superseded.");
    anyhow::ensure!(apply(occurrence, current, claim)?, "Timer changed; choose the current result again.");
    Ok(())
}

fn search_request(raw: &str) -> Option<(Operation, Option<u64>)> {
    let (query, _) = multi_launcher::common::query::split_action_filters(raw);
    let query = query.trim();
    let strip = multi_launcher::common::strip_prefix_ci;
    if strip(query, "timer list").is_some() || strip(query, "alarm list").is_some() {
        return Some((Operation::List, None));
    }
    for (prefix, operation) in [("timer cancel", Operation::Cancel), ("timer rm", Operation::Remove)] {
        if strip(query, prefix).is_some() { return Some((operation, None)); }
    }
    let (operation, tail) = if let Some(tail) = strip(query, "timer pause") {
        (Operation::Pause, tail)
    } else {
        (Operation::Resume, strip(query, "timer resume")?)
    };
    let tail = tail.trim();
    let id = if tail.is_empty() {
        None
    } else {
        Some(tail.parse::<u64>().ok()?)
    };
    Some((operation, id))
}

pub(super) fn requires_owner(query: &str) -> bool {
    search_request(query).is_some_and(|(operation, _)| matches!(operation, Operation::Pause | Operation::Resume))
}

pub(super) fn designer_requires_owner(query: &str) -> bool { search_request(query).is_some() }

/// Identify the stock dialog/create queries without admitting TimerPlugin's
/// other commands or its foreground session mutations.
pub(super) fn bare_query(query: &str) -> bool {
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    !search_providers::TimerBare.search(&filtered).is_empty()
}

#[cfg(test)]
pub(super) fn sheet_countdown_fixture() -> LauncherSearchResult {
    let timer = TimerRow {
        id: 7, generation: 3, kind: TimerKind::Countdown, paused: false,
        label: "Parity".into(), remaining: std::time::Duration::from_secs(20), start_ts: 1,
    };
    let entry = project("timer list", &[timer]).remove(0);
    LauncherSearchResult {
        action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry),
        display_label: None, hide_description: false,
    }
}

fn project(raw: &str, rows: &[TimerRow]) -> Vec<SearchRow> {
    let Some((operation, id)) = search_request(raw) else {
        return Vec::new();
    };
    if matches!(operation, Operation::List | Operation::Cancel | Operation::Remove) {
        return rows.iter().map(|row| {
            let label = match operation {
                Operation::List => format!("{} ({} left)", row.label, multi_launcher::plugins::timer::format_duration(row.remaining)),
                Operation::Cancel => format!("Cancel {}", row.label),
                Operation::Remove => format!("Remove {} ({} left)", row.label, multi_launcher::plugins::timer::format_duration(row.remaining)),
                _ => unreachable!(),
            };
            let mut action = operation.action(row.id, &row.label);
            action.label = label;
            SearchRow { action, occurrence: Some(Occurrence::from(row)), operation, id: row.id,
                timed_label: matches!(operation, Operation::List | Operation::Remove).then(|| row.label.clone()) }
        }).collect();
    }
    let eligible = |row: &&TimerRow| row.paused == operation.expected_paused();
    if let Some(id) = id {
        let occurrence = rows
            .iter()
            .filter(eligible)
            .find(|row| row.id == id)
            .map(Occurrence::from);
        return vec![SearchRow {
            action: operation.action(id, &format!("timer {id}")),
            occurrence,
            operation,
            id,
            timed_label: None,
        }];
    }
    rows.iter()
        .filter(eligible)
        .map(|row| SearchRow {
            action: operation.action(row.id, &row.label),
            occurrence: Some(Occurrence::from(row)),
            operation,
            id: row.id,
            timed_label: None,
        })
        .collect()
}

fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|plugins| plugins.contains("timer"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "timer")
}

fn routed_rows(
    raw: &str,
    rows: &[TimerRow],
    plugins: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Vec<SearchRow> {
    if !enabled(plugins, caps) {
        return Vec::new();
    }
    let rows = project(raw, rows);
    let actions: Vec<_> = rows.iter().map(|row| row.action.clone()).collect();
    let routed = search_providers::search_routed(
        [&search_providers::TimerMutationRows(&actions) as &dyn Plugin],
        raw,
        plugins,
        caps,
    );
    rows.into_iter()
        .filter(|row| routed.iter().any(|(_, action)| action == &row.action))
        .collect()
}

fn selection_is_current(
    entry: &SearchRow,
    selected: &LauncherSearchResult,
    live: &[SearchRow],
) -> bool {
    selected.action == entry.action
        && selected.origin == LauncherResultOrigin::TimerMutation(entry.clone())
        && live.iter().filter(|row| row.id == entry.id).count() == 1
        && live.iter().any(|row| entry.matches_live(row))
}

/// A terminal, read-only projection of the exact retained Timer session.
/// Remaining time is intentionally absent from occurrence identity because it
/// changes continuously while a timer runs.
pub(super) struct RadialProjection {
    session: Arc<TimerSession>,
    query: String,
    plugins: Option<HashSet<String>>,
    caps: Option<HashMap<String, Vec<String>>>,
    rows: Vec<SearchRow>,
}

impl RadialProjection {
    pub(super) fn capture(root: &RootWindow, query: &str) -> Option<(Arc<TimerSession>, String,
        Option<HashSet<String>>, Option<HashMap<String, Vec<String>>>)> {
        if !requires_owner(query) { return None; }
        Self::capture_designer(root, query)
    }

    pub(super) fn capture_designer(root: &RootWindow, query: &str) -> Option<(Arc<TimerSession>, String,
        Option<HashSet<String>>, Option<HashMap<String, Vec<String>>>)> {
        if !designer_requires_owner(query) || !enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
            || root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "timer") {
            return None;
        }
        Some((root.timer_session.clone()?, query.into(), root.enabled_plugins.clone(), root.enabled_capabilities.clone()))
    }

    pub(super) fn project(session: Arc<TimerSession>, query: String, plugins: Option<HashSet<String>>,
        caps: Option<HashMap<String, Vec<String>>>) -> Result<Self, String> {
        let live = session.try_rows().ok_or("Timer source is busy")?;
        let rows = routed_rows(&query, &live, plugins.as_ref(), caps.as_ref());
        Ok(Self { session, query, plugins, caps, rows })
    }

    pub(super) fn current(&self) -> bool {
        self.session.try_rows().is_some_and(|live| {
            let rows = routed_rows(&self.query, &live, self.plugins.as_ref(), self.caps.as_ref());
            rows.len() == self.rows.len() && rows.iter().zip(&self.rows).all(|(a, b)|
                a.occurrence == b.occurrence && a.operation == b.operation && a.action.action == b.action.action)
        })
    }

    pub(super) fn root_current(&self, root: &RootWindow) -> bool {
        root.enabled_plugins == self.plugins && root.enabled_capabilities == self.caps
            && !root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "timer")
            && root.timer_session.as_ref().is_some_and(|session| Arc::ptr_eq(session, &self.session)) && self.current()
    }

    pub(super) fn rows(&self) -> Vec<(String, Action)> {
        self.rows.iter().map(|row| ("timer".into(), row.action.clone())).collect()
    }

    pub(super) fn select(&self, row: &LauncherSearchResult) -> Option<SearchRow> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "timer") { return None; }
        let mut matches = self.rows.iter().filter(|entry| entry.action == row.action);
        let entry = matches.next()?;
        matches.next().is_none().then(|| entry.clone())
    }

    pub(super) fn session(&self) -> Arc<TimerSession> { self.session.clone() }
}

impl SearchRow {
    pub(super) fn is_show(&self) -> bool { self.operation == Operation::List }
    pub(super) fn is_cancel(&self) -> bool { matches!(self.operation, Operation::Cancel | Operation::Remove) }
    pub(super) fn matches_binding(&self, binding: &FrozenBinding) -> bool {
        let FrozenBinding::Runtime { target: ActionTarget::Generic { action }, selected_action,
            action_id, identity: None } = binding else { return false; };
        self.occurrence.is_some_and(|exact| exact.id == self.id && (matches!(self.operation, Operation::List | Operation::Cancel | Operation::Remove) || exact.paused == self.operation.expected_paused()))
            && action == &self.action && selected_action == &self.action && *action_id == action_ids::RESULT_EXECUTE
            && self.action.args.is_none() && self.action.desc == "Timer"
            && (self.is_show() && action.action == format!("timer:show:{}", self.id)
                || !self.is_show() && multi_launcher::commands::parse_action(action).ok() == Some(Command::Timer(self.command())))
    }
}

enum Projection {
    Inactive,
    Ready(Vec<SearchRow>),
    Contended,
}

pub(super) struct ListRefresh {
    seconds: f32,
    disabled: bool,
    task: Option<gpui::Task<()>>,
}

impl ListRefresh {
    pub(super) fn new(seconds: f32, disabled: bool) -> Self {
        Self { seconds, disabled, task: None }
    }

    fn interval(&self) -> Option<Duration> {
        list_interval(self.seconds, self.disabled)
    }

    fn update(&mut self, seconds: Option<f32>, disabled: Option<bool>) -> bool {
        let previous = self.interval();
        if let Some(seconds) = seconds { self.seconds = seconds; }
        if let Some(disabled) = disabled { self.disabled = disabled; }
        self.interval() != previous
    }
}

pub(super) fn list_interval(seconds: f32, disabled: bool) -> Option<Duration> {
    if disabled || !seconds.is_finite() { return None; }
    Duration::try_from_secs_f32(seconds.max(0.05)).ok()
}

fn ticking_list(query: &str, actions: &[LauncherSearchResult]) -> bool {
    let query = query.trim();
    (query.starts_with("timer list") || query.starts_with("alarm list"))
        && actions.iter().any(|row| matches!(&row.origin, LauncherResultOrigin::TimerMutation(entry)
            if entry.is_show() && entry.occurrence.is_some_and(|exact| !exact.paused)))
}

fn published_timers_current(actions: &[LauncherSearchResult], live: &[SearchRow]) -> bool {
    // Search may have filtered or truncated the session projection.
    actions.iter().all(|row| match &row.origin {
        LauncherResultOrigin::TimerMutation(entry) => selection_is_current(entry, row, live),
        _ => true,
    })
}

#[derive(Default)]
pub(super) struct Retry {
    query: String,
    remaining: u8,
}

impl Retry {
    fn request(&mut self, query: &str) -> bool {
        if self.query != query {
            query.clone_into(&mut self.query);
            self.remaining = 2;
        }
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }

    fn settle(&mut self) {
        self.query.clear();
        self.remaining = 0;
    }
}

impl RootWindow {
    pub(super) fn apply_timer_list_preferences(&mut self, seconds: Option<f32>, disabled: Option<bool>, cx: &mut Context<Self>) {
        if self.timer_list_refresh.update(seconds, disabled) {
            let query = self.query.read(cx).value().to_string();
            self.arm_timer_list_refresh(&query, cx);
        }
    }

    pub(super) fn arm_timer_list_refresh(&mut self, query: &str, cx: &mut Context<Self>) {
        self.timer_list_refresh.task = None;
        let Some(interval) = self.timer_list_refresh.interval() else { return; };
        if !ticking_list(query, &self.launcher_results.actions) { return; }
        let generation = self.launcher_results.generation;
        let query = query.to_owned();
        self.timer_list_refresh.task = Some(cx.spawn(async move |root, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let ticking = root.update(cx, |root, cx| {
                    if root.timer_list_refresh.interval() != Some(interval)
                        || root.launcher_results.generation != generation || root.launcher_results.query != query
                        || root.query.read(cx).value().as_str() != query { return false; }
                    if root.timer_busy.load(Ordering::Acquire) || !root.root_visibility.visible.load(Ordering::Acquire) {
                        return true;
                    }
                    let live = match root.project_timer_search_mutations(&query) {
                        Projection::Inactive => return false,
                        Projection::Contended => return true,
                        Projection::Ready(rows) => rows,
                    };
                    if !published_timers_current(&root.launcher_results.actions, &live) {
                        root.refresh_launcher_results_with_viewport(query.clone(), false, cx);
                        return false;
                    }
                    // Elapsed seconds change presentation only. Keep selection,
                    // publication generation and outstanding click receipts intact.
                    let mut changed = false;
                    for row in &mut root.launcher_results.actions {
                        let LauncherResultOrigin::TimerMutation(entry) = &row.origin else { continue; };
                        let Some(now) = live.iter().find(|now| entry.matches_live(now)) else { continue; };
                        if row.label() != now.action.label {
                            row.display_label = Some(now.action.label.clone());
                            changed = true;
                        }
                    }
                    if changed { cx.notify(); }
                    true
                });
                if !matches!(ticking, Ok(true)) { break; }
            }
        }));
    }

    pub(super) fn gesture_timer_mutation_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> Option<SearchRow> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "timer") { return None; }
        let entry = gesture_published_row(&self.launcher_results, query, row, generation,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())?;
        self.timer_search_selection_current(&entry, query, generation, 0, cx).then_some(entry)
    }

    fn project_timer_search_mutations(&self, query: &str) -> Projection {
        if search_request(query).is_none()
            || self.plugin_membership_uncertain
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "timer")
            || !enabled(
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            )
        {
            return Projection::Inactive;
        }
        let Some(session) = self.timer_session.as_ref() else {
            return Projection::Inactive;
        };
        let Some(rows) = session.try_rows() else {
            return Projection::Contended;
        };
        Projection::Ready(routed_rows(
            query,
            &rows,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ))
    }

    pub(super) fn timer_search_rows_for_publication(&mut self, query: &str) -> Vec<SearchRow> {
        match self.project_timer_search_mutations(query) {
            Projection::Contended => {
                if self.timer_search_retry.request(query) {
                    self.timer_wake.notify();
                }
                Vec::new()
            }
            Projection::Inactive => {
                self.timer_search_retry.settle();
                Vec::new()
            }
            Projection::Ready(rows) => {
                self.timer_search_retry.settle();
                rows
            }
        }
    }

    pub(super) fn timer_search_selection_current(
        &self,
        entry: &SearchRow,
        query: &str,
        generation: u64,
        index: usize,
        cx: &App,
    ) -> bool {
        if self.query.read(cx).value().as_str() != query {
            return false;
        }
        let Some(selected) = self
            .launcher_results
            .resolve_result(generation, index, query)
        else {
            return false;
        };
        matches!(self.project_timer_search_mutations(query), Projection::Ready(live)
            if selection_is_current(entry, &selected, &live))
    }

    pub(super) fn refresh_timer_search_after_wake(&mut self, cx: &mut Context<Self>) -> bool {
        let query = self.query.read(cx).value().to_string();
        if self.launcher_results.query != query {
            return false;
        }
        let live = match self.project_timer_search_mutations(&query) {
            Projection::Inactive => {
                self.timer_search_retry.settle();
                return false;
            }
            Projection::Contended => return self.timer_search_retry.request(&query),
            Projection::Ready(live) => live,
        };
        let published: Vec<_> = self
            .launcher_results
            .actions
            .iter()
            .filter_map(|row| match &row.origin {
                LauncherResultOrigin::TimerMutation(entry) => Some(entry),
                _ => None,
            })
            .collect();
        if published.len() != live.len()
            || live.iter().any(|entry| !published.iter().any(|row| row.matches_live(entry))) {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        } else {
            self.timer_search_retry.settle();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LauncherResultOrigin, LauncherSearchResult, TimerKind, TimerRow, project, routed_rows,
        selection_is_current,
    };
    use std::collections::{HashMap, HashSet};
    use std::time::Duration;

    fn row(id: u64, generation: u64, kind: TimerKind, paused: bool) -> TimerRow {
        TimerRow {
            id,
            generation,
            kind,
            paused,
            label: "same label".into(),
            remaining: Duration::from_secs(20),
            start_ts: 1,
        }
    }

    #[test]
    fn sheet_timer_occurrence_rejects_replacement_state_and_duplicate_ids() {
        let original = row(7, 3, TimerKind::Countdown, false);
        let expected = super::Occurrence::from(&original);
        assert_eq!(super::occurrence_index(std::slice::from_ref(&original), expected), Some(0));
        for replacement in [
            row(7, 4, TimerKind::Countdown, false),
            row(7, 3, TimerKind::Countdown, true),
            row(7, 3, TimerKind::Alarm, false),
            row(8, 3, TimerKind::Countdown, false),
        ] {
            assert_eq!(super::occurrence_index(&[replacement], expected), None);
        }
        assert_eq!(super::occurrence_index(&[original, row(7, 3, TimerKind::Countdown, false)], expected), None);
    }

    #[test]
    fn sheet_timer_rebind_accepts_only_the_same_countdown_occurrence() {
        let original = row(7, 3, TimerKind::Countdown, false);
        let captured = project("timer list", std::slice::from_ref(&original)).remove(0);
        let occurrence = super::Occurrence::from(&original);
        let result = |timer: &TimerRow| {
            let entry = project("timer list", std::slice::from_ref(timer)).remove(0);
            LauncherSearchResult { action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry),
                display_label: None, hide_description: false }
        };
        let tick = TimerRow { remaining: Duration::from_secs(19), ..original.clone() };
        assert!(super::sheet_result_matches(&captured, occurrence, &result(&tick)));
        for changed in [
            row(7, 4, TimerKind::Countdown, false), row(7, 3, TimerKind::Countdown, true),
            row(7, 3, TimerKind::Alarm, false), row(8, 3, TimerKind::Countdown, false),
            TimerRow { label: "renamed".into(), ..original.clone() },
        ] {
            assert!(!super::sheet_result_matches(&captured, occurrence, &result(&changed)));
        }
        let mut forged = result(&tick);
        forged.action.label.push('!');
        assert!(!super::sheet_result_matches(&captured, occurrence, &forged));
        forged.origin = LauncherResultOrigin::Saved;
        assert!(!super::sheet_result_matches(&captured, occurrence, &forged));
    }

    #[test]
    fn timer_search_snapshot_contention_retries_are_bounded_per_query() {
        let mut retry = super::Retry::default();
        assert!(retry.request("timer pause"));
        assert!(retry.request("timer pause"));
        assert!(!retry.request("timer pause"));
        assert!(retry.request("timer resume"));
        retry.settle();
        assert!(retry.request("timer resume"));
    }

    #[test]
    fn timer_search_mutations_bind_exact_selection_query_state_and_capability() {
        let timers = [
            row(5, 3, TimerKind::Alarm, true),
            row(6, 4, TimerKind::Countdown, true),
            row(7, 2, TimerKind::Countdown, false),
        ];
        let resume = project("TiMeR ReSuMe", &timers);
        assert_eq!(
            resume
                .iter()
                .map(|entry| entry.action.label.as_str())
                .collect::<Vec<_>>(),
            ["Resume same label", "Resume same label"]
        );
        assert_ne!(resume[0].action.action, resume[1].action.action);
        assert_eq!(
            project("timer pause", &timers)[0].action.action,
            "timer:pause:7"
        );
        assert_eq!(
            project("timer resume5", &timers)[0].action.label,
            "Resume timer 5"
        );
        let absent = routed_rows("timer resume 11", &timers, None, None);
        assert_eq!(absent[0].action.label, "Resume timer 11");
        assert!(absent[0].occurrence.is_none());
        assert!(project("timer resume 5x", &timers).is_empty());
        assert!(routed_rows("timer resume", &timers, Some(&HashSet::new()), None).is_empty());
        let caps = HashMap::from([("timer".into(), vec!["completion_dialog".into()])]);
        assert!(routed_rows("timer resume", &timers, None, Some(&caps)).is_empty());
        let routed = routed_rows("timer resume", &timers, None, None);
        assert_eq!(routed, resume);
        let mut selected = LauncherSearchResult {
            action: resume[0].action.clone(),
            origin: LauncherResultOrigin::TimerMutation(resume[0].clone()),
            display_label: None,
            hide_description: false,
        };
        assert!(selection_is_current(&resume[0], &selected, &resume));
        assert!(!selection_is_current(&resume[1], &selected, &resume));
        let changed = [
            row(5, 4, TimerKind::Alarm, true),
            timers[1].clone(),
            timers[2].clone(),
        ];
        assert!(!selection_is_current(
            &resume[0],
            &selected,
            &project("timer resume", &changed)
        ));
        selected.action.label = "forged".into();
        assert!(!selection_is_current(&resume[0], &selected, &resume));
    }

    #[test]
    fn launcher_cancel_remove_and_list_require_exact_current_timer() {
        let timers = [
            row(12, 7, TimerKind::Countdown, false),
            row(13, 8, TimerKind::Alarm, true),
            row(14, 9, TimerKind::Countdown, true),
        ];
        let caps = HashMap::from([("timer".into(), vec!["completion_dialog".into()])]);
        for query in ["timer cancel", "timer rm", "timer list", "alarm list"] {
            let entries = routed_rows(query, &timers, None, None);
            assert_eq!(entries.len(), timers.len(), "{query}");
            assert!(routed_rows(query, &timers, Some(&HashSet::new()), None).is_empty());
            assert!(routed_rows(query, &timers, None, Some(&caps)).is_empty());
            for (entry, timer) in entries.iter().zip(&timers) {
                let exact = super::Occurrence::from(timer);
                let mut selected = LauncherSearchResult {
                    action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry.clone()),
                    display_label: None, hide_description: false,
                };
                assert!(entry.gesture_occurrence().is_none());
                if query.ends_with("list") {
                    assert!(entry.mutation_occurrence().is_none());
                    let (actual, command) = entry.show_command().unwrap();
                    assert_eq!(actual, exact);
                    assert_eq!(command.target, format!("timer:show:{}", timer.id));
                    assert!(command.args.is_none() && command.namespace.is_none());
                    assert_eq!(multi_launcher::commands::parse_action(&entry.action).unwrap(),
                        super::Command::External(command));
                } else {
                    assert!(entry.show_command().is_none());
                    assert_eq!(entry.mutation_occurrence(), Some(exact));
                    assert_eq!(entry.command(), super::TimerCommand::Cancel(timer.id));
                }
                let mut forged = entry.clone();
                forged.action.action.push_str(":extra");
                assert!(forged.show_command().is_none() && forged.mutation_occurrence().is_none());
                let mut forged = entry.clone();
                forged.action.args = Some("unexpected".into());
                assert!(forged.show_command().is_none() && forged.mutation_occurrence().is_none());
                let mut tick = timer.clone();
                tick.remaining = Duration::from_secs(17);
                assert!(selection_is_current(entry, &selected, &project(query, &[tick])));
                assert!(!selection_is_current(entry, &selected, &project(query, &[timer.clone(), timer.clone()])));
                for replacement in [
                    row(timer.id, timer.generation + 1, timer.kind, timer.paused),
                    row(timer.id, timer.generation, timer.kind, !timer.paused),
                    TimerRow { label: "changed".into(), ..timer.clone() },
                ] {
                    assert!(!selection_is_current(entry, &selected, &project(query, &[replacement])));
                }
                selected.action.label = "forged".into();
                assert!(!selection_is_current(entry, &selected, &entries));
            }
        }
    }

    #[test]
    fn timer_show_captures_the_displayed_countdown_from_the_exact_publication() {
        let timer = row(12, 7, TimerKind::Countdown, false);
        let entry = project("timer list", std::slice::from_ref(&timer)).remove(0);
        let mut results = super::LauncherSearchResults::default();
        results.query = "timer list".into();
        results.generation = 3;
        results.actions.push(LauncherSearchResult {
            action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry.clone()),
            display_label: Some("same label (00:16 left)".into()), hide_description: false,
        });
        let captured = entry.show_label(&results, 3, 0, "timer list");
        results.actions[0].display_label = Some("same label (00:15 left)".into());
        assert_eq!(captured.as_deref(), Some("same label (00:16 left)"));
        assert_eq!(entry.action.action, "timer:show:12");
        assert_eq!(entry.action, results.actions[0].action);
        assert!(entry.show_label(&results, 2, 0, "timer list").is_none());
        assert!(entry.show_label(&results, 3, 1, "timer list").is_none());
        assert!(entry.show_label(&results, 3, 0, "alarm list").is_none());
        let replaced = project("timer list", &[TimerRow { generation: 8, ..timer }]).remove(0);
        assert!(replaced.show_label(&results, 3, 0, "timer list").is_none());
    }

    #[test]
    fn timer_list_tick_republishes_only_when_visible_occurrences_change() {
        let timer = row(12, 7, TimerKind::Countdown, false);
        let entry = project("timer list", std::slice::from_ref(&timer)).remove(0);
        let published = [LauncherSearchResult {
            action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry),
            display_label: Some("same label (19 left)".into()), hide_description: false,
        }];
        let tick = TimerRow { remaining: Duration::from_secs(18), ..timer.clone() };
        let extra = row(13, 9, TimerKind::Alarm, false);
        assert!(super::published_timers_current(&published, &project("timer list", &[extra.clone(), tick])));
        assert!(!super::published_timers_current(&published, &[]));
        for changed in [
            extra, row(12, 8, TimerKind::Countdown, false), row(12, 7, TimerKind::Countdown, true),
            row(12, 7, TimerKind::Alarm, false),
        ] {
            assert!(!super::published_timers_current(&published, &project("timer list", &[changed])));
        }
        assert!(!super::published_timers_current(&published, &project("timer list", &[timer.clone(), timer])));
    }

    #[test]
    fn timer_list_refresh_replaces_once_and_cancels_without_losing_rate() {
        let mut refresh = super::ListRefresh::new(1.0, false);
        assert!(refresh.update(Some(0.5), None));
        assert_eq!(refresh.interval(), Some(Duration::from_millis(500)));
        assert!(!refresh.update(Some(0.5), Some(false)));
        assert!(refresh.update(None, Some(true)));
        assert_eq!(refresh.interval(), None);
        assert!(!refresh.update(None, Some(true)));
        assert!(refresh.update(None, Some(false)));
        assert_eq!(refresh.interval(), Some(Duration::from_millis(500)));
        assert_eq!(super::list_interval(0.01, false), Duration::try_from_secs_f32(0.05).ok());
    }

    #[test]
    fn timer_list_refresh_only_for_stock_live_queries() {
        assert_eq!(super::list_interval(1.5, false), Some(Duration::from_millis(1500)));
        assert_eq!(super::list_interval(1.5, true), None);
        assert_eq!(super::list_interval(f32::NAN, false), None);
        for (query, paused, expected) in [
            (" timer list ", false, true), ("alarm list", false, true),
            ("timer list", true, false), ("Timer list", false, false),
            ("timer rm", false, false), ("timer cancel", false, false),
        ] {
            let entry = project(query, &[row(12, 7, TimerKind::Countdown, paused)]).remove(0);
            let selected = LauncherSearchResult {
                action: entry.action.clone(), origin: LauncherResultOrigin::TimerMutation(entry),
                display_label: None, hide_description: false,
            };
            assert_eq!(super::ticking_list(query, &[selected]), expected);
        }
    }

    #[test]
    fn gesture_requires_exact_first_live_pause_or_resume() {
        use super::{gesture_published_row, LauncherResultOrigin, LauncherSearchResults};
        let timers = [row(5, 3, TimerKind::Alarm, false), row(6, 4, TimerKind::Countdown, false)];
        let entries = project("timer pause", &timers);
        let selected = LauncherSearchResult { action: entries[0].action.clone(),
            origin: LauncherResultOrigin::TimerMutation(entries[0].clone()), display_label: None, hide_description: false };
        let other = LauncherSearchResult { action: entries[1].action.clone(),
            origin: LauncherResultOrigin::TimerMutation(entries[1].clone()), display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        results.query = "timer pause".into();
        results.generation = 4;
        results.actions = vec![selected.clone(), other.clone()];
        assert_eq!(gesture_published_row(&results, "timer pause", &selected, 4, None, None), Some(entries[0].clone()));
        assert!(gesture_published_row(&results, "timer pause", &other, 4, None, None).is_none());
        assert!(gesture_published_row(&results, "timer pause", &selected, 3, None, None).is_none());
        assert!(gesture_published_row(&results, "timer resume", &selected, 4, None, None).is_none());
        assert!(gesture_published_row(&results, "timer pause", &selected, 4, Some(&HashSet::new()), None).is_none());
        let caps = HashMap::from([("timer".into(), vec!["completion_dialog".into()])]);
        assert!(gesture_published_row(&results, "timer pause", &selected, 4, None, Some(&caps)).is_none());
        for query in ["timer list", "timer cancel", "timer rm"] {
            assert!(project(query, &timers).iter().all(|entry| entry.gesture_occurrence().is_none()));
        }
        let mut forged = entries[0].clone();
        forged.action.action = "timer:resume:5".into();
        assert!(forged.gesture_occurrence().is_none());
        let missing = project("timer pause 99", &timers).remove(0);
        assert!(missing.gesture_occurrence().is_none());
    }

    #[test]
    fn gesture_timer_owner_checks_occurrence_and_claims_once() {
        use std::cell::Cell;
        let initial = row(5, 3, TimerKind::Alarm, false);
        let store = Cell::new(super::Occurrence::from(&initial));
        let live = Cell::new(true);
        let claimed = Cell::new(false);
        let invoke = |entry: &super::SearchRow| super::execute_gesture(entry, &|| live.get(), &|| !claimed.replace(true),
            |expected, current, claim| {
                anyhow::ensure!(store.get() == expected && current() && claim(), "stale timer");
                store.set(super::Occurrence { generation: expected.generation + 1, paused: !expected.paused, ..expected });
                Ok(true)
            });
        let pause = project("timer pause", std::slice::from_ref(&initial)).remove(0);
        assert!(invoke(&pause).is_ok());
        assert!(invoke(&pause).is_err());
        let mut paused = initial.clone();
        paused.generation += 1;
        paused.paused = true;
        let resume = project("timer resume", &[paused]).remove(0);
        claimed.set(false);
        live.set(false);
        assert!(invoke(&resume).is_err());
        assert!(!claimed.get());
        live.set(true);
        assert!(invoke(&resume).is_ok());
        assert!(invoke(&resume).is_err());
    }

    #[::core::prelude::v1::test]
    fn radial_timer_binding_requires_exact_live_occurrence_and_operation() {
        use super::{ActionTarget, FrozenBinding, action_ids};
        let timers = [row(5, 3, TimerKind::Alarm, true)];
        let selected = project("timer resume 5", &timers).remove(0);
        let binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic { action: selected.action.clone() },
            selected_action: selected.action.clone(),
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        };
        assert!(selected.matches_binding(&binding));
        let missing = project("timer resume 6", &timers).remove(0);
        let missing_binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic { action: missing.action.clone() },
            selected_action: missing.action.clone(),
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        };
        assert!(!missing.matches_binding(&missing_binding));
        let mut changed = binding.clone();
        if let FrozenBinding::Runtime { selected_action, .. } = &mut changed {
            selected_action.action = "timer:pause:5".into();
        }
        assert!(!selected.matches_binding(&changed));
        let replacement = [row(5, 4, TimerKind::Alarm, true)];
        assert_ne!(selected, project("timer resume 5", &replacement).remove(0));
        let resumed = [row(5, 4, TimerKind::Alarm, false)];
        assert!(project("timer resume", &resumed).is_empty());
    }

    #[::core::prelude::v1::test]
    fn designer_timer_projection_distinguishes_occurrence_and_rejects_forged_bindings() {
        use super::{ActionTarget, FrozenBinding, action_ids};
        let original = row(12, 7, TimerKind::Countdown, false);
        let selected = project("timer pause 12", &[original.clone()]).remove(0);
        let binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic { action: selected.action.clone() },
            selected_action: selected.action.clone(),
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        };
        assert!(selected.matches_binding(&binding));
        for replacement in [
            row(12, 8, TimerKind::Countdown, false),
            row(12, 7, TimerKind::Alarm, false),
            row(12, 7, TimerKind::Countdown, true),
            row(13, 7, TimerKind::Countdown, false),
        ] {
            assert!(!project("timer pause 12", &[replacement]).contains(&selected));
        }
        let mut forged = binding.clone();
        if let FrozenBinding::Runtime { action_id, .. } = &mut forged {
            *action_id = action_ids::WINDOW_CLOSE;
        }
        assert!(!selected.matches_binding(&forged));
        let mut forged = binding;
        if let FrozenBinding::Runtime { target, .. } = &mut forged {
            let mut action = selected.action.clone();
            action.action = "timer:resume:12".into();
            *target = ActionTarget::Generic { action };
        }
        assert!(!selected.matches_binding(&forged));
        assert!(routed_rows("timer pause 12", &[original], Some(&HashSet::new()), None).is_empty());
    }

    #[::core::prelude::v1::test]
    fn show_selection_requires_unique_current_occurrence() {
        let original = row(12, 7, TimerKind::Countdown, false);
        let occurrence = super::Occurrence::from(&original);
        assert_eq!(super::occurrence_index(&[original.clone()], occurrence), Some(0));
        assert_eq!(super::occurrence_index(&[original.clone(), original.clone()], occurrence), None);
        for replacement in [
            row(12, 8, TimerKind::Countdown, false),
            row(12, 7, TimerKind::Alarm, false),
            row(12, 7, TimerKind::Countdown, true),
            row(13, 7, TimerKind::Countdown, false),
        ] {
            assert_eq!(super::occurrence_index(&[replacement], occurrence), None);
        }
        assert_eq!(super::occurrence_index(&[], occurrence), None);
    }

    #[::core::prelude::v1::test]
    fn designer_list_and_cancel_bind_exact_occurrences() {
        let timers = [row(12, 7, TimerKind::Countdown, false), row(13, 8, TimerKind::Alarm, true)];
        for query in ["timer list", "alarm list", "timer cancel", "timer rm"] {
            assert!(super::designer_requires_owner(query));
            assert!(!super::requires_owner(query));
            let rows = project(query, &timers);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].occurrence.unwrap().generation, 7);
            assert_eq!(rows[1].occurrence.unwrap().kind, TimerKind::Alarm);
            assert_ne!(rows[0].occurrence, project(query, &[row(12, 9, TimerKind::Countdown, false)])[0].occurrence);
        }
        assert!(project("timer list", &[]).is_empty());
        assert!(routed_rows("timer cancel", &timers, Some(&HashSet::new()), None).is_empty());
    }

    #[::core::prelude::v1::test]
    fn bare_timer_queries_exclude_session_lists_and_mutations() {
        assert!(super::bare_query("timer"));
        assert!(super::bare_query("alarm"));
        assert!(super::bare_query("timer add 5m tea"));
        assert!(super::bare_query("alarm 12:00 meeting"));
        for query in ["timer list", "alarm list", "timer cancel 12", "timer rm 12", "timer pause 12", "timer resume 12"] {
            assert!(!super::bare_query(query), "{query}");
        }
    }
}
