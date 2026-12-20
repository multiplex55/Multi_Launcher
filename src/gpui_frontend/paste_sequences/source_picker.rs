//! Read-only catalog and checked Insert for the retained editor's inline picker.
use multi_launcher::common::persistence::LoadState;
use multi_launcher::paste_sequence::Step;
use multi_launcher::plugins::{
    clipboard::{CLIPBOARD_FILE, load_history_typed},
    snippets::{SNIPPETS_FILE, SnippetEntry, load_snippets_for_reload},
};
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

// A jump name must never identify a row from a later catalog or picker.
static NEXT_PICKER_GENERATION: AtomicU64 = AtomicU64::new(1);
pub(super) fn next_picker_generation() -> u64 {
    NEXT_PICKER_GENERATION.fetch_add(1, Ordering::Relaxed)
}

const PREVIEW_LIMIT: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceKind {
    Snippet,
    History,
}

impl SourceKind {
    pub(super) fn read(self) -> SourceSnapshot {
        match self {
            Self::Snippet => match load_snippets_for_reload(SNIPPETS_FILE) {
                Ok(LoadState::Loaded(rows)) => SourceSnapshot(Rows::Snippets(rows)),
                Ok(_) => SourceSnapshot(Rows::Snippets(Vec::new())),
                Err(_) => SourceSnapshot(Rows::Unavailable(self)),
            },
            Self::History => match load_history_typed(CLIPBOARD_FILE) {
                Ok(LoadState::Loaded(rows)) => SourceSnapshot(Rows::History(rows)),
                Ok(_) => SourceSnapshot(Rows::History(Vec::new())),
                Err(_) => SourceSnapshot(Rows::Unavailable(self)),
            },
        }
    }
}

enum Rows {
    Snippets(Vec<SnippetEntry>),
    History(Vec<String>),
    Unavailable(SourceKind),
}

/// Opaque result of an explicit canonical read, safe to move from a worker.
pub(super) struct SourceSnapshot(Rows);

#[derive(Clone)]
pub(super) struct SourceRowId {
    generation: Arc<()>,
    jump_generation: u64,
    index: usize,
}

impl SourceRowId {
    pub(super) fn jump_name(&self) -> String {
        format!("picker-row-{}-{}", self.jump_generation, self.index)
    }
}

pub(super) struct SourceRow {
    pub(super) id: SourceRowId,
    pub(super) index: usize,
    pub(super) label: String,
    pub(super) selected: bool,
}

pub(super) struct SelectedPreview {
    pub(super) title: String,
    pub(super) body: Option<String>,
    pub(super) history_excerpt_truncated: bool,
}

/// Contains the exact old selection but exposes only an explicit checked read.
pub(super) struct InsertRequest {
    ticket: Arc<()>,
    selection: SelectedSource,
}

enum SelectedSource {
    Snippet(SnippetEntry),
    History(Step),
}

pub(super) struct InsertResult {
    ticket: Arc<()>,
    snapshot: SourceSnapshot,
    checked: Result<Step, &'static str>,
}

impl InsertRequest {
    pub(super) fn resolve(self) -> InsertResult {
        let kind = match &self.selection {
            SelectedSource::Snippet(_) => SourceKind::Snippet,
            SelectedSource::History(_) => SourceKind::History,
        };
        self.check(kind.read())
    }

    fn check(self, snapshot: SourceSnapshot) -> InsertResult {
        let checked = match (&self.selection, &snapshot.0) {
            (SelectedSource::Snippet(old), Rows::Snippets(rows)) => {
                let mut matching = rows.iter().filter(|entry| entry.alias == old.alias);
                let first = matching.next();
                if matching.next().is_some() {
                    Err(
                        "This alias is ambiguous in the current snippet catalog. Choose another item.",
                    )
                } else if first == Some(old) {
                    Ok(Step::SnippetRef {
                        alias: old.alias.clone(),
                    })
                } else {
                    Err(
                        "This snippet changed or was removed. Choose it again from the refreshed list.",
                    )
                }
            }
            (SelectedSource::History(reference), Rows::History(rows))
                if rows
                    .iter()
                    .any(|text| Step::clipboard_history_reference(text) == *reference) =>
            {
                Ok(reference.clone())
            }
            (SelectedSource::History(_), Rows::History(_)) => Err(
                "This history item is no longer available. Choose an item from the refreshed list.",
            ),
            (SelectedSource::Snippet(_), _) => {
                Err("The saved snippet catalog could not be refreshed.")
            }
            (SelectedSource::History(_), _) => Err("Clipboard history could not be refreshed."),
        };
        InsertResult {
            ticket: self.ticket,
            snapshot,
            checked,
        }
    }
}

/// One instance belongs to one open picker. The caller checks its editor/draft
/// lifetime before delivering any worker result to this instance.
pub(super) struct SourcePicker {
    snapshot: SourceSnapshot,
    generation: Arc<()>,
    jump_generation: u64,
    selected: Option<usize>,
    pending: Option<Arc<()>>,
    message: Option<&'static str>,
}

impl SourcePicker {
    pub(super) fn new(snapshot: SourceSnapshot) -> Self {
        Self {
            snapshot,
            generation: Arc::new(()),
            jump_generation: next_picker_generation(),
            selected: None,
            pending: None,
            message: None,
        }
    }

    pub(super) fn jump_generation(&self) -> u64 {
        self.jump_generation
    }

    /// Resolve only rows in the current filtered catalog. Focusing a match
    /// leaves selection and the pending insert ticket untouched.
    pub(super) fn has_jump_row(&self, query: &str, name: &str) -> bool {
        self.rows(query).iter().any(|row| row.id.jump_name() == name)
    }

    pub(super) fn message(&self) -> Option<&'static str> {
        self.message
            .or(self.insert_refusal())
            .or(match &self.snapshot.0 {
                Rows::Unavailable(SourceKind::Snippet) => {
                    Some("The saved snippet catalog could not be read.")
                }
                Rows::Unavailable(SourceKind::History) => {
                    Some("Clipboard history could not be read.")
                }
                Rows::Snippets(rows) if rows.is_empty() => Some("No snippets are available."),
                Rows::History(rows) if rows.is_empty() => Some("Clipboard history is empty."),
                _ => None,
            })
    }

    pub(super) fn rows(&self, query: &str) -> Vec<SourceRow> {
        let query = query.to_lowercase();
        let row = |index, label| SourceRow {
            id: SourceRowId {
                generation: self.generation.clone(),
                jump_generation: self.jump_generation,
                index,
            },
            index,
            label,
            selected: self.selected == Some(index),
        };
        match &self.snapshot.0 {
            Rows::Snippets(rows) => rows
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    (query.is_empty()
                        || entry.alias.to_lowercase().contains(&query)
                        || entry
                            .tags
                            .iter()
                            .any(|tag| tag.to_lowercase().contains(&query))
                        || (!entry.hide_contents && entry.text.to_lowercase().contains(&query)))
                    .then(|| row(index, snippet_label(entry)))
                })
                .collect(),
            Rows::History(rows) => rows
                .iter()
                .enumerate()
                .filter_map(|(index, text)| {
                    (query.is_empty() || text.to_lowercase().contains(&query)).then(|| {
                        row(
                            index,
                            format!("History item {} · {}", index + 1, excerpt(text, 72)),
                        )
                    })
                })
                .collect(),
            Rows::Unavailable(_) => Vec::new(),
        }
    }

    pub(super) fn select(&mut self, id: &SourceRowId) -> bool {
        if !Arc::ptr_eq(&self.generation, &id.generation) {
            return false;
        }
        self.pending = None;
        self.selected = Some(id.index);
        self.message = None;
        true
    }

    pub(super) fn preview(&self) -> Option<SelectedPreview> {
        let index = self.selected?;
        match &self.snapshot.0 {
            Rows::Snippets(rows) => {
                let entry = rows.get(index)?;
                Some(SelectedPreview {
                    title: format!("{} · selected preview", excerpt(&entry.alias, 64)),
                    body: (!entry.hide_contents).then(|| bounded_text(&entry.text).0),
                    history_excerpt_truncated: false,
                })
            }
            Rows::History(rows) => {
                let (body, truncated) = bounded_text(rows.get(index)?);
                Some(SelectedPreview {
                    title: format!("History item {} · selected preview", index + 1),
                    body: Some(body),
                    history_excerpt_truncated: truncated,
                })
            }
            Rows::Unavailable(_) => None,
        }
    }

    pub(super) fn can_insert(&self) -> bool {
        self.selected.is_some() && self.pending.is_none() && self.insert_refusal().is_none()
    }

    fn insert_refusal(&self) -> Option<&'static str> {
        let Rows::Snippets(rows) = &self.snapshot.0 else {
            return None;
        };
        let entry = rows.get(self.selected?)?;
        rows.iter()
            .filter(|candidate| candidate.alias == entry.alias)
            .nth(1)
            .map(|_| "This alias is ambiguous. Resolve duplicate aliases before inserting it.")
    }

    pub(super) fn begin_insert(&mut self) -> Option<InsertRequest> {
        if !self.can_insert() {
            return None;
        }
        let index = self.selected?;
        let selection = match &self.snapshot.0 {
            Rows::Snippets(rows) => SelectedSource::Snippet(rows.get(index)?.clone()),
            Rows::History(rows) => {
                SelectedSource::History(Step::clipboard_history_reference(rows.get(index)?))
            }
            Rows::Unavailable(_) => return None,
        };
        let ticket = Arc::new(());
        self.pending = Some(ticket.clone());
        Some(InsertRequest { ticket, selection })
    }

    /// On a current refusal, replace the catalog and expire every old row.
    /// The caller resets its search input and keeps the draft untouched.
    pub(super) fn finish_insert(&mut self, result: InsertResult) -> InsertOutcome {
        if !self
            .pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &result.ticket))
        {
            return InsertOutcome::Retired;
        }
        self.pending = None;
        self.selected = None;
        self.generation = Arc::new(());
        self.jump_generation = next_picker_generation();
        self.snapshot = result.snapshot;
        match result.checked {
            Ok(step) => InsertOutcome::Accepted(step),
            Err(message) => {
                self.message = Some(message);
                InsertOutcome::RefreshRequired
            }
        }
    }
}

pub(super) enum InsertOutcome {
    Accepted(Step),
    RefreshRequired,
    Retired,
}

fn bounded_text(text: &str) -> (String, bool) {
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(PREVIEW_LIMIT).collect();
    let truncated = chars.next().is_some();
    if truncated {
        preview.push('…');
    }
    (preview, truncated)
}

fn excerpt(text: &str, limit: usize) -> String {
    let mut chars = text
        .split(|character: char| character.is_control() || character.is_whitespace())
        .filter(|part| !part.is_empty())
        .flat_map(|part| part.chars().chain(std::iter::once(' ')));
    let mut excerpt: String = chars.by_ref().take(limit).collect();
    if chars.any(|character| character != ' ') {
        excerpt.push('…');
    } else if excerpt.ends_with(' ') {
        excerpt.pop();
    }
    excerpt
}

fn snippet_label(entry: &SnippetEntry) -> String {
    let tags = if entry.tags.is_empty() {
        "none".into()
    } else {
        excerpt(&entry.tags.join(", "), 56)
    };
    let visibility = if entry.hide_contents {
        " · hidden"
    } else {
        ""
    };
    format!(
        "{} · tags: {tags} · fields: {}{visibility}",
        excerpt(&entry.alias, 64),
        entry.fields.len()
    )
}

#[cfg(test)]
mod tests {
    use super::{InsertOutcome, Rows, SourcePicker, SourceSnapshot};
    use multi_launcher::{paste_sequence::Step, plugins::snippets::SnippetEntry};

    fn snippet(alias: &str, text: &str, hidden: bool) -> SnippetEntry {
        SnippetEntry {
            alias: alias.into(),
            text: text.into(),
            hide_contents: hidden,
            prompt_for_fields: false,
            fields: Vec::new(),
            tags: vec!["example-tag".into()],
        }
    }

    #[test]
    fn source_picker_masks_hidden_body_and_requires_explicit_insert() {
        let hidden = snippet("hidden", "private source body", true);
        let visible = snippet("visible", "public source body", false);
        let mut picker = SourcePicker::new(SourceSnapshot(Rows::Snippets(vec![
            hidden.clone(),
            visible,
        ])));
        assert!(picker.rows("private").is_empty());
        assert_eq!(picker.rows("public").len(), 1);
        assert_eq!(picker.rows("example-tag").len(), 2);
        assert!(picker.begin_insert().is_none());
        let row = picker.rows("hidden").pop().unwrap();
        assert!(!row.label.contains("private"));
        assert!(picker.select(&row.id));
        assert!(picker.preview().unwrap().body.is_none());
        let result = picker
            .begin_insert()
            .unwrap()
            .check(SourceSnapshot(Rows::Snippets(vec![hidden])));
        assert!(
            matches!(picker.finish_insert(result), InsertOutcome::Accepted(Step::SnippetRef { alias }) if alias == "hidden")
        );
    }

    #[test]
    fn source_picker_expires_changed_ambiguous_or_unreadable_snippet_rows() {
        let old = snippet("exact", "old body", false);
        for snapshot in [
            SourceSnapshot(Rows::Snippets(vec![snippet("exact", "new body", true)])),
            SourceSnapshot(Rows::Snippets(vec![old.clone(), old.clone()])),
            SourceSnapshot(Rows::Unavailable(super::SourceKind::Snippet)),
        ] {
            let mut picker = SourcePicker::new(SourceSnapshot(Rows::Snippets(vec![old.clone()])));
            let id = picker.rows("exact").pop().unwrap().id;
            assert!(picker.select(&id));
            let result = picker.begin_insert().unwrap().check(snapshot);
            assert!(matches!(
                picker.finish_insert(result),
                InsertOutcome::RefreshRequired
            ));
            assert!(!picker.select(&id));
            assert!(picker.preview().is_none());
            assert!(picker.message().is_some());
        }
    }

    #[test]
    fn jump_rows_use_filtered_source_indices_and_do_not_select_or_insert() {
        let mut picker = SourcePicker::new(SourceSnapshot(Rows::History(vec![
            "first".into(), "second".into(), "third".into(),
        ])));
        let all = picker.rows("");
        let filtered = picker.rows("third");
        let target = filtered[0].id.jump_name();
        assert_eq!(target, all[2].id.jump_name());
        assert!(picker.has_jump_row("third", &target));
        assert!(!picker.has_jump_row("first", &target));
        assert!(picker.preview().is_none());
        assert!(!picker.can_insert());
        assert!(picker.select(&filtered[0].id));
        let result = picker.begin_insert().unwrap().check(SourceSnapshot(Rows::History(vec![])));
        assert!(matches!(picker.finish_insert(result), InsertOutcome::RefreshRequired));
        assert!(!picker.has_jump_row("", &target));
        assert!(!picker.select(&filtered[0].id));
    }

    #[test]
    fn source_picker_reorders_history_by_digest_and_rejects_retired_insert() {
        let source = || SourceSnapshot(Rows::History(vec!["first".into(), "intended".into()]));
        let mut picker = SourcePicker::new(source());
        let id = picker.rows("intended").pop().unwrap().id;
        assert!(picker.select(&id));
        let request = picker.begin_insert().unwrap();
        assert!(matches!(
            SourcePicker::new(source()).finish_insert(request.check(source())),
            InsertOutcome::Retired
        ));
        let other_id = picker.rows("first").pop().unwrap().id;
        assert!(picker.select(&id));
        let previous = picker.begin_insert().unwrap();
        assert!(picker.select(&other_id));
        assert!(matches!(
            picker.finish_insert(previous.check(source())),
            InsertOutcome::Retired
        ));
        assert!(picker.select(&id));
        let result = picker
            .begin_insert()
            .unwrap()
            .check(SourceSnapshot(Rows::History(vec!["first".into()])));
        assert!(matches!(
            picker.finish_insert(result),
            InsertOutcome::RefreshRequired
        ));
        assert!(picker.preview().is_none());

        let mut picker = SourcePicker::new(source());
        assert!(picker.select(&picker.rows("intended").pop().unwrap().id));
        let reordered = SourceSnapshot(Rows::History(vec!["intended".into(), "first".into()]));
        let result = picker.begin_insert().unwrap().check(reordered);
        assert!(
            matches!(picker.finish_insert(result), InsertOutcome::Accepted(step) if step == Step::clipboard_history_reference("intended"))
        );
    }

    #[test]
    fn source_picker_refuses_initial_duplicate_and_bounds_history_projection() {
        let row = snippet("exact", "body", false);
        let mut picker = SourcePicker::new(SourceSnapshot(Rows::Snippets(vec![row.clone(), row])));
        assert!(picker.select(&picker.rows("exact")[0].id));
        assert!(!picker.can_insert());
        assert!(picker.message().unwrap().contains("ambiguous"));
        assert!(picker.begin_insert().is_none());

        let long = "🧪".repeat(super::PREVIEW_LIMIT + 10);
        let mut picker = SourcePicker::new(SourceSnapshot(Rows::History(vec![long.clone()])));
        let row = picker.rows("").pop().unwrap();
        assert!(row.label.ends_with('…'));
        assert!(picker.select(&row.id));
        let preview = picker.preview().unwrap();
        assert!(preview.history_excerpt_truncated);
        assert_eq!(
            preview.body.unwrap().chars().count(),
            super::PREVIEW_LIMIT + 1
        );
        let result = picker
            .begin_insert()
            .unwrap()
            .check(SourceSnapshot(Rows::History(vec![long.clone()])));
        assert!(
            matches!(picker.finish_insert(result), InsertOutcome::Accepted(step) if step == Step::clipboard_history_reference(&long))
        );
    }
}
