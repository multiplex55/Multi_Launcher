use super::{CommandHelpProvider, is_supported_launcher_search_action};
use multi_launcher::actions::Action;
use multi_launcher::plugins::{
    note::NoteRelationshipCommand,
    todo::{CheckedTodoOwner, CheckedTodoSnapshot},
};
use std::{collections::{HashMap, HashSet}, sync::{Arc, Mutex}};
use std::sync::atomic::Ordering;

pub(super) fn clipboard_catalog_is_current(
    shared: &multi_launcher::clipboard_modify::runtime::SharedClipboardModifierCatalog,
    expected: &Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>,
) -> bool {
    shared.read().ok().is_some_and(|live| Arc::ptr_eq(&live, expected))
}

#[derive(Default)]
pub(super) struct CalculatorMetadata(multi_launcher::plugins_builtin::CalculatorPlugin);

pub(super) struct TimerBare;

/// Timer Search rows captured from the exact launcher TimerSession.
pub(super) struct TimerMutationRows<'a>(pub &'a [Action]);

impl multi_launcher::plugin::Plugin for TimerMutationRows<'_> {
    fn name(&self) -> &str { multi_launcher::plugin::Plugin::name(&TimerBare) }
    fn description(&self) -> &str { multi_launcher::plugin::Plugin::description(&TimerBare) }
    fn capabilities(&self) -> &[&str] { multi_launcher::plugin::Plugin::capabilities(&TimerBare) }
    fn query_prefixes(&self) -> &[&str] { multi_launcher::plugin::Plugin::query_prefixes(&TimerBare) }
    fn search(&self, _: &str) -> Vec<Action> { self.0.to_vec() }
}
pub(super) struct CalendarBare;
struct ScreenshotProvider;

/// Keep the stock action, query and ordering for the installed static routes.
/// Live source binding needs its own native lifetime.
pub(super) struct StaticPinboard;

impl multi_launcher::plugin::Plugin for StaticPinboard {
    fn name(&self) -> &str {
        multi_launcher::plugin::Plugin::name(&multi_launcher::plugins::pinboard::PinboardPlugin)
    }

    fn description(&self) -> &str {
        multi_launcher::plugin::Plugin::description(&multi_launcher::plugins::pinboard::PinboardPlugin)
    }

    fn capabilities(&self) -> &[&str] {
        multi_launcher::plugin::Plugin::capabilities(&multi_launcher::plugins::pinboard::PinboardPlugin)
    }

    fn query_prefixes(&self) -> &[&str] {
        multi_launcher::plugin::Plugin::query_prefixes(&multi_launcher::plugins::pinboard::PinboardPlugin)
    }

    fn search(&self, query: &str) -> Vec<Action> {
        multi_launcher::plugin::Plugin::search(
            &multi_launcher::plugins::pinboard::PinboardPlugin,
            query,
        )
        .into_iter()
        .filter(|action| {
            action.args.is_none()
                && matches!(
                    multi_launcher::commands::parse_action(action),
                    Ok(multi_launcher::commands::Command::Pinboard(
                        multi_launcher::commands::PinboardCommand::List
                        | multi_launcher::commands::PinboardCommand::Capture
                        | multi_launcher::commands::PinboardCommand::Live
                    ))
                )
        })
        .collect()
    }

    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::pinboard::PinboardPlugin)
            .into_iter()
            .filter(|action| action.action == "query:pinboard")
            .collect()
    }
}

/// Start and Close require live provider admission. Only the idle toolbar
/// opener can be included in the generic command catalog.
pub(super) struct ScreenDrawBare;

impl multi_launcher::plugin::Plugin for ScreenDrawBare {
    fn name(&self) -> &str {
        multi_launcher::plugin::Plugin::name(&multi_launcher::plugins::screen_draw::ScreenDrawPlugin)
    }

    fn description(&self) -> &str {
        multi_launcher::plugin::Plugin::description(
            &multi_launcher::plugins::screen_draw::ScreenDrawPlugin,
        )
    }

    fn capabilities(&self) -> &[&str] {
        multi_launcher::plugin::Plugin::capabilities(
            &multi_launcher::plugins::screen_draw::ScreenDrawPlugin,
        )
    }

    fn query_prefixes(&self) -> &[&str] {
        multi_launcher::plugin::Plugin::query_prefixes(
            &multi_launcher::plugins::screen_draw::ScreenDrawPlugin,
        )
    }

    fn search(&self, query: &str) -> Vec<Action> {
        multi_launcher::plugin::Plugin::search(
            &multi_launcher::plugins::screen_draw::ScreenDrawPlugin,
            query,
        )
        .into_iter()
        .filter(|action| {
            super::screen_draw_capture::search_available(action, false)
                || super::screen_draw_capture::search_available(action, true)
        })
        .collect()
    }

    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(
            &multi_launcher::plugins::screen_draw::ScreenDrawPlugin,
        )
        .into_iter()
        .filter(screen_draw_toolbar_action)
        .collect()
    }
}

fn screen_draw_toolbar_action(action: &Action) -> bool {
    action.args.is_none()
        && matches!(
            multi_launcher::commands::parse_action(action),
            Ok(multi_launcher::commands::Command::ScreenDraw(
                multi_launcher::commands::ScreenDrawCommand::OpenToolbar
            ))
        )
}

impl multi_launcher::plugin::Plugin for ScreenshotProvider {
    fn name(&self) -> &str { "screenshot" }
    fn description(&self) -> &str { "Capture the desktop, active window, or Region (prefix: `ss`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["ss"] }

    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::screenshot::ScreenshotPlugin)
    }

    fn search(&self, query: &str) -> Vec<Action> {
        let query = query.trim();
        let mut tokens = query.split_whitespace();
        if !tokens.next().is_some_and(|prefix| prefix.eq_ignore_ascii_case("ss")) {
            return Vec::new();
        }
        if tokens.next().is_some_and(|suffix| {
            !suffix.eq_ignore_ascii_case("delay") && !suffix.eq_ignore_ascii_case("cancel")
        }) {
            return Vec::new();
        }
        multi_launcher::plugin::Plugin::search(
            &multi_launcher::plugins::screenshot::ScreenshotPlugin,
            query,
        )
        .into_iter()
        .filter(|action| super::screenshot_countdown::published_action_supported(action))
        .collect()
    }
}

impl multi_launcher::plugin::Plugin for CalendarBare {
    fn name(&self) -> &str { "calendar" }
    fn description(&self) -> &str { "View the calendar" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["cal"] }
    fn search(&self, query: &str) -> Vec<Action> {
        use multi_launcher::commands::{CalendarCommand, Command, parse_action};
        let mut words = query.split_whitespace();
        if !words.next().is_some_and(|word| word.eq_ignore_ascii_case("cal")) {
            return Vec::new();
        }
        let route = words.next().unwrap_or("default").to_ascii_lowercase();
        let allowed = match route.as_str() {
            "default" => query.trim().eq_ignore_ascii_case("cal"),
            "day" | "week" | "month" | "upcoming" => words.next().is_none(),
            "find" => words.next().is_some(),
            _ => false,
        };
        if !allowed { return Vec::new(); }
        multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::calendar::CalendarPlugin, query)
            .into_iter()
            .filter(|action| action.args.is_none() && match parse_action(action) {
                Ok(Command::Calendar(CalendarCommand::Open { view })) => view == route,
                Ok(Command::Calendar(CalendarCommand::Upcoming)) => route == "upcoming",
                Ok(Command::Calendar(CalendarCommand::Search { input })) =>
                    route == "find" && !input.trim().is_empty()
                        && multi_launcher::plugins::calendar::parse_calendar_search(&input).is_ok(),
                _ => false,
            })
            .collect()
    }
}
pub(super) struct TodoViewBare;
impl multi_launcher::plugin::Plugin for TodoViewBare {
    fn name(&self) -> &str { "todo" }
    fn description(&self) -> &str { "View todos" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["todo"] }
    fn search(&self, query: &str) -> Vec<Action> {
        if let Some(actions) = multi_launcher::plugins::todo::todo_add_rows(query) {
            actions
        } else if query.trim().eq_ignore_ascii_case("todo") {
            vec![multi_launcher::plugins::todo::todo_dialog_action()]
        } else if query.trim().eq_ignore_ascii_case("todo view") {
            vec![multi_launcher::plugins::todo::todo_view_action()]
        } else if query.trim().eq_ignore_ascii_case("todo links") {
            vec![multi_launcher::plugins::todo::todo_links_usage_action()]
        } else { Vec::new() }
    }
}

/// Route rows already projected from one checked Todo snapshot through the
/// same membership, prefix and action filters used for stock Todo search.
pub(super) struct TodoEditRows<'a>(pub &'a [Action]);

impl multi_launcher::plugin::Plugin for TodoEditRows<'_> {
    fn name(&self) -> &str { multi_launcher::plugin::Plugin::name(&TodoViewBare) }
    fn description(&self) -> &str { multi_launcher::plugin::Plugin::description(&TodoViewBare) }
    fn capabilities(&self) -> &[&str] { multi_launcher::plugin::Plugin::capabilities(&TodoViewBare) }
    fn query_prefixes(&self) -> &[&str] { multi_launcher::plugin::Plugin::query_prefixes(&TodoViewBare) }
    fn search(&self, _: &str) -> Vec<Action> { self.0.to_vec() }
}
pub(super) struct MouseGestureEdit;

fn mouse_gesture_inspection_query(query: &str) -> Option<String> {
    let (namespace, rest) = query.trim().split_once(char::is_whitespace)?;
    if !namespace.eq_ignore_ascii_case("mg") {
        return None;
    }
    let rest = rest.trim_start();
    let verb = rest.split_whitespace().next()?;
    let suffix = &rest[verb.len()..];
    if ["list", "find", "where"].iter().any(|name| verb.eq_ignore_ascii_case(name))
        || (verb.eq_ignore_ascii_case("conflicts") && suffix.is_empty())
    {
        Some(format!("mg {rest}"))
    } else {
        None
    }
}

impl multi_launcher::plugin::Plugin for MouseGestureEdit {
    fn name(&self) -> &str { "mouse_gestures" }
    fn description(&self) -> &str { "Edit mouse gestures" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["mg"] }
    fn search(&self, query: &str) -> Vec<Action> {
        let command = query.trim();
        let inspection;
        let (route, stock_query) = if command.eq_ignore_ascii_case("mg edit") {
            ("mg:dialog", command)
        } else if command.eq_ignore_ascii_case("mg add") {
            ("mg:dialog:binding", command)
        } else if command.eq_ignore_ascii_case("mg settings") {
            ("mg:dialog:settings", command)
        } else {
            let Some(approved) = mouse_gesture_inspection_query(command) else { return Vec::new(); };
            inspection = approved;
            ("mg:dialog", inspection.as_str())
        };
        multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::mouse_gestures::MouseGesturesPlugin::default(), stock_query)
            .into_iter().filter(|action| action.action == route && action.args.is_none()).collect()
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::mouse_gestures::MouseGesturesPlugin::default())
            .into_iter().filter(|action| matches!(action.action.as_str(), "mg:dialog" | "mg:dialog:binding" | "mg:dialog:settings") && action.args.is_none()).collect()
    }
}
impl multi_launcher::plugin::Plugin for TimerBare {
    fn name(&self) -> &str { "timer" }
    fn description(&self) -> &str { "Create timers and alarms (prefix: `timer` / `alarm`)" }
    fn capabilities(&self) -> &[&str] { &["search", "completion_dialog"] }
    fn query_prefixes(&self) -> &[&str] { &["timer", "alarm"] }
    fn search(&self, query: &str) -> Vec<Action> {
        let lowered = query.trim().to_ascii_lowercase();
        if lowered.starts_with("alarm list")
            || (lowered != "timer" && lowered != "alarm"
                && !lowered.starts_with("timer add") && !lowered.starts_with("alarm "))
        {
            return Vec::new();
        }
        multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::timer::TimerPlugin, query)
            .into_iter().filter(|action| action.args.is_none() && matches!(
                multi_launcher::commands::parse_action(action),
                Ok(multi_launcher::commands::Command::Timer(
                    multi_launcher::commands::TimerCommand::TimerDialog
                    | multi_launcher::commands::TimerCommand::AlarmDialog
                    | multi_launcher::commands::TimerCommand::Start { .. }
                    | multi_launcher::commands::TimerCommand::AlarmSet { .. }
                ))
            )).collect()
    }
    fn commands(&self) -> Vec<Action> {
        // Suggestions fill Search only. Live timer actions still require a
        // projection from the launcher's current TimerSession.
        multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::timer::TimerPlugin)
            .into_iter().filter(|action| action.args.is_none() && matches!(
                action.action.as_str(),
                "query:timer" | "query:alarm" | "query:timer add " | "query:timer list"
                    | "query:timer pause" | "query:timer resume" | "query:timer cancel" | "query:timer rm"
            )).collect()
    }
}

pub(super) struct NoteSnapshot {
    pub version: u64,
    pub by_slug: std::collections::HashMap<String, Arc<multi_launcher::plugins::note::Note>>,
}
impl NoteSnapshot {
    fn new(version: u64, notes: Vec<multi_launcher::plugins::note::Note>) -> Self {
        Self { version, by_slug: notes.into_iter().map(|note| (note.slug.clone(), Arc::new(note))).collect() }
    }
}
#[derive(Default)]
pub(super) struct NoteSnapshots(std::sync::Mutex<Option<Arc<NoteSnapshot>>>);
impl NoteSnapshots {
    pub fn current(&self) -> Option<Arc<NoteSnapshot>> {
        let mut slot = self.0.lock().ok()?;
        let version = multi_launcher::plugins::note::note_version();
        if let Some(snapshot) = slot.as_ref().filter(|snapshot| snapshot.version == version) { return Some(snapshot.clone()); }
        let (version, notes) = multi_launcher::plugins::note::note_cache_snapshot_with_version().ok()?;
        if multi_launcher::plugins::note::note_version() != version { return None; }
        let snapshot = Arc::new(NoteSnapshot::new(version, notes));
        *slot = Some(snapshot.clone()); Some(snapshot)
    }
}

pub(super) fn bare_notes_query(query: &str) -> bool {
    query.trim().eq_ignore_ascii_case("note") || query.trim().eq_ignore_ascii_case("notes")
}

fn installed_note_root_query(row: &Action) -> bool {
    row.args.is_none()
        && (matches!(row.action.as_str(),
            "query:note search " | "query:note list" | "query:note backlinks " | "query:note mentions " | "query:note templates" |
            "query:note template list" | "query:note new " | "query:note add " |
            "query:note create " | "query:note alias " | "query:note aliases" |
            "query:note open " | "query:note today" | "query:note rm " | "query:note graph")
            || note_reload_action_is_stock(row))
}

/// The one argument-free Notes reload completion admitted by the stock plugin.
pub(super) fn note_reload_action() -> Option<Action> {
    multi_launcher::plugins::note::note_command_suggestions(true, true, true)
        .into_iter()
        .find(|action| {
            action.args.is_none()
                && matches!(
                    multi_launcher::commands::parse_action(action),
                    Ok(multi_launcher::commands::Command::Note(
                        multi_launcher::commands::NoteCommand::Reload
                    ))
                )
        })
}

pub(super) fn note_reload_action_is_stock(action: &Action) -> bool {
    note_reload_action().as_ref() == Some(action)
}

pub(super) fn note_reload_query_is_stock_completion(query: &str) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    if effective.trim().is_empty() {
        return true;
    }
    let mut words = effective.split_whitespace();
    let Some(prefix) = words.next() else {
        return false;
    };
    let Some(second) = words.next() else {
        return bare_notes_query(prefix);
    };
    words.next().is_none()
        && (prefix.eq_ignore_ascii_case("note") || prefix.eq_ignore_ascii_case("notes"))
        && "reload".starts_with(&second.to_ascii_lowercase())
}

pub(super) fn note_relationship_query(effective: &str) -> bool {
    effective.split_whitespace().next().is_some_and(bare_notes_query)
        && multi_launcher::plugins::note::note_relationship_args(effective).is_some()
}

pub(super) fn note_mentions_query(effective: &str) -> bool {
    effective.split_whitespace().next().is_some_and(bare_notes_query)
        && matches!(multi_launcher::plugins::note::note_relationship_args(effective),
            Some((NoteRelationshipCommand::Mentions, _)))
}

pub(super) type TodoOwnerSlot = Arc<Mutex<Option<Result<Arc<CheckedTodoOwner>, String>>>>;

#[derive(Clone)]
pub(super) struct MentionTodos {
    slot: TodoOwnerSlot,
    checked: Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>,
}

impl MentionTodos {
    fn checked(slot: &TodoOwnerSlot) -> Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)> {
        let owner = slot.lock().ok()?.as_ref()?.as_ref().ok()?.clone();
        let snapshot = owner.snapshot();
        snapshot.actionable.then_some((owner, snapshot))
    }

    fn current(&self) -> bool {
        match (&self.checked, Self::checked(&self.slot)) {
            (Some((owner, snapshot)), Some((live, current))) =>
                Arc::ptr_eq(owner, &live) && Arc::ptr_eq(snapshot, &current),
            // Note-only guidance is valid until a usable Todo snapshot arrives.
            (None, None) => true,
            _ => false,
        }
    }

    pub(super) fn durable_current(&self, current: impl Fn() -> bool) -> bool {
        self.checked.as_ref().is_some_and(|(owner, snapshot)|
            owner.durable_snapshot_current(snapshot, || self.current() && current()).unwrap_or(false))
    }
}

// The stock resolver builds a relationship index and may initialize Todo data.
// Only project it on the worker. Publication and activation use the same snapshot.
#[derive(Default)]
pub(super) enum RelationshipFlight {
    #[default]
    Idle,
    Running,
    Queued { generation: u64, scroll: bool },
}

impl RelationshipFlight {
    pub(super) fn begin(&mut self, generation: u64, scroll: bool) -> bool {
        if matches!(self, Self::Idle) {
            *self = Self::Running;
            true
        } else {
            *self = Self::Queued { generation, scroll };
            false
        }
    }

    pub(super) fn settle(&mut self, current: u64) -> Option<bool> {
        match std::mem::take(self) {
            Self::Queued { generation, scroll } if generation == current => Some(scroll),
            _ => None,
        }
    }
}

pub(super) struct NoteRelationshipRequest {
    query: String,
    enabled: bool,
    todos: Option<MentionTodos>,
    owner: Arc<multi_launcher::plugins::note::NotePlugin>,
    owner_slot: Arc<Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>>,
}

pub(super) struct NoteRelationshipProjection {
    query: String,
    enabled: bool,
    snapshot: Arc<NoteSnapshot>,
    todos: Option<MentionTodos>,
    rows: Vec<Action>,
    // Selectors share one command with different JSON payloads. Todo commands
    // have distinct target IDs but no payload.
    query_rows: HashMap<String, HashMap<Option<String>, usize>>,
    owner: Arc<multi_launcher::plugins::note::NotePlugin>,
    owner_slot: Arc<Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>>,
    complete: bool,
}

impl NoteRelationshipProjection {
    pub(super) fn complete(&self) -> bool { self.complete }
    pub(super) fn current(&self) -> bool {
        self.snapshot.version == multi_launcher::plugins::note::note_version()
            && self.todos.as_ref().is_none_or(MentionTodos::current)
            && self.owner_slot.lock().ok().and_then(|owner| owner.clone())
                .is_some_and(|owner| Arc::ptr_eq(&owner, &self.owner))
    }
    pub(super) fn rows(&self) -> Vec<Action> { self.rows.clone() }

    pub(super) fn source(&self, action: &Action) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        let slug = action.action.strip_prefix("note:open:")?;
        if action.args.is_some() || self.rows.iter().filter(|row| *row == action).count() != 1 { return None; }
        Some((self.snapshot.version, self.snapshot.by_slug.get(slug)?.clone()))
    }

    pub(super) fn query_row(&self, action: &Action) -> bool {
        self.rows.iter().filter(|row| row.action == action.action && row.args == action.args).count() == 1
            && self.query_rows.get(&action.action).and_then(|rows| rows.get(&action.args))
            .is_some_and(|&index| self.rows[index] == *action)
    }

    pub(super) fn mention_destination(&self, action: &Action) -> bool {
        self.query_row(action) && super::todo_links::exact_destination_id(&action.action).is_some()
    }

    pub(super) fn durable_mention_current(&self, current: impl Fn() -> bool) -> bool {
        self.todos.as_ref().is_some_and(|todos| todos.durable_current(|| self.current() && current()))
    }
}

impl NoteRelationshipRequest {
    pub(super) fn project(self) -> Option<NoteRelationshipProjection> {
        let (command, args) = multi_launcher::plugins::note::note_relationship_args(&self.query)?;
        let todos = self.todos.as_ref().and_then(|basis| basis.checked.as_ref())
            .map_or(&[][..], |(_, snapshot)| snapshot.entries.as_ref());
        let (version, notes, mut rows) =
            multi_launcher::plugins::note::note_relationship_search_snapshot(command, args, self.enabled, todos).ok()?;
        if version != multi_launcher::plugins::note::note_version()
            || self.todos.as_ref().is_some_and(|basis| !basis.current()) { return None; }
        let mut slug_counts = HashMap::new();
        for note in &notes { *slug_counts.entry(note.slug.clone()).or_insert(0usize) += 1; }
        let mut snapshot = NoteSnapshot::new(version, notes);
        snapshot.by_slug.retain(|slug, _| slug_counts.get(slug) == Some(&1));
        let snapshot = Arc::new(snapshot);
        let selector = format!("query:note {}", command.query_name());
        let guidance = format!("{selector} ");
        let mut todo_counts = HashMap::new();
        for todo in todos {
            *todo_counts.entry(todo.id.as_str()).or_insert(0usize) += 1;
        }
        let stock_count = rows.len();
        rows.retain(|row| {
            if !self.enabled {
                return row.action == "query:note" && row.args.is_none();
            }
            match row.action.as_str() {
                action if action == guidance => row.args.is_none(),
                action if action == selector => {
                    let Some(args) = row.args.as_deref() else { return false; };
                    let Ok(value) = serde_json::from_str::<serde_json::Value>(args) else { return false; };
                    value.as_object().is_some_and(|object| object.len() == 1)
                        && value.get("query").and_then(|item| item.as_str())
                            .and_then(|target| target.strip_prefix("slug:"))
                            .is_some_and(|slug| !slug.is_empty() && snapshot.by_slug.contains_key(slug))
                }
                action if action.starts_with("query:todo links id:") => row.args.is_none()
                    && super::todo_links::exact_destination_id(action)
                        .is_some_and(|id| todo_counts.get(id) == Some(&1)),
                _ => row.args.is_none() && row.action.strip_prefix("note:open:")
                    .is_some_and(|slug| snapshot.by_slug.contains_key(slug)),
            }
        });
        let mut query_rows: HashMap<_, HashMap<_, _>> = HashMap::new();
        for (index, row) in rows.iter().enumerate().filter(|(_, row)| row.action.starts_with("query:")) {
            query_rows.entry(row.action.clone()).or_default().insert(row.args.clone(), index);
        }
        let complete = rows.len() == stock_count;
        Some(NoteRelationshipProjection { query: self.query, enabled: self.enabled, snapshot, todos: self.todos, rows, query_rows, owner: self.owner, owner_slot: self.owner_slot, complete })
    }
}

#[derive(Default)]
pub(super) struct QuickNotesBare {
    features: multi_launcher::plugins::note::NotePluginSettings,
    relationship: Option<NoteRelationshipProjection>,
    owner: Arc<std::sync::Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>>,
    snapshots: Arc<NoteSnapshots>,
    projected: std::sync::Mutex<Option<(String, u64, std::collections::HashMap<String, Vec<(Action, Arc<multi_launcher::plugins::note::Note>)>>)>>,
    remove_projected: std::sync::Mutex<Option<(String, u64, std::collections::HashMap<String, (Action, Arc<multi_launcher::plugins::note::Note>)>)>>,
    new_projected: std::sync::Mutex<Option<(String, u64, Vec<Action>)>>,
    note_queries_projected: std::sync::Mutex<Option<(String, Vec<Action>)>>,
}
impl multi_launcher::plugin::Plugin for QuickNotesBare {
    fn name(&self) -> &str { "notes" }
    fn description(&self) -> &str { "Notes (prefix: `note`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["note", "notes"] }
    fn search(&self, query: &str) -> Vec<Action> {
        if let Ok(mut slot) = self.remove_projected.lock() { *slot = None; }
        if let Ok(mut slot) = self.projected.lock() { *slot = None; }
        if let Ok(mut slot) = self.note_queries_projected.lock() { *slot = None; }
        if let Some(action) = super::unused_note_assets::action(query) {
            return vec![action];
        }
        if let Some(action) = super::note_graph::query_action(query) {
            return vec![action];
        }
        if bare_notes_query(query) {
            // Keep the command list navigable while the watcher starts. Its wake
            // reprojects the query with the current optional features.
            let mut rows = self.owner.lock().ok().and_then(|owner| owner.clone()).map_or_else(
                || multi_launcher::plugins::note::note_root_actions(self.features.backlinks_enabled, self.features.templates_enabled),
                |plugin| plugin.search_with_settings(query, &self.features),
            );
            rows.retain(|row| installed_note_root_query(row)
                || matches!(row.action.as_str(), "note:dialog" | "note:unused_assets"));
            if let Ok(mut slot) = self.note_queries_projected.lock() {
                *slot = Some((query.to_owned(), rows.clone()));
            }
            rows
        } else {
            let command = query.trim().split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase();
            if note_relationship_query(query) {
                let Some(projection) = self.current_relationship(query) else { return Vec::new(); };
                let mut projected: HashMap<String, Vec<_>> = HashMap::new();
                for action in &projection.rows {
                    if let Some(note) = action.action.strip_prefix("note:open:")
                        .and_then(|slug| projection.snapshot.by_slug.get(slug))
                    {
                        projected.entry(action.action.clone()).or_default().push((action.clone(), note.clone()));
                    }
                }
                if let Ok(mut slot) = self.projected.lock() {
                    *slot = Some((query.to_owned(), projection.snapshot.version, projected));
                }
                return projection.rows.clone();
            }
            // Stock treats an unfinished command as guidance. Bind the exact
            // canonical rows to this raw query before allowing Query Set.
            if query.split_whitespace().count() == 2 && !matches!(command.as_str(),
                "new" | "list" | "open" | "search" | "rm" | "templates" | "template" | "today")
            {
                let rows: Vec<Action> = multi_launcher::plugins::note::note_suggestions_for_query_prefix(
                    &command, self.features.backlinks_enabled, self.features.aliases_enabled, self.features.templates_enabled,
                ).into_iter().filter(installed_note_root_query).collect();
                if let Ok(mut slot) = self.note_queries_projected.lock() {
                    *slot = Some((query.to_owned(), rows.clone()));
                }
                return rows;
            }
            let bare_new = command == "new" && query.split_whitespace().count() == 2;
            if bare_new || matches!(command.as_str(), "templates" | "template") {
                let rows = self.owner.lock().ok().and_then(|owner| owner.clone())
                    .map_or_else(Vec::new, |plugin| plugin.search_with_settings(query, &self.features).into_iter()
                        .filter(|row| row.action == "query:note new " && if bare_new {
                            row.label == "note new" && row.args.is_none()
                        } else {
                            template_list_name(row).is_some()
                        })
                        .collect());
                if let Ok(mut projection) = self.note_queries_projected.lock() {
                    *projection = Some((query.to_owned(), rows.clone()));
                }
                return rows;
            }
            let today = query.trim().eq_ignore_ascii_case("note today")
                || query.trim().eq_ignore_ascii_case("notes today");
            if matches!(command.as_str(), "new" | "add" | "create") || today {
                let requests_template = query.to_ascii_lowercase().contains("--template");
                return self.owner.lock().ok().and_then(|owner| owner.clone()).map_or_else(Vec::new, |plugin| {
                    let Some(snapshot) = self.snapshots.current() else { return Vec::new(); };
                    let rows: Vec<Action> = plugin.search_with_settings(query, &self.features).into_iter().filter(|action|
                        action.action.starts_with("note:new:")
                        && matches!(multi_launcher::commands::parse_action(action), Ok(multi_launcher::commands::Command::Note(multi_launcher::commands::NoteCommand::New { template, .. })) if today || (requests_template && template.is_some()) || (!requests_template && template.is_none() && action.args.is_none()))
                    ).collect();
                    if multi_launcher::plugins::note::note_version() != snapshot.version { return Vec::new(); }
                    if let Ok(mut slot) = self.new_projected.lock() { *slot = Some((query.to_owned(), snapshot.version, rows.clone())); }
                    rows
                });
            }
            if command == "rm" {
                return self.owner.lock().ok().and_then(|owner| owner.clone()).map_or_else(Vec::new, |plugin| {
                    let Some(snapshot) = self.snapshots.current() else { return Vec::new(); };
                    let version = snapshot.version;
                    let rows = plugin.search_with_settings(query, &self.features);
                    if multi_launcher::plugins::note::note_version() != version { return Vec::new(); }
                    let mut projected = std::collections::HashMap::new();
                    let mut admitted = Vec::new();
                    for action in rows {
                        match multi_launcher::commands::parse_action(&action) {
                            Ok(multi_launcher::commands::Command::Note(
                                multi_launcher::commands::NoteCommand::Remove { slug },
                            )) => {
                                let Some(note) = snapshot.by_slug.get(&slug) else { continue; };
                                let expected = multi_launcher::plugins::note::note_remove_action(note);
                                if slug == note.slug && action == expected {
                                    projected.insert(action.action.clone(), (action.clone(), note.clone()));
                                    admitted.push(action);
                                }
                            }
                            _ if action == multi_launcher::plugins::note::note_remove_command_action() => admitted.push(action),
                            _ => {}
                        }
                    }
                    if multi_launcher::plugins::note::note_version() != version { return Vec::new(); }
                    if let Ok(mut slot) = self.remove_projected.lock() {
                        *slot = Some((query.to_owned(), version, projected));
                    }
                    admitted
                });
            }
            if !matches!(command.as_str(), "list" | "open" | "search" | "alias" | "aliases") { return Vec::new(); }
            self.owner.lock().ok().and_then(|owner| owner.clone()).map_or_else(Vec::new, |plugin| {
                let Some(snapshot) = self.snapshots.current() else { return Vec::new(); };
                let version = snapshot.version;
                let mut projected: std::collections::HashMap<String, Vec<_>> = std::collections::HashMap::new();
                let rows: Vec<Action> = plugin.search_with_settings(query, &self.features).into_iter().filter(|action| {
                    let Ok(multi_launcher::commands::Command::Note(
                        multi_launcher::commands::NoteCommand::Open { slug },
                    )) = multi_launcher::commands::parse_action(action) else { return false; };
                    let Some(note) = snapshot.by_slug.get(&slug) else { return false; };
                    projected.entry(action.action.clone()).or_default().push((action.clone(), note.clone()));
                    true
                }).collect();
                if multi_launcher::plugins::note::note_version() != version { return Vec::new(); }
                if let Ok(mut slot) = self.projected.lock() { *slot = Some((query.to_owned(), version, projected)); }
                rows
            })
        }
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugins::note::note_command_suggestions(
            self.features.backlinks_enabled, self.features.aliases_enabled, self.features.templates_enabled,
        ).into_iter().filter(|row| installed_note_root_query(row)
            || *row == multi_launcher::plugins::note::quick_notes_command()
            || super::unused_note_assets::action("notes unused").as_ref() == Some(row)
        ).collect()
    }
}

fn template_list_name(action: &Action) -> Option<String> {
    let args = serde_json::from_str::<serde_json::Value>(action.args.as_deref()?).ok()?;
    let name = args.get("template")?.as_str()?;
    (name == action.label).then(|| name.to_owned())
}

impl QuickNotesBare {
    pub(super) fn fork_pinned(&self) -> Self {
        Self {
            features: self.features.clone(),
            owner: self.owner.clone(),
            snapshots: self.snapshots.clone(),
            ..Default::default()
        }
    }
    pub(super) fn pinned_stamp(&self, query: &str, slot: &TodoOwnerSlot) -> (u64, bool, bool, bool, Option<u64>) {
        let todos = (self.features.backlinks_enabled && note_mentions_query(query))
            .then(|| MentionTodos::checked(slot).map(|(_, snapshot)| snapshot.generation))
            .flatten();
        (multi_launcher::plugins::note::note_version(), self.features.backlinks_enabled,
            self.features.aliases_enabled, self.features.templates_enabled, todos)
    }

    pub(super) fn prepare_pinned_relationship(&mut self, query: &str, slot: &TodoOwnerSlot) -> bool {
        if !note_relationship_query(query) {
            return true;
        }
        let Some(owner) = self.owner.lock().ok().and_then(|owner| owner.clone()) else { return false; };
        let request = NoteRelationshipRequest {
            query: query.to_owned(),
            enabled: self.features.backlinks_enabled,
            owner,
            owner_slot: self.owner.clone(),
            todos: (self.features.backlinks_enabled && note_mentions_query(query)).then(|| MentionTodos {
                slot: slot.clone(),
                checked: MentionTodos::checked(slot),
            }),
        };
        self.relationship = request.project();
        self.current_relationship(query).is_some()
    }

    pub(super) fn pinned_source(&self, query: &str, action: &Action) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        if note_relationship_query(query) {
            self.current_relationship(query)?;
        }
        let projection = self.projected.lock().ok()?;
        let (projected_query, version, rows) = projection.as_ref()?;
        if projected_query != query || *version != multi_launcher::plugins::note::note_version() {
            return None;
        }
        let mut matches = rows.get(&action.action)?.iter().filter(|(row, _)| row == action);
        let (_, note) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let command = multi_launcher::commands::parse_action(action).ok()?;
        if !matches!(command, multi_launcher::commands::Command::Note(multi_launcher::commands::NoteCommand::Open { ref slug }) if slug == &note.slug) {
            return None;
        }
        Some((*version, note.clone()))
    }
    fn current_relationship(&self, effective: &str) -> Option<&NoteRelationshipProjection> {
        self.relationship.as_ref().filter(|projection| projection.query == effective
            && projection.enabled == self.features.backlinks_enabled
            && projection.todos.as_ref().is_none_or(MentionTodos::current)
            && projection.snapshot.version == multi_launcher::plugins::note::note_version())
    }

    fn note_remove_source(&self, effective: &str, action: &Action) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        let projection = self.remove_projected.lock().ok()?;
        let (query, version, rows) = projection.as_ref()?;
        if query != effective || *version != multi_launcher::plugins::note::note_version() { return None; }
        let (expected, note) = rows.get(&action.action)?;
        (expected == action).then(|| (*version, note.clone()))
    }
}

impl multi_launcher::plugin::Plugin for CalculatorMetadata {
    fn name(&self) -> &str { "calculator" }
    fn description(&self) -> &str { "Evaluate inline expressions and browse Calculator history" }
    fn capabilities(&self) -> &[&str] { self.0.capabilities() }
    fn search(&self, query: &str) -> Vec<Action> {
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        if !effective.trim().eq_ignore_ascii_case("calc pad") { return Vec::new(); }
        self.0.search(&effective)
    }
    fn commands(&self) -> Vec<Action> {
        self.0.commands().into_iter().filter(|action| matches!(action.action.as_str(), "query:= " | "query:= history" | "query:calc list" | "query:calc pad")).collect()
    }
}

impl CalculatorMetadata {
    pub(super) fn apply_save_on_enter(&mut self, enabled: bool) {
        multi_launcher::plugin::Plugin::apply_settings(
            &mut self.0,
            &serde_json::json!({"save_on_enter": enabled}),
        );
    }
}

#[cfg(windows)]
struct WindowsMetadata;
#[cfg(windows)]
impl multi_launcher::plugin::Plugin for WindowsMetadata {
    fn name(&self) -> &str { "windows" }
    fn description(&self) -> &str { "Switch windows (prefix: `win`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["win"] }
    fn search(&self, _: &str) -> Vec<Action> { Vec::new() }
    fn commands(&self) -> Vec<Action> {
        vec![Action { label: "win".into(), desc: "Windows".into(), action: "query:win ".into(), args: None }]
    }
}

#[derive(Default)]
struct LegacyMacroProvider {
    source: Option<multi_launcher::plugins::macros::MacrosPlugin>,
    projected: Arc<Vec<multi_launcher::plugins::macros::MacroEntry>>,
}

impl multi_launcher::plugin::Plugin for LegacyMacroProvider {
    fn name(&self) -> &str { "macros" }
    fn description(&self) -> &str { "Run command macros (prefix: `macro`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["macro"] }
    fn search(&self, query: &str) -> Vec<Action> {
        multi_launcher::plugins::macros::project_legacy_macro_search(&self.projected, query)
    }
}

struct FileSearchBarePlugin(multi_launcher::plugins::file_search::FileSearchPlugin);

impl multi_launcher::plugin::Plugin for FileSearchBarePlugin {
    fn name(&self) -> &str {
        "file_search"
    }
    fn description(&self) -> &str {
        "Open local File Search"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["fs"]
    }
    fn search(&self, query: &str) -> Vec<Action> {
        if query.trim().eq_ignore_ascii_case("fs") {
            multi_launcher::plugin::Plugin::search(&self.0, query)
        } else {
            Vec::new()
        }
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(&self.0)
    }
}

struct ClipboardModifyBare {
    catalog: multi_launcher::clipboard_modify::runtime::SharedClipboardModifierCatalog,
    ready: std::sync::atomic::AtomicBool,
    projected: std::sync::Mutex<Option<(String, Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>)>>,
}
impl multi_launcher::plugin::Plugin for ClipboardModifyBare {
    fn name(&self) -> &str { "clipboard_modify" }
    fn description(&self) -> &str { "Builds clipboard modification pipelines with prefix `cm`" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["cm"] }
    fn search(&self, query: &str) -> Vec<Action> {
        if self.ready.load(std::sync::atomic::Ordering::Acquire) {
            if let Ok(catalog) = self.catalog.read() {
                let catalog = catalog.clone();
                let rows = multi_launcher::plugins::clipboard_modify::search_with_catalog(query, &catalog);
                if let Ok(mut projected) = self.projected.lock() { *projected = Some((query.to_owned(), catalog)); }
                return rows;
            }
        }
        multi_launcher::plugins::clipboard_modify::bare_modify_opener(query).or_else(|| multi_launcher::plugins::clipboard_modify::bare_undo_action(query)).into_iter().collect()
    }
    fn commands(&self) -> Vec<Action> { multi_launcher::plugins::clipboard_modify::admitted_modify_commands() }
}

// Shell Search reads its store on the shared projection worker.
use super::shell_search::ShellSearch;

struct TempfileBare;
impl multi_launcher::plugin::Plugin for TempfileBare {
    fn name(&self) -> &str { "tempfile" }
    fn description(&self) -> &str { "Create a temporary file" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["tmp"] }
    fn search(&self, query: &str) -> Vec<Action> {
        if query.trim().eq_ignore_ascii_case("tmp") {
            multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::tempfile::TempfilePlugin, query)
        } else { multi_launcher::plugins::tempfile::immediate_create_action(query)
            .or_else(|| multi_launcher::plugins::tempfile::open_directory_action(query))
            .or_else(|| multi_launcher::plugins::tempfile::clear_action(query)).into_iter().collect() }
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::tempfile::TempfilePlugin)
            .into_iter().filter(|action| matches!(action.action.as_str(), "query:tmp" | "query:tmp new " | "query:tmp create " | "query:tmp open" | "query:tmp clear" | "query:tmp list" | "query:tmp rm ")).collect()
    }
}

struct MissingMetadata;
impl multi_launcher::plugin::Plugin for MissingMetadata {
    fn name(&self) -> &str { "missing" }
    fn description(&self) -> &str { "Check saved entries for missing targets" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn search(&self, _: &str) -> Vec<Action> { Vec::new() }
    fn commands(&self) -> Vec<Action> { vec![multi_launcher::plugins::missing::command_action()] }
}

pub(super) fn tempfile_rows(query: &str, enabled: Option<&HashSet<String>>, caps: Option<&std::collections::HashMap<String, Vec<String>>>) -> Vec<Action> {
    search_routed([&TempfileBare as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
        .into_iter().map(|(_, action)| action).collect()
}

struct ClipboardBare;
impl multi_launcher::plugin::Plugin for ClipboardBare {
    fn name(&self) -> &str { "clipboard" }
    fn description(&self) -> &str { "Provides clipboard history search (prefix: `cb`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["cb"] }
    fn search(&self, query: &str) -> Vec<Action> { multi_launcher::plugins::clipboard::bare_history_opener(query).into_iter().collect() }
    fn commands(&self) -> Vec<Action> { vec![Action { label: "cb".into(), desc: "Clipboard".into(), action: "query:cb".into(), args: None }] }
}

#[derive(Default)]
struct SnippetsBare {
    owner: std::sync::Mutex<Option<Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>>>,
    projected: std::sync::Mutex<Option<(String, multi_launcher::plugins::snippets::SnippetSearchSnapshot)>>,
    plain_aliases: std::sync::Mutex<Option<(Arc<Vec<multi_launcher::plugins::snippets::SnippetEntry>>, HashSet<String>)>>,
}
impl multi_launcher::plugin::Plugin for SnippetsBare {
    fn name(&self) -> &str { "snippets" }
    fn description(&self) -> &str { "Search saved text snippets (prefix: `cs`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["cs"] }
    fn always_search(&self) -> bool { true }
    fn search(&self, query: &str) -> Vec<Action> {
        if !snippet_query(query) { return Vec::new(); }
        if let Some(action) = multi_launcher::plugins::snippets::bare_dialog_opener(query) { return vec![action]; }
        let Some(owner) = self.owner.lock().ok().and_then(|owner| owner.clone()) else { return Vec::new(); };
        let snapshot = owner.snapshot();
        if !snapshot.healthy && !owner.allows_initial_create(&snapshot) { return Vec::new(); }
        let actions = multi_launcher::plugins::snippets::search_with_entries(query, &snapshot.entries);
        let has_run = actions.iter().any(|action| matches!(multi_launcher::commands::parse_action(action), Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(_)))));
        let plain = if !has_run { HashSet::new() } else if let Ok(mut cache) = self.plain_aliases.lock() {
            if cache.as_ref().is_none_or(|(entries, _)| !Arc::ptr_eq(entries, &snapshot.entries)) {
                let aliases = snapshot.entries.iter().filter_map(|entry| {
                    snippet_without_prompt(entry).then(|| entry.alias.clone())
                }).collect();
                *cache = Some((snapshot.entries.clone(), aliases));
            }
            cache.as_ref().map(|(_, aliases)| aliases.clone()).unwrap_or_default()
        } else { HashSet::new() };
        let rows = filter_projected_snippet_actions(actions, &snapshot.entries, Some(&plain));
        if let Ok(mut projected) = self.projected.lock() { *projected = Some((query.to_owned(), snapshot)); }
        rows
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugins::snippets::stock_search_commands()
    }
}

pub(super) fn snippet_query(query: &str) -> bool {
    multi_launcher::common::strip_prefix_ci(query.trim(), "cs").is_some()
}

fn snippet_without_prompt(entry: &multi_launcher::plugins::snippets::SnippetEntry) -> bool {
    matches!(multi_launcher::snippet_prompt::prepare(entry),
        Ok(multi_launcher::snippet_prompt::PreparedInvocation::Plain(_)
            | multi_launcher::snippet_prompt::PreparedInvocation::Automatic(_)
            | multi_launcher::snippet_prompt::PreparedInvocation::Prompted(_)))
}

fn projected_snippet_actions(query: &str, entries: &[multi_launcher::plugins::snippets::SnippetEntry], plain: Option<&HashSet<String>>) -> Vec<Action> {
    if !snippet_query(query) { return Vec::new(); }
    if let Some(opener) = multi_launcher::plugins::snippets::bare_dialog_opener(query) {
        return vec![opener];
    }
    filter_projected_snippet_actions(multi_launcher::plugins::snippets::search_with_entries(query, entries), entries, plain)
}

fn filter_projected_snippet_actions(actions: Vec<Action>, entries: &[multi_launcher::plugins::snippets::SnippetEntry], plain: Option<&HashSet<String>>) -> Vec<Action> {
    if actions.is_empty() { return actions; }
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    for entry in entries { *counts.entry(&entry.alias).or_default() += 1; }
    actions.into_iter()
        .filter(|action| match multi_launcher::commands::parse_action(action) {
            Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetAdd { alias, text })) => {
                !alias.is_empty() && !text.is_empty() && action.args.is_none()
                    && super::snippets::decode_typed_add_action(action).is_some()
            }
            Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetEdit(alias))) => {
                counts.get(alias.as_str()) == Some(&1)
            }
            Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetRemove(alias))) => {
                !alias.trim().is_empty() && counts.get(alias.as_str()) == Some(&1)
                    && action.desc == "Snippet" && action.args.is_none()
                    && action.label == format!("Remove snippet {alias}")
                    && action.action == format!("snippet:remove:{alias}")
            }
            Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(alias))) => {
                counts.get(alias.as_str()) == Some(&1) && plain.is_none_or(|plain| plain.contains(&alias))
            }
            _ => false,
        })
        .collect()
}

struct SnippetsProjection<'a>(&'a [multi_launcher::plugins::snippets::SnippetEntry]);
impl multi_launcher::plugin::Plugin for SnippetsProjection<'_> {
    fn name(&self) -> &str { "snippets" }
    fn description(&self) -> &str { "Search saved text snippets (prefix: `cs`)" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &["cs"] }
    fn always_search(&self) -> bool { true }
    fn search(&self, query: &str) -> Vec<Action> {
        projected_snippet_actions(query, self.0, None)
    }
}

pub(super) fn snippets_named_rows(query: &str, entries: &[multi_launcher::plugins::snippets::SnippetEntry], enabled: Option<&HashSet<String>>, caps: Option<&std::collections::HashMap<String, Vec<String>>>) -> Vec<Action> {
    let projection = SnippetsProjection(entries);
    search_routed([&projection as &dyn multi_launcher::plugin::Plugin], query, enabled, caps).into_iter().map(|(_, action)| action).collect()
}

pub(super) fn snippets_rows(
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Vec<Action> {
    search_routed([&SnippetsBare::default() as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
        .into_iter().map(|(_, action)| action).collect()
}

/// Providers admitted by GPUI Search, including the owners of watched stores.
#[derive(Default)]
struct PasteSequenceCatalogProvider {
    stock: multi_launcher::plugins::paste_sequence::PasteSequencePlugin,
    catalog: Mutex<multi_launcher::paste_sequence::SavedSequenceCatalog>,
}

impl multi_launcher::plugin::Plugin for PasteSequenceCatalogProvider {
    fn name(&self) -> &str { "paste_sequence" }
    fn description(&self) -> &str { self.stock.description() }
    fn capabilities(&self) -> &[&str] { self.stock.capabilities() }
    fn query_prefixes(&self) -> &[&str] { &["paste", "paste:open"] }
    fn commands(&self) -> Vec<Action> { self.stock.commands() }
    fn search(&self, query: &str) -> Vec<Action> {
        if super::paste_sequences::explicit_open_alias(query) {
            return super::paste_sequences::opener(query).into_iter().collect();
        }
        self.catalog.lock().map_or_else(
            |_| super::paste_sequences::opener(query).into_iter().collect(),
            |catalog| self.stock.search_catalog(query, &catalog),
        )
    }
}

#[cfg(test)]
#[test]
fn named_paste_catalog_keeps_explicit_open_aliases_non_executable() {
    use multi_launcher::paste_sequence::{SavedSequenceCatalog, SavedSequenceSummary, SequenceId};
    use multi_launcher::plugin::Plugin as _;
    let providers = InstalledLauncherProviders::test_without_persisted_providers();
    let id = SequenceId::from_raw(9).unwrap();
    assert!(providers.publish_paste_sequence_catalog(SavedSequenceCatalog {
        revision: 1,
        sequences: vec![SavedSequenceSummary { id, name: "Daily reply".into(), step_count: 1 }],
    }));
    let rows = providers.paste_sequences.search("paste daily");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(super::paste_sequences::named_id("paste daily", row), Some(id));
    assert!(providers.paste_sequence_row_current("paste daily", row, None, None));
    for alias in ["paste open", "paste:open", "paste :open"] {
        assert_eq!(providers.paste_sequences.search(alias), [multi_launcher::plugins::paste_sequence::open_action()]);
        assert!(!providers.paste_sequence_row_current(alias, row, None, None));
    }
    assert!(providers.publish_paste_sequence_catalog(SavedSequenceCatalog { revision: 2, sequences: Vec::new() }));
    assert!(!providers.paste_sequence_row_current("paste daily", row, None, None));
}

pub(super) struct InstalledLauncherProviders {
    pub(super) browser_tabs: super::browser_tabs::Owner,
    pub(super) sysinfo: super::sysinfo_search::Owner,
    pub(super) processes: super::process_search::Owner,
    pub(super) ip: super::ip_search::Owner,
    pub(super) network: super::network_search::Owner,
    pub(super) layout: super::layout_preview::Owner,
    pub(super) virtual_desktop: super::virtual_desktop_search::Owner,
    pub(super) history: super::history_search::Provider,
    missing: MissingMetadata,
    pub(super) hash_generator: multi_launcher::plugins::hash_generator::HashGeneratorPlugin,
    settings: multi_launcher::plugins::settings::SettingsPlugin,
    help: multi_launcher::plugins::help::HelpPlugin,
    favorites: super::favorite_search::Provider,
    activity: multi_launcher::plugins::activity::ActivityPlugin,
    media: multi_launcher::plugins::media::MediaPlugin,
    timestamp: multi_launcher::plugins::timestamp::TimestampPlugin,
    task_manager: multi_launcher::plugins::task_manager::TaskManagerPlugin,
    keys: multi_launcher::plugins::keys::KeysPlugin,
    notification_inbox: multi_launcher::plugins::notification_inbox::NotificationInboxPlugin,
    json_utility: multi_launcher::plugins::json_utility::JsonUtilityPlugin,
    xml_toolkit: multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin,
    regex_tester: multi_launcher::plugins::regex_tester::RegexTesterPlugin,
    markdown_studio: multi_launcher::plugins::markdown_studio::MarkdownStudioPlugin,
    diagram_studio: multi_launcher::plugins::diagram_studio::DiagramStudioPlugin,
    qr: multi_launcher::plugins::qr::QrPlugin,
    table_utility: multi_launcher::plugins::table_utility::TableUtilityPlugin,
    csv: multi_launcher::plugins::csv::CsvPlugin,
    screenshot: ScreenshotProvider,
    pinboard: StaticPinboard,
    image_crop: multi_launcher::plugins::crop::CropPlugin,
    pub(super) color_picker: multi_launcher::plugins::color_picker::ColorPickerPlugin,
    pub(super) mouse: multi_launcher::plugins::mouse::MousePlugin,
    screen_draw: ScreenDrawBare,
    timer: TimerBare,
    pub(super) stopwatch: multi_launcher::plugins::stopwatch::StopwatchPlugin,
    calendar: CalendarBare,
    todo_view: TodoViewBare,
    mouse_gestures: MouseGestureEdit,
    clipboard: ClipboardBare,
    snippets: SnippetsBare,
    pub(super) shell: ShellSearch,
    tempfile: TempfileBare,
    clipboard_modify: ClipboardModifyBare,
    paste_sequences: PasteSequenceCatalogProvider,
    file_search: FileSearchBarePlugin,
    pub(super) mkmacro: super::mkmacro::named::Provider,
    legacy_macros: LegacyMacroProvider,
    folder_size: multi_launcher::plugins::folder_size::FolderSizePlugin,
    diff: super::diff_view::DiffOpener,
    batch_rename: multi_launcher::plugins::batch_rename::BatchRenamePlugin,
    search_replace: multi_launcher::plugins::search_replace::SearchReplacePlugin,
    #[cfg(windows)]
    file_operations: multi_launcher::plugins::file_operations::FileOperationsPlugin,
    explorer_tabs: multi_launcher::plugins::ExplorerTabsManager,
    hotfolder: multi_launcher::plugins::hotfolder::HotFolderPlugin,
    duplicate_finder: multi_launcher::plugins::duplicate_finder::DuplicateFinderPlugin,
    #[cfg(windows)]
    zip_extractor: multi_launcher::plugins::zip_extractor::ZipExtractorPlugin,
    quick_notes: QuickNotesBare,
    pub(super) link: super::link_search::LinkSearch,
    multi_manager: multi_launcher::plugins::multi_manager::MultiManagerPlugin,
    #[cfg(windows)]
    file_lock: multi_launcher::plugins::file_lock::FileLockPlugin,
    calculator: CalculatorMetadata,
    dropcalc: multi_launcher::plugins::dropcalc::DropCalcPlugin,
    #[cfg(windows)]
    windows: WindowsMetadata,
    date_arithmetic: multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin,
    pub(super) password_opener: super::password_generator::PasswordOpener,
    pub(super) random: super::random_search::Provider,
    base_convert: multi_launcher::plugins::base_convert::BaseConvertPlugin,
    unit_convert: multi_launcher::plugins::unit_convert::UnitConvertPlugin,
    convert_panel: multi_launcher::plugins::convert_panel::ConvertPanelPlugin,
    text_case: multi_launcher::plugins::text_case::TextCasePlugin,
    emoji: multi_launcher::plugins::emoji::EmojiPlugin,
    asciiart: multi_launcher::plugins::asciiart::AsciiArtPlugin,
    lorem: multi_launcher::plugins::lorem::LoremPlugin,
    #[cfg(windows)]
    downloads_triage: multi_launcher::plugins::downloads_triage::DownloadsTriagePlugin,
    folders: Option<Arc<multi_launcher::plugins::folders::FoldersPlugin>>,
    bookmarks: Option<Arc<multi_launcher::plugins::bookmarks::BookmarksPlugin>>,
    pub(super) omni: Arc<super::omni_search::Provider>,
    pub(super) association_watch: Arc<super::omni_search::AssociationWatch>,
    pub(super) notes_wake: Arc<super::HashWakeSignal>,
    pub(super) notes_started: Arc<std::sync::atomic::AtomicBool>,
    pub(super) notes_worker: Arc<std::sync::Mutex<Vec<std::thread::JoinHandle<()>>>>,
    pub(super) notes_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl Drop for InstalledLauncherProviders {
    fn drop(&mut self) { self.association_watch.close(); self.notes_wake.close(); }
}

#[derive(Clone)]
pub(super) struct AssociationAuthority {
    watch: Arc<super::omni_search::AssociationWatch>,
    source: Option<super::omni_search::Source>,
    revision: u64,
}

impl AssociationAuthority {
    pub(super) fn current(&self) -> bool {
        use super::omni_search::Source;
        let revision = match self.source {
            Some(Source::Folder) => self.watch.folders_revision.load(Ordering::Acquire),
            Some(Source::Bookmark) => self.watch.bookmarks_revision.load(Ordering::Acquire),
            None => 0,
        };
        revision == self.revision
    }
}

impl InstalledLauncherProviders {
    pub(super) fn association_authority(&self, kind: super::external_launch::AssociationKind,
        query: &str, action: &Action, enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>) -> Option<AssociationAuthority> {
        use super::external_launch::AssociationKind;
        let name = match kind {
            AssociationKind::Folder => "folders",
            AssociationKind::Bookmark => "bookmarks",
            AssociationKind::Web(provider) => provider.plugin().name(),
            _ => return None,
        };
        if enabled.is_some_and(|set| !set.contains(name))
            || !multi_launcher::settings::provider_search_capability_enabled(caps, name) { return None; }
        let source = match kind {
            AssociationKind::Folder => Some(super::omni_search::Source::Folder),
            AssociationKind::Bookmark => Some(super::omni_search::Source::Bookmark),
            AssociationKind::Web(_) => None,
            _ => return None,
        };
        let authority = AssociationAuthority { watch: self.association_watch.clone(), source,
            revision: self.association_revision(source) };
        let current = match kind {
            AssociationKind::Folder => self.folders.as_ref().is_some_and(|provider|
                search_routed([provider.as_ref() as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
                    .iter().filter(|(name, row)| name == "folders" && row == action).count() == 1),
            AssociationKind::Bookmark => self.bookmarks.as_ref().is_some_and(|provider|
                search_routed([provider.as_ref() as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
                    .iter().filter(|(name, row)| name == "bookmarks" && row == action).count() == 1),
            AssociationKind::Web(provider) => search_routed([provider.plugin()], query, enabled, caps)
                .iter().filter(|(name, row)| WebProvider::from_name(name) == Some(provider) && row == action).count() == 1,
            _ => false,
        };
        (current && authority.current()).then_some(authority)
    }

    fn association_revision(&self, source: Option<super::omni_search::Source>) -> u64 {
        match source {
            Some(super::omni_search::Source::Folder) => self.association_watch.folders_revision.load(Ordering::Acquire),
            Some(super::omni_search::Source::Bookmark) => self.association_watch.bookmarks_revision.load(Ordering::Acquire),
            None => 0,
        }
    }
    /// Resolve a gesture editor list without replacing the foreground Search
    /// projection. The caller supplies current membership and capability gates.
    pub(super) fn gesture_action_choices(
        &self, name: &str, filter: &str, todo: &TodoOwnerSlot,
        enabled: Option<&HashSet<String>>,
        caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> Vec<Action> {
        use multi_launcher::plugin::Plugin;
        let Some(plugin) = self.plugins().find(|plugin| plugin.name() == name) else {
            return Vec::new();
        };
        if enabled.is_some_and(|set| !set.contains(name))
            || !multi_launcher::settings::provider_search_capability_enabled(caps, name)
        {
            return Vec::new();
        }
        multi_launcher::mouse_gestures::action_source::resolve_action_source(
            name, filter, |query| match name {
                "folders" => self.folders.as_ref().map(|p| p.search(query)).unwrap_or_default(),
                "bookmarks" => self.bookmarks.as_ref().map(|p| p.search(query)).unwrap_or_default(),
                "notes" => self.pinned_notes().map(|p| p.search(query)).unwrap_or_default(),
                "todo" => {
                    let Some((_, snapshot)) = MentionTodos::checked(todo) else { return Vec::new(); };
                    let filter = multi_launcher::common::strip_prefix_ci(query, "todo list")
                        .or_else(|| multi_launcher::common::strip_prefix_ci(query, "todo"));
                    filter.map(|filter| multi_launcher::plugins::todo::project_todo_list(&snapshot.entries, filter))
                        .unwrap_or_default()
                }
                "snippets" if snippet_query(query) => self.snippets.owner.lock().ok().and_then(|owner| owner.clone())
                    .map(|owner| owner.snapshot()).filter(|snapshot| snapshot.healthy)
                    .map(|snapshot| multi_launcher::plugins::snippets::search_with_entries(query, &snapshot.entries))
                    .unwrap_or_default(),
                "clipboard" => multi_launcher::plugins::clipboard::project_history_list(query,
                    &multi_launcher::plugins::clipboard::load_history(multi_launcher::plugins::clipboard::CLIPBOARD_FILE).unwrap_or_default()),
                "emoji" => plugin.search(query),
                _ => Vec::new(),
            }, || plugin.commands(),
        )
    }
    /// Read-only projection for the radial query surface. Each admitted owner
    /// must either supply a projection or prove this particular query empty.
    pub(super) fn retained_projection(
        &self, plugin: &dyn multi_launcher::plugin::Plugin, query: &str,
    ) -> Result<Vec<Action>, String> {
        use multi_launcher::plugin::Plugin;
        let name = plugin.name();
        if name == "snippets" {
            if !snippet_query(query) { return Ok(Vec::new()); }
            if let Some(action) = multi_launcher::plugins::snippets::bare_dialog_opener(query) {
                return Ok(vec![action]);
            }
            let owner = self.snippets_owner().ok_or_else(|| "The snippet catalog has not loaded".to_owned())?;
            let snapshot = owner.snapshot();
            if !snapshot.healthy && !owner.allows_initial_create(&snapshot) {
                return Err("The snippet catalog is unavailable".to_owned());
            }
            return Ok(projected_snippet_actions(query, &snapshot.entries, None));
        }
        // These providers construct results from immutable configuration and
        // query text. Stateful providers use their snapshot APIs below.
        macro_rules! stateless {
            ($($field:ident),* $(,)?) => {$(
                if name == Plugin::name(&self.$field) {
                    return Ok(Plugin::search(&self.$field, query));
                }
            )*};
        }
        stateless!(
            hash_generator, settings, help, activity, media, timestamp, task_manager, keys, notification_inbox,
            json_utility, xml_toolkit, regex_tester, markdown_studio,
            diagram_studio, qr, table_utility, csv, image_crop, color_picker,
            screenshot, pinboard, screen_draw, timer, calendar, todo_view,
            clipboard, tempfile, diff, password_opener,
            folder_size, batch_rename, search_replace, explorer_tabs,
            hotfolder, duplicate_finder, multi_manager, dropcalc,
            base_convert, unit_convert, convert_panel, text_case, emoji,
            asciiart, lorem,
        );
        #[cfg(windows)]
        stateless!(file_operations, file_lock, zip_extractor, downloads_triage);
        if let Some(web) = WebProvider::from_name(name) {
            return Ok(match web {
                WebProvider::Google => Plugin::search(&multi_launcher::plugins_builtin::WebSearchPlugin, query),
                WebProvider::Reddit => Plugin::search(&multi_launcher::plugins::reddit::RedditPlugin, query),
                WebProvider::Runescape => Plugin::search(&multi_launcher::plugins::runescape::RunescapeSearchPlugin, query),
                WebProvider::Weather => Plugin::search(&multi_launcher::plugins::weather::WeatherPlugin, query),
                WebProvider::Wikipedia => Plugin::search(&multi_launcher::plugins::wikipedia::WikipediaPlugin, query),
                WebProvider::Youtube => Plugin::search(&multi_launcher::plugins::youtube::YoutubePlugin, query),
            });
        }
        match name {
            "ip" => {
                let effective = multi_launcher::common::query::split_action_filters(query).0;
                return Ok(Plugin::search(&self.ip, &effective));
            }
            "favorites" => {
                let browse = Plugin::search(&multi_launcher::plugins::fav::FavBrowsePlugin, query);
                if !browse.is_empty() { return Ok(browse); }
                if ["fav add", "fav rm"].iter().any(|prefix|
                    multi_launcher::common::strip_prefix_ci(query.trim(), prefix).is_some())
                    || multi_launcher::common::strip_prefix_ci(query.trim(), "fav ").is_none() {
                    return Ok(Vec::new());
                }
            }
            "calculator" => {
                if query.trim().eq_ignore_ascii_case("calc pad") {
                    return Ok(Plugin::search(&self.calculator, query));
                }
                if !super::calculator_search::eligible_query(query) {
                    return Ok(Vec::new());
                }
            }
            "mouse_gestures" => {
                if ["mg edit", "mg add", "mg settings"].iter().any(|q| query.trim().eq_ignore_ascii_case(q)) {
                    return Ok(Plugin::search(&self.mouse_gestures, query));
                }
                if !["mg list", "mg find", "mg where", "mg conflicts"].iter().any(|prefix|
                    multi_launcher::common::strip_prefix_ci(query.trim(), prefix).is_some()) {
                    return Ok(Vec::new());
                }
            }
            "recording" => return Ok(Plugin::search(&multi_launcher::plugins::recording::RecordingPlugin, query)),
            "image_compare" => return Ok(Plugin::search(&multi_launcher::plugins::image_compare::ImageComparePlugin, query)),
            "brightness" => return Ok(Plugin::search(&multi_launcher::plugins::brightness::BrightnessPlugin, query)),
            "volume" => return Ok(Plugin::search(&multi_launcher::plugins::volume::VolumeDialogPlugin, query)),
            "ocr" => return Ok(Plugin::search(&multi_launcher::plugins::ocr::OcrPlugin, query)),
            "data" => return Ok(Plugin::search(&super::data_health_host::HealthProvider, query)),
            "system" => return Ok(Plugin::search(&super::system_search::Provider, query)),
            _ => {}
        }
        if name == "random" && !query.trim().eq_ignore_ascii_case("password") {
            return Ok(Vec::new());
        }
        let starts = |prefix: &str| multi_launcher::common::strip_prefix_ci(query.trim(), prefix).is_some();
        // These owners' foreground searches can publish projections, load
        // stores or sample the system. Only bypass them for queries their
        // own grammars reject.
        let empty = match name {
            "missing" => return super::missing_search::retained_metadata(query),
            "favorites" | "calculator" => false,
            "omni_search" => multi_launcher::plugins::omni_search::omni_query_term(query).is_none(),
            "date_arithmetic" => !starts("date"),
            "stopwatch" => !starts("sw"),
            "layout" => !starts("layout"),
            "data" => !starts("data"),
            "link" => !starts("link"),
            "history" => !starts("hi"),
            // The retained Process adapter is routed globally because it does
            // not expose prefix metadata. Its stock parser can prove unrelated
            // queries empty without publishing a foreground process snapshot.
            "processes" => !multi_launcher::plugins::processes::ProcessesPlugin::is_process_query(query),
            // The remaining installed adapters route by explicit prefix.
            "notes" | "screenshot" | "pinboard" | "screen_draw" | "timer"
            | "calendar" | "todo" | "mouse_gestures" | "clipboard"
            | "snippets" | "shell" | "tempfile" | "browser_tabs" | "sysinfo"
            | "network" | "clipboard_modify" | "paste_sequence" | "file_search"
            | "mkmacro" | "macros" | "diff" | "random" | "windows"
            | "recording" | "image_compare" | "brightness" | "volume"
            | "ocr" | "folders" | "bookmarks" => false,
            _ => false,
        };
        if empty { Ok(Vec::new()) } else {
            Err(format!("{name} requires its retained owner projection"))
        }
    }
    pub(super) fn note_relationship_request(&self, effective: &str, slot: &TodoOwnerSlot) -> Option<NoteRelationshipRequest> {
        if !note_relationship_query(effective) || self.quick_notes.current_relationship(effective).is_some()
            || self.quick_notes.owner.lock().ok()?.is_none() {
            return None;
        }
        Some(NoteRelationshipRequest {
            query: effective.to_owned(),
            enabled: self.quick_notes.features.backlinks_enabled,
            owner: self.quick_notes.owner.lock().ok()?.clone()?,
            owner_slot: self.quick_notes.owner.clone(),
            todos: if self.quick_notes.features.backlinks_enabled && note_mentions_query(effective) {
                Some(MentionTodos { slot: slot.clone(), checked: MentionTodos::checked(slot) })
            } else { None },
        })
    }

    /// Capture a separate request without reading or changing foreground projections.
    pub(super) fn radial_note_relationship_request(&self, effective: &str, slot: &TodoOwnerSlot) -> Option<NoteRelationshipRequest> {
        if !note_relationship_query(effective) { return None; }
        let owner = self.quick_notes.owner.lock().ok()?.clone()?;
        Some(NoteRelationshipRequest {
            query: effective.to_owned(), enabled: self.quick_notes.features.backlinks_enabled, owner,
            owner_slot: self.quick_notes.owner.clone(),
            todos: (self.quick_notes.features.backlinks_enabled && note_mentions_query(effective))
                .then(|| MentionTodos { slot: slot.clone(), checked: MentionTodos::checked(slot) }),
        })
    }

    pub(super) fn radial_note_relationship_current(&self, projection: &NoteRelationshipProjection, effective: &str) -> bool {
        projection.query == effective && projection.enabled == self.quick_notes.features.backlinks_enabled
            && projection.snapshot.version == multi_launcher::plugins::note::note_version()
            && projection.todos.as_ref().is_none_or(MentionTodos::current)
            && self.quick_notes.owner.lock().ok().and_then(|owner| owner.clone())
                .is_some_and(|owner| Arc::ptr_eq(&owner, &projection.owner))
    }

    pub(super) fn install_note_relationship(&mut self, projection: NoteRelationshipProjection) -> bool {
        if projection.snapshot.version != multi_launcher::plugins::note::note_version()
            || projection.todos.as_ref().is_some_and(|basis| !basis.current())
            || projection.enabled != self.quick_notes.features.backlinks_enabled { return false; }
        self.quick_notes.relationship = Some(projection);
        true
    }

    pub(super) fn mention_todos(&self, effective: &str) -> Option<(u64, MentionTodos)> {
        let projection = self.quick_notes.current_relationship(effective)?;
        Some((projection.snapshot.version, projection.todos.clone()?))
    }

    pub(super) fn configure_note_features(&mut self, settings: multi_launcher::plugins::note::NotePluginSettings) {
        let old = &self.quick_notes.features;
        if old.backlinks_enabled != settings.backlinks_enabled
            || old.aliases_enabled != settings.aliases_enabled
            || old.templates_enabled != settings.templates_enabled
        {
            // Keep the installed watcher and snapshots, but retire every row
            // receipt so an off/on cycle cannot revive an earlier projection.
            self.quick_notes = self.quick_notes.fork_pinned();
        }
        self.quick_notes.features = settings;
    }
    pub(super) fn apply_calculator_save_on_enter(&mut self, enabled: bool) {
        self.calculator.apply_save_on_enter(enabled);
    }

    pub(super) fn install_legacy_macro_source(&mut self, path: &std::path::Path) {
        if let Some(path) = path.to_str() {
            self.legacy_macros.source = Some(multi_launcher::plugins::macros::MacrosPlugin::new_for_path(path));
        }
    }

    pub(super) fn prepare_legacy_macro_projection(&mut self, query: &str) {
        let (base, _) = multi_launcher::common::query::split_action_filters(query);
        if multi_launcher::common::strip_prefix_ci(base.trim(), "macro ").is_none() {
            return;
        }
        if let Some(source) = &self.legacy_macros.source {
            let entries = source.snapshot();
            if *self.legacy_macros.projected != entries {
                self.legacy_macros.projected = Arc::new(entries);
            }
        }
    }

    pub(super) fn legacy_macro_projection(&self) -> Arc<Vec<multi_launcher::plugins::macros::MacroEntry>> {
        self.legacy_macros.projected.clone()
    }

    pub(super) fn publish_paste_sequence_catalog(&self, catalog: multi_launcher::paste_sequence::SavedSequenceCatalog) -> bool {
        let Ok(mut current) = self.paste_sequences.catalog.lock() else { return false; };
        if *current == catalog || current.revision > catalog.revision { return false; }
        *current = catalog;
        true
    }

    pub(super) fn adopt_paste_sequence_catalog(&self, catalog: multi_launcher::paste_sequence::SavedSequenceCatalog) -> bool {
        let Ok(mut current) = self.paste_sequences.catalog.lock() else { return false; };
        if current.revision > catalog.revision || (current.revision == catalog.revision && *current != catalog) { return false; }
        *current = catalog;
        true
    }

    pub(super) fn paste_sequence_row_current(&self, query: &str, action: &Action,
        enabled: Option<&HashSet<String>>, capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        if !super::paste_sequences::current_provider(query, action, enabled, capabilities) { return false; }
        super::paste_sequences::named_id(query, action).is_none_or(|id| self.paste_sequences.catalog.lock().is_ok_and(|catalog| {
            catalog.sequences.iter().any(|sequence| sequence.id == id && sequence.name == action.label)
        }))
    }
    #[cfg(test)]
    pub(super) fn install_test_link_note(&self, note: multi_launcher::plugins::note::Note) {
        let snapshot = NoteSnapshot {
            version: multi_launcher::plugins::note::note_version(),
            by_slug: HashMap::from([(note.slug.clone(), Arc::new(note))]),
        };
        *self.quick_notes.snapshots.0.lock().unwrap() = Some(Arc::new(snapshot));
    }

    #[cfg(test)]
    pub(super) fn install_test_note_remove_row(
        &self,
        query: &str,
        note: multi_launcher::plugins::note::Note,
    ) -> Action {
        let note = Arc::new(note);
        let action = multi_launcher::plugins::note::note_remove_action(&note);
        let rows = std::collections::HashMap::from([(
            action.action.clone(),
            (action.clone(), note),
        )]);
        if let Ok(mut slot) = self.quick_notes.remove_projected.lock() {
            *slot = Some((
                query.to_owned(),
                multi_launcher::plugins::note::note_version(),
                rows,
            ));
        }
        action
    }

    pub(super) fn note_source(&self, effective: &str, action: &Action) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        if note_relationship_query(effective) { self.quick_notes.current_relationship(effective)?; }
        let projection = self.quick_notes.projected.lock().ok()?;
        let (query, version, rows) = projection.as_ref()?;
        if query != effective || *version != multi_launcher::plugins::note::note_version() { return None; }
        let (_, note) = rows.get(&action.action)?.iter().find(|(expected, _)| expected == action)?;
        Some((*version, note.clone()))
    }
    pub(super) fn note_remove_source(&self, effective: &str, action: &Action) -> Option<(u64, Arc<multi_launcher::plugins::note::Note>)> {
        self.quick_notes.note_remove_source(effective, action)
    }
    pub(super) fn note_query_row(&self, effective: &str, action: &Action, templates_enabled: bool) -> bool {
        if note_relationship_query(effective) {
            let Some(projection) = self.quick_notes.current_relationship(effective) else { return false; };
            return projection.query_rows.get(&action.action).and_then(|rows| rows.get(&action.args))
                .is_some_and(|&index| projection.rows[index] == *action)
                && self.quick_notes.projected.lock().ok().is_some_and(|slot| slot.as_ref()
                    .is_some_and(|(query, version, _)| query == effective && *version == projection.snapshot.version));
        } else if installed_note_root_query(action) {
            if ((action.action == "query:note templates" || action.action == "query:note template list") && !templates_enabled)
                || (matches!(action.action.as_str(), "query:note backlinks " | "query:note mentions ") && !self.quick_notes.features.backlinks_enabled)
                || (matches!(action.action.as_str(), "query:note alias " | "query:note aliases") && !self.quick_notes.features.aliases_enabled) {
                return false;
            }
        } else if bare_notes_query(effective) || action.action != "query:note new " {
            return false;
        } else if action.args.is_some() {
            let Some(name) = template_list_name(action) else { return false; };
            if !templates_enabled || multi_launcher::plugins::note::get_template(&name).is_none() {
                return false;
            }
        } else if action.label != "note new" {
            return false;
        }
        self.quick_notes.note_queries_projected.lock().ok().is_some_and(|projection| {
            projection.as_ref().is_some_and(|(query, rows)| query == effective && rows.contains(action))
        })
    }
    pub(super) fn note_new_source(&self, effective: &str, action: &Action) -> Option<u64> {
        let slot = self.quick_notes.new_projected.lock().ok()?;
        let (query, version, rows) = slot.as_ref()?;
        (query == effective && *version == multi_launcher::plugins::note::note_version() && rows.contains(action)).then_some(*version)
    }
    pub(super) fn notes_owner(&self) -> Arc<std::sync::Mutex<Option<Arc<multi_launcher::plugins::note::NotePlugin>>>> {
        self.quick_notes.owner.clone()
    }
    pub(super) fn install_snippets_owner(&self, owner: Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>) {
        if let Ok(mut current) = self.snippets.owner.lock() { *current = Some(owner); }
    }
    pub(super) fn snippets_owner(&self) -> Option<Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>> {
        self.snippets.owner.lock().ok()?.clone()
    }
    pub(super) fn take_snippets_projection(&self) -> Option<(String, multi_launcher::plugins::snippets::SnippetSearchSnapshot)> {
        self.snippets.projected.lock().ok()?.take()
    }
    pub(super) fn clipboard_modify_ready(&self) {
        self.clipboard_modify.ready.store(true, std::sync::atomic::Ordering::Release);
    }
    pub(super) fn take_clipboard_modify_projection(&self) -> Option<(String, Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>)> {
        self.clipboard_modify.projected.lock().ok()?.take()
    }
    pub(super) fn clipboard_modify_catalog(&self) -> multi_launcher::clipboard_modify::runtime::SharedClipboardModifierCatalog {
        self.clipboard_modify.catalog.clone()
    }
    #[cfg(not(test))]
    pub(super) fn new(enabled_plugins: Option<&HashSet<String>>) -> Self {
        use super::omni_search::{AssociationWatch, Source};
        let watch = Arc::new(AssociationWatch::default());
        Self::with_providers(
            Some(multi_launcher::plugins::folders::FoldersPlugin::new_with_wake(watch.callback(Source::Folder))),
            Some(multi_launcher::plugins::bookmarks::BookmarksPlugin::new_with_wake(watch.callback(Source::Bookmark))),
            enabled_plugins.is_none_or(|enabled| enabled.contains("favorites")),
            watch,
        )
    }

    fn with_providers(
        folders: Option<multi_launcher::plugins::folders::FoldersPlugin>,
        bookmarks: Option<multi_launcher::plugins::bookmarks::BookmarksPlugin>,
        watch_favorites: bool,
        association_watch: Arc<super::omni_search::AssociationWatch>,
    ) -> Self {
        let folders = folders.map(Arc::new);
        let bookmarks = bookmarks.map(Arc::new);
        let quick_notes = QuickNotesBare::default();
        let omni = super::omni_search::Provider::new(folders.clone(), bookmarks.clone(), quick_notes.owner.clone(), quick_notes.snapshots.clone());
        Self {
            history: super::history_search::Provider::default(),
            missing: MissingMetadata,
            browser_tabs: super::browser_tabs::Owner::default(),
            sysinfo: super::sysinfo_search::Owner::default(),
            processes: super::process_search::Owner::default(),
            ip: super::ip_search::Owner::default(),
            network: super::network_search::Owner::default(),
            layout: super::layout_preview::Owner::default(),
            virtual_desktop: super::virtual_desktop_search::Owner::default(),
            omni: Arc::new(omni),
            association_watch,
            notes_wake: Arc::new(super::HashWakeSignal::default()),
            notes_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            notes_worker: Arc::new(std::sync::Mutex::new(Vec::new())),
            notes_error: Arc::new(std::sync::Mutex::new(None)),
            hash_generator: multi_launcher::plugins::hash_generator::HashGeneratorPlugin,
            settings: multi_launcher::plugins::settings::SettingsPlugin,
            help: multi_launcher::plugins::help::HelpPlugin,
            favorites: super::favorite_search::Provider::new(watch_favorites),
            activity: multi_launcher::plugins::activity::ActivityPlugin,
            media: multi_launcher::plugins::media::MediaPlugin,
            timestamp: multi_launcher::plugins::timestamp::TimestampPlugin,
            task_manager: multi_launcher::plugins::task_manager::TaskManagerPlugin,
            keys: multi_launcher::plugins::keys::KeysPlugin,
            notification_inbox: multi_launcher::plugins::notification_inbox::NotificationInboxPlugin,
            json_utility: multi_launcher::plugins::json_utility::JsonUtilityPlugin,
            xml_toolkit: multi_launcher::plugins::xml_toolkit::XmlToolkitPlugin,
            regex_tester: multi_launcher::plugins::regex_tester::RegexTesterPlugin,
            markdown_studio: multi_launcher::plugins::markdown_studio::MarkdownStudioPlugin,
            diagram_studio: multi_launcher::plugins::diagram_studio::DiagramStudioPlugin,
            qr: multi_launcher::plugins::qr::QrPlugin,
            table_utility: multi_launcher::plugins::table_utility::TableUtilityPlugin,
            csv: multi_launcher::plugins::csv::CsvPlugin,
            screenshot: ScreenshotProvider,
            pinboard: StaticPinboard,
            image_crop: multi_launcher::plugins::crop::CropPlugin,
            color_picker: multi_launcher::plugins::color_picker::ColorPickerPlugin::default(),
            mouse: multi_launcher::plugins::mouse::MousePlugin,
            screen_draw: ScreenDrawBare,
            timer: TimerBare,
            stopwatch: multi_launcher::plugins::stopwatch::StopwatchPlugin::default(),
            calendar: CalendarBare,
            todo_view: TodoViewBare,
            mouse_gestures: MouseGestureEdit,
            clipboard: ClipboardBare,
            snippets: SnippetsBare::default(),
            shell: ShellSearch::default(),
            tempfile: TempfileBare,
            clipboard_modify: ClipboardModifyBare {
                catalog: multi_launcher::clipboard_modify::runtime::shared_default_catalog(),
                ready: std::sync::atomic::AtomicBool::new(false),
                projected: std::sync::Mutex::new(None),
            },
            paste_sequences: PasteSequenceCatalogProvider::default(),
            mkmacro: super::mkmacro::named::Provider::default(),
            legacy_macros: LegacyMacroProvider::default(),
            file_search: FileSearchBarePlugin(
                multi_launcher::plugins::file_search::FileSearchPlugin::default(),
            ),
            folder_size: multi_launcher::plugins::folder_size::FolderSizePlugin,
            diff: super::diff_view::DiffOpener::default(),
            batch_rename: multi_launcher::plugins::batch_rename::BatchRenamePlugin,
            search_replace: multi_launcher::plugins::search_replace::SearchReplacePlugin,
            #[cfg(windows)]
            file_operations: multi_launcher::plugins::file_operations::FileOperationsPlugin,
            explorer_tabs: multi_launcher::plugins::ExplorerTabsManager,
            hotfolder: multi_launcher::plugins::hotfolder::HotFolderPlugin,
            duplicate_finder: multi_launcher::plugins::duplicate_finder::DuplicateFinderPlugin,
            #[cfg(windows)]
            zip_extractor: multi_launcher::plugins::zip_extractor::ZipExtractorPlugin,
            link: super::link_search::LinkSearch::new(quick_notes.snapshots.clone()),
            quick_notes,
            multi_manager: multi_launcher::plugins::multi_manager::MultiManagerPlugin,
            #[cfg(windows)]
            file_lock: multi_launcher::plugins::file_lock::FileLockPlugin,
            calculator: CalculatorMetadata(multi_launcher::plugins_builtin::CalculatorPlugin::default()),
            dropcalc: multi_launcher::plugins::dropcalc::DropCalcPlugin,
            #[cfg(windows)]
            windows: WindowsMetadata,
            date_arithmetic: multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin,
            password_opener: super::password_generator::PasswordOpener::default(),
            random: super::random_search::Provider::default(),
            base_convert: multi_launcher::plugins::base_convert::BaseConvertPlugin,
            unit_convert: multi_launcher::plugins::unit_convert::UnitConvertPlugin,
            convert_panel: multi_launcher::plugins::convert_panel::ConvertPanelPlugin,
            text_case: multi_launcher::plugins::text_case::TextCasePlugin,
            emoji: multi_launcher::plugins::emoji::EmojiPlugin::default(),
            asciiart: multi_launcher::plugins::asciiart::AsciiArtPlugin::default(),
            lorem: multi_launcher::plugins::lorem::LoremPlugin,
            #[cfg(windows)]
            downloads_triage: multi_launcher::plugins::downloads_triage::DownloadsTriagePlugin,
            folders,
            bookmarks,
        }
    }

    #[cfg(test)]
    pub(super) fn test_without_persisted_providers() -> Self {
        Self::with_providers(None, None, false, Default::default())
    }

    /// Keep dashboard projections separate from the launcher's mutable search rows.
    pub(super) fn pinned_notes(&self) -> Option<QuickNotesBare> {
        self.quick_notes.owner.lock().ok()?.as_ref()?;
        Some(self.quick_notes.fork_pinned())
    }

    pub(super) fn favorite_removal_targets(
        &self,
        query: &str,
    ) -> std::collections::HashMap<String, multi_launcher::plugins::fav::FavoriteRowTarget> {
        self.favorites.removal_targets(query)
    }

    pub(super) fn replace_favorites_watcher(
        &self,
        watcher: Option<multi_launcher::plugins::fav::FavPlugin>,
    ) -> Option<multi_launcher::plugins::fav::FavPlugin> {
        self.favorites.replace_watcher(watcher)
    }

    pub(super) fn pinned_bookmarks(&self) -> Option<Arc<multi_launcher::plugins::bookmarks::BookmarksPlugin>> {
        self.bookmarks.clone()
    }

    pub(super) fn pinned_folders(&self) -> Option<Arc<multi_launcher::plugins::folders::FoldersPlugin>> {
        self.folders.clone()
    }

    /// Invalidate direct and pinned receipts before a membership transition.
    /// The watched owners remain shared with Omni.
    pub(super) fn fence_association_membership(&self, plugin: multi_launcher::settings::PluginMembershipTarget) {
        use multi_launcher::settings::PluginMembershipTarget as Target;
        let source = match plugin {
            Target::Bookmarks => super::omni_search::Source::Bookmark,
            Target::Folders => super::omni_search::Source::Folder,
            _ => return,
        };
        (self.association_watch.callback(source))();
    }

    /// Capture the exact retained owner for a background membership refresh.
    /// Invalid or removed stores retain their last good data.
    pub(super) fn association_membership_refresh(
        &self,
        plugin: multi_launcher::settings::PluginMembershipTarget,
    ) -> Option<Arc<dyn Fn() + Send + Sync>> {
        use multi_launcher::settings::PluginMembershipTarget as Target;
        let refresh: Box<dyn Fn() -> anyhow::Result<bool> + Send + Sync> = match plugin {
            Target::Bookmarks => {
                let owner = self.bookmarks.clone()?;
                Box::new(move || owner.refresh_from_persisted())
            }
            Target::Folders => {
                let owner = self.folders.clone()?;
                Box::new(move || owner.refresh_from_persisted())
            }
            _ => return None,
        };
        let source = if plugin == Target::Bookmarks { super::omni_search::Source::Bookmark } else { super::omni_search::Source::Folder };
        let wake = self.association_watch.callback(source);
        Some(Arc::new(move || match refresh() {
            Ok(true) => wake(),
            Err(error) => tracing::warn!(%error, "association refresh retained last-good state"),
            Ok(false) => {}
        }))
    }

    pub(super) fn plugins<'a>(
        &'a self,
    ) -> impl Iterator<Item = &'a dyn multi_launcher::plugin::Plugin> {
        [
            Some(&self.history as &dyn multi_launcher::plugin::Plugin),
            Some(&self.missing as &dyn multi_launcher::plugin::Plugin),
            Some(&self.hash_generator as &dyn multi_launcher::plugin::Plugin),
            Some(self.omni.as_ref() as &dyn multi_launcher::plugin::Plugin),
            Some(&self.settings as &dyn multi_launcher::plugin::Plugin),
            Some(&self.help as &dyn multi_launcher::plugin::Plugin),
            Some(&self.favorites as &dyn multi_launcher::plugin::Plugin),
            Some(&self.activity as &dyn multi_launcher::plugin::Plugin),
            Some(&self.media as &dyn multi_launcher::plugin::Plugin),
            Some(&self.timestamp as &dyn multi_launcher::plugin::Plugin),
            Some(&self.task_manager as &dyn multi_launcher::plugin::Plugin),
            Some(&self.keys as &dyn multi_launcher::plugin::Plugin),
            Some(&self.ip as &dyn multi_launcher::plugin::Plugin),
            Some(&self.notification_inbox as &dyn multi_launcher::plugin::Plugin),
            Some(&self.json_utility as &dyn multi_launcher::plugin::Plugin),
            Some(&self.xml_toolkit as &dyn multi_launcher::plugin::Plugin),
            Some(&self.regex_tester as &dyn multi_launcher::plugin::Plugin),
            Some(&self.markdown_studio as &dyn multi_launcher::plugin::Plugin),
            Some(&self.diagram_studio as &dyn multi_launcher::plugin::Plugin),
            Some(&self.qr as &dyn multi_launcher::plugin::Plugin),
            Some(&self.table_utility as &dyn multi_launcher::plugin::Plugin),
            Some(&self.csv as &dyn multi_launcher::plugin::Plugin),
            Some(&self.screenshot as &dyn multi_launcher::plugin::Plugin),
            Some(&self.pinboard as &dyn multi_launcher::plugin::Plugin),
            Some(&self.image_crop as &dyn multi_launcher::plugin::Plugin),
            Some(&self.color_picker as &dyn multi_launcher::plugin::Plugin),
            Some(&self.mouse as &dyn multi_launcher::plugin::Plugin),
            Some(&self.screen_draw as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::ocr::OcrPlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&self.timer as &dyn multi_launcher::plugin::Plugin),
            Some(&self.stopwatch as &dyn multi_launcher::plugin::Plugin),
            Some(&self.calendar as &dyn multi_launcher::plugin::Plugin),
            Some(&self.todo_view as &dyn multi_launcher::plugin::Plugin),
            Some(&self.mouse_gestures as &dyn multi_launcher::plugin::Plugin),
            Some(&self.clipboard as &dyn multi_launcher::plugin::Plugin),
            Some(&self.snippets as &dyn multi_launcher::plugin::Plugin),
            Some(&self.shell as &dyn multi_launcher::plugin::Plugin),
            Some(&self.tempfile as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::recycle::RecyclePlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&self.browser_tabs as &dyn multi_launcher::plugin::Plugin),
            Some(&self.sysinfo as &dyn multi_launcher::plugin::Plugin),
            Some(&self.processes as &dyn multi_launcher::plugin::Plugin),
            Some(&self.network as &dyn multi_launcher::plugin::Plugin),
            Some(&self.layout as &dyn multi_launcher::plugin::Plugin),
            Some(&self.virtual_desktop as &dyn multi_launcher::plugin::Plugin),
            Some(&self.clipboard_modify as &dyn multi_launcher::plugin::Plugin),
            Some(&self.paste_sequences as &dyn multi_launcher::plugin::Plugin),
            Some(&self.file_search as &dyn multi_launcher::plugin::Plugin),
            Some(&self.mkmacro as &dyn multi_launcher::plugin::Plugin),
            Some(&self.legacy_macros as &dyn multi_launcher::plugin::Plugin),
            Some(&self.folder_size as &dyn multi_launcher::plugin::Plugin),
            Some(&self.diff as &dyn multi_launcher::plugin::Plugin),
            Some(&self.batch_rename as &dyn multi_launcher::plugin::Plugin),
            Some(&self.search_replace as &dyn multi_launcher::plugin::Plugin),
            #[cfg(windows)]
            Some(&self.file_operations as &dyn multi_launcher::plugin::Plugin),
            Some(&self.explorer_tabs as &dyn multi_launcher::plugin::Plugin),
            Some(&self.hotfolder as &dyn multi_launcher::plugin::Plugin),
            Some(&self.duplicate_finder as &dyn multi_launcher::plugin::Plugin),
            #[cfg(windows)]
            Some(&self.zip_extractor as &dyn multi_launcher::plugin::Plugin),
            Some(&self.quick_notes as &dyn multi_launcher::plugin::Plugin),
            Some(&self.link as &dyn multi_launcher::plugin::Plugin),
            Some(&self.multi_manager as &dyn multi_launcher::plugin::Plugin),
            #[cfg(windows)]
            Some(&self.file_lock as &dyn multi_launcher::plugin::Plugin),
            Some(&self.calculator as &dyn multi_launcher::plugin::Plugin),
            Some(&self.dropcalc as &dyn multi_launcher::plugin::Plugin),
            #[cfg(windows)]
            Some(&self.windows as &dyn multi_launcher::plugin::Plugin),
            Some(&self.date_arithmetic as &dyn multi_launcher::plugin::Plugin),
            Some(&self.random as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::recording::RecordingPlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::image_compare::ImageComparePlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::brightness::BrightnessPlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&multi_launcher::plugins::volume::VolumeDialogPlugin as &dyn multi_launcher::plugin::Plugin),
            Some(&super::data_health_host::HealthProvider as &dyn multi_launcher::plugin::Plugin),
            Some(&super::system_search::Provider as &dyn multi_launcher::plugin::Plugin),
            Some(&self.unit_convert as &dyn multi_launcher::plugin::Plugin),
            Some(&self.base_convert as &dyn multi_launcher::plugin::Plugin),
            Some(&self.convert_panel as &dyn multi_launcher::plugin::Plugin),
            Some(&self.asciiart as &dyn multi_launcher::plugin::Plugin),
            Some(&self.text_case as &dyn multi_launcher::plugin::Plugin),
            Some(&self.emoji as &dyn multi_launcher::plugin::Plugin),
            Some(&self.lorem as &dyn multi_launcher::plugin::Plugin),
            #[cfg(windows)]
            Some(&self.downloads_triage as &dyn multi_launcher::plugin::Plugin),
            self.folders
                .as_ref()
                .map(|p| p.as_ref() as &dyn multi_launcher::plugin::Plugin),
            self.bookmarks
                .as_ref()
                .map(|p| p.as_ref() as &dyn multi_launcher::plugin::Plugin),
        ]
        .into_iter()
        .flatten()
        .chain(
            WebProvider::ALL
                .into_iter()
                .map(|provider| -> &'a dyn multi_launcher::plugin::Plugin { provider.plugin() }),
        )
    }

    pub(super) fn current_search_aliases(
        &self,
        targets: &HashSet<&str>,
    ) -> (
        Option<std::collections::HashMap<String, Option<String>>>,
        Option<std::collections::HashMap<String, Option<String>>>,
    ) {
        (
            self.folders
                .as_ref()
                .map(|folder| folder.search_aliases_lc(targets)),
            self.bookmarks
                .as_ref()
                .map(|bookmark| bookmark.search_aliases_lc(targets)),
        )
    }

    pub(super) fn bookmark_aliases(&self) -> Option<std::collections::HashMap<String, Option<String>>> {
        let bookmarks = self.bookmarks.as_ref()?;
        let rows = multi_launcher::plugin::Plugin::search(bookmarks.as_ref(), "bm list");
        let targets = rows.iter().map(|row| row.action.as_str()).collect::<HashSet<_>>();
        Some(bookmarks.search_aliases_lc(&targets))
    }
    pub(super) fn bookmark_row_is_current(&self, query: &str, action: &Action, enabled: Option<&HashSet<String>>,
        caps: Option<&std::collections::HashMap<String, Vec<String>>>) -> bool {
        self.bookmarks.as_ref().is_some_and(|provider| search_routed([provider.as_ref() as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
            .iter().any(|(name, candidate)| name == "bookmarks" && candidate == action))
    }

    pub(super) fn folder_aliases(&self) -> Option<std::collections::HashMap<String, Option<String>>> {
        let folder = self.folders.as_ref()?;
        let rows = multi_launcher::plugin::Plugin::search(folder.as_ref(), "f list");
        let targets = rows.iter().map(|row| row.action.as_str()).collect::<HashSet<_>>();
        Some(folder.search_aliases_lc(&targets))
    }

    pub(super) fn folder_row_is_current(&self, query: &str, action: &Action, enabled: Option<&HashSet<String>>,
        caps: Option<&std::collections::HashMap<String, Vec<String>>>) -> bool {
        self.folders.as_ref().is_some_and(|provider| search_routed([provider.as_ref() as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
            .iter().any(|(name, candidate)| name == "folders" && candidate == action))
    }

    pub(super) fn aliased_folder_rows(&self) -> std::collections::HashMap<String, HashSet<String>> {
        self.folders
            .as_ref()
            .map(|folder| folder.aliased_search_rows())
            .unwrap_or_default()
    }

    pub(super) fn cached_commands(&self, enabled_plugins: Option<&HashSet<String>>) -> Vec<Action> {
        self.cached_commands_for_search(enabled_plugins, None)
    }

    pub(super) fn cached_commands_for_search(
        &self,
        enabled_plugins: Option<&HashSet<String>>,
        capabilities: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> Vec<Action> {
        let mut commands: Vec<_> = self.plugins()
            .into_iter()
            .filter(|provider| {
                enabled_plugins.is_none_or(|enabled| enabled.contains(provider.name()))
                    && (!matches!(provider.name(), "notes" | "timer" | "date_arithmetic" | "diff" | "screenshot" | "browser_tabs" | "shell")
                        || multi_launcher::settings::provider_search_capability_enabled(capabilities, provider.name()))
            })
            .flat_map(admitted_commands)
            .collect();
        commands.sort_by_cached_key(|action| action.label.to_lowercase());
        commands
    }

    /// Admitted commands shared with Dashboard Plugin Home and gesture choices.
    pub(super) fn command_help_providers(&self) -> Arc<[CommandHelpProvider]> {
        let mut providers = self
            .plugins()
            .into_iter()
            .map(|provider| CommandHelpProvider {
                name: provider.name().to_owned(),
                description: provider.description().to_owned(),
                capabilities: provider
                    .capabilities()
                    .iter()
                    .map(|capability| (*capability).to_owned())
                    .collect(),
                commands: admitted_commands(provider),
            })
            .collect::<Vec<_>>();
        providers.sort_by(|left, right| left.name.cmp(&right.name));
        providers.into()
    }

    /// Display metadata only. MultiManager and Gestures use dedicated dispatch, so these
    /// commands cannot be added to the generic actionable catalog.
    pub(super) fn read_only_command_help(&self, admitted: &[CommandHelpProvider]) -> Arc<[CommandHelpProvider]> {
        use multi_launcher::plugin::Plugin;
        let mut display = admitted.to_vec();
        if let Some(provider) = display.iter_mut().find(|provider| provider.name == self.multi_manager.name()) {
            provider.commands = self.multi_manager.commands().into_iter()
                .filter(|action| super::multi_manager::current_provider(&action.label, action, None, None))
                .collect();
        }
        if let Some(provider) = display.iter_mut().find(|provider| provider.name == self.mouse_gestures.name()) {
            // Stock Help also documents the bare query and gesture inspection verbs.
            let stock = multi_launcher::plugins::mouse_gestures::MouseGesturesPlugin::default();
            provider.description = stock.description().to_owned();
            provider.commands = stock.commands();
        }
        display.into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WebProvider {
    Google,
    Reddit,
    Runescape,
    Weather,
    Wikipedia,
    Youtube,
}

impl WebProvider {
    const ALL: [Self; 6] = [
        Self::Google,
        Self::Reddit,
        Self::Runescape,
        Self::Weather,
        Self::Wikipedia,
        Self::Youtube,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "web_search" => Some(Self::Google),
            "reddit" => Some(Self::Reddit),
            "runescape_search" => Some(Self::Runescape),
            "weather" => Some(Self::Weather),
            "wikipedia" => Some(Self::Wikipedia),
            "youtube" => Some(Self::Youtube),
            _ => None,
        }
    }

    pub(super) fn plugin(self) -> &'static dyn multi_launcher::plugin::Plugin {
        match self {
            Self::Google => &multi_launcher::plugins_builtin::WebSearchPlugin,
            Self::Reddit => &multi_launcher::plugins::reddit::RedditPlugin,
            Self::Runescape => &multi_launcher::plugins::runescape::RunescapeSearchPlugin,
            Self::Weather => &multi_launcher::plugins::weather::WeatherPlugin,
            Self::Wikipedia => &multi_launcher::plugins::wikipedia::WikipediaPlugin,
            Self::Youtube => &multi_launcher::plugins::youtube::YoutubePlugin,
        }
    }

    pub fn is_current(
        self,
        query: &str,
        action: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    ) -> bool {
        search_routed([self.plugin()], query, enabled, caps)
            .iter()
            .any(|(name, row)| Self::from_name(name) == Some(self) && row == action)
    }
}

/// Preserve the foreground launcher's exclusive, raw `g ` route.
pub(super) fn search_routed<'a>(
    plugins: impl IntoIterator<Item = &'a dyn multi_launcher::plugin::Plugin>,
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Vec<(String, Action)> {
    search_routed_excluding(plugins, query, enabled, caps, None)
}

pub(super) fn search_routed_excluding<'a>(
    plugins: impl IntoIterator<Item = &'a dyn multi_launcher::plugin::Plugin>,
    query: &str,
    enabled: Option<&HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
    excluded: Option<&str>,
) -> Vec<(String, Action)> {
    let google_only = query.trim().to_lowercase().starts_with("g ")
        .then(|| HashSet::from(["web_search".to_owned()]));
    multi_launcher::plugin::search_filtered_plugins_with_origin(
        plugins.into_iter().filter(|plugin| Some(plugin.name()) != excluded), query, google_only.as_ref().or(enabled), caps,
    )
}

fn admitted_commands(provider: &dyn multi_launcher::plugin::Plugin) -> Vec<Action> {
    // Hot Folder owns its typed controls and dispatches them through its
    // retained runtime. They are admitted at that dedicated boundary.
    if provider.name() == "hotfolder" {
        return provider.commands().into_iter().filter(|action| matches!(
            multi_launcher::commands::parse_action(action),
            Ok(multi_launcher::commands::Command::HotFolder(_))
        ) || action.action == "query:hotfolder").collect();
    }
    // Notes owns its typed query destinations and the dedicated unused-assets
    // opener. Its catalog already filters to routes installed by GPUI.
    if provider.name() == "notes" {
        return provider.commands();
    }
    provider.commands().into_iter()
        .filter(|action| {
            // These stock catalog entries have dedicated checked dispatch.
            (provider.name() == "date_arithmetic" && super::date_search::is_cached_studio_action(action))
                || (provider.name() == "diff" && super::diff_view::is_cached_open_action(action))
                || is_supported_launcher_search_action(action)
        })
        .filter(|action| match provider.name() {
            "folders" => matches!(action.action.as_str(), "query:f " | "query:f list " | "query:f add " | "query:f rm "),
            "bookmarks" => matches!(action.action.as_str(), "query:bm " | "query:bm list" | "query:bm add " | "query:bm rm "),
            _ => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn screenshot_catalog_retains_stock_commands() {
        use multi_launcher::plugin::Plugin;
        let stock = multi_launcher::plugins::screenshot::ScreenshotPlugin.commands();
        let provider = super::ScreenshotProvider;
        assert_eq!(provider.commands(), stock);
        assert_eq!(super::admitted_commands(&provider), stock);
    }

    #[::core::prelude::v1::test]
    fn date_and_diff_catalogs_retain_stock_openers() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin;
        let date = DateArithmeticPlugin;
        let diff = super::super::diff_view::DiffOpener::default();
        let studio = date.commands().into_iter().find(|row| row.action == "date:studio").unwrap();
        let stock_diff = multi_launcher::plugins::diff::DiffPlugin::default().commands();
        assert_eq!(diff.commands(), stock_diff);
        assert!(super::admitted_commands(&date).contains(&studio));
        assert_eq!(super::admitted_commands(&diff), stock_diff);
    }

    #[::core::prelude::v1::test]
    fn file_search_command_catalog_retains_stock_shortcuts() {
        use multi_launcher::plugin::Plugin;

        let stock = multi_launcher::plugins::file_search::FileSearchPlugin::default();
        let expected = stock.commands();
        let provider = super::FileSearchBarePlugin(stock);
        assert_eq!(provider.commands(), expected);
        assert_eq!(super::admitted_commands(&provider), expected);
        assert_eq!(expected.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(),
            ["fs", "fs file", "fs content", "fs here", "fs here file", "fs here content"]);
    }

    #[test]
    fn gesture_associations_bind_exact_stock_rows_and_owner_revision() {
        use super::super::external_launch::{provider_association, AssociationKind};
        use super::super::LauncherResultOrigin;
        use super::super::omni_search::{AssociationWatch, Source};
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{bookmarks, folders};
        use std::collections::{HashMap, HashSet};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let folder_path = dir.path().join("folders.json");
        let bookmark_path = dir.path().join("bookmarks.json");
        let folder_path = folder_path.to_str().unwrap();
        let bookmark_path = bookmark_path.to_str().unwrap();
        folders::save_folders(folder_path, &[folders::FolderEntry {
            label: "Fixture".into(), path: "fixture-folder".into(), alias: None,
        }]).unwrap();
        bookmarks::save_bookmarks(bookmark_path, &[bookmarks::BookmarkEntry {
            url: "https://fixture.example".into(), alias: Some("Fixture".into()),
        }]).unwrap();
        let watch = Arc::new(AssociationWatch::default());
        let providers = super::InstalledLauncherProviders::with_providers(
            Some(folders::FoldersPlugin::new_for_path_with_wake(folder_path, Some(watch.callback(Source::Folder)))),
            Some(bookmarks::BookmarksPlugin::new_for_path_with_wake(bookmark_path, Some(watch.callback(Source::Bookmark)))),
            false, watch.clone(),
        );
        let enabled = HashSet::from(["folders", "bookmarks", "web_search"].map(str::to_owned));
        for (name, query, rows, kind, source) in [
            ("folders", "f Fixture", providers.pinned_folders().unwrap().search("f Fixture"), AssociationKind::Folder, Some(Source::Folder)),
            ("bookmarks", "bm Fixture", providers.pinned_bookmarks().unwrap().search("bm Fixture"), AssociationKind::Bookmark, Some(Source::Bookmark)),
            ("web_search", "g fixture", super::WebProvider::Google.plugin().search("g fixture"), AssociationKind::Web(super::WebProvider::Google), None),
        ] {
            let row = &rows[0];
            assert_eq!(provider_association(&LauncherResultOrigin::Provider(name.into()), row).unwrap().0, kind);
            let authority = providers.association_authority(kind, query, row, Some(&enabled), None).unwrap();
            assert!(authority.current());
            assert!(providers.association_authority(kind, query, row, Some(&HashSet::new()), None).is_none());
            let caps = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(providers.association_authority(kind, query, row, Some(&enabled), Some(&caps)).is_none());
            let mut forged = row.clone(); forged.desc.push('!');
            assert!(providers.association_authority(kind, query, &forged, Some(&enabled), None).is_none());
            assert!(provider_association(&LauncherResultOrigin::Saved, row).is_none());
            if let Some(source) = source {
                watch.callback(source)();
                assert!(!authority.current());
                assert!(providers.association_authority(kind, query, row, Some(&enabled), None).unwrap().current());
            }
        }
        let mutation = providers.pinned_folders().unwrap().search("f add Fixture");
        for row in mutation {
            assert!(provider_association(&LauncherResultOrigin::Provider("folders".into()), &row).is_none());
        }
    }

    #[test]
    fn association_membership_fences_receipts_and_refreshes_shared_owners() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{bookmarks, folders};
        use multi_launcher::settings::PluginMembershipTarget as Target;
        use std::collections::HashSet;
        use std::sync::Arc;
        use std::sync::atomic::Ordering;

        let dir = tempfile::tempdir().unwrap();
        let bookmark_path = dir.path().join("bookmarks.json");
        let folder_path = dir.path().join("folders.json");
        let bookmark_path = bookmark_path.to_str().unwrap();
        let folder_path = folder_path.to_str().unwrap();
        let initial_bookmark = bookmarks::BookmarkEntry { url: "https://old.example".into(), alias: Some("Old".into()) };
        let initial_folder = folders::FolderEntry { label: "Old".into(), path: "old-folder".into(), alias: None };
        bookmarks::save_bookmarks(bookmark_path, &[initial_bookmark]).unwrap();
        folders::save_folders(folder_path, &[initial_folder]).unwrap();
        let watch = Arc::new(super::super::omni_search::AssociationWatch::default());
        let providers = super::InstalledLauncherProviders::with_providers(
            Some(folders::FoldersPlugin::new_for_path_with_wake(folder_path, Some(watch.callback(super::super::omni_search::Source::Folder)))),
            Some(bookmarks::BookmarksPlugin::new_for_path_with_wake(bookmark_path, Some(watch.callback(super::super::omni_search::Source::Bookmark)))),
            false, watch.clone(),
        );
        let bookmark_owner = providers.pinned_bookmarks().unwrap();
        let folder_owner = providers.pinned_folders().unwrap();
        let bookmark_revision = watch.bookmarks_revision.load(Ordering::Acquire);
        let folder_revision = watch.folders_revision.load(Ordering::Acquire);
        let enabled = HashSet::from(["bookmarks".to_owned(), "folders".to_owned(), "omni_search".to_owned()]);
        let pending = super::super::plugin_editor::effective_membership(Some(&enabled), Some(Target::Bookmarks)).unwrap();
        assert!(!providers.bookmark_row_is_current("bm Old", &bookmark_owner.search("bm Old")[0], Some(&pending), None));
        assert!(pending.contains("folders") && pending.contains("omni_search"));
        providers.fence_association_membership(Target::Bookmarks);
        assert_ne!(watch.bookmarks_revision.load(Ordering::Acquire), bookmark_revision);
        assert_eq!(watch.folders_revision.load(Ordering::Acquire), folder_revision);
        providers.fence_association_membership(Target::Folders);
        assert_ne!(watch.folders_revision.load(Ordering::Acquire), folder_revision);

        std::fs::write(bookmark_path, serde_json::to_vec(&[bookmarks::BookmarkEntry {
            url: "https://new.example".into(), alias: Some("New".into()),
        }]).unwrap()).unwrap();
        std::fs::write(folder_path, serde_json::to_vec(&[folders::FolderEntry {
            label: "New".into(), path: "new-folder".into(), alias: None,
        }]).unwrap()).unwrap();
        providers.association_membership_refresh(Target::Bookmarks).unwrap()();
        providers.association_membership_refresh(Target::Folders).unwrap()();
        assert!(Arc::ptr_eq(&bookmark_owner, &providers.pinned_bookmarks().unwrap()));
        assert!(Arc::ptr_eq(&folder_owner, &providers.pinned_folders().unwrap()));
        assert!(bookmark_owner.search("bm New").iter().any(|row| row.action == "https://new.example"));
        assert!(folder_owner.search("f New").iter().any(|row| row.action == "new-folder"));
        assert!(!providers.bookmark_row_is_current("bm New", &bookmark_owner.search("bm New")[0], Some(&pending), None));
        assert!(providers.bookmark_row_is_current("bm New", &bookmark_owner.search("bm New")[0], Some(&enabled), None));
    }

    #[test]
    fn mouse_gesture_inspection_requires_a_whole_explicit_command() {
        for (query, expected) in [
            (" MG LIST ", "mg LIST"),
            ("mG\tfind  Keep Case", "mg find  Keep Case"),
            ("mg where\tquery:run", "mg where\tquery:run"),
            ("mg conflicts ", "mg conflicts"),
        ] {
            assert_eq!(super::mouse_gesture_inspection_query(query).as_deref(), Some(expected));
        }
        for query in ["mg", "mg free text", "mgl ist", "mg listing", "mg finder", "mg wherever", "mg conflictsExtra", "mg conflicts extra"] {
            assert_eq!(super::mouse_gesture_inspection_query(query), None, "{query}");
        }
    }

    #[test]
    fn bare_notes_publish_installed_stock_rows_and_require_explicit_selection() {
        use super::super::{LauncherSearchResults, QuerySelectionMove, notes_provider_row_is_current};
        use multi_launcher::commands::{Command, parse_action};
        use multi_launcher::plugin::Plugin;
        let catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let providers = &catalog.providers;
        let notes = &providers.quick_notes as &dyn Plugin;
        let mut results = LauncherSearchResults::default();
        let expected = [
            "note:dialog", "query:note search ", "query:note list", "query:note graph", "query:note backlinks ", "query:note mentions ", "query:note templates", "query:note new ",
            "query:note add ", "query:note open ", "query:note today", "query:note rm ", "note:reload",
            "note:unused_assets",
        ];
        for query in ["note", "NoTeS", "kind:note note"] {
            let rows = super::search_routed([notes], query, None, None);
            assert_eq!(rows.iter().map(|(_, row)| row.action.as_str()).collect::<Vec<_>>(), expected);
            let effective = multi_launcher::common::query::split_action_filters(query).0;
            for (name, row) in &rows {
                assert_eq!(name, "notes");
                assert!(notes_provider_row_is_current(providers, query, row, None, None));
                assert!(!notes_provider_row_is_current(providers, query, row, Some(&HashSet::new()), None));
                assert!(!notes_provider_row_is_current(providers, query, row, None,
                    Some(&HashMap::from([("notes".to_owned(), Vec::new())]))));
                let mut forged = row.clone();
                forged.label.push('!');
                assert!(!notes_provider_row_is_current(providers, query, &forged, None, None));
                if row.action.starts_with("query:") {
                    assert!(matches!(parse_action(row), Ok(Command::Query(_))));
                    assert!(providers.note_query_row(&effective, row, true));
                    assert!(!providers.note_query_row("note list", row, true));
                } else if row.action == "note:reload" {
                    assert_eq!(Some(row.clone()), super::note_reload_action());
                    assert!(matches!(
                        parse_action(row),
                        Ok(Command::Note(multi_launcher::commands::NoteCommand::Reload))
                    ));
                    assert!(providers.note_query_row(&effective, row, true));
                    assert!(!providers.note_query_row("note list", row, true));
                }
            }
            let composed = catalog.compose(query, rows, false);
            assert_eq!(composed.iter().map(|row| row.action.action.as_str()).collect::<Vec<_>>(), expected);
            let old = results.generation;
            results.replace(query.into(), composed, Default::default(), 2);
            assert_eq!(results.enter_target(query), None);
            assert!(results.move_selection(QuerySelectionMove::Down));
            assert_eq!(results.enter_target(query), Some((results.generation, 0)));
            assert_eq!(results.resolve_action(results.generation, 0, query),
                Some(multi_launcher::plugins::note::quick_notes_action()));
            assert_eq!(results.resolve_action(old, 0, query), None);
        }
        assert!(super::search_routed([notes], "note", Some(&HashSet::new()), None).is_empty());
        let search = notes.search("note").remove(1);
        notes.search("note unused");
        assert!(!providers.note_query_row("note", &search, true));
    }

    #[test]
    fn note_feature_round_trip_requires_new_projection_receipts() {
        use multi_launcher::plugin::Plugin;
        let mut providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let row = providers.quick_notes.search("note").into_iter()
            .find(|row| row.action == "query:note templates").unwrap();
        assert!(providers.note_query_row("note", &row, true));
        providers.configure_note_features(multi_launcher::plugins::note::NotePluginSettings {
            templates_enabled: false, ..Default::default()
        });
        providers.configure_note_features(Default::default());
        assert!(!providers.note_query_row("note", &row, true));
        assert!(providers.quick_notes.search("note").contains(&row));
        assert!(providers.note_query_row("note", &row, true));
    }

    #[test]
    fn notes_completion_and_guidance_use_current_canonical_routes() {
        use multi_launcher::commands::{Command, QueryPolicy, parse_action};
        use multi_launcher::plugin::Plugin;
        let mut providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["notes".to_owned()]);
        let commands = providers.cached_commands(Some(&enabled));
        let canonical = multi_launcher::plugins::note::note_command_suggestions(true, true, true);
        assert!(commands.iter().all(|row| canonical.contains(row)));
        for label in ["note", "note add", "note alias", "note aliases", "note create", "note new",
            "note list", "note open", "note search", "note today", "note rm", "note templates",
            "note template list", "note backlinks", "note mentions", "note reload", "notes unused"] {
            assert!(commands.iter().any(|row| row.label == label), "{label}");
        }
        let reload = super::note_reload_action().expect("stock Notes reload completion");
        let reload_position = canonical.iter().position(|row| row == &reload).unwrap();
        assert!(reload_position > canonical.iter().position(|row| row.action == "query:note rm ").unwrap());
        assert!(reload_position < canonical.iter().position(|row| row.action == "note:unused_assets").unwrap());
        let root = multi_launcher::plugins::note::note_root_actions(true, true);
        let root_reload_position = root.iter().position(|row| row == &reload).unwrap();
        assert!(root_reload_position > root.iter().position(|row| row.action == "query:note rm ").unwrap());
        assert!(root_reload_position < root.iter().position(|row| row.action == "note:unused_assets").unwrap());
        assert!(reload.args.is_none());
        assert!(!commands.iter().any(|row| matches!(row.label.as_str(), "note links" | "note link")));
        assert!(commands.iter().any(|row| row.label == "note graph" && row.action == "query:note graph"));
        assert!(providers.cached_commands(Some(&HashSet::new())).is_empty());
        let denied = HashMap::from([("notes".to_owned(), Vec::new())]);
        assert!(providers.cached_commands_for_search(Some(&enabled), Some(&denied)).is_empty());
        assert!(super::search_routed([&providers.quick_notes as &dyn Plugin], "note add", Some(&enabled), Some(&denied)).is_empty());
        let index = multi_launcher::completion::build_index(&commands, &[]);
        assert_eq!(multi_launcher::completion::suggestions(&index, "note a", 5),
            ["note add", "note alias", "note aliases"]);
        assert_eq!(multi_launcher::completion::suggestions(&index, "notes", 5), ["notes unused"]);
        for query in ["note add", "notes create", "note alias", "note aliases", "note a", "notes back", "note men"] {
            let rows = providers.quick_notes.search(query);
            assert!(!rows.is_empty(), "{query}");
            for row in &rows {
                assert!(providers.note_query_row(query, row, true));
                assert!(!providers.note_query_row("note other", row, true));
                let mut forged = row.clone();
                forged.label.push('!');
                assert!(!providers.note_query_row(query, &forged, true));
                let Ok(Command::Query(command)) = parse_action(row) else { panic!("expected query guidance"); };
                let outcome = multi_launcher::commands::handlers::handle_query(&command, multi_launcher::commands::ActivationSource::Click);
                assert!(matches!(outcome.query, QueryPolicy::Set(_)));
                assert!(outcome.activate_first_result.is_none());
                assert!(outcome.toasts.is_empty());
            }
        }
        for query in ["note", "note reload", "note re", "notes rel"] {
            let rows = providers.quick_notes.search(query);
            assert!(rows.contains(&reload), "{query}");
            assert!(providers.note_query_row(query, &reload, true));
            let mut forged = reload.clone();
            forged.label.push('!');
            assert!(!providers.note_query_row(query, &forged, true));
            forged = reload.clone();
            forged.args = Some("{}".into());
            assert!(!providers.note_query_row(query, &forged, true));
        }
        assert!(providers.quick_notes.search("note reload extra").is_empty());
        let stale_reload = providers.quick_notes.search("note reload").remove(0);
        providers.quick_notes.search("note create");
        assert!(!providers.note_query_row("note reload", &stale_reload, true));
        let stale = providers.quick_notes.search("note add").remove(0);
        providers.quick_notes.search("note create");
        assert!(!providers.note_query_row("note add", &stale, true));
        let settings = multi_launcher::settings::NoteSettings {
            backlinks_enabled: false, aliases_enabled: false, templates_enabled: false, ..Default::default()
        };
        let owner_settings = super::super::note_owner_settings(Some(&serde_json::json!({
            "external_open": "Notepad", "backlinks_enabled": true, "aliases_enabled": true, "templates_enabled": true
        })), &settings);
        assert_eq!(owner_settings.external_open, multi_launcher::plugins::note::NoteExternalOpen::Notepad);
        assert!(!owner_settings.backlinks_enabled && !owner_settings.aliases_enabled && !owner_settings.templates_enabled);
        let opted_out = super::super::note_owner_settings(Some(&serde_json::json!({
            "external_open": "Wezterm", "backlinks_enabled": false, "aliases_enabled": false, "templates_enabled": false
        })), &Default::default());
        assert!(!opted_out.backlinks_enabled && !opted_out.aliases_enabled && !opted_out.templates_enabled);
        let unused = commands.iter().find(|row| row.label == "notes unused").unwrap();
        assert!(super::super::cached_unused_note_assets_current(&commands, unused, Some(&enabled), None));
        assert!(!super::super::cached_unused_note_assets_current(&commands, unused, Some(&HashSet::new()), None));
        assert!(!super::super::cached_unused_note_assets_current(&commands, unused, Some(&enabled), Some(&denied)));
        assert!(!super::super::cached_unused_note_assets_current(&[], unused, Some(&enabled), None));
        let mut forged = unused.clone();
        forged.args = Some("forged".into());
        assert!(!super::super::cached_unused_note_assets_current(&commands, &forged, Some(&enabled), None));
        providers.configure_note_features(opted_out);
        let commands = providers.cached_commands(Some(&enabled));
        assert!(!commands.iter().any(|row| matches!(row.label.as_str(), "note alias" | "note aliases" | "note templates" | "note template list" | "note backlinks" | "note mentions")));
        assert!(providers.quick_notes.search("note back").is_empty());
        assert!(providers.quick_notes.search("note men").is_empty());
        assert!(!providers.quick_notes.search("note").iter().any(|row| row.action == "query:note templates"));
        assert!(providers.quick_notes.search("note alias").is_empty());
        assert!(providers.quick_notes.search("note aliases").is_empty());
        assert!(super::super::unused_note_assets::current_provider("notes unused",
            &providers.quick_notes.search("notes unused")[0], Some(&enabled), None));
    }

    #[test]
    fn note_reload_cached_completion_uses_only_stock_prefixes_and_browse() {
        for query in [
            "",
            "note",
            "notes",
            "note r",
            "NOTE rel",
            "notes reload",
            "kind:note note rel",
        ] {
            assert!(
                super::note_reload_query_is_stock_completion(query),
                "{query}"
            );
        }
        for query in [
            "reload",
            "note reload extra",
            "notes reload extra",
            "note reloadx",
            "note new",
        ] {
            assert!(
                !super::note_reload_query_is_stock_completion(query),
                "{query}"
            );
        }
    }

    #[test]
    fn note_backlinks_single_flight_replays_only_the_latest_live_generation() {
        let mut flight = super::RelationshipFlight::default();
        assert!(flight.begin(1, true));
        assert!(!flight.begin(2, true));
        assert!(!flight.begin(3, false));
        assert_eq!(flight.settle(3), Some(false));
        assert!(flight.begin(4, false));
        assert!(!flight.begin(5, true));
        assert_eq!(flight.settle(6), None);
        assert!(flight.begin(7, true));
        assert_eq!(flight.settle(7), None);
    }

    #[test]
    fn note_backlinks_search_binds_stock_selectors_and_exact_open_receipts() {
        use super::super::{LauncherResultOrigin, notes_provider_row_is_current};
        use multi_launcher::commands::{ActivationSource, Command, QueryPolicy, parse_action};
        use multi_launcher::plugins::note::{self, NotePlugin, NotePluginSettings};

        fn project(providers: &mut super::InstalledLauncherProviders, query: &str) -> Vec<Action> {
            let effective = multi_launcher::common::query::split_action_filters(query).0;
            if let Some(request) = providers.note_relationship_request(&effective, &Default::default()) {
                assert!(providers.install_note_relationship(request.project().unwrap()));
            }
            let rows = super::search_routed([&providers.quick_notes as &dyn Plugin], query, None, None);
            let stock = providers.notes_owner().lock().unwrap().clone().unwrap();
            assert_eq!(rows, super::search_routed([stock.as_ref() as &dyn Plugin], query, None, None));
            rows.into_iter().map(|(_, row)| row).collect()
        }

        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("ML_NOTES_DIR");
        let old_templates = std::env::var_os("ML_NOTE_TEMPLATES_DIR");
        unsafe {
            std::env::set_var("ML_NOTES_DIR", dir.path());
            std::env::set_var("ML_NOTE_TEMPLATES_DIR", dir.path().join("templates"));
        }
        for (name, body) in [
            ("anchor", "# Anchor"),
            ("peer", "# Peer\nAliases: Peer Alias, Shared\n\nSee [[Anchor]]."),
            ("mention", "# Mention\n\nSee [[Anchor]]."),
            ("parity-decoy", "# Decoy\nAlias: Shared"),
        ] {
            std::fs::write(dir.path().join(format!("{name}.md")), body).unwrap();
        }
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let providers = &mut catalog.providers;
        *providers.notes_owner().lock().unwrap() = Some(std::sync::Arc::new(NotePlugin::new()));
        // Radial projection must not install or overwrite the foreground Search projection.
        let radial = providers.radial_note_relationship_request("note backlinks anchor", &Default::default())
            .unwrap().project().unwrap();
        assert!(radial.current());
        assert!(providers.quick_notes.current_relationship("note backlinks anchor").is_none());
        let peer = radial.rows().into_iter().find(|row| row.action == "note:open:peer").unwrap();
        let (_, source) = radial.source(&peer).unwrap();
        assert_eq!(source.slug, "peer");
        let mut forged = peer.clone();
        forged.label.push('!');
        assert!(radial.source(&forged).is_none());
        assert!(!providers.radial_note_relationship_current(&radial, "note backlinks peer"));
        let mut guidance = providers.radial_note_relationship_request("note backlinks missing", &Default::default())
            .unwrap().project().unwrap();
        let row = &guidance.rows[0];
        assert!(guidance.query_row(row));
        let mut forged = row.clone();
        forged.args = Some(r#"{"query":"slug:peer"}"#.into());
        assert!(!guidance.query_row(&forged));
        let duplicate = row.clone();
        guidance.rows.push(duplicate);
        assert!(!guidance.query_row(&guidance.rows[0]));
        let filtered = multi_launcher::plugin::project_filtered_plugins_with_origin(
            [&providers.quick_notes as &dyn Plugin], "id:note:open:peer note backlinks anchor", None, None,
            |_, _| Ok::<_, String>(radial.rows()),
        ).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1, peer);
        let padded = "  notes   backlinks   slug:parity-decoy";
        let stock = providers.notes_owner().lock().unwrap().clone().unwrap();
        let projection = providers.note_relationship_request(padded, &Default::default()).unwrap().project().unwrap();
        assert_eq!(projection.rows, stock.search(padded));
        drop(stock);
        assert_eq!(projection.rows[0].action, "note:open:parity-decoy");
        assert!(super::note_relationship_query("notes\tbacklinks slug:parity-decoy"));
        assert!(!super::note_relationship_query("notes backlinks\tslug:parity-decoy"));
        let routed = project(providers, "notes backlinks\tslug:parity-decoy");
        assert_eq!(routed, projection.rows);
        let usage = project(providers, "note backlinks");
        assert_eq!(usage.len(), 5);
        assert_eq!(usage[0].label, "Usage: note backlinks <query>");
        assert!(usage.iter().all(|row| providers.note_query_row("note backlinks", row, true)));
        let ambiguous = "notes backlinks shared";
        let choices = project(providers, ambiguous);
        assert_eq!(choices.len(), 3);
        assert!(choices[0].label.contains("2 matches"));
        let decoy = choices.iter().find(|row| row.label == "backlinks for slug:parity-decoy").unwrap();
        assert!(providers.note_query_row(ambiguous, decoy, true));
        assert!(!providers.note_query_row("note backlinks shared", decoy, true));
        let mut forged = decoy.clone();
        forged.args = Some(r#"{"query":"slug:peer"}"#.into());
        assert!(!providers.note_query_row(ambiguous, &forged, true));
        let Ok(Command::Query(command)) = parse_action(decoy) else { panic!("expected selector"); };
        let outcome = multi_launcher::commands::handlers::handle_query(&command, ActivationSource::Enter);
        assert!(matches!(outcome.query, QueryPolicy::Set(ref query) if query == "note backlinks slug:parity-decoy"));
        let empty = project(providers, "note backlinks slug:parity-decoy");
        assert_eq!(empty[0].label, "No backlinks for Decoy");
        assert_eq!(providers.note_source("note backlinks slug:parity-decoy", &empty[0]).unwrap().1.slug, "parity-decoy");
        let missing = project(providers, "note backlinks missing");
        assert!(missing[0].label.starts_with("No note found"));
        assert!(providers.note_query_row("note backlinks missing", &missing[0], true));
        let base = "note backlinks anchor";
        let related = project(providers, base);
        assert_eq!(related.len(), 2);
        assert!(related.iter().all(|row| row.label.starts_with("[backlink]")));
        let filtered = "id:note:open:peer note backlinks anchor";
        let rows = project(providers, filtered);
        assert_eq!(rows.len(), 1);
        let peer = &rows[0];
        assert!(peer.label.contains("Peer Alias"));
        let (version, note) = providers.note_source(base, peer).unwrap();
        assert_eq!(note.slug, "peer");
        assert!(notes_provider_row_is_current(providers, filtered, peer, None, None));
        assert!(!notes_provider_row_is_current(providers, filtered, peer, Some(&HashSet::new()), None));
        assert!(!notes_provider_row_is_current(providers, filtered, peer, None,
            Some(&HashMap::from([("notes".into(), Vec::new())]))));
        let mut forged = peer.clone();
        forged.label.push('!');
        assert!(providers.note_source(base, &forged).is_none());
        let composed = catalog.compose(filtered, vec![("notes".into(), peer.clone())], false);
        assert!(matches!(&composed[0].origin, LauncherResultOrigin::Note { version: actual, note: source }
            if *actual == version && std::sync::Arc::ptr_eq(source, &note)));
        let providers = &mut catalog.providers;
        let stale = providers.note_relationship_request("note backlinks peer", &Default::default()).unwrap().project().unwrap();
        std::fs::write(dir.path().join("peer.md"), "# Peer changed").unwrap();
        note::refresh_cache().unwrap();
        assert!(!radial.current());
        assert!(!guidance.current());
        assert!(providers.note_source(base, peer).is_none());
        assert!(!providers.install_note_relationship(stale));
        providers.configure_note_features(NotePluginSettings {
            backlinks_enabled: false, ..Default::default()
        });
        let mut disabled = NotePlugin::new();
        disabled.apply_settings(&serde_json::to_value(NotePluginSettings {
            backlinks_enabled: false, ..Default::default()
        }).unwrap());
        *providers.notes_owner().lock().unwrap() = Some(std::sync::Arc::new(disabled));
        let disabled = project(providers, base);
        assert_eq!(disabled.len(), 1);
        assert_eq!(disabled[0].action, "query:note");
        assert!(providers.note_query_row(base, &disabled[0], true));
        drop(catalog);
        unsafe {
            if let Some(old) = old { std::env::set_var("ML_NOTES_DIR", old); }
            else { std::env::remove_var("ML_NOTES_DIR"); }
            if let Some(old) = old_templates { std::env::set_var("ML_NOTE_TEMPLATES_DIR", old); }
            else { std::env::remove_var("ML_NOTE_TEMPLATES_DIR"); }
        }
    }

    #[test]
    fn note_mentions_bind_checked_todos_and_keep_note_only_guidance() {
        use super::super::{LauncherResultOrigin, notes_provider_row_is_current, todo_links};
        use multi_launcher::commands::{ActivationSource, Command, QueryPolicy, parse_action};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::{note::{NotePlugin, NotePluginSettings}, todo::{self, CheckedTodoOwner}};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes");
        std::fs::create_dir(&notes).unwrap();
        let old = std::env::var_os("ML_NOTES_DIR");
        let old_templates = std::env::var_os("ML_NOTE_TEMPLATES_DIR");
        unsafe {
            std::env::set_var("ML_NOTES_DIR", &notes);
            std::env::set_var("ML_NOTE_TEMPLATES_DIR", dir.path().join("templates"));
        }
        for (name, body) in [
            ("anchor", "# Anchor"),
            ("peer", "# Peer\nAliases: Peer Alias, Shared\n\nSee [[Anchor]]."),
            ("decoy", "# Decoy\nAlias: Shared"),
        ] {
            std::fs::write(notes.join(format!("{name}.md")), body).unwrap();
        }
        let slot: super::TodoOwnerSlot = Default::default();
        *slot.lock().unwrap() = Some(Err("unavailable".into()));
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        *catalog.providers.notes_owner().lock().unwrap() = Some(Arc::new(NotePlugin::new()));
        let disabled = HashMap::from([("todo".to_owned(), Vec::new())]);
        let project = |providers: &mut super::InstalledLauncherProviders, query: &str| {
            let request = providers.note_relationship_request(query, &slot).unwrap();
            assert!(providers.install_note_relationship(request.project().unwrap()));
            super::search_routed([&providers.quick_notes as &dyn Plugin], query, None, Some(&disabled))
        };
        let providers = &mut catalog.providers;
        let usage = project(providers, "note mentions");
        assert_eq!(usage[0].1.label, "Usage: note mentions <query>");
        assert!(usage.iter().all(|(_, row)| providers.note_query_row("note mentions", row, true)));
        let ambiguous = project(providers, "notes mentions shared");
        assert_eq!(ambiguous.len(), 3);
        assert!(ambiguous.iter().all(|(_, row)| providers.note_query_row("notes mentions shared", row, true)));
        assert!(project(providers, "note mentions missing")[0].1.label.starts_with("No note found"));
        assert_eq!(project(providers, "note mentions slug:decoy")[0].1.label, "No mentions for Decoy");
        let query = "note mentions anchor";
        let fallback = project(providers, query);
        assert_eq!(fallback.len(), 1);
        let peer = &fallback[0].1;
        assert_eq!(peer.label, "[mention] type=note | title=Peer Alias | target=link://note/peer | anchor=- | status=mentions");
        assert!(providers.note_source(query, peer).is_some());

        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(todo::TODO_FILE), r#"[
            {"id":"linked one","text":"Owned source with links","done":false,"entity_refs":[{"kind":"note","id":"anchor"}]},
            {"id":"second","text":"Second source","done":false,"entity_refs":[{"kind":"note","id":"anchor"}]},
            {"id":"duplicate","text":"Duplicate","done":false,"entity_refs":[{"kind":"note","id":"anchor"}]},
            {"id":"duplicate","text":"Duplicate 2","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        *slot.lock().unwrap() = Some(Ok(owner.clone()));
        assert!(providers.note_source(query, peer).is_none());
        let mixed = project(providers, query);
        assert_eq!(mixed.len(), 3);
        assert!(mixed.iter().all(|(name, _)| name == "notes"));
        let mut tasks = mixed.iter().filter(|(_, row)| row.action.starts_with("query:todo"));
        let first = &tasks.next().unwrap().1;
        let second = &tasks.next().unwrap().1;
        assert_ne!(first.action, second.action);
        assert!(!todo_links::enabled(None, Some(&disabled)));
        for row in [first, second] {
            assert!(row.args.is_none());
            assert!(notes_provider_row_is_current(providers, query, row, None, Some(&disabled)));
            assert!(!notes_provider_row_is_current(providers, query, row, Some(&HashSet::new()), None));
            assert!(!providers.note_query_row("note mentions peer", row, true));
            let mut forged = row.clone();
            forged.label.push('!');
            assert!(!providers.note_query_row(query, &forged, true));
            let Ok(Command::Query(command)) = parse_action(row) else { panic!("expected Query Set"); };
            let outcome = multi_launcher::commands::handlers::handle_query(&command, ActivationSource::Click);
            assert_eq!(outcome.query, QueryPolicy::Set(row.action.strip_prefix("query:").unwrap().into()));
            assert!(outcome.activate_first_result.is_none());
        }
        assert!(mixed.iter().any(|(_, row)| row.action == "query:todo links id:linked one"
            && row.label.starts_with("[mention] type=todo | title=Owned source with links |")));
        let composed = catalog.compose(query, mixed.clone(), false);
        assert_eq!(composed.iter().filter(|row| matches!(&row.origin,
            LauncherResultOrigin::Provider(name) if name == "notes")).count(), 2);
        let providers = &mut catalog.providers;
        let (_, receipt) = providers.mention_todos(query).unwrap();
        assert!(receipt.durable_current(|| true));
        assert!(!receipt.durable_current(|| false));
        let stale = providers.note_relationship_request("note mentions peer", &slot).unwrap().project().unwrap();
        let basis = owner.edit_basis(&owner.snapshot(), "second").unwrap();
        owner.edit(&basis, &todo::CheckedTodoEdit { text: "Changed".into(), priority: 0, tags: String::new() }, || true).unwrap();
        assert!(!receipt.durable_current(|| true));
        assert!(providers.note_source(query, peer).is_none());
        assert!(!providers.note_query_row(query, first, true));
        assert!(!providers.install_note_relationship(stale));
        providers.configure_note_features(NotePluginSettings { backlinks_enabled: false, ..Default::default() });
        let guidance = project(providers, query);
        assert_eq!(guidance[0].1.action, "query:note");
        assert!(providers.note_query_row(query, &guidance[0].1, true));
        owner.shutdown();
        drop(catalog);
        unsafe {
            if let Some(old) = old { std::env::set_var("ML_NOTES_DIR", old); }
            else { std::env::remove_var("ML_NOTES_DIR"); }
            if let Some(old) = old_templates { std::env::set_var("ML_NOTE_TEMPLATES_DIR", old); }
            else { std::env::remove_var("ML_NOTE_TEMPLATES_DIR"); }
        }
    }

    #[test]
    fn note_provider_projects_body_search_to_exact_stock_open() {
        use multi_launcher::plugin::Plugin;
        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("ML_NOTES_DIR");
        let old_templates = std::env::var_os("ML_NOTE_TEMPLATES_DIR");
        unsafe { std::env::set_var("ML_NOTES_DIR", dir.path()); std::env::set_var("ML_NOTE_TEMPLATES_DIR", dir.path().join("templates")); }
        std::fs::write(dir.path().join("alpha.md"), "# Alpha\nAliases: shared one, shared two\n\nunique body needle").unwrap();
        std::fs::create_dir(dir.path().join("templates")).unwrap();
        std::fs::write(dir.path().join("templates/today.md"), "# Today\n\n{{date}}").unwrap();
        std::fs::write(dir.path().join("templates/default.md"), "# Default").unwrap();
        let mut provider = super::QuickNotesBare::default();
        *provider.owner.lock().unwrap() = Some(std::sync::Arc::new(multi_launcher::plugins::note::NotePlugin::new()));
        let root = provider.search("notes");
        assert_eq!(root[3].action, "query:note graph");
        assert_eq!(root[4].action, "query:note backlinks ");
        assert_eq!(root[5].action, "query:note mentions ");
        assert_eq!(root[6].action, "query:note templates");
        assert_eq!(root[7].action, "query:note new ");
        let rows = provider.search("note search needle");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "note:open:alpha");
        let (version, note) = provider.pinned_source("note search needle", &rows[0]).unwrap();
        assert_eq!(version, multi_launcher::plugins::note::note_version());
        assert_eq!(note.slug, "alpha");
        assert!(provider.pinned_source("note search other", &rows[0]).is_none());
        let mut forged_open = rows[0].clone();
        forged_open.label.push('!');
        assert!(provider.pinned_source("note search needle", &forged_open).is_none());
        {
            let mut projection = provider.projected.lock().unwrap();
            let (_, _, projected) = projection.as_mut().unwrap();
            let matches = projected.get_mut(&rows[0].action).unwrap();
            matches.push(matches[0].clone());
        }
        assert!(provider.pinned_source("note search needle", &rows[0]).is_none(),
            "duplicate projected rows cannot authorize a pinned note");
        assert!(provider
            .commands()
            .contains(&multi_launcher::plugins::note::note_remove_command_action()));
        let remove_rows = provider.search("note rm Alpha");
        assert_eq!(remove_rows.len(), 1);
        assert_eq!(remove_rows[0].action, "note:remove:alpha");
        assert!(provider.pinned_source("note rm Alpha", &remove_rows[0]).is_none());
        let (remove_version, remove_note) = provider
            .note_remove_source("note rm Alpha", &remove_rows[0])
            .expect("the exact installed Remove row is bound to its Notes snapshot");
        assert_eq!(remove_version, multi_launcher::plugins::note::note_version());
        assert_eq!(remove_note.slug, "alpha");
        let mut forged_remove = remove_rows[0].clone();
        forged_remove.label.push('!');
        assert!(provider.note_remove_source("note rm Alpha", &forged_remove).is_none());
        assert!(provider.note_remove_source("note rm alpha", &remove_rows[0]).is_none());
        assert!(super::search_routed(
            [&provider as &dyn multi_launcher::plugin::Plugin],
            "note rm Alpha",
            Some(&HashSet::new()),
            None,
        )
        .is_empty());
        for query in ["note new alpha", "notes add alpha", "note create alpha"] {
            let rows = provider.search(query);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].action, "note:new:alpha");
            assert!(rows[0].args.is_none());
            let projected = provider.new_projected.lock().unwrap();
            let (projected_query, version, projected_rows) = projected.as_ref().unwrap();
            assert_eq!(projected_query, query);
            assert_eq!(*version, multi_launcher::plugins::note::note_version());
            assert_eq!(projected_rows, &rows);
        }
        let explicit = provider.search("note new alpha --template today");
        assert_eq!(explicit.len(), 1);
        assert!(matches!(multi_launcher::commands::parse_action(&explicit[0]),
            Ok(multi_launcher::commands::Command::Note(multi_launcher::commands::NoteCommand::New { template: Some(ref name), .. })) if name == "today"));
        assert!(provider.search("note new alpha --template").is_empty());
        for query in ["note today", "notes today"] {
            let rows = provider.search(query);
            assert_eq!(rows.len(), 1);
            assert!(matches!(multi_launcher::commands::parse_action(&rows[0]),
                Ok(multi_launcher::commands::Command::Note(multi_launcher::commands::NoteCommand::New { template: Some(ref name), .. })) if name == "today"));
            let projected = provider.new_projected.lock().unwrap();
            assert_eq!(projected.as_ref().unwrap().2, rows);
            let mut forged = rows[0].clone();
            forged.args = Some(r#"{"template":"default"}"#.into());
            assert!(!projected.as_ref().unwrap().2.contains(&forged));
        }
        assert!(provider.search("note today extra").is_empty());
        multi_launcher::plugins::note::delete_template("today").unwrap();
        let fallback = provider.search("note today");
        assert!(matches!(multi_launcher::commands::parse_action(&fallback[0]),
            Ok(multi_launcher::commands::Command::Note(multi_launcher::commands::NoteCommand::New { template: Some(ref name), .. })) if name == "default"));
        multi_launcher::plugins::note::delete_template("default").unwrap();
        assert!(provider.search("note today")[0].args.is_none());
        multi_launcher::plugins::note::save_template("today", "# Today").unwrap();
        let installed = provider.owner.lock().unwrap().clone().unwrap();
        provider.features.templates_enabled = false;
        provider.features.aliases_enabled = false;
        provider.features.backlinks_enabled = false;
        assert!(installed.search("note").iter().any(|row| row.action == "query:note templates"));
        assert!(!provider.search("note").iter().any(|row| row.action == "query:note backlinks "));
        assert!(!provider.search("note").iter().any(|row| row.action == "query:note templates"));
        assert!(provider.search("note today")[0].args.is_none());
        assert!(provider.search("note new alpha --template today").is_empty());
        assert!(provider.search("note aliases shared").is_empty());
        provider.features = Default::default();
        assert!(provider.search("note").iter().any(|row| row.action == "query:note backlinks "));
        assert!(provider.search("note today")[0].args.is_some());
        assert_eq!(provider.search("note new alpha --template today").len(), 1);
        assert!(std::sync::Arc::ptr_eq(&installed, provider.owner.lock().unwrap().as_ref().unwrap()));
        drop(installed);
        let aliases = provider.search("note aliases shared");
        assert_eq!(aliases.len(), 2);
        assert!(aliases.iter().all(|row| row.action == "note:open:alpha"));
        let stored = provider.projected.lock().unwrap();
        let (_, version, projection) = stored.as_ref().unwrap();
        assert_eq!(*version, multi_launcher::plugins::note::note_version());
        let bound = projection.get("note:open:alpha").unwrap();
        assert_eq!(bound.len(), 2);
        assert!(aliases.iter().all(|alias| bound.iter().any(|(row, note)|
            row == alias && note.path == dir.path().join("alpha.md"))));
        drop(stored);
        let stale_remove = provider.search("note rm Alpha").remove(0);
        let (stale_remove_version, _) = provider
            .note_remove_source("note rm Alpha", &stale_remove)
            .expect("the freshly projected Remove result is current");
        let omni = super::super::omni_search::Provider::new(None, None, provider.owner.clone(), provider.snapshots.clone());
        let app = multi_launcher::actions::Action { label: "Alpha App".into(), desc: "App".into(), action: "alpha.exe".into(), args: None };
        let catalog = multi_launcher::plugins::omni_search::OmniAppCatalog::build(std::sync::Arc::new(vec![app.clone()]), 7, || true).unwrap();
        omni.install(Some(std::sync::Arc::new(catalog)));
        let enabled = HashSet::from(["omni_search".to_owned()]);
        let routed = super::search_routed([&omni as &dyn Plugin, &provider as &dyn Plugin], "o", Some(&enabled), None);
        assert!(routed.iter().all(|(name, _)| name == "omni_search"));
        let note_action = routed.iter().find(|(_, action)| action.action == "note:open:alpha").unwrap().1.clone();
        let projection = omni.projection("o").unwrap();
        assert!(projection.note_for(&note_action).is_some());
        assert!(projection.source_for(&app).is_some());
        std::fs::write(dir.path().join("alpha.md"), "# Alpha\n\nchanged").unwrap();
        multi_launcher::plugins::note::refresh_cache().unwrap();
        assert!(projection.source_for(&note_action).is_none());
        assert!(projection.source_for(&app).is_some());
        assert!(provider.note_remove_source("note rm Alpha", &stale_remove).is_none());
        assert_ne!(stale_remove_version, multi_launcher::plugins::note::note_version());
        omni.configure(Some(&serde_json::json!({"include_notes": false})));
        assert!(omni.search("o").iter().all(|action| action.action != "note:open:alpha"));
        drop(omni); drop(provider);
        if let Some(old) = old { unsafe { std::env::set_var("ML_NOTES_DIR", old); } }
        else { unsafe { std::env::remove_var("ML_NOTES_DIR"); } }
        if let Some(old) = old_templates { unsafe { std::env::set_var("ML_NOTE_TEMPLATES_DIR", old); } }
        else { unsafe { std::env::remove_var("ML_NOTE_TEMPLATES_DIR"); } }
    }

    use super::admitted_commands;
    use multi_launcher::{
        actions::Action,
        plugin::{Plugin, search_filtered_plugins_with_origin},
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn timer_command_fallback_preserves_stock_rows_and_only_fills_search() {
        use super::super::{ActivationSource, InstalledSearchRoute, parse_installed_search_invocation, query_set_outcome_text};
        let timer = HashSet::from(["timer".to_owned()]);
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, Some(&timer));
        let mut stock = multi_launcher::plugins::timer::TimerPlugin.commands();
        assert_eq!(super::TimerBare.commands(), stock);
        stock.sort_by_cached_key(|action| action.label.to_lowercase());
        assert_eq!(catalog.commands, stock);
        for row in stock {
            let invocation = parse_installed_search_invocation(row.clone(), ActivationSource::Enter).unwrap();
            let InstalledSearchRoute::QuerySet(outcome) = invocation.route else { panic!("expected Query Set") };
            assert_eq!(query_set_outcome_text(&outcome), row.action.strip_prefix("query:"));
        }
        catalog.match_exact = false;
        let rows = catalog.compose_actions("timer rm", Vec::new());
        assert_eq!(rows.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(),
            ["query:timer rm", "query:timer resume"]);
        assert!(catalog.compose("timer rm", Vec::new(), false).is_empty());
        let caps = HashMap::from([("timer".to_owned(), vec!["completion_dialog".to_owned()])]);
        catalog.refresh_commands(Some(&timer), Some(&caps));
        assert!(catalog.commands.is_empty());
        assert!(catalog.compose_actions("timer rm", Vec::new()).is_empty());
        catalog.refresh_commands(Some(&HashSet::new()), None);
        assert!(catalog.commands.is_empty());
    }

    #[test]
    fn missing_completion_uses_stock_command_and_membership() {
        let provider = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["missing".to_owned()]);
        let commands = provider.cached_commands(Some(&enabled));
        assert!(commands.contains(&multi_launcher::plugins::missing::command_action()));
        assert!(!provider.cached_commands(Some(&HashSet::new())).contains(&multi_launcher::plugins::missing::command_action()));
    }

    #[test]
    fn shell_provider_requires_snapshot_for_effects_and_gates_stock_catalog() {
        use multi_launcher::plugin::Plugin;
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let shell_rows = |query: &str, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
            super::search_routed([&providers.shell as &dyn Plugin], query, enabled, caps)
                .into_iter().map(|(_, action)| action).collect::<Vec<_>>()
        };
        let enabled = HashSet::from(["shell".to_owned()]);
        for query in ["sh", " SH "] {
            let rows = shell_rows(query, Some(&enabled), None);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].action, "shell:dialog");
            assert_eq!(rows, multi_launcher::plugins::shell::ShellPlugin.search(query));
        }
        for query in ["sh echo hello", "sh add name echo", "sh rm name", "shfoo"] {
            assert!(shell_rows(query, Some(&enabled), None).is_empty());
        }
        assert!(shell_rows("sh", Some(&HashSet::new()), None).is_empty());
        let no_search = HashMap::from([("shell".to_owned(), Vec::new())]);
        assert!(shell_rows("sh", Some(&enabled), Some(&no_search)).is_empty());
        let stock = multi_launcher::plugins::shell::ShellPlugin.commands();
        assert_eq!(providers.shell.commands(), stock);
        assert_eq!(stock.len(), 4);
        let commands = providers.cached_commands(Some(&enabled));
        assert_eq!(commands.len(), stock.len());
        assert!(stock.iter().all(|row| commands.contains(row)));
        assert!(providers.cached_commands_for_search(Some(&enabled), Some(&no_search)).is_empty());
        assert!(providers.cached_commands(Some(&HashSet::new())).is_empty());
    }

    #[test]
    fn tempfile_bare_provider_admits_checked_create_and_dialog() {
        let enabled = HashSet::from(["tempfile".to_owned()]);
        let rows = super::tempfile_rows("TmP", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, "tempfile:dialog");
        let created = super::tempfile_rows("tmp new café notes", Some(&enabled), None);
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].action, "tempfile:new:café notes");
        let cleared = super::tempfile_rows("tmp clear", Some(&enabled), None);
        assert_eq!(cleared, vec![multi_launcher::plugins::tempfile::clear_action("tmp clear").unwrap()]);
        assert!(super::tempfile_rows("tmp clear", Some(&HashSet::new()), None).is_empty());
        assert!(super::tempfile_rows("tmp create café notes", Some(&HashSet::new()), None).is_empty());
        assert!(super::tempfile_rows("tmp", Some(&HashSet::new()), None).is_empty());
        let commands = super::TempfileBare.commands();
        assert!(commands.iter().any(|action| action.action == "query:tmp rm "));
        assert_eq!(commands.iter().filter(|action| action.action == "query:tmp clear").count(), 1);
    }

    #[test]
    fn snippets_bare_provider_admits_only_stock_dialog_with_search_capability() {
        use multi_launcher::plugin::Plugin;
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["snippets".to_owned()]);
        for query in ["cs", " CS "] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, "snippets");
            assert_eq!(rows[0].1, multi_launcher::plugins::snippets::bare_dialog_opener(query).unwrap());
        }
        for query in ["cs edit sample", "cs add sample text", "csfoo"] {
            assert!(super::search_routed(providers.plugins(), query, Some(&enabled), None).is_empty());
        }
        let no_search = HashMap::from([("snippets".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "cs", Some(&enabled), Some(&no_search)).is_empty());
        let commands = super::SnippetsBare::default().commands();
        assert!(commands.iter().any(|action| action.action == "query:cs"));
        assert!(commands.iter().any(|action| action.action == "query:cs add "));
        assert!(commands.iter().any(|action| action.action == "query:cs edit"));
        assert!(commands.iter().any(|action| action.action == "query:cs rm "));
        assert!(commands.iter().any(|action| action.action == "query:cs list"));
    }

    #[::core::prelude::v1::test]
    fn snippets_snapshot_preserves_stock_adjacent_prefix_and_filters() {
        use multi_launcher::plugins::snippets::{SnippetEntry, search_with_entries};
        let entry = |alias: &str| SnippetEntry {
            alias: alias.into(), text: "body".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: vec!["work".into()],
        };
        let entries = vec![entry("foo"), entry("bar")];
        let enabled = HashSet::from(["snippets".to_owned()]);
        let caps = HashMap::from([("snippets".to_owned(), vec!["search".to_owned()])]);
        let no_search = HashMap::from([("snippets".to_owned(), Vec::new())]);
        for query in ["cs", "csfoo", "CSfoo", "cs list foo", "cs edit foo", "cs rm foo", "id:snippet:run:foo csfoo"] {
            let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
            let expected = multi_launcher::common::query::apply_action_filters(search_with_entries(&effective, &entries), &filters);
            let rows = super::snippets_named_rows(query, &entries, Some(&enabled), Some(&caps));
            assert_eq!(rows, expected, "{query}");
            assert!(super::snippets_named_rows(query, &entries, Some(&HashSet::new()), None).is_empty());
            assert!(super::snippets_named_rows(query, &entries, Some(&enabled), Some(&no_search)).is_empty());
        }
        assert_eq!(super::snippets_named_rows("csfoo", &entries, None, None)[0].action, "snippet:run:foo");
        assert!(super::snippets_named_rows("unrelated", &entries, None, None).is_empty());
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        assert!(providers.retained_projection(&super::SnippetsBare::default(), "unrelated").unwrap().is_empty());
        assert!(providers.retained_projection(&super::SnippetsBare::default(), "csfoo").is_err());
        assert_eq!(providers.retained_projection(&super::SnippetsBare::default(), "cs").unwrap()[0].action, "snippet:dialog");
    }

    #[::core::prelude::v1::test]
    fn snippets_remove_projection_requires_a_unique_exact_stock_row() {
        use multi_launcher::plugins::snippets::{SnippetEntry, search_with_entries};
        let entry = SnippetEntry { alias: "foo".into(), text: "body".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: Vec::new() };
        let entries = vec![entry.clone()];
        let stock = search_with_entries("cs rm foo", &entries);
        assert_eq!(super::filter_projected_snippet_actions(stock.clone(), &entries, None), stock);
        let mut forged = stock[0].clone();
        forged.label = "Remove snippet other".into();
        assert!(super::filter_projected_snippet_actions(vec![forged], &entries, None).is_empty());
        assert!(super::filter_projected_snippet_actions(stock, &[entry.clone(), entry], None).is_empty());
    }

    #[::core::prelude::v1::test]
    fn snippets_saved_provider_refreshes_adjacent_queries_without_unrelated_publication() {
        use multi_launcher::plugins::snippets::{SnippetEntry, SnippetSearchOwner, search_with_entries};
        use std::sync::Arc;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("snippets.json");
        let entries = vec![SnippetEntry { alias: "foo".into(), text: "body".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: Vec::new() }];
        std::fs::write(&path, serde_json::to_vec(&entries).unwrap()).unwrap();
        let owner = SnippetSearchOwner::open(&path, Arc::new(|| {}));
        assert!(owner.snapshot().healthy);
        let provider = super::SnippetsBare::default();
        *provider.owner.lock().unwrap() = Some(owner);
        let enabled = HashSet::from(["snippets".to_owned()]);
        let no_search = HashMap::from([("snippets".to_owned(), Vec::new())]);
        assert!(super::search_routed([&provider as &dyn multi_launcher::plugin::Plugin], "unrelated", Some(&enabled), None).is_empty());
        assert!(provider.projected.lock().unwrap().is_none());
        for query in ["csfoo", "CSfoo", "cs list foo", "cs rm foo"] {
            let rows = super::search_routed([&provider as &dyn multi_launcher::plugin::Plugin], query, Some(&enabled), None);
            assert_eq!(rows.into_iter().map(|(_, action)| action).collect::<Vec<_>>(), search_with_entries(query, &entries));
            assert!(super::search_routed([&provider as &dyn multi_launcher::plugin::Plugin], query, Some(&HashSet::new()), None).is_empty());
            assert!(super::search_routed([&provider as &dyn multi_launcher::plugin::Plugin], query, Some(&enabled), Some(&no_search)).is_empty());
        }
    }

    #[test]
    fn screen_draw_admits_only_exact_toolbar_start_and_close_aliases() {
        use multi_launcher::plugin::Plugin;

        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["screen_draw".to_owned()]);
        let commands = super::ScreenDrawBare.commands();
        assert_eq!(commands.len(), 1);
        let expected = commands[0].clone();

        for query in [
            "sd toolbar",
            "sd open",
            "sa toolbar",
            "sa open",
            " SD  OPEN ",
            " sa\ttoolbar ",
        ] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            assert_eq!(rows, [("screen_draw".to_owned(), expected.clone())]);
            assert!(super::super::screen_draw_toolbar::current_provider(
                query,
                &rows[0].1,
                Some(&enabled),
                None,
            ));
        }

        for (query, wire, busy) in [
            ("sd", "screen_draw:start", false),
            ("sa", "screen_draw:start", false),
            ("sd start", "screen_draw:start", false),
            (" SA  START ", "screen_draw:start", false),
            ("sd close", "screen_draw:close", true),
            ("sa close", "screen_draw:close", true),
        ] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            let [(provider, row)] = rows.as_slice() else { panic!("expected one stock row for {query}") };
            assert_eq!(provider, "screen_draw");
            assert_eq!(row.action, wire);
            assert!(super::super::screen_draw_toolbar::current_provider(query, row, Some(&enabled), None));
            assert!(super::super::screen_draw_capture::search_available(row, busy));
            assert!(!super::super::screen_draw_capture::search_available(row, !busy));
            assert!(!super::super::is_supported_launcher_search_action(row));
            assert!(!super::super::screen_draw_toolbar::current_provider("sd open", row, Some(&enabled), None));
            let mut forged = row.clone();
            forged.label.push('!');
            assert!(!super::super::screen_draw_toolbar::current_provider(query, &forged, Some(&enabled), None));
        }

        for query in [
            "sa start extra",
            "sd close --flag",
            "sd new",
            "sd clear",
            "sa ghost",
            "sa done",
            "sd toolbar extra",
            "sd toolbar --flag",
            "sddone",
        ] {
            assert!(
                super::search_routed(providers.plugins(), query, Some(&enabled), None).is_empty(),
                "{query}"
            );
        }

        assert!(super::search_routed(providers.plugins(), "sd toolbar", Some(&HashSet::new()), None).is_empty());
        let no_search = HashMap::from([("screen_draw".to_owned(), Vec::new())]);
        for query in ["sd", "sa start", "sd close"] {
            assert!(super::search_routed(providers.plugins(), query, Some(&HashSet::new()), None).is_empty());
            assert!(super::search_routed(providers.plugins(), query, Some(&enabled), Some(&no_search)).is_empty());
        }
        assert!(super::search_routed(providers.plugins(), "sa open", Some(&enabled), Some(&no_search)).is_empty());
        assert_eq!(
            super::admitted_commands(&providers.screen_draw),
            [expected],
        );
        let mut forged = commands[0].clone();
        forged.label.push('!');
        assert!(!super::super::screen_draw_toolbar::current_provider(
            "sd toolbar",
            &forged,
            Some(&enabled),
            None,
        ));
    }

    #[test]
    fn pinboard_admits_only_exact_stock_static_capture_and_list_queries() {
        use multi_launcher::commands::{Command, PinboardCommand, parse_action};

        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["pinboard".to_owned()]);
        let expected = multi_launcher::plugins::pinboard::PinboardPlugin
            .search("pinboard list")
            .pop()
            .expect("stock Pinboard List action");

        let capture = multi_launcher::plugins::pinboard::PinboardPlugin
            .search("pinboard capture").pop().unwrap();
        for query in ["pinboard", " PINBOARD ", "pinboard list", "PiNbOaRd CaPtUrE", "pinboard live"] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            let stock = multi_launcher::plugins::pinboard::PinboardPlugin.search(query)
                .into_iter().filter(|row| row == &capture || row == &expected || row.action == "pinboard:live")
                .map(|row| ("pinboard".to_owned(), row)).collect::<Vec<_>>();
            assert_eq!(rows, stock, "{query:?}");
            assert!(!rows.is_empty());
            for (provider, row) in rows {
                assert!(matches!(parse_action(&row), Ok(Command::Pinboard(PinboardCommand::List | PinboardCommand::Capture | PinboardCommand::Live))));
                assert!(super::super::provider_action_is_publishable(&providers, &provider, query, &row, Some(&enabled), None));
                assert!(!super::super::provider_action_is_publishable(&providers, "other", query, &row, Some(&enabled), None));
                assert!(!super::super::is_supported_launcher_search_action(&row));
            }
        }

        for query in [
            "pinboard capture extra",
            "pinboard live extra",
            "pinboard list extra",
            "pinboard: list",
            "pinboardish",
        ] {
            assert!(
                super::search_routed(providers.plugins(), query, Some(&enabled), None).is_empty(),
                "{query:?}"
            );
        }

        assert!(super::search_routed(providers.plugins(), "pinboard", Some(&HashSet::new()), None).is_empty());
        let disabled_search = HashMap::from([("pinboard".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "pinboard", Some(&enabled), Some(&disabled_search)).is_empty());
        assert!(!super::super::pinboard_list::current_provider("pinboard list", &capture, Some(&enabled), None));
        assert!(!super::super::pinboard_list::current_provider("pinboard", &capture, Some(&enabled), Some(&disabled_search)));
        let mut with_args = capture;
        with_args.args = Some("extra".into());
        assert!(!super::super::pinboard_list::current_provider("pinboard", &with_args, Some(&enabled), None));
        let mut forged = expected;
        forged.label.push('!');
        assert!(!super::super::pinboard_list::current_provider(
            "pinboard list",
            &forged,
            Some(&enabled),
            None,
        ));
        assert_eq!(super::admitted_commands(&providers.pinboard).iter().map(|row| row.action.as_str()).collect::<Vec<_>>(), ["query:pinboard"]);
    }

    #[test]
    fn snippets_projection_keeps_stock_filters_and_distinguishes_typed_and_named_edits() {
        use multi_launcher::plugins::snippets::SnippetEntry;
        let rows = vec![SnippetEntry { alias: "alpha".into(), text: "text".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: vec!["work".into()] }];
        let enabled = HashSet::from(["snippets".to_owned()]);
        let projected = super::snippets_named_rows("cs edit tag:work !tag:private !id:unrelated", &rows, Some(&enabled), None);
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].action, "snippet:edit:alpha");
        let typed_edit = super::snippets_named_rows("cs edit alpha replacement", &rows, Some(&enabled), None);
        assert_eq!(typed_edit.len(), 1);
        assert_eq!(typed_edit[0].action, "snippet:add:alpha|replacement");
        assert!(super::snippets_named_rows("cs edit alpha", &rows, Some(&HashSet::new()), None).is_empty());
    }

    #[test]
    fn snippets_named_projection_excludes_duplicates_even_if_only_one_matches_filter() {
        use multi_launcher::plugins::snippets::SnippetEntry;
        let rows = vec![
            SnippetEntry { alias: "same".into(), text: "first".into(), hide_contents: false, prompt_for_fields: false, fields: Vec::new(), tags: vec!["work".into()] },
            SnippetEntry { alias: "same".into(), text: "second".into(), hide_contents: false, prompt_for_fields: false, fields: Vec::new(), tags: vec!["other".into()] },
        ];
        assert!(super::snippets_named_rows("cs edit tag:work", &rows, None, None).is_empty());
    }
    #[test]
    fn snippet_run_admission_includes_all_supported_modes() {
        use multi_launcher::plugins::snippets::SnippetEntry;
        let entry = |text: &str, prompted| SnippetEntry {
            alias: "a".into(), text: text.into(), hide_contents: false,
            prompt_for_fields: prompted, fields: Vec::new(), tags: Vec::new(),
        };
        assert!(super::snippet_without_prompt(&entry("plain", false)));
        assert!(super::snippet_without_prompt(&entry("{{sys.clipboard}}", false)));
        assert!(super::snippet_without_prompt(&entry("{{name}}", true)));
    }

    #[test]
    fn snippets_plain_projection_admits_only_unique_safe_run_actions() {
        use multi_launcher::plugins::snippets::SnippetEntry;
        let rows = vec![SnippetEntry { alias: "alpha".into(), text: "text".into(), hide_contents: false,
            prompt_for_fields: false, fields: Vec::new(), tags: vec!["work".into()] }];
        let allowed = HashSet::from(["alpha".to_owned()]);
        let projected = super::projected_snippet_actions("cs list tag:work", &rows, Some(&allowed));
        assert_eq!(projected.len(), 1);
        assert!(matches!(multi_launcher::commands::parse_action(&projected[0]), Ok(multi_launcher::commands::Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(_)))));
        assert!(super::projected_snippet_actions("cs list tag:work", &rows, Some(&HashSet::new())).is_empty());
        let typed_edit = super::projected_snippet_actions("cs edit alpha replacement", &rows, Some(&allowed));
        assert_eq!(typed_edit.len(), 1);
        assert_eq!(typed_edit[0].action, "snippet:add:alpha|replacement");
    }

    #[test]
    fn clipboard_catalog_receipt_rejects_same_id_with_changed_body() {
        use std::sync::{Arc, RwLock};
        use multi_launcher::clipboard_modify::model::{ClipboardModifierCatalog, ClipboardTemplate};
        let old = Arc::new(ClipboardModifierCatalog::new(vec![ClipboardTemplate {
            id: "same-id".into(), label: "Same".into(), aliases: vec![],
            template: "before {{clipboard}}".into(), processor: None,
        }], vec![]).unwrap());
        let shared = Arc::new(RwLock::new(old.clone()));
        assert!(super::clipboard_catalog_is_current(&shared, &old));
        let mut replacement = (*old).clone();
        replacement.templates[0].template = "after {{clipboard}}".into();
        *shared.write().unwrap() = Arc::new(replacement);
        assert!(!super::clipboard_catalog_is_current(&shared, &old));
    }

    #[test]
    fn clipboard_provider_projects_cold_custom_catalog_and_effective_filtered_query() {
        use std::sync::{Arc, Mutex, RwLock, atomic::AtomicBool};
        use multi_launcher::clipboard_modify::model::{ClipboardModifierCatalog, ClipboardTemplate};
        let catalog = Arc::new(ClipboardModifierCatalog::new(vec![ClipboardTemplate {
            id: "custom-owned".into(), label: "Custom owned".into(), aliases: vec![],
            template: "owned {{clipboard}}".into(), processor: None,
        }], vec![]).unwrap());
        let provider = super::ClipboardModifyBare {
            catalog: Arc::new(RwLock::new(catalog.clone())), ready: AtomicBool::new(false), projected: Mutex::new(None),
        };
        assert!(provider.search("cm template custom-owned").is_empty());
        provider.ready.store(true, std::sync::atomic::Ordering::Release);
        let enabled = HashSet::from(["clipboard_modify".to_owned()]);
        let rows = super::search_routed([&provider as &dyn Plugin], "cm template custom-owned !id:unrelated", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.action, "clipboard_modify:execute");
        let (effective, used) = provider.projected.lock().unwrap().take().unwrap();
        assert_eq!(effective.trim(), "cm template custom-owned");
        assert!(Arc::ptr_eq(&used, &catalog));
        assert_eq!(provider.search("cm template custom-owned")[0].action, "clipboard_modify:execute");
    }

    #[test]
    fn installed_folder_size_provider_obeys_exact_query_and_capabilities() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["folder_size".to_owned()]);
        let rows = super::search_routed(providers.plugins(), "FolderSize", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "folder_size");
        let filtered = super::search_routed(providers.plugins(), "kind:foldersize foldersize", Some(&enabled), None);
        assert_eq!(filtered.len(), 1);
        assert!(super::super::folder_size::current_provider("kind:foldersize foldersize", &filtered[0].1, Some(&enabled), None));
        assert!(super::super::folder_size::current_provider("FolderSize", &rows[0].1, Some(&enabled), None));
        assert!(super::search_routed(providers.plugins(), "foldersize extra", Some(&enabled), None).is_empty());
        assert!(super::search_routed(providers.plugins(), "foldersize", Some(&HashSet::new()), None).is_empty());
        let disabled = HashMap::from([("folder_size".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "foldersize", Some(&enabled), Some(&disabled)).is_empty());
    }

    #[test]
    fn installed_duplicate_finder_provider_obeys_exact_query_and_capabilities() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["duplicate_finder".to_owned()]);
        let rows = super::search_routed(providers.plugins(), "DFF", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "duplicate_finder");
        assert!(super::super::duplicate_finder::current_provider("DFF", &rows[0].1, Some(&enabled), None));
        let filtered = super::search_routed(providers.plugins(), "kind:dff dff", Some(&enabled), None);
        assert_eq!(filtered.len(), 1);
        assert!(super::super::duplicate_finder::current_provider("kind:dff dff", &filtered[0].1, Some(&enabled), None));
        assert!(super::search_routed(providers.plugins(), "dff extra", Some(&enabled), None).is_empty());
        assert!(super::search_routed(providers.plugins(), "dff", Some(&HashSet::new()), None).is_empty());
        let disabled = HashMap::from([("duplicate_finder".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "dff", Some(&enabled), Some(&disabled)).is_empty());
        assert_eq!(providers.plugins().find(|plugin| plugin.name() == "duplicate_finder").unwrap().commands()[0].action, "query:dff");
    }

    #[cfg(windows)]
    #[test]
    fn installed_zip_extractor_provider_obeys_exact_query_and_capabilities() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["zip_extractor".to_owned()]);
        let rows = super::search_routed(providers.plugins(), " ZIP ", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "zip_extractor");
        assert!(super::super::zip_extractor::current_provider("zip", &rows[0].1, Some(&enabled), None));
        let mut forged = rows[0].1.clone();
        forged.args = Some("from.zip".into());
        assert!(!super::super::zip_extractor::current_provider("zip", &forged, Some(&enabled), None));
        assert!(super::search_routed(providers.plugins(), "zip path.zip", Some(&enabled), None).is_empty());
        assert!(super::search_routed(providers.plugins(), "zip", Some(&HashSet::new()), None).is_empty());
        let disabled = HashMap::from([("zip_extractor".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "zip", Some(&enabled), Some(&disabled)).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn installed_file_lock_provider_obeys_exact_query_and_capabilities() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["file_lock".to_owned()]);
        let rows = super::search_routed(providers.plugins(), "FileLock", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "file_lock");
        assert!(super::super::file_lock::current_provider("FileLock", &rows[0].1, Some(&enabled), None));
        let filtered = super::search_routed(providers.plugins(), "kind:filelock filelock", Some(&enabled), None);
        assert_eq!(filtered.len(), 1);
        assert!(super::super::file_lock::current_provider("kind:filelock filelock", &filtered[0].1, Some(&enabled), None));
        assert!(super::search_routed(providers.plugins(), "filelock extra", Some(&enabled), None).is_empty());
        assert!(super::search_routed(providers.plugins(), "filelock", Some(&HashSet::new()), None).is_empty());
        let disabled = HashMap::from([("file_lock".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "filelock", Some(&enabled), Some(&disabled)).is_empty());
    }

    #[test]
    fn installed_screenshot_provider_publishes_all_stock_destinations() {
        use multi_launcher::plugin::Plugin;

        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["screenshot".to_owned()]);
        let stock = multi_launcher::plugins::screenshot::ScreenshotPlugin;
        for query in ["ss", "ss delay 3", "ss delay 5", "ss delay 10", "ss cancel"] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            let expected = stock.search(query);
            assert!(!expected.is_empty());
            assert_eq!(rows.len(), expected.len(), "{query}");
            for ((provider, actual), expected) in rows.iter().zip(expected) {
                assert_eq!(provider, "screenshot");
                assert_eq!(actual.action, expected.action);
                assert_eq!(actual.label, expected.label);
            }
        }
        for query in ["ss delay 4", "ss delay 3 region", "ss cancel extra"] {
            assert!(super::search_routed(providers.plugins(), query, Some(&enabled), None).is_empty());
        }
        let caps = HashMap::from([("screenshot".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "ss", Some(&enabled), Some(&caps)).is_empty());
    }

    #[test]
    fn installed_qr_provider_preserves_literal_payload_and_search_gates() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["qr".to_owned()]);
        for (query, expected) in [("qr", None), ("qr  β", Some(" β"))] {
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            assert_eq!(rows.len(), 1, "{query:?}");
            let (provider, action) = &rows[0];
            assert_eq!(provider, "qr");
            assert_eq!(action.action, "qr:open");
            assert_eq!(action.args.as_deref(), expected);
            assert!(!action.label.contains('β'));
            assert!(!action.desc.contains('β'));
            assert_eq!(
                multi_launcher::plugin::Plugin::capabilities(&providers.qr),
                &["search"],
            );
        }
        assert!(super::search_routed(providers.plugins(), "qr  β", Some(&HashSet::new()), None).is_empty());
        let caps = HashMap::from([("qr".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "qr", Some(&enabled), Some(&caps)).is_empty());
    }

    #[test]
    fn installed_activity_provider_uses_stock_search_gates() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["activity".to_owned()]);
        let rows = super::search_routed(providers.plugins(), "activity", Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "activity");
        assert!(super::super::activity::provider_is_current("activity", &rows[0].1, Some(&enabled), None));
        let caps = HashMap::from([("activity".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers.plugins(), "activity", Some(&enabled), Some(&caps)).is_empty());
    }

    #[test]
    fn installed_web_providers_use_shared_search_and_capability_gates() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        for (name, query) in [("reddit", "red cat"), ("runescape_search", "rs cat"),
            ("runescape_search", "osrs cat"), ("weather", "weather London"),
            ("wikipedia", "wiki cat"), ("youtube", "yt cat")] {
            let enabled = HashSet::from([name.to_owned()]);
            let caps = HashMap::from([(name.to_owned(), vec!["search".to_owned()])]);
            let rows = search_filtered_plugins_with_origin(providers.plugins(), query, Some(&enabled), Some(&caps));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, name);
            assert!(super::WebProvider::from_name(name).unwrap().is_current(query, &rows[0].1, Some(&enabled), Some(&caps)));
            assert!(!super::WebProvider::from_name(name).unwrap().is_current(query, &rows[0].1, Some(&HashSet::new()), Some(&caps)));
            let disabled = HashMap::from([(name.to_owned(), Vec::new())]);
            assert!(!super::WebProvider::from_name(name).unwrap().is_current(query, &rows[0].1, Some(&enabled), Some(&disabled)));
        }
        assert_eq!(super::WebProvider::from_name("web_search"), Some(super::WebProvider::Google));
    }

    #[test]
    fn convert_cached_commands_follow_stable_egui_order() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["base_convert".to_owned(), "unit_convert".to_owned()]);
        let commands = providers.cached_commands(Some(&enabled));
        let rows = commands.iter().map(|action| (action.label.as_str(), action.desc.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(rows, [
            ("conv", "Unit convert"),
            ("conv", "Base Convert"),
            ("convert", "Unit convert"),
            ("convert", "Base Convert"),
        ]);
    }

    #[test]
    fn installed_text_case_and_emoji_keep_stock_rows_and_completions() {
        use multi_launcher::{
            plugin::Plugin,
            plugins::{emoji::EmojiPlugin, text_case::TextCasePlugin},
        };

        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["text_case".to_owned(), "emoji".to_owned()]);
        let capabilities = HashMap::from([
            ("text_case".to_owned(), vec!["search".to_owned()]),
            ("emoji".to_owned(), vec!["search".to_owned()]),
        ]);
        let text_case = TextCasePlugin;
        let emoji = EmojiPlugin::default();

        for (provider, query, stock_rows) in [
            (
                "text_case",
                "case hello world",
                text_case.search("case hello world"),
            ),
            (
                "text_case",
                "case upper straße café",
                text_case.search("case upper straße café"),
            ),
            ("emoji", "emoji list", emoji.search("emoji list")),
            ("emoji", "emoji thumbs", emoji.search("emoji thumbs")),
        ] {
            let rows = super::search_routed(
                providers.plugins(),
                query,
                Some(&enabled),
                Some(&capabilities),
            );
            assert_eq!(
                rows.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
                vec![provider; stock_rows.len()],
            );
            assert_eq!(
                rows.into_iter().map(|(_, action)| action).collect::<Vec<_>>(),
                stock_rows,
                "{provider} must publish its stock output in stock order for {query:?}",
            );
        }

        assert!(super::search_routed(
            providers.plugins(),
            "case hello world",
            Some(&HashSet::new()),
            Some(&capabilities),
        )
        .is_empty());
        let emoji_search_disabled = HashMap::from([("emoji".to_owned(), Vec::new())]);
        assert!(super::search_routed(
            providers.plugins(),
            "emoji thumbs",
            Some(&enabled),
            Some(&emoji_search_disabled),
        )
        .is_empty());

        let commands = providers.cached_commands(Some(&enabled));
        let command_rows = commands
            .iter()
            .map(|action| (action.label.as_str(), action.desc.as_str(), action.action.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(command_rows, [
            ("case <text>", "Text Case", "query:case "),
            ("emoji", "Emoji", "query:emoji "),
            ("emoji list", "Emoji", "query:emoji list"),
        ]);
        let completion_index = multi_launcher::completion::build_index(&commands, &[]);
        assert_eq!(
            multi_launcher::completion::suggestions(&completion_index, "case", 5),
            ["case <text>"]
        );
        assert_eq!(
            multi_launcher::completion::suggestions(&completion_index, "emoji", 5),
            ["emoji list"]
        );
    }

    struct Fixture {
        name: &'static str,
        prefix: &'static str,
        rows: Vec<Action>,
        commands: Vec<Action>,
    }
    impl Plugin for Fixture {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            "fixture"
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
        fn query_prefixes(&self) -> &[&str] {
            std::slice::from_ref(&self.prefix)
        }
        fn commands(&self) -> Vec<Action> {
            self.commands.clone()
        }
        fn search(&self, _: &str) -> Vec<Action> {
            self.rows.clone()
        }
    }
    fn action(label: &str, command: &str) -> Action {
        Action {
            label: label.into(),
            desc: String::new(),
            action: command.into(),
            args: None,
        }
    }

    #[test]
    fn google_exclusive_route_preserves_shared_query_and_capability_policy() {
        let google = multi_launcher::plugins_builtin::WebSearchPlugin;
        let competitor = Fixture {
            name: "competitor", prefix: "g", rows: vec![action("competitor", "other")], commands: Vec::new(),
        };
        let providers: [&dyn Plugin; 2] = [&google, &competitor];
        let disabled = HashSet::from(["competitor".to_owned()]);
        let query = "g Café+Tea";
        let rows = super::search_routed(providers, query, Some(&disabled), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "web_search");
        assert!(super::search_routed_excluding(providers, query, Some(&disabled), None, Some("web_search")).is_empty());
        assert_eq!(rows[0].1.action, "https://www.google.com/search?q=Caf%C3%A9%2BTea");
        assert!(super::WebProvider::Google.is_current(query, &rows[0].1, Some(&disabled), None));
        let no_search = HashMap::from([("web_search".to_owned(), Vec::new())]);
        assert!(super::search_routed(providers, query, Some(&disabled), Some(&no_search)).is_empty());
        assert!(!super::WebProvider::Google.is_current(query, &rows[0].1, Some(&disabled), Some(&no_search)));
        assert!(super::search_routed(providers, "G cat", Some(&disabled), None).is_empty());
        let tab = super::search_routed(providers, "g\tcat", Some(&disabled), None);
        assert_eq!(tab.len(), 1);
        assert_eq!(tab[0].0, "competitor");
        let enabled = HashSet::from(["web_search".to_owned()]);
        assert!(super::search_routed(providers, "kind:https g cat", Some(&disabled), None).is_empty());
        let filtered = super::search_routed(providers, "kind:https g cat", Some(&enabled), None);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1.action, "https://www.google.com/search?q=cat");
        assert!(super::search_routed(providers, "g ", Some(&enabled), None).is_empty());
    }

    #[test]
    fn web_membership_fence_precedes_provider_search_and_google_exception() {
        let providers = super::InstalledLauncherProviders::test_without_persisted_providers();
        for (id, query) in [("web_search", "g cats"), ("wikipedia", "wiki cats"),
            ("youtube", "yt cats"), ("reddit", "red cats"),
            ("runescape_search", "rs cats"), ("weather", "weather London")] {
            let enabled = HashSet::from([id.to_owned()]);
            let rows = super::search_routed(providers.plugins(), query, Some(&enabled), None);
            assert!(rows.iter().any(|(name, _)| name == id), "{id}");
            assert!(super::search_routed_excluding(providers.plugins(), query, Some(&enabled), None, Some(id)).is_empty(), "{id}");
        }
        let disabled = HashSet::new();
        assert!(!super::search_routed(providers.plugins(), "g cats", Some(&disabled), None).is_empty());
        assert!(super::search_routed_excluding(providers.plugins(), "g cats", Some(&disabled), None, Some("web_search")).is_empty());
        assert!(!providers.cached_commands(Some(&disabled)).iter().any(|action| action.action == "query:g "));
    }

    #[test]
    fn provider_admission_keeps_navigation_and_shared_gate_order() {
        let folder = Fixture {
            name: "folders",
            prefix: "f",
            rows: vec![action("one", "C:\\one"), action("two", "C:\\two")],
            commands: vec![
                action("f", "query:f "),
                action("f list", "query:f list "),
                action("f add", "query:f add "),
                action("f rm", "query:f rm "),
            ],
        };
        let bookmark = Fixture {
            name: "bookmarks",
            prefix: "bm",
            rows: vec![action("site", "https://example.com")],
            commands: vec![
                action("bm", "query:bm "),
                action("bm list", "query:bm list"),
                action("bm add", "query:bm add "),
            ],
        };
        assert_eq!(
            admitted_commands(&folder)
                .iter()
                .map(|a| a.label.as_str())
                .collect::<Vec<_>>(),
            vec!["f", "f list", "f add", "f rm"]
        );
        assert_eq!(
            admitted_commands(&bookmark)
                .iter()
                .map(|a| a.label.as_str())
                .collect::<Vec<_>>(),
            vec!["bm", "bm list", "bm add"]
        );
        let providers: [&dyn Plugin; 2] = [&folder, &bookmark];
        let enabled = HashSet::from(["folders".to_owned(), "bookmarks".to_owned()]);
        let caps = HashMap::from([
            ("folders".to_owned(), vec!["search".to_owned()]),
            ("bookmarks".to_owned(), vec![]),
        ]);
        let rows =
            search_filtered_plugins_with_origin(providers, "F list", Some(&enabled), Some(&caps));
        assert_eq!(
            rows,
            vec![
                ("folders".to_owned(), folder.rows[0].clone()),
                ("folders".to_owned(), folder.rows[1].clone())
            ]
        );
        assert!(
            search_filtered_plugins_with_origin(providers, "bm list", Some(&enabled), Some(&caps))
                .is_empty()
        );
        assert!(
            search_filtered_plugins_with_origin(providers, "f", Some(&HashSet::new()), None)
                .is_empty()
        );
    }
}
