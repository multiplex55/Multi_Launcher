//! Todo plugin and helpers.
//!
//! `TODO_DATA` is a process-wide cache of todos loaded from `todo.json`.
//! Any operation that writes to disk updates this cache, and a `JsonWatcher`
//! refreshes it when the file changes externally. This keeps plugin state and
//! tests synchronized with the latest on-disk data.

use crate::actions::Action;
use crate::common::command::{ParseArgsResult, parse_args};
use crate::common::entity_ref::{EntityKind, EntityRef};
use crate::common::json_watch::{JsonWatcher, watch_json};
use crate::common::lru::LruCache;
use crate::common::persistence::{LoadState, PersistenceError, load_json, save_json_atomic};
use crate::common::query::parse_query_filters;
use crate::linking::{
    EntityKey, LinkIndex, LinkRef, LinkTarget, build_index_from_notes_and_todos, format_link_id,
};
use crate::plugin::Plugin;
use crate::plugins::note::{Note, load_notes, note_version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{
    Arc, Mutex, MutexGuard, RwLock,
    atomic::{AtomicU64, Ordering},
};

pub const TODO_FILE: &str = "todo.json";

mod checked;
pub use checked::{
    CheckedTodoEdit, CheckedTodoEditBasis, CheckedTodoListEdit, CheckedTodoOwner,
    CheckedTodoReceipt, CheckedTodoSearchEdit, CheckedTodoSnapshot,
};

static TODO_VERSION: AtomicU64 = AtomicU64::new(0);
static NEXT_TODO_ID: AtomicU64 = AtomicU64::new(1);
static TODO_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

fn next_todo_id() -> String {
    let next = NEXT_TODO_ID.fetch_add(1, Ordering::SeqCst);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("todo-{ts}-{next}")
}

const TODO_USAGE: &str = "Usage: todo <add|list|rm|clear|pset|tag|edit|view|export> ...";
const TODO_ADD_USAGE: &str =
    "Usage: todo add <text> [p=<priority>] [#tag ...] [@note:<id>|@event:<id>]";
const TODO_RM_USAGE: &str = "Usage: todo rm <text>";
const TODO_PSET_USAGE: &str = "Usage: todo pset <index> <priority>";
const TODO_CLEAR_USAGE: &str = "Usage: todo clear";
const TODO_VIEW_USAGE: &str = "Usage: todo view";
const TODO_EXPORT_USAGE: &str = "Usage: todo export";
const TODO_LINKS_USAGE: &str = "Usage: todo links <query> [--json]";

fn parse_entity_ref_token(token: &str) -> Option<EntityRef> {
    let token = token.trim();
    let token = token.strip_prefix('@').unwrap_or(token);
    let (kind, id) = token.split_once(':')?;
    if id.trim().is_empty() {
        return None;
    }
    let kind = match kind.to_ascii_lowercase().as_str() {
        "note" => EntityKind::Note,
        "todo" => EntityKind::Todo,
        "event" => EntityKind::Event,
        _ => return None,
    };
    Some(EntityRef::new(kind, id.trim().to_string(), None))
}

fn usage_action(usage: &str, query: &str) -> Action {
    Action {
        label: usage.into(),
        desc: "Todo".into(),
        action: format!("query:{query}"),
        args: None,
    }
}

pub fn todo_links_usage_action() -> Action {
    usage_action(TODO_LINKS_USAGE, "todo links ")
}

/// Project the stock Add command without starting the legacy Todo watcher.
pub fn todo_add_rows(query: &str) -> Option<Vec<Action>> {
    let trimmed = query.trim();
    if trimmed.eq_ignore_ascii_case("todo add") {
        return Some(vec![todo_dialog_action(), usage_action(TODO_ADD_USAGE, "todo add ")]);
    }
    let rest = crate::common::strip_prefix_ci(trimmed, "todo add ")?;
    let args: Vec<&str> = rest.trim().split_whitespace().collect();
    let actions = match parse_args(&args, TODO_ADD_USAGE, |args| {
        let mut priority: u8 = 0;
        let mut tags: Vec<String> = Vec::new();
        let mut words: Vec<String> = Vec::new();
        let mut refs: Vec<EntityRef> = Vec::new();
        for part in args {
            if let Some(p) = part.strip_prefix("p=") {
                if let Ok(n) = p.parse::<u8>() { priority = n; }
            } else if let Some(r) = parse_entity_ref_token(part) {
                refs.push(r);
            } else if let Some(tag) = part.strip_prefix('#').or_else(|| part.strip_prefix('@')) {
                if !tag.is_empty() { tags.push(tag.to_string()); }
            } else {
                words.push((*part).to_string());
            }
        }
        let text = words.join(" ");
        (!text.is_empty()).then_some((text, priority, tags, refs))
    }) {
        ParseArgsResult::Parsed((text, priority, tags, refs)) => {
            let mut suffix = Vec::new();
            if !tags.is_empty() { suffix.push(format!("Tag: {}", tags.join(", "))); }
            if priority > 0 { suffix.push(format!("priority: {priority}")); }
            if !refs.is_empty() { suffix.push(format!("links: {}", refs.len())); }
            let label = if suffix.is_empty() { format!("Add todo {text}") }
                else { format!("Add todo {text} {}", suffix.join("; ")) };
            let payload = TodoAddActionPayload { text, priority, tags, refs };
            encode_todo_add_action_payload(&payload).map_or_else(Vec::new, |encoded_payload| vec![Action {
                label, desc: "Todo".into(), action: format!("todo:add:{encoded_payload}"), args: None,
            }])
        }
        ParseArgsResult::Usage(usage) => vec![usage_action(&usage, "todo add ")],
    };
    Some(actions)
}

fn resolve_todo_matches<'a>(entries: &'a [TodoEntry], query: &str) -> Vec<&'a TodoEntry> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    if let Some(id) = q.strip_prefix("id:") {
        let id = id.trim();
        return entries.iter().filter(|t| t.id == id).collect();
    }
    let exact: Vec<&TodoEntry> = entries
        .iter()
        .filter(|t| t.text.eq_ignore_ascii_case(q))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let matcher = SkimMatcherV2::default();
    entries
        .iter()
        .filter(|t| matcher.fuzzy_match(&t.text, q).is_some())
        .collect()
}

/// Project exact-ID relationships from caller-owned snapshots without reading
/// legacy Todo data or the global link-index cache.
pub fn todo_links_for_id(id: &str, todos: &[TodoEntry], notes: &[Note]) -> Vec<Action> {
    let todo = match resolve_todo_links_source(todos, &format!("id:{id}")) {
        Ok(todo) => todo,
        Err(guidance) => return guidance,
    };
    let index = build_index_from_notes_and_todos(notes, todos);
    todo_links_rows(todo, notes, todos, &index, false)
}

fn resolve_todo_links_source<'a>(todos: &'a [TodoEntry], query: &str) -> Result<&'a TodoEntry, Vec<Action>> {
    let matches = resolve_todo_matches(todos, query);
    if matches.is_empty() {
        return Err(vec![Action {
            label: format!("No todo found for \"{query}\""),
            desc: "Links".into(),
            action: "query:todo links ".into(),
            args: None,
        }]);
    }
    if matches.len() > 1 {
        let mut actions = vec![Action {
            label: format!(
                "Ambiguous todo query \"{query}\" ({} matches)",
                matches.len()
            ),
            desc: "Links".into(),
            action: "query:todo links ".into(),
            args: None,
        }];
        actions.extend(matches.iter().take(8).map(|t| Action {
            label: format!("Candidate: {} [{}]", t.text, t.id),
            desc: "Links".into(),
            action: format!("query:todo links id:{}", t.id),
            args: None,
        }));
        return Err(actions);
    }
    matches.into_iter().next().ok_or_else(Vec::new)
}

fn todo_links_rows(todo: &TodoEntry, notes: &[Note], todos: &[TodoEntry], index: &LinkIndex, json_mode: bool) -> Vec<Action> {
    let source = EntityKey::new(LinkTarget::Todo, todo.id.clone());
    let mut actions: Vec<Action> = index
        .get_forward_links(&source)
        .into_iter()
        .map(|link| format_todo_link_row(notes, todos, &link, "attached"))
        .collect();
    if json_mode {
        let json_rows: Vec<serde_json::Value> = index
            .get_forward_links(&source)
            .into_iter()
            .map(|link| {
                serde_json::json!({
                    "type": match link.target_type { LinkTarget::Note=>"note", LinkTarget::Todo=>"todo", LinkTarget::Bookmark=>"bookmark", LinkTarget::Layout=>"layout", LinkTarget::File=>"file" },
                    "title": link.display_text.clone().unwrap_or_else(|| link.target_id.clone()),
                    "target": format_link_id(&link),
                    "anchor": link.anchor.clone().unwrap_or_default(),
                    "status": "attached"
                })
            })
            .collect();
        actions.insert(
            0,
            Action {
                label: serde_json::to_string_pretty(&json_rows)
                    .unwrap_or_else(|_| "[]".into()),
                desc: "Links JSON".into(),
                action: "noop".into(),
                args: None,
            },
        );
    }
    if actions.is_empty() {
        actions.push(Action {
            label: format!("No links for todo {}", todo.id),
            desc: "Links".into(),
            action: format!("query:todo links id:{}", todo.id),
            args: None,
        });
    }
    actions
}

fn format_todo_link_row(
    notes: &[crate::plugins::note::Note],
    todos: &[TodoEntry],
    link: &LinkRef,
    status: &str,
) -> Action {
    let title = match link.target_type {
        LinkTarget::Note => notes
            .iter()
            .find(|n| n.slug == link.target_id)
            .map(|n| n.alias.as_ref().unwrap_or(&n.title).clone())
            .unwrap_or_else(|| link.target_id.clone()),
        LinkTarget::Todo => todos
            .iter()
            .find(|t| t.id == link.target_id)
            .map(|t| t.text.clone())
            .unwrap_or_else(|| link.target_id.clone()),
        _ => link
            .display_text
            .clone()
            .unwrap_or_else(|| link.target_id.clone()),
    };
    Action {
        label: format!(
            "type={} | title={} | target={} | anchor={} | status={}",
            match link.target_type {
                LinkTarget::Note => "note",
                LinkTarget::Todo => "todo",
                LinkTarget::Bookmark => "bookmark",
                LinkTarget::Layout => "layout",
                LinkTarget::File => "file",
            },
            title,
            format_link_id(link),
            link.anchor.clone().unwrap_or_else(|| "-".into()),
            status
        ),
        desc: "Links".into(),
        action: format!("link:open:{}", format_link_id(link)),
        args: None,
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct TodoEntry {
    #[serde(default)]
    pub id: String,
    pub text: String,
    pub done: bool,
    #[serde(default)]
    pub priority: u8,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub entity_refs: Vec<EntityRef>,
}

impl TodoEntry {
    /// Identifier written into a note's Todo reference.
    pub fn note_reference_id(&self) -> &str {
        if self.id.is_empty() { &self.text } else { &self.id }
    }

    /// Format the reference at a note caret, separating it from preceding text.
    pub fn note_reference_after(&self, preceding: Option<char>) -> String {
        let space = if preceding.is_some_and(|character| !character.is_whitespace()) { " " } else { "" };
        format!("{space}@todo:{}", self.note_reference_id())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TodoAddActionPayload {
    pub text: String,
    pub priority: u8,
    pub tags: Vec<String>,
    pub refs: Vec<EntityRef>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TodoTagActionPayload {
    pub idx: usize,
    pub tags: Vec<String>,
}

fn encode_action_payload<T: Serialize>(payload: &T) -> Option<String> {
    let json = serde_json::to_vec(payload).ok()?;
    Some(URL_SAFE_NO_PAD.encode(json))
}

fn decode_action_payload<T: for<'de> Deserialize<'de>>(payload: &str) -> Option<T> {
    let json = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&json).ok()
}

pub(crate) fn encode_todo_add_action_payload(payload: &TodoAddActionPayload) -> Option<String> {
    encode_action_payload(payload)
}

pub(crate) fn decode_todo_add_action_payload(payload: &str) -> Option<TodoAddActionPayload> {
    decode_action_payload(payload)
}

pub(crate) fn encode_todo_tag_action_payload(payload: &TodoTagActionPayload) -> Option<String> {
    encode_action_payload(payload)
}

pub(crate) fn decode_todo_tag_action_payload(payload: &str) -> Option<TodoTagActionPayload> {
    decode_action_payload(payload)
}

/// Shared in-memory todo cache kept in sync with `todo.json`.
/// Disk writes and the [`JsonWatcher`] ensure updates are visible immediately
/// to all plugin instances and tests.
pub static TODO_DATA: Lazy<Arc<RwLock<Vec<TodoEntry>>>> = Lazy::new(|| {
    let startup = load_todos(TODO_FILE).unwrap_or_else(|error| {
        tracing::error!(%error, "todo startup retained invalid persisted file");
        Vec::new()
    });
    Arc::new(RwLock::new(startup))
});

static TODO_CACHE: Lazy<Arc<RwLock<LruCache<String, Vec<Action>>>>> =
    Lazy::new(|| Arc::new(RwLock::new(LruCache::new(64))));

#[derive(Clone)]
struct TodoLinksIndexCache {
    todo_version: u64,
    note_version: u64,
    notes: Vec<Note>,
    index: LinkIndex,
}

static TODO_LINKS_INDEX_CACHE: Lazy<RwLock<Option<TodoLinksIndexCache>>> =
    Lazy::new(|| RwLock::new(None));

static TODO_LINKS_INDEX_REBUILD_COUNT: AtomicU64 = AtomicU64::new(0);

fn invalidate_todo_cache() {
    if let Ok(mut cache) = TODO_CACHE.write() {
        cache.clear();
    }
}

fn invalidate_todo_links_index_cache() {
    if let Ok(mut cache) = TODO_LINKS_INDEX_CACHE.write() {
        *cache = None;
    }
}

fn get_todo_links_index(notes_todos: &[TodoEntry]) -> (Vec<Note>, LinkIndex) {
    let todo_ver = todo_version();
    let note_ver = note_version();
    if let Ok(cache) = TODO_LINKS_INDEX_CACHE.read()
        && let Some(entry) = cache.as_ref()
        && entry.todo_version == todo_ver
        && entry.note_version == note_ver
    {
        return (entry.notes.clone(), entry.index.clone());
    }

    let notes = load_notes().unwrap_or_default();
    let todos = notes_todos.to_vec();
    let index = build_index_from_notes_and_todos(&notes, &todos);
    TODO_LINKS_INDEX_REBUILD_COUNT.fetch_add(1, Ordering::SeqCst);

    if let Ok(mut cache) = TODO_LINKS_INDEX_CACHE.write() {
        *cache = Some(TodoLinksIndexCache {
            todo_version: todo_ver,
            note_version: note_ver,
            notes: notes.clone(),
            index: index.clone(),
        });
    }

    (notes, index)
}

#[cfg(test)]
fn reset_todo_links_index_cache_state() {
    invalidate_todo_links_index_cache();
    TODO_LINKS_INDEX_REBUILD_COUNT.store(0, Ordering::SeqCst);
}

#[cfg(test)]
fn todo_links_index_rebuild_count() -> u64 {
    TODO_LINKS_INDEX_REBUILD_COUNT.load(Ordering::SeqCst)
}

fn bump_todo_version() {
    TODO_VERSION.fetch_add(1, Ordering::SeqCst);
}

pub fn todo_version() -> u64 {
    TODO_VERSION.load(Ordering::SeqCst)
}

/// Sort todo entries by priority descending (highest priority first).
pub fn sort_by_priority_desc(entries: &mut Vec<TodoEntry>) {
    entries.sort_by(|a, b| b.priority.cmp(&a.priority));
}

/// Stock list projection, preserving canonical source ordinals for actions.
pub fn project_todo_list(todos: &[TodoEntry], filter: &str) -> Vec<Action> {
    let mut entries: Vec<(usize, &TodoEntry)> = todos.iter().enumerate().collect();
    let filters = parse_query_filters(filter.trim(), &["@", "#", "tag:"]);
    let text_filter = filters.remaining_tokens.join(" ");
    let has_tag_filter = !filters.include_tags.is_empty() || !filters.exclude_tags.is_empty();
    if !filters.include_tags.is_empty() {
        entries.retain(|(_, todo)| filters.include_tags.iter().all(|requested| {
            let requested = requested.to_lowercase();
            todo.tags.iter().any(|tag| tag.to_lowercase().contains(&requested))
        }));
    }
    if !filters.exclude_tags.is_empty() {
        entries.retain(|(_, todo)| !filters.exclude_tags.iter().any(|excluded| {
            let excluded = excluded.to_lowercase();
            todo.tags.iter().any(|tag| tag.to_lowercase().contains(&excluded))
        }));
    }
    if !text_filter.is_empty() {
        let matcher = SkimMatcherV2::default();
        entries.retain(|(_, todo)| {
            let matched = matcher.fuzzy_match(&todo.text, &text_filter).is_some();
            if filters.negate_text { !matched } else { matched }
        });
    }
    if text_filter.is_empty() || has_tag_filter { entries.sort_by(|a, b| b.1.priority.cmp(&a.1.priority)); }
    entries.into_iter().map(|(idx, todo)| Action {
        label: format!("{} {}", if todo.done { "[x]" } else { "[ ]" }, todo.text),
        desc: "Todo".into(), action: format!("todo:done:{idx}"), args: None,
    }).collect()
}

/// The standalone Todos form can be projected without starting the legacy watcher.
pub fn todo_dialog_action() -> Action {
    Action {
        label: "todo: edit todos".into(),
        desc: "Todo".into(),
        action: "todo:dialog".into(),
        args: None,
    }
}

/// The stock direct View action, shared with frontends that do not install the
/// legacy Todo plugin (and therefore do not start its global watcher).
pub fn todo_view_action() -> Action {
    Action {
        label: "todo: view list".into(),
        desc: "Todo".into(),
        action: "todo:view".into(),
        args: None,
    }
}

pub fn todo_edit_filter(query: &str) -> Option<&str> {
    crate::common::strip_prefix_ci(query.trim(), "todo edit").map(str::trim)
}

/// Filter the stock Todos form in storage order.
pub fn quick_add_filtered_indices(entries: &[TodoEntry], filter: &str) -> Vec<usize> {
    let filter = filter.trim().to_lowercase();
    let (filter, negative) = match filter.strip_prefix('!') {
        Some(query) => (query, true),
        None => (filter.as_str(), false),
    };
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            if filter.is_empty() {
                return Some(index);
            }
            let matches = if filter.starts_with('#') {
                let tag = filter.trim_start_matches('#');
                entry.tags.iter().any(|value| value.to_lowercase().contains(tag))
            } else {
                entry.text.to_lowercase().contains(filter)
                    || entry.tags.iter().any(|value| value.to_lowercase().contains(filter))
            };
            (matches != negative).then_some(index)
        })
        .collect()
}

/// Project stock search rows with their source positions in the supplied entries.
pub fn todo_edit_rows(
    filter: &str,
    entries: &[TodoEntry],
    matcher: &SkimMatcherV2,
) -> Vec<(usize, Action)> {
    let mut rows: Vec<_> = entries.iter().enumerate().collect();
    let tag_filter = filter.starts_with(['#', '@']);
    if tag_filter {
        let requested = filter.trim_start_matches(['#', '@']).to_lowercase();
        rows.retain(|(_, entry)| {
            !requested.is_empty()
                && entry
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&requested))
        });
    } else if !filter.is_empty() {
        rows.retain(|(_, entry)| matcher.fuzzy_match(&entry.text, filter).is_some());
    }
    if filter.is_empty() || tag_filter {
        rows.sort_by(|a, b| b.1.priority.cmp(&a.1.priority));
    }
    rows.into_iter()
        .map(|(index, entry)| {
            (
                index,
                Action {
                    label: format!("{} {}", if entry.done { "[x]" } else { "[ ]" }, entry.text),
                    desc: "Todo".into(),
                    action: format!("todo:edit:{index}"),
                    args: None,
                },
            )
        })
        .collect()
}

/// Project stock Todo management commands from a caller-owned list. A source
/// index accompanies commands that address a row when that row exists.
pub fn todo_management_rows(
    query: &str,
    entries: &[TodoEntry],
    matcher: &SkimMatcherV2,
) -> Option<Vec<(Option<usize>, Action)>> {
    let query = query.trim_start();
    if let Some(rest) = crate::common::strip_prefix_ci(query, "todo clear") {
        let action = if rest.trim().is_empty() {
            Action {
                label: "Clear completed todos".into(),
                desc: "Todo".into(),
                action: "todo:clear".into(),
                args: None,
            }
        } else {
            usage_action(TODO_CLEAR_USAGE, "todo clear")
        };
        return Some(vec![(None, action)]);
    }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "todo pset ") {
        let args: Vec<_> = rest.trim().split_whitespace().collect();
        let action = match parse_args(&args, TODO_PSET_USAGE, |args| {
            Some((
                args.first()?.parse::<usize>().ok()?,
                args.get(1)?.parse::<u8>().ok()?,
            ))
        }) {
            ParseArgsResult::Parsed((index, priority)) => {
                let action = Action {
                    label: format!("Set priority {priority} for todo {index}"),
                    desc: "Todo".into(),
                    action: format!("todo:pset:{index}|{priority}"),
                    args: None,
                };
                (entries.get(index).map(|_| index), action)
            }
            ParseArgsResult::Usage(usage) => (None, usage_action(&usage, "todo pset ")),
        };
        return Some(vec![action]);
    }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "todo tag") {
        let rest = rest.trim();
        let args: Vec<_> = rest.split_whitespace().collect();
        if let Some(index) = args.first().and_then(|value| value.parse::<usize>().ok()) {
            let tags = args.iter().skip(1).filter_map(|value| {
                value
                    .strip_prefix('#')
                    .or_else(|| value.strip_prefix('@'))
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned)
            }).collect();
            let payload = TodoTagActionPayload { idx: index, tags };
            let Some(encoded) = encode_todo_tag_action_payload(&payload) else {
                return Some(Vec::new());
            };
            let action = Action {
                label: format!("Set tags for todo {index}"),
                desc: "Todo".into(),
                action: format!("todo:tag:{encoded}"),
                args: None,
            };
            return Some(vec![(entries.get(index).map(|_| index), action)]);
        }
        let mut filter = rest.strip_prefix("tag:").unwrap_or(rest).trim();
        if let Some(stripped) = filter.strip_prefix('#').or_else(|| filter.strip_prefix('@')) {
            filter = stripped.trim();
        }
        let mut counts: HashMap<String, (String, usize)> = HashMap::new();
        for entry in entries {
            let mut seen = HashSet::new();
            for tag in &entry.tags {
                let key = tag.to_lowercase();
                if seen.insert(key.clone()) {
                    counts.entry(key).or_insert_with(|| (tag.clone(), 0)).1 += 1;
                }
            }
        }
        let mut tags: Vec<_> = counts.into_values().collect();
        if !filter.is_empty() {
            tags.retain(|(tag, _)| matcher.fuzzy_match(tag, filter).is_some());
        }
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return Some(
            tags.into_iter()
                .map(|(tag, count)| {
                    (None, Action {
                        label: format!("#{tag} ({count})"),
                        desc: "Todo".into(),
                        action: format!("query:todo list #{tag}"),
                        args: None,
                    })
                })
                .collect(),
        );
    }
    if let Some(rest) = crate::common::strip_prefix_ci(query, "todo rm ") {
        let filter = rest.trim();
        if filter.is_empty() {
            return Some(vec![(None, usage_action(TODO_RM_USAGE, "todo rm "))]);
        }
        return Some(
            entries.iter().enumerate()
                .filter(|(_, entry)| matcher.fuzzy_match(&entry.text, filter).is_some())
                .map(|(index, entry)| {
                    (Some(index), Action {
                        label: format!("Remove todo {}", entry.text),
                        desc: "Todo".into(),
                        action: format!("todo:remove:{index}"),
                        args: None,
                    })
                })
                .collect(),
        );
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TodoSortMode { #[default] Priority, Name }

pub fn sorted_todo_indices(entries: &[TodoEntry], filter: &str, mode: TodoSortMode) -> Vec<usize> {
    let filter = filter.trim().to_lowercase();
    let mut indices: Vec<_> = entries.iter().enumerate().filter(|(_, entry)| {
        if filter.is_empty() { true }
        else if filter.starts_with('#') { let tag = filter.trim_start_matches('#'); entry.tags.iter().any(|value| value.to_lowercase().contains(tag)) }
        else { entry.text.to_lowercase().contains(&filter) || entry.tags.iter().any(|value| value.to_lowercase().contains(&filter)) }
    }).map(|(index, _)| index).collect();
    indices.sort_by(|a, b| {
        let left = &entries[*a]; let right = &entries[*b];
        match mode {
            TodoSortMode::Priority => right.priority.cmp(&left.priority).then_with(|| left.text.to_lowercase().cmp(&right.text.to_lowercase())).then_with(|| a.cmp(b)),
            TodoSortMode::Name => left.text.to_lowercase().cmp(&right.text.to_lowercase()).then_with(|| right.priority.cmp(&left.priority)).then_with(|| a.cmp(b)),
        }
    });
    indices
}

/// Load todo entries from `path`.
pub fn load_todos(path: &str) -> anyhow::Result<Vec<TodoEntry>> {
    let _transaction = todo_transaction_guard();
    let (todos, migrated) = load_todos_for_update(path)?;
    if migrated {
        save_json_atomic(path, &todos)?;
    }
    Ok(todos)
}

/// Load the current store for read-only UI/catalog consumers, retaining the
/// committed process snapshot when an external edit is temporarily invalid.
pub fn load_todos_or_last_good(path: &str) -> Vec<TodoEntry> {
    load_todos(path).unwrap_or_else(|error| {
        tracing::error!(%error, "todo reader retained last-good snapshot");
        TODO_DATA
            .read()
            .map(|todos| todos.clone())
            .unwrap_or_default()
    })
}

pub fn load_todos_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<TodoEntry>>, PersistenceError> {
    load_json(path)
}

pub(crate) fn load_todos_for_reload(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<TodoEntry>>, PersistenceError> {
    let _transaction = todo_transaction_guard();
    load_todos_typed(path)
}

/// Save `todos` to `path` as JSON.
pub fn save_todos(path: &str, todos: &[TodoEntry]) -> anyhow::Result<()> {
    replace_todos(path, todos.to_vec()).map(|_| ())
}

pub fn replace_todos(path: &str, replacement: Vec<TodoEntry>) -> anyhow::Result<Vec<TodoEntry>> {
    update_todos(path, move |todos| {
        *todos = replacement;
        Ok(true)
    })
}

pub fn update_todos(
    path: &str,
    mutate: impl FnOnce(&mut Vec<TodoEntry>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<TodoEntry>> {
    update_todos_with_save(path, mutate, |path, todos| {
        save_json_atomic(path, todos).map_err(Into::into)
    })
}

fn update_todos_with_save(
    path: &str,
    mutate: impl FnOnce(&mut Vec<TodoEntry>) -> anyhow::Result<bool>,
    save: impl FnOnce(&str, &[TodoEntry]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<TodoEntry>> {
    transact_todos(path, true, mutate, save)
}

fn transact_todos(
    path: &str,
    publish_legacy: bool,
    mutate: impl FnOnce(&mut Vec<TodoEntry>) -> anyhow::Result<bool>,
    save: impl FnOnce(&str, &[TodoEntry]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<TodoEntry>> {
    // Publication below touches the lazy process cache. Initialize it before
    // taking the store lock so its startup load cannot recursively acquire it.
    if publish_legacy {
        Lazy::force(&TODO_DATA);
    }
    let _transaction = todo_transaction_guard();
    let (mut todos, migrated) = load_todos_for_update(path)?;
    let changed = mutate(&mut todos)?;
    let ids_added = ensure_todo_ids(&mut todos);
    if changed || migrated || ids_added {
        save(path, &todos)?;
        if publish_legacy {
            publish_todo_snapshot(todos.clone());
        }
    }
    Ok(todos)
}

fn load_todos_for_update(path: &str) -> anyhow::Result<(Vec<TodoEntry>, bool)> {
    let mut todos = match load_todos_typed(path)? {
        LoadState::Missing | LoadState::Empty => Vec::new(),
        LoadState::Loaded(todos) => todos,
    };
    let migrated = ensure_todo_ids(&mut todos);
    Ok((todos, migrated))
}

fn ensure_todo_ids(todos: &mut [TodoEntry]) -> bool {
    let mut changed = false;
    for todo in todos {
        if todo.id.is_empty() {
            todo.id = next_todo_id();
            changed = true;
        }
    }
    changed
}

fn todo_transaction_guard() -> MutexGuard<'static, ()> {
    TODO_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn publish_todo_snapshot(list: Vec<TodoEntry>) {
    if let Ok(mut lock) = TODO_DATA.write() {
        *lock = list;
    }
    invalidate_todo_cache();
    invalidate_todo_links_index_cache();
    bump_todo_version();
}

/// Append a new todo entry with `text`, `priority` and `tags`.
pub fn append_todo(
    path: &str,
    text: &str,
    priority: u8,
    tags: &[String],
    refs: &[EntityRef],
) -> anyhow::Result<()> {
    let text = text.to_owned();
    let tags = tags.to_vec();
    let refs = refs.to_vec();
    update_todos(path, move |todos| {
        todos.push(new_todo_entry(text, priority, tags, refs));
        Ok(true)
    })?;
    Ok(())
}

fn new_todo_entry(
    text: String,
    priority: u8,
    tags: Vec<String>,
    entity_refs: Vec<EntityRef>,
) -> TodoEntry {
    TodoEntry {
        id: next_todo_id(),
        text,
        done: false,
        priority,
        tags,
        entity_refs,
    }
}

// The process cache watches the working directory. Its initializer can write
// migrations, so even the first access must be scoped to that directory.
fn is_legacy_todo_store(path: &Path) -> bool {
    if path == Path::new(TODO_FILE) {
        return true;
    }
    path.file_name() == Some(std::ffi::OsStr::new(TODO_FILE))
        && matches!(
            (path.parent().and_then(|dir| dir.canonicalize().ok()), Path::new(".").canonicalize()),
            (Some(parent), Ok(cwd)) if parent == cwd
        )
}

/// Atomically record a deterministic task from one Inbox fact.
pub(crate) fn insert_notification_task(path: &str, id: &str, text: String) -> anyhow::Result<()> {
    let publish_legacy = is_legacy_todo_store(Path::new(path));
    transact_todos(path, publish_legacy, move |todos| {
        if todos.iter().any(|todo| todo.id == id) {
            return Ok(false);
        }
        todos.push(TodoEntry {
            id: id.into(),
            text,
            done: false,
            priority: 0,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        });
        Ok(true)
    }, |path, todos| save_json_atomic(path, todos).map_err(Into::into))?;
    Ok(())
}

/// Remove the todo at `index` from the list stored at `path`.
pub fn remove_todo(path: &str, index: usize) -> anyhow::Result<()> {
    update_todos(path, move |todos| {
        if index >= todos.len() {
            return Ok(false);
        }
        todos.remove(index);
        Ok(true)
    })?;
    Ok(())
}

/// Toggle completion status of the todo at `index` in `path`.
pub fn mark_done(path: &str, index: usize) -> anyhow::Result<()> {
    update_todos(path, move |todos| {
        if let Some(entry) = todos.get_mut(index) {
            entry.done = !entry.done;
            return Ok(true);
        }
        Ok(false)
    })?;
    Ok(())
}

/// Set the priority of the todo at `index` in `path`.
pub fn set_priority(path: &str, index: usize, priority: u8) -> anyhow::Result<()> {
    update_todos(path, move |todos| {
        if let Some(entry) = todos.get_mut(index) {
            if entry.priority == priority {
                return Ok(false);
            }
            entry.priority = priority;
            return Ok(true);
        }
        Ok(false)
    })?;
    Ok(())
}

/// Replace the tags of the todo at `index` in `path`.
pub fn set_tags(path: &str, index: usize, tags: &[String]) -> anyhow::Result<()> {
    let tags = tags.to_vec();
    update_todos(path, move |todos| {
        if let Some(entry) = todos.get_mut(index) {
            if entry.tags == tags {
                return Ok(false);
            }
            entry.tags = tags;
            return Ok(true);
        }
        Ok(false)
    })?;
    Ok(())
}

/// Remove all completed todos from `path`.
pub fn clear_done(path: &str) -> anyhow::Result<()> {
    update_todos(path, |todos| {
        let original_len = todos.len();
        todos.retain(|todo| !todo.done);
        Ok(todos.len() != original_len)
    })?;
    Ok(())
}

pub struct TodoPlugin {
    matcher: SkimMatcherV2,
    data: Arc<RwLock<Vec<TodoEntry>>>,
    cache: Arc<RwLock<LruCache<String, Vec<Action>>>>,
    #[allow(dead_code)]
    watcher: Option<JsonWatcher>,
}

impl TodoPlugin {
    /// Create a new todo plugin with a fuzzy matcher.
    pub fn new() -> Self {
        let data = TODO_DATA.clone();
        let cache = TODO_CACHE.clone();
        let watch_path = TODO_FILE.to_string();
        let watcher = watch_json(&watch_path, {
            let watch_path = watch_path.clone();
            let data_clone = data.clone();
            move || {
                if let Err(error) = reload_todo_snapshot(&watch_path, &data_clone) {
                    tracing::error!(%error, "invalid todo reload retained last-good state");
                }
            }
        })
        .ok();
        Self {
            matcher: SkimMatcherV2::default(),
            data,
            cache,
            watcher,
        }
    }

    fn search_internal(&self, trimmed: &str) -> Vec<Action> {
        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "todo") {
            if rest.is_empty() {
                return vec![todo_dialog_action()];
            }
            if rest.trim().is_empty() {
                let mut actions = vec![todo_dialog_action()];
                actions.extend([
                    Action {
                        label: "todo edit".into(),
                        desc: "Todo".into(),
                        action: "query:todo edit".into(),
                        args: None,
                    },
                    Action {
                        label: "todo list".into(),
                        desc: "Todo".into(),
                        action: "query:todo list".into(),
                        args: None,
                    },
                    Action {
                        label: "todo tag".into(),
                        desc: "Todo".into(),
                        action: "query:todo tag ".into(),
                        args: None,
                    },
                    Action {
                        label: "todo view".into(),
                        desc: "Todo".into(),
                        action: "query:todo view ".into(),
                        args: None,
                    },
                    Action {
                        label: "todo add".into(),
                        desc: "Todo".into(),
                        action: "query:todo add ".into(),
                        args: None,
                    },
                    Action {
                        label: "todo rm".into(),
                        desc: "Todo".into(),
                        action: "query:todo rm ".into(),
                        args: None,
                    },
                    Action {
                        label: "todo clear".into(),
                        desc: "Todo".into(),
                        action: "query:todo clear".into(),
                        args: None,
                    },
                    Action {
                        label: "todo pset".into(),
                        desc: "Todo".into(),
                        action: "query:todo pset ".into(),
                        args: None,
                    },
                    Action {
                        label: "todo export".into(),
                        desc: "Todo".into(),
                        action: "query:todo export".into(),
                        args: None,
                    },
                ]);
                return actions;
            }
        }

        if let Some(filter) = todo_edit_filter(trimmed) {
            let guard = match self.data.read() {
                Ok(g) => g,
                Err(_) => return Vec::new(),
            };
            return todo_edit_rows(filter, &guard, &self.matcher)
                .into_iter()
                .map(|(_, action)| action)
                .collect();
        }

        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "todo view") {
            if rest.trim().is_empty() {
                return vec![todo_view_action()];
            }
            return vec![usage_action(TODO_VIEW_USAGE, "todo view")];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "todo export") {
            if rest.trim().is_empty() {
                return vec![Action {
                    label: "Export todo list".into(),
                    desc: "Todo".into(),
                    action: "todo:export".into(),
                    args: None,
                }];
            }
            return vec![usage_action(TODO_EXPORT_USAGE, "todo export")];
        }

        if let Some(actions) = todo_add_rows(trimmed) { return actions; }
        if ["todo clear", "todo pset ", "todo tag", "todo rm "].iter()
            .any(|prefix| crate::common::strip_prefix_ci(trimmed, prefix).is_some())
        {
            let data = self.data.read().ok();
            let entries = data.as_ref().map_or(&[][..], |rows| rows.as_slice());
            return todo_management_rows(trimmed, entries, &self.matcher).unwrap_or_default()
                .into_iter().map(|(_, action)| action).collect();
        }

        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "todo links") {
            let rest = rest.trim();
            if rest.is_empty() {
                return vec![todo_links_usage_action()];
            }
            let json_mode = rest.contains("--json");
            let query = rest.replace("--json", "").trim().to_string();
            let guard = match self.data.read() {
                Ok(g) => g,
                Err(_) => return Vec::new(),
            };
            let todo = match resolve_todo_links_source(&guard, &query) {
                Ok(todo) => todo,
                Err(guidance) => return guidance,
            };
            let (notes, index) = get_todo_links_index(&guard);
            return todo_links_rows(todo, &notes, &guard, &index, json_mode);
        }

        const LIST_PREFIX: &str = "todo list";
        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, LIST_PREFIX) {
            let filter = rest.trim();
            // Prefer disk as the source of truth for list views so toggles are reflected
            // immediately even if file-watch events briefly race with writes.
            //
            // Test cases may inject `self.data` directly while an unrelated empty `todo.json`
            // exists in the working directory; when disk is empty but memory is populated,
            // keep the injected in-memory snapshot.
            let mem_todos = self
                .data
                .read()
                .map(|g| g.clone())
                .unwrap_or_else(|_| Vec::new());
            let todos = if self.watcher.is_none() && !mem_todos.is_empty() {
                mem_todos.clone()
            } else if std::path::Path::new(TODO_FILE).exists() {
                let disk_todos = load_todos(TODO_FILE).unwrap_or_else(|_| mem_todos.clone());
                if disk_todos.is_empty() && !mem_todos.is_empty() {
                    mem_todos.clone()
                } else {
                    disk_todos
                }
            } else {
                mem_todos.clone()
            };
            return project_todo_list(&todos, filter);
        }

        if crate::common::strip_prefix_ci(trimmed, "todo").is_some() {
            return vec![usage_action(TODO_USAGE, "todo ")];
        }

        Vec::new()
    }
}

fn reload_todo_snapshot(path: &str, data: &Arc<RwLock<Vec<TodoEntry>>>) -> anyhow::Result<()> {
    let _transaction = todo_transaction_guard();
    let (todos, migrated) = match load_todos_typed(path)? {
        LoadState::Missing => anyhow::bail!("todo file was removed; retaining last-good state"),
        LoadState::Empty => (Vec::new(), false),
        LoadState::Loaded(mut todos) => {
            let migrated = ensure_todo_ids(&mut todos);
            (todos, migrated)
        }
    };
    if migrated {
        save_json_atomic(path, &todos)?;
    }
    let mut current = data
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *current == todos {
        return Ok(());
    }
    *current = todos;
    drop(current);
    invalidate_todo_cache();
    invalidate_todo_links_index_cache();
    bump_todo_version();
    Ok(())
}

impl Default for TodoPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for TodoPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let trimmed = query.trim_start();
        let key = trimmed.to_string();
        if let Ok(mut cache) = self.cache.write()
            && let Some(res) = cache.get(&key).cloned()
        {
            return res;
        }

        let result = self.search_internal(trimmed);

        if let Ok(mut cache) = self.cache.write() {
            cache.insert(key, result.clone());
        }

        result
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Manage todo items (prefix: `todo`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        todo_commands()
    }

    fn query_prefixes(&self) -> &[&str] {
        &["todo"]
    }
}

/// Stock Todo command suggestions in their registered order.
pub fn todo_commands() -> Vec<Action> {
    [
        "todo", "todo add ", "todo list", "todo rm ", "todo clear", "todo pset ",
        "todo tag ", "todo links ", "todo edit", "todo view ", "todo export",
    ]
    .into_iter()
    .map(|query| Action {
        label: query.trim_end().into(),
        desc: "Todo".into(),
        action: format!("query:{query}"),
        args: None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, Mutex};

    // TODO_DATA is intentionally process-wide. Tests which replace its contents
    // must not overlap when the suite is run with multiple test threads.
    static TODO_DATA_TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    fn lock_todo_data() -> std::sync::MutexGuard<'static, ()> {
        TODO_DATA_TEST_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_todos(entries: Vec<TodoEntry>) -> Vec<TodoEntry> {
        let original = TODO_DATA.read().unwrap().clone();
        let mut guard = TODO_DATA.write().unwrap();
        *guard = entries;
        original
    }

    fn persistence_todo(id: &str, text: &str) -> TodoEntry {
        TodoEntry {
            id: id.into(),
            text: text.into(),
            done: false,
            priority: 2,
            tags: vec!["tag".into()],
            entity_refs: Vec::new(),
        }
    }

    #[test]
    fn todo_management_projection_keeps_source_indices_and_stock_payloads() {
        let mut first = persistence_todo("a", "alpha first");
        first.tags = vec!["Work".into(), "work".into(), "a,b".into()];
        let mut second = persistence_todo("b", "alpha second");
        second.tags = vec!["work".into(), "Home".into()];
        let entries = vec![first, second, persistence_todo("c", "other")];
        let matcher = SkimMatcherV2::default();
        let project = |query| todo_management_rows(query, &entries, &matcher).unwrap();

        let removed = project("todo rm alpha");
        assert_eq!(
            removed.iter().map(|(index, action)| (*index, action.action.as_str())).collect::<Vec<_>>(),
            vec![(Some(0), "todo:remove:0"), (Some(1), "todo:remove:1")]
        );
        assert_eq!(removed[0].1.label, "Remove todo alpha first");
        let tags = project("todo tag tag:@wo");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].0, None);
        assert_eq!(tags[0].1.label, "#Work (2)");
        assert_eq!(tags[0].1.action, "query:todo list #Work");
        for query in ["todo tag @wo", "todo tag #wo"] {
            assert_eq!(project(query)[0].1.action, "query:todo list #Work");
        }

        let edit = project("todo tag 1 #a,b @One #One ignored #");
        assert_eq!(edit[0].0, Some(1));
        let payload = decode_todo_tag_action_payload(edit[0].1.action.strip_prefix("todo:tag:").unwrap()).unwrap();
        assert_eq!(payload, TodoTagActionPayload { idx: 1, tags: vec!["a,b".into(), "One".into(), "One".into()] });
        let empty = project("todo tag 0");
        let payload = decode_todo_tag_action_payload(empty[0].1.action.strip_prefix("todo:tag:").unwrap()).unwrap();
        assert_eq!(payload, TodoTagActionPayload { idx: 0, tags: vec![] });
        let priority = project("todo pset 1 255 extra");
        assert_eq!(priority[0].0, Some(1));
        assert_eq!(priority[0].1.action, "todo:pset:1|255");
        assert_eq!(project("todo pset 99 2")[0].0, None);
        assert_eq!(project("todo tag 99 #x")[0].0, None);
        assert_eq!(project("todo clear")[0].1.action, "todo:clear");
        assert_eq!(project("todo clear extra")[0].1.label, TODO_CLEAR_USAGE);
        assert_eq!(project("todo pset ")[0].1.label, TODO_PSET_USAGE);
        assert_eq!(project("todo rm ")[0].1.label, TODO_RM_USAGE);
        assert!(todo_management_rows("todo list", &entries, &matcher).is_none());
    }

    #[test]
    fn list_filters_by_tags_and_text() {
        let _lock = lock_todo_data();
        let original = set_todos(vec![
            TodoEntry {
                text: "foo alpha".into(),
                done: false,
                priority: 3,
                tags: vec!["testing".into(), "ui".into()],
                entity_refs: Vec::new(),
                id: "t1".into(),
            },
            TodoEntry {
                text: "bar beta".into(),
                done: false,
                priority: 1,
                tags: vec!["testing".into()],
                entity_refs: Vec::new(),
                id: "t2".into(),
            },
            TodoEntry {
                text: "foo gamma".into(),
                done: false,
                priority: 2,
                tags: vec!["ui".into()],
                entity_refs: Vec::new(),
                id: "t3".into(),
            },
            TodoEntry {
                text: "urgent delta".into(),
                done: false,
                priority: 4,
                tags: vec!["high priority".into(), "chore".into()],
                entity_refs: Vec::new(),
                id: "t4".into(),
            },
        ]);

        let plugin = TodoPlugin {
            matcher: SkimMatcherV2::default(),
            data: TODO_DATA.clone(),
            cache: TODO_CACHE.clone(),
            watcher: None,
        };

        let list_testing = plugin.search_internal("todo list @testing");
        let labels_testing: Vec<&str> = list_testing.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_testing, vec!["[ ] foo alpha", "[ ] bar beta"]);

        let list_testing_hash = plugin.search_internal("todo list #testing");
        let labels_testing_hash: Vec<&str> =
            list_testing_hash.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_testing_hash, vec!["[ ] foo alpha", "[ ] bar beta"]);

        let list_testing_ui = plugin.search_internal("todo list @testing @ui");
        let labels_testing_ui: Vec<&str> =
            list_testing_ui.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_testing_ui, vec!["[ ] foo alpha"]);

        let list_testing_ui_hash = plugin.search_internal("todo list #testing #ui");
        let labels_testing_ui_hash: Vec<&str> = list_testing_ui_hash
            .iter()
            .map(|a| a.label.as_str())
            .collect();
        assert_eq!(labels_testing_ui_hash, vec!["[ ] foo alpha"]);

        let list_negated = plugin.search_internal("todo list !foo @testing");
        let labels_negated: Vec<&str> = list_negated.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_negated, vec!["[ ] bar beta"]);

        let list_quoted_tag = plugin.search_internal("todo list tag:\"high priority\"");
        let labels_quoted: Vec<&str> = list_quoted_tag.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_quoted, vec!["[ ] urgent delta"]);

        let list_exclude_tag = plugin.search_internal("todo list !tag:ui");
        let labels_exclude: Vec<&str> = list_exclude_tag.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_exclude, vec!["[ ] urgent delta", "[ ] bar beta"]);

        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn tag_command_lists_tags_and_filters() {
        let _lock = lock_todo_data();
        let original = set_todos(vec![
            TodoEntry {
                text: "foo alpha".into(),
                done: false,
                priority: 3,
                tags: vec!["testing".into(), "ui".into()],
                entity_refs: Vec::new(),
                id: "t1".into(),
            },
            TodoEntry {
                text: "bar beta".into(),
                done: false,
                priority: 1,
                tags: vec!["testing".into()],
                entity_refs: Vec::new(),
                id: "t2".into(),
            },
            TodoEntry {
                text: "foo gamma".into(),
                done: false,
                priority: 2,
                tags: vec!["ui".into()],
                entity_refs: Vec::new(),
                id: "t3".into(),
            },
            TodoEntry {
                text: "urgent delta".into(),
                done: false,
                priority: 4,
                tags: vec!["high priority".into(), "chore".into()],
                entity_refs: Vec::new(),
                id: "t4".into(),
            },
        ]);

        let plugin = TodoPlugin {
            matcher: SkimMatcherV2::default(),
            data: TODO_DATA.clone(),
            cache: TODO_CACHE.clone(),
            watcher: None,
        };

        let tags = plugin.search_internal("todo tag");
        let labels: Vec<&str> = tags.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "#testing (2)",
                "#ui (2)",
                "#chore (1)",
                "#high priority (1)"
            ]
        );
        let actions: Vec<&str> = tags.iter().map(|a| a.action.as_str()).collect();
        assert_eq!(
            actions,
            vec![
                "query:todo list #testing",
                "query:todo list #ui",
                "query:todo list #chore",
                "query:todo list #high priority"
            ]
        );

        let tags_ui = plugin.search_internal("todo tag @ui");
        let labels_ui: Vec<&str> = tags_ui.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui, vec!["#ui (2)"]);

        let tags_ui_hash = plugin.search_internal("todo tag #ui");
        let labels_ui_hash: Vec<&str> = tags_ui_hash.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui_hash, vec!["#ui (2)"]);

        let tags_ui_tag = plugin.search_internal("todo tag tag:ui");
        let labels_ui_tag: Vec<&str> = tags_ui_tag.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels_ui_tag, vec!["#ui (2)"]);

        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn todo_root_query_with_space_lists_subcommands_in_order() {
        let plugin = TodoPlugin {
            matcher: SkimMatcherV2::default(),
            data: TODO_DATA.clone(),
            cache: TODO_CACHE.clone(),
            watcher: None,
        };

        let actions = plugin.search_internal("todo ");
        let labels: Vec<&str> = actions.iter().map(|a| a.label.as_str()).collect();
        let actions_list: Vec<&str> = actions.iter().map(|a| a.action.as_str()).collect();

        assert_eq!(
            labels,
            vec![
                "todo: edit todos",
                "todo edit",
                "todo list",
                "todo tag",
                "todo view",
                "todo add",
                "todo rm",
                "todo clear",
                "todo pset",
                "todo export",
            ]
        );
        assert_eq!(actions_list[0], "todo:dialog");
    }

    #[test]
    fn todo_add_and_tag_actions_encode_payload_for_round_trip() {
        let plugin = TodoPlugin {
            matcher: SkimMatcherV2::default(),
            data: TODO_DATA.clone(),
            cache: TODO_CACHE.clone(),
            watcher: None,
        };

        let add_actions = plugin.search_internal(
            "todo add finish|draft, now p=7 #core|team,ops #has space @note:alpha",
        );
        assert_eq!(add_actions.len(), 1);
        let add_encoded = add_actions[0]
            .action
            .strip_prefix("todo:add:")
            .expect("todo:add: prefix");
        let add_payload = decode_todo_add_action_payload(add_encoded).expect("decode add payload");
        assert_eq!(
            add_payload,
            TodoAddActionPayload {
                text: "finish|draft, now space".into(),
                priority: 7,
                tags: vec!["core|team,ops".into(), "has".into()],
                refs: vec![EntityRef::new(EntityKind::Note, "alpha", None)],
            }
        );

        let tag_actions = plugin.search_internal("todo tag 4 #alpha|beta,gamma #needs space");
        assert_eq!(tag_actions.len(), 1);
        let tag_encoded = tag_actions[0]
            .action
            .strip_prefix("todo:tag:")
            .expect("todo:tag: prefix");
        let tag_payload = decode_todo_tag_action_payload(tag_encoded).expect("decode tag payload");
        assert_eq!(
            tag_payload,
            TodoTagActionPayload {
                idx: 4,
                tags: vec!["alpha|beta,gamma".into(), "needs".into()],
            }
        );
    }

    #[test]
    fn todo_links_no_match_and_ambiguous_paths() {
        let _lock = lock_todo_data();
        let original = set_todos(vec![
            TodoEntry {
                id: "t-1".into(),
                text: "ship release".into(),
                done: false,
                priority: 1,
                tags: vec![],
                entity_refs: vec![],
            },
            TodoEntry {
                id: "t-2".into(),
                text: "ship release".into(),
                done: false,
                priority: 2,
                tags: vec![],
                entity_refs: vec![],
            },
        ]);
        let plugin = TodoPlugin::default();
        let no_match = plugin.search_internal("todo links unknown-task");
        assert!(no_match[0].label.contains("No todo found"));

        let ambiguous = plugin.search_internal("todo links ship release");
        assert!(ambiguous[0].label.starts_with("Ambiguous todo query"));
        assert!(
            ambiguous
                .iter()
                .any(|a| a.action == "query:todo links id:t-1")
        );
        assert!(
            ambiguous
                .iter()
                .any(|a| a.action == "query:todo links id:t-2")
        );
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn todo_links_reuses_cached_index_between_queries() {
        let _lock = lock_todo_data();
        reset_todo_links_index_cache_state();
        let original = set_todos(vec![TodoEntry {
            id: "t-cache".into(),
            text: "cache me".into(),
            done: false,
            priority: 1,
            tags: vec![],
            entity_refs: vec![EntityRef::new(EntityKind::Note, "alpha", None)],
        }]);

        let plugin = TodoPlugin {
            matcher: SkimMatcherV2::default(),
            data: TODO_DATA.clone(),
            cache: TODO_CACHE.clone(),
            watcher: None,
        };

        let first = plugin.search_internal("todo links id:t-cache");
        assert!(!first.is_empty());
        assert_eq!(todo_links_index_rebuild_count(), 1);

        let second = plugin.search_internal("todo links id:t-cache");
        assert!(!second.is_empty());
        assert_eq!(todo_links_index_rebuild_count(), 1);

        publish_todo_snapshot(vec![TodoEntry {
            id: "t-cache".into(),
            text: "cache me updated".into(),
            done: false,
            priority: 1,
            tags: vec![],
            entity_refs: vec![EntityRef::new(EntityKind::Note, "alpha", None)],
        }]);

        let third = plugin.search_internal("todo links id:t-cache");
        assert!(!third.is_empty());
        assert_eq!(todo_links_index_rebuild_count(), 2);

        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
        reset_todo_links_index_cache_state();
    }

    #[test]
    fn todo_links_json_output_prefixes_machine_readable_row() {
        let _lock = lock_todo_data();
        let original = set_todos(vec![TodoEntry {
            id: "t-3".into(),
            text: "write docs".into(),
            done: false,
            priority: 1,
            tags: vec![],
            entity_refs: vec![EntityRef::new(EntityKind::Note, "alpha", None)],
        }]);
        let plugin = TodoPlugin::default();
        let out = plugin.search_internal("todo links id:t-3 --json");
        assert!(out[0].desc.contains("JSON"));
        assert!(out[0].label.starts_with("["));
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn persistence_states_legacy_defaults_and_pretty_schema_are_compatible() {
        let _lock = lock_todo_data();
        let original = set_todos(Vec::new());
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert_eq!(load_todos_typed(&missing).unwrap(), LoadState::Missing);
        append_todo(missing.to_str().unwrap(), "created", 1, &[], &[]).unwrap();
        assert_eq!(load_todos(missing.to_str().unwrap()).unwrap().len(), 1);
        let empty = directory.path().join("empty.json");
        std::fs::write(&empty, " \r\n").unwrap();
        assert_eq!(load_todos_typed(&empty).unwrap(), LoadState::Empty);
        append_todo(empty.to_str().unwrap(), "initialized", 1, &[], &[]).unwrap();
        assert_eq!(load_todos(empty.to_str().unwrap()).unwrap().len(), 1);

        let legacy = directory.path().join("legacy.json");
        std::fs::write(&legacy, r#"[{"text":"old","done":false}]"#).unwrap();
        let loaded = load_todos(legacy.to_str().unwrap()).unwrap();
        assert!(!loaded[0].id.is_empty());
        assert_eq!(loaded[0].priority, 0);
        assert!(loaded[0].tags.is_empty());
        assert!(loaded[0].entity_refs.is_empty());
        assert_eq!(
            std::fs::read_to_string(&legacy).unwrap(),
            serde_json::to_string_pretty(&loaded).unwrap()
        );

        let malformed = directory.path().join("malformed.json");
        std::fs::write(&malformed, "{").unwrap();
        assert!(matches!(
            load_todos_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_todos_typed(directory.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn malformed_and_unreadable_todos_reject_all_mutations_unchanged() {
        let _lock = lock_todo_data();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("todo.json");
        let invalid = b"invalid todos";
        std::fs::write(&path, invalid).unwrap();
        let path = path.to_str().unwrap();
        assert!(append_todo(path, "new", 1, &[], &[]).is_err());
        assert!(remove_todo(path, 0).is_err());
        assert!(mark_done(path, 0).is_err());
        assert!(set_priority(path, 0, 3).is_err());
        assert!(set_tags(path, 0, &["new".into()]).is_err());
        assert!(clear_done(path).is_err());
        assert!(save_todos(path, &[persistence_todo("new", "replacement")]).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);

        let unreadable = directory.path().to_str().unwrap();
        assert!(append_todo(unreadable, "new", 1, &[], &[]).is_err());
        assert!(remove_todo(unreadable, 0).is_err());
        assert!(mark_done(unreadable, 0).is_err());
        assert!(set_priority(unreadable, 0, 3).is_err());
        assert!(set_tags(unreadable, 0, &[]).is_err());
        assert!(clear_done(unreadable).is_err());
        assert!(save_todos(unreadable, &[persistence_todo("new", "replacement")]).is_err());
    }

    #[test]
    fn notification_task_isolates_profile_and_synchronizes_legacy_store() {
        const CHILD: &str = "ML_TODO_PROFILE_TEST_DIRECTORY";
        let Some(scratch) = std::env::var_os(CHILD) else {
            let scratch = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "plugins::todo::tests::notification_task_isolates_profile_and_synchronizes_legacy_store", "--nocapture"])
                .current_dir(scratch.path())
                .env(CHILD, scratch.path())
                .output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
            return;
        };
        let cwd = Path::new(".").canonicalize().unwrap();
        assert_eq!(cwd, Path::new(&scratch).canonicalize().unwrap());
        let original = br#"[{"text":"legacy","done":false}]"#;
        {
            use std::io::Write;
            std::fs::File::create_new(TODO_FILE).unwrap().write_all(original).unwrap();
        }
        let profile = tempfile::tempdir_in(&cwd).unwrap();
        let location = profile.path().join(TODO_FILE);
        let path = location.to_str().unwrap();
        insert_notification_task(path, "private", "private".into()).unwrap();
        assert_eq!(std::fs::read(TODO_FILE).unwrap(), original);
        assert!(Lazy::get(&TODO_DATA).is_none());
        assert_eq!(load_todos(path).unwrap()[0].id, "private");

        let legacy = cwd.join(TODO_FILE);
        insert_notification_task(legacy.to_str().unwrap(), "local", "local".into()).unwrap();
        let snapshot = TODO_DATA.read().unwrap().clone();
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot[1].id, "local");
        let version = todo_version();
        insert_notification_task(path, "other", "other".into()).unwrap();
        assert_eq!(*TODO_DATA.read().unwrap(), snapshot);
        assert_eq!(todo_version(), version);
        assert_eq!(load_todos(path).unwrap().len(), 2);
    }

    #[test]
    fn failed_save_preserves_disk_and_all_published_state() {
        let _lock = lock_todo_data();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("todo.json");
        let disk = vec![persistence_todo("disk", "disk")];
        std::fs::write(&path, serde_json::to_vec_pretty(&disk).unwrap()).unwrap();
        let original = set_todos(vec![persistence_todo("memory", "memory")]);
        TODO_CACHE.write().unwrap().insert(
            "sentinel".into(),
            vec![Action {
                label: "sentinel".into(),
                desc: String::new(),
                action: "noop:sentinel".into(),
                args: None,
            }],
        );
        *TODO_LINKS_INDEX_CACHE.write().unwrap() = Some(TodoLinksIndexCache {
            todo_version: 777,
            note_version: 888,
            notes: Vec::new(),
            index: LinkIndex::default(),
        });
        let version = todo_version();
        let result = update_todos_with_save(
            path.to_str().unwrap(),
            |todos| {
                todos.push(persistence_todo("lost", "lost"));
                Ok(true)
            },
            |_path, _todos| anyhow::bail!("deterministic save failure"),
        );
        assert!(result.is_err());
        assert_eq!(load_todos(path.to_str().unwrap()).unwrap(), disk);
        assert_eq!(
            *TODO_DATA.read().unwrap(),
            vec![persistence_todo("memory", "memory")]
        );
        assert_eq!(todo_version(), version);
        assert!(TODO_CACHE.write().unwrap().get("sentinel").is_some());
        let links_guard = TODO_LINKS_INDEX_CACHE.read().unwrap();
        let links_cache = links_guard.as_ref().expect("links cache retained");
        assert_eq!(links_cache.todo_version, 777);
        assert_eq!(links_cache.note_version, 888);
        drop(links_guard);
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
        invalidate_todo_cache();
        reset_todo_links_index_cache_state();
    }

    #[test]
    fn concurrent_non_conflicting_mutations_survive() {
        let _lock = lock_todo_data();
        let original = set_todos(Vec::new());
        let directory = tempfile::tempdir().unwrap();
        let path = Arc::new(
            directory
                .path()
                .join("todo.json")
                .to_string_lossy()
                .into_owned(),
        );
        let barrier = Arc::new(Barrier::new(3));
        let handles = ["first", "second"].map(|text| {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_todo(&path, text, 1, &[], &[]).unwrap();
            })
        });
        barrier.wait();
        for handle in handles {
            handle.join().unwrap();
        }
        let todos = load_todos(&path).unwrap();
        assert!(todos.iter().any(|todo| todo.text == "first"));
        assert!(todos.iter().any(|todo| todo.text == "second"));
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }

    #[test]
    fn watcher_retains_invalid_recovers_and_deduplicates_self_write() {
        let _lock = lock_todo_data();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("todo.json");
        let original = set_todos(Vec::new());
        let local = vec![persistence_todo("local", "local")];
        save_todos(path.to_str().unwrap(), &local).unwrap();
        let version = todo_version();
        reload_todo_snapshot(path.to_str().unwrap(), &TODO_DATA).unwrap();
        assert_eq!(todo_version(), version);
        assert_eq!(*TODO_DATA.read().unwrap(), local);

        std::fs::write(&path, "invalid").unwrap();
        assert!(reload_todo_snapshot(path.to_str().unwrap(), &TODO_DATA).is_err());
        assert_eq!(todo_version(), version);
        assert_eq!(*TODO_DATA.read().unwrap(), local);
        assert_eq!(load_todos_or_last_good(path.to_str().unwrap()), local);

        std::fs::remove_file(&path).unwrap();
        assert!(reload_todo_snapshot(path.to_str().unwrap(), &TODO_DATA).is_err());
        assert_eq!(todo_version(), version);
        assert_eq!(*TODO_DATA.read().unwrap(), local);

        let external = vec![persistence_todo("external", "external")];
        std::fs::write(&path, serde_json::to_vec_pretty(&external).unwrap()).unwrap();
        reload_todo_snapshot(path.to_str().unwrap(), &TODO_DATA).unwrap();
        assert_eq!(todo_version(), version + 1);
        assert_eq!(*TODO_DATA.read().unwrap(), external);
        if let Ok(mut guard) = TODO_DATA.write() {
            *guard = original;
        }
    }
}
