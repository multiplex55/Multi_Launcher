//! Checked Pause and Resume results projected from the retained Timer session.
use super::*;
use multi_launcher::commands::TimerCommand;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::timer_session::{TimerKind, TimerRow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Pause,
    Resume,
}

impl Operation {
    fn expected_paused(self) -> bool {
        matches!(self, Self::Resume)
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Pause => "Pause",
            Self::Resume => "Resume",
        }
    }

    fn command(self, id: u64) -> TimerCommand {
        match self {
            Self::Pause => TimerCommand::Pause(id),
            Self::Resume => TimerCommand::Resume(id),
        }
    }

    fn action(self, id: u64, label: &str) -> Action {
        let wire = match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchRow {
    pub action: Action,
    pub occurrence: Option<Occurrence>,
    operation: Operation,
    id: u64,
}

impl SearchRow {
    pub(super) fn command(&self) -> TimerCommand {
        self.operation.command(self.id)
    }
}

fn search_request(raw: &str) -> Option<(Operation, Option<u64>)> {
    let (query, _) = multi_launcher::common::query::split_action_filters(raw);
    let query = query.trim();
    let strip = multi_launcher::common::strip_prefix_ci;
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
    search_request(query).is_some()
}

fn project(raw: &str, rows: &[TimerRow]) -> Vec<SearchRow> {
    let Some((operation, id)) = search_request(raw) else {
        return Vec::new();
    };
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
        }];
    }
    rows.iter()
        .filter(eligible)
        .map(|row| SearchRow {
            action: operation.action(row.id, &row.label),
            occurrence: Some(Occurrence::from(row)),
            operation,
            id: row.id,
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
        && live.contains(entry)
}

enum Projection {
    Inactive,
    Ready(Vec<SearchRow>),
    Contended,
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
    fn project_timer_search_mutations(&self, query: &str) -> Projection {
        if search_request(query).is_none()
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
        if published.len() != live.len() || live.iter().any(|entry| !published.contains(&entry)) {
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
}
