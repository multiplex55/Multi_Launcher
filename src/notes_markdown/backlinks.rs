//! Relationships displayed in the Note Editor's Details pane.

use crate::{
    common::entity_ref::EntityKind,
    plugins::{note::Note, todo::TodoEntry},
};

#[cfg(test)]
use std::time::Instant;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum BacklinkTarget {
    Note(String),
    Todo(String),
}

#[derive(Clone)]
pub struct BacklinkRow {
    pub title: String,
    pub type_badge: String,
    pub updated: String,
    pub snippet: String,
    pub reason: String,
    pub target: BacklinkTarget,
}

impl BacklinkRow {
    pub fn note_slug(&self) -> Option<&str> {
        match &self.target {
            BacklinkTarget::Note(slug) => Some(slug),
            BacklinkTarget::Todo(_) => None,
        }
    }

    pub fn todo_id(&self) -> Option<&str> {
        match &self.target {
            BacklinkTarget::Note(_) => None,
            BacklinkTarget::Todo(id) => Some(id),
        }
    }
}

pub(crate) fn extract_snippet_around(content: &str, needle: &str) -> String {
    const WINDOW: usize = 44;
    #[cfg(test)]
    let observer = NoteRefreshObserverHandle::current();
    let compact = content.replace('\n', " ");
    #[cfg(test)]
    if let Some(observer) = &observer {
        observer.record_materialized_string(NoteRefreshStringClass::Snippet, &compact);
    }
    if compact.is_empty() {
        let output = String::new();
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record_materialized_string(NoteRefreshStringClass::Snippet, &output);
        }
        return output;
    }
    let lower = compact.to_lowercase();
    #[cfg(test)]
    if let Some(observer) = &observer {
        observer.record_materialized_string(NoteRefreshStringClass::Snippet, &lower);
    }
    let needle_lower = needle.to_lowercase();
    #[cfg(test)]
    if let Some(observer) = &observer {
        observer.record_materialized_string(NoteRefreshStringClass::Snippet, &needle_lower);
    }
    if let Some(pos) = lower.find(&needle_lower) {
        let lowercase_end = pos + needle_lower.len();
        let mut match_start = pos;
        let mut match_end = lowercase_end;
        if !compact.get(..lowercase_end).is_some_and(str::is_ascii) {
            // Lowercasing can move a match even when the resulting byte
            // offsets happen to be valid boundaries in the authored text.
            let mut lowercase_offset = 0;
            for (offset, character) in compact.char_indices() {
                let character_start = lowercase_offset;
                lowercase_offset += character.to_lowercase().map(char::len_utf8).sum::<usize>();
                if (character_start..lowercase_offset).contains(&pos) {
                    match_start = offset;
                }
                if lowercase_offset >= lowercase_end {
                    match_end = offset + character.len_utf8();
                    break;
                }
            }
        }
        let start = compact.floor_char_boundary(match_start.saturating_sub(WINDOW));
        let end = compact.ceil_char_boundary((match_end + WINDOW).min(compact.len()));
        let mut out = compact[start..end].trim().to_string();
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record_materialized_string(NoteRefreshStringClass::Snippet, &out);
        }
        if start > 0 {
            out = format!("…{out}");
            #[cfg(test)]
            if let Some(observer) = &observer {
                observer.record_materialized_string(NoteRefreshStringClass::Snippet, &out);
            }
        }
        if end < compact.len() {
            out.push('…');
        }
        out
    } else {
        let output = compact.chars().take(90).collect::<String>();
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record_materialized_string(NoteRefreshStringClass::Snippet, &output);
        }
        output
    }
}

fn format_note_updated(note: &Note) -> String {
    std::fs::metadata(&note.path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| {
            chrono::DateTime::<chrono::Local>::from(t)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown".to_string())
}

pub(crate) fn content_without_fenced_code(content: &str) -> String {
    #[cfg(test)]
    let observer = NoteRefreshObserverHandle::current();
    let mut out = String::new();
    let mut in_code = false;
    for line in content.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            out.push('\n');
            continue;
        }
        if !in_code {
            out.push_str(line);
        }
        out.push('\n');
    }
    #[cfg(test)]
    if let Some(observer) = &observer {
        observer.record(|observation| {
            observation.fenced_content_calls = observation.fenced_content_calls.saturating_add(1);
            observation.fenced_input_bytes = observation
                .fenced_input_bytes
                .saturating_add(content.len() as u64);
            observation.fenced_output_bytes = observation
                .fenced_output_bytes
                .saturating_add(out.len() as u64);
        });
        observer.record_materialized_string(NoteRefreshStringClass::FencedContent, &out);
    }
    out
}

pub(crate) fn note_reference_needles(current: &Note) -> Vec<(String, String)> {
    #[cfg(test)]
    let observer = NoteRefreshObserverHandle::current();
    let mut needles = vec![
        (format!("[[{}]]", current.title), "wiki title".to_string()),
        (format!("[[{}]]", current.slug), "wiki slug".to_string()),
        (
            format!("link://note/{}", current.slug),
            "link id".to_string(),
        ),
        (
            format!("@note:{}", current.slug),
            "note mention".to_string(),
        ),
    ];
    #[cfg(test)]
    if let Some(observer) = &observer {
        for (needle, reason) in &needles {
            observer.record_materialized_string(NoteRefreshStringClass::Needles, needle);
            observer.record_materialized_string(NoteRefreshStringClass::Needles, reason);
        }
    }
    if let Some(alias) = current.alias.as_deref().filter(|a| !a.trim().is_empty()) {
        let alias_needle = format!("[[{}]]", alias.trim());
        let alias_reason = "wiki alias".to_string();
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record_materialized_string(NoteRefreshStringClass::Needles, &alias_needle);
            observer.record_materialized_string(NoteRefreshStringClass::Needles, &alias_reason);
        }
        needles.push((alias_needle, alias_reason));
    }
    needles.sort();
    needles.dedup();
    needles
}

pub struct PreparedBacklinkRows {
    pub linked_todos: Vec<BacklinkRow>,
    pub related_notes: Vec<BacklinkRow>,
    pub mentions: Vec<BacklinkRow>,
}

/// Compute the stock Details categories from the currently observed Notes and Todo rows.
pub fn backlink_rows_for_note(
    current_note: &Note,
    todos: &[TodoEntry],
    notes: &[Note],
) -> PreparedBacklinkRows {
    #[cfg(test)]
    let observer = NoteRefreshObserverHandle::current();
    #[cfg(test)]
    if let Some(observer) = &observer {
        observer.record(|observation| {
            observation.fused_traversal.calls = observation.fused_traversal.calls.saturating_add(1);
        });
    }
    #[cfg(test)]
    let _fused_observation_timer = NoteRefreshObservationTimer::start(
        observer.clone(),
        NoteRefreshDurationKind::FusedTraversal,
    );

    let mut prepared = PreparedBacklinkRows {
        linked_todos: Vec::new(),
        related_notes: Vec::new(),
        mentions: Vec::new(),
    };
    let current_slug = current_note.slug.as_str();
    let needles = note_reference_needles(current_note);
    let current_searchable = content_without_fenced_code(&current_note.content);

    for todo in todos {
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record(|observation| {
                observation.fused_traversal.todo_visits =
                    observation.fused_traversal.todo_visits.saturating_add(1);
            });
        }
        let matched = todo
            .entity_refs
            .iter()
            .any(|r| r.kind == EntityKind::Note && r.id == current_slug)
            .then(|| {
                (
                    format!("@note:{current_slug}"),
                    "todo linked to note".to_string(),
                )
            })
            .or_else(|| {
                needles
                    .iter()
                    .find(|(needle, _)| todo.text.contains(needle))
                    .cloned()
            });
        let current_note_mentions_todo = !todo.id.is_empty()
            && (current_searchable.contains(&format!("@todo:{}", todo.id))
                || current_note
                    .entity_refs
                    .iter()
                    .any(|r| r.kind == EntityKind::Todo && r.id == todo.id));
        let matched = matched.or_else(|| {
            current_note_mentions_todo.then(|| {
                (
                    format!("@todo:{}", todo.id),
                    "note mentions todo".to_string(),
                )
            })
        });
        if let Some((needle, reason)) = matched {
            let row = BacklinkRow {
                title: todo.text.clone(),
                type_badge: "Todo".to_string(),
                updated: "n/a".to_string(),
                snippet: extract_snippet_around(&todo.text, &needle),
                reason,
                target: BacklinkTarget::Todo(todo.id.clone()),
            };
            // Todo relationships intentionally appear in both categories.
            prepared.linked_todos.push(row.clone());
            prepared.mentions.push(row);
        }
    }

    for note in notes {
        #[cfg(test)]
        if let Some(observer) = &observer {
            observer.record(|observation| {
                observation.fused_traversal.note_visits =
                    observation.fused_traversal.note_visits.saturating_add(1);
            });
        }
        if note.slug == current_slug {
            continue;
        }
        let searchable = content_without_fenced_code(&note.content);
        let matched = note
            .links
            .iter()
            .any(|l| l == current_slug)
            .then(|| (format!("[[{current_slug}"), "wiki link".to_string()))
            .or_else(|| {
                note.entity_refs
                    .iter()
                    .any(|r| r.kind == EntityKind::Note && r.id == current_slug)
                    .then(|| {
                        (
                            format!("@note:{current_slug}"),
                            "entity reference".to_string(),
                        )
                    })
            })
            .or_else(|| {
                needles
                    .iter()
                    .find(|(needle, _)| searchable.contains(needle))
                    .cloned()
            });
        if let Some((needle, reason)) = matched {
            let is_mention = reason.contains("mention") || reason.contains("entity");
            let row = BacklinkRow {
                title: note.title.clone(),
                type_badge: "Note".to_string(),
                updated: format_note_updated(note),
                snippet: extract_snippet_around(&searchable, &needle),
                reason,
                target: BacklinkTarget::Note(note.slug.clone()),
            };
            if is_mention {
                prepared.mentions.push(row);
            } else {
                prepared.related_notes.push(row);
            }
        }
    }
    prepared
}

// C1-B attribution is compiled only into test builds and is active only while
// a test owns a `NoteRefreshObservationScope`. It intentionally does not feed
// the existing Track C collector or alter frozen C0/C1-A result artifacts.
#[cfg(test)]
#[derive(Clone, Copy)]
enum NoteRefreshStringClass {
    Needles = 0,
    FencedContent = 1,
    Snippet = 2,
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum NoteRefreshDurationKind {
    Refresh,
    Snapshot,
    TodoLoad,
    LabelMapBuild,
    FusedTraversal,
    DerivedInstall,
}

#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteRefreshFusedTraversalObservation {
    pub(crate) calls: u64,
    pub(crate) todo_visits: u64,
    pub(crate) note_visits: u64,
    pub(crate) elapsed_nanos: u64,
}

#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteRefreshObservation {
    pub(crate) refresh_calls: u64,
    pub(crate) successful_recomputes: u64,
    pub(crate) failed_snapshots: u64,
    pub(crate) snapshot_calls: u64,
    pub(crate) snapshot_successes: u64,
    pub(crate) todo_load_calls: u64,
    pub(crate) label_map_visits: u64,
    pub(crate) fused_traversal: NoteRefreshFusedTraversalObservation,
    pub(crate) fenced_content_calls: u64,
    pub(crate) fenced_input_bytes: u64,
    pub(crate) fenced_output_bytes: u64,
    pub(crate) materialized_string_counts: [u64; 3],
    pub(crate) materialized_string_len_bytes: [u64; 3],
    pub(crate) materialized_string_capacity_bytes: [u64; 3],
    pub(crate) refresh_elapsed_nanos: u64,
    pub(crate) snapshot_elapsed_nanos: u64,
    pub(crate) todo_load_elapsed_nanos: u64,
    pub(crate) label_map_build_elapsed_nanos: u64,
    pub(crate) derived_install_elapsed_nanos: u64,
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct NoteRefreshObserverHandle(
    std::rc::Rc<std::cell::RefCell<NoteRefreshObservation>>,
);

#[cfg(test)]
impl NoteRefreshObserverHandle {
    pub(crate) fn current() -> Option<Self> {
        NOTE_REFRESH_OBSERVER.with(|observer| observer.borrow().clone())
    }

    pub(crate) fn record(&self, update: impl FnOnce(&mut NoteRefreshObservation)) {
        update(&mut self.0.borrow_mut());
    }

    fn record_materialized_string(&self, class: NoteRefreshStringClass, value: &String) {
        self.record(|observation| {
            let index = class as usize;
            observation.materialized_string_counts[index] =
                observation.materialized_string_counts[index].saturating_add(1);
            observation.materialized_string_len_bytes[index] =
                observation.materialized_string_len_bytes[index].saturating_add(value.len() as u64);
            observation.materialized_string_capacity_bytes[index] = observation
                .materialized_string_capacity_bytes[index]
                .saturating_add(value.capacity() as u64);
        });
    }

    fn add_elapsed(&self, kind: NoteRefreshDurationKind, elapsed_nanos: u64) {
        self.record(|observation| match kind {
            NoteRefreshDurationKind::Refresh => {
                observation.refresh_elapsed_nanos = observation
                    .refresh_elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
            NoteRefreshDurationKind::Snapshot => {
                observation.snapshot_elapsed_nanos = observation
                    .snapshot_elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
            NoteRefreshDurationKind::TodoLoad => {
                observation.todo_load_elapsed_nanos = observation
                    .todo_load_elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
            NoteRefreshDurationKind::LabelMapBuild => {
                observation.label_map_build_elapsed_nanos = observation
                    .label_map_build_elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
            NoteRefreshDurationKind::FusedTraversal => {
                observation.fused_traversal.elapsed_nanos = observation
                    .fused_traversal
                    .elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
            NoteRefreshDurationKind::DerivedInstall => {
                observation.derived_install_elapsed_nanos = observation
                    .derived_install_elapsed_nanos
                    .saturating_add(elapsed_nanos);
            }
        });
    }
}

#[cfg(test)]
pub(crate) struct NoteRefreshObservationTimer {
    observer: Option<NoteRefreshObserverHandle>,
    kind: NoteRefreshDurationKind,
    started: Option<Instant>,
}

#[cfg(test)]
impl NoteRefreshObservationTimer {
    pub(crate) fn start(
        observer: Option<NoteRefreshObserverHandle>,
        kind: NoteRefreshDurationKind,
    ) -> Self {
        let started = observer.as_ref().map(|_| Instant::now());
        Self {
            observer,
            kind,
            started,
        }
    }
}

#[cfg(test)]
impl Drop for NoteRefreshObservationTimer {
    fn drop(&mut self) {
        if let (Some(observer), Some(started)) = (&self.observer, self.started) {
            observer.add_elapsed(
                self.kind,
                started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
            );
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static NOTE_REFRESH_OBSERVER: std::cell::RefCell<Option<NoteRefreshObserverHandle>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
pub(crate) struct NoteRefreshObservationScope {
    handle: NoteRefreshObserverHandle,
    previous: Option<NoteRefreshObserverHandle>,
}

#[cfg(test)]
impl NoteRefreshObservationScope {
    pub(crate) fn new() -> Self {
        let handle = NoteRefreshObserverHandle(std::rc::Rc::new(std::cell::RefCell::new(
            NoteRefreshObservation::default(),
        )));
        let previous =
            NOTE_REFRESH_OBSERVER.with(|observer| observer.borrow_mut().replace(handle.clone()));
        Self { handle, previous }
    }

    pub(crate) fn snapshot(&self) -> NoteRefreshObservation {
        self.handle.0.borrow().clone()
    }

    pub(crate) fn reset(&self) {
        *self.handle.0.borrow_mut() = NoteRefreshObservation::default();
    }
}

#[cfg(test)]
impl Drop for NoteRefreshObservationScope {
    fn drop(&mut self) {
        NOTE_REFRESH_OBSERVER.with(|observer| {
            *observer.borrow_mut() = self.previous.take();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::extract_snippet_around;

    #[test]
    fn backlink_snippets_keep_unicode_boundaries_and_lowercase_expansions() {
        let around = format!("{} [[target]] {}", "🌿".repeat(20), "🦀".repeat(20));
        let snippet = extract_snippet_around(&around, "[[target]]");
        assert!(snippet.starts_with('…') && snippet.ends_with('…'));
        assert!(snippet.contains("[[target]]"));

        let expanded = format!("{} [[TARGET]]", "İ".repeat(140));
        let snippet = extract_snippet_around(&expanded, "[[target]]");
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with("[[TARGET]]"));

        let padded = format!("{expanded} {}", "x".repeat(200));
        let snippet = extract_snippet_around(&padded, "[[target]]");
        assert!(snippet.starts_with('…') && snippet.ends_with('…'));
        assert!(snippet.contains("[[TARGET]]"));

        let balanced = format!("{padded}{}", "K".repeat(70));
        assert_eq!(balanced.len(), balanced.to_lowercase().len());
        assert_eq!(extract_snippet_around(&balanced, "[[target]]"), snippet);
    }
}
