//! Stock Todo row and Attached notes presentation for inline Note references.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use multi_launcher::plugins::note::{self, Note};
use multi_launcher::plugins::todo::TodoEntry;

pub(super) struct NoteCatalog {
    pub(super) version: u64,
    by_slug: HashMap<String, Option<Arc<Note>>>,
}

impl NoteCatalog {
    pub(super) fn capture(entries: &[TodoEntry], requested_version: u64) -> Option<Self> {
        let referenced: HashSet<_> = entries.iter().flat_map(|entry| row_words(&entry.text))
            .filter_map(|word| word.note.map(|note| note.slug)).collect();
        if referenced.is_empty() {
            return Some(Self { version: requested_version, by_slug: HashMap::new() });
        }
        let (version, notes) = note::note_cache_snapshot_with_version().ok()?;
        let mut by_slug = HashMap::new();
        for note in notes.into_iter().filter(|note| referenced.contains(note.slug.as_str())) {
            by_slug.entry(note.slug.clone()).and_modify(|match_| *match_ = None)
                .or_insert_with(|| Some(Arc::new(note)));
        }
        Some(Self { version, by_slug })
    }

    pub(super) fn get(&self, slug: &str) -> Option<&Arc<Note>> {
        self.by_slug.get(slug)?.as_ref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NoteToken<'a> {
    pub(super) slug: &'a str,
    pub(super) anchor: Option<&'a str>,
}

pub(super) fn parse_note_token(word: &str) -> Option<NoteToken<'_>> {
    let target = word.strip_prefix("@note:")?.trim_matches([',', '.', ';', ')']);
    if target.is_empty() {
        return None;
    }
    let (slug, anchor) = if let Some((slug, anchor)) = target.split_once('#') {
        (slug.trim(), Some(anchor.trim()))
    } else {
        (target, None)
    };
    (!slug.is_empty()).then_some(NoteToken { slug, anchor })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RowWord<'a> {
    pub(super) source: Range<usize>,
    pub(super) text: &'a str,
    pub(super) note: Option<NoteToken<'a>>,
}

/// Stock rows wrap by word. Each word retains its exact occurrence in the
/// unmodified Todo text so duplicate links and multibyte prefixes are distinct.
pub(super) fn row_words(text: &str) -> impl Iterator<Item = RowWord<'_>> {
    let mut remaining = text;
    std::iter::from_fn(move || {
        remaining = remaining.trim_start_matches(char::is_whitespace);
        if remaining.is_empty() {
            return None;
        }
        let start = text.len() - remaining.len();
        let length = remaining.find(char::is_whitespace).unwrap_or(remaining.len());
        let word = &remaining[..length];
        remaining = &remaining[length..];
        Some(RowWord {
            source: start..start + length,
            text: word,
            note: parse_note_token(word),
        })
    })
}

/// A receipt refers to the whole original word, including stock punctuation.
pub(super) fn note_occurrence(text: &str, source: Range<usize>) -> Option<NoteToken<'_>> {
    row_words(text).find(|word| word.source == source)?.note
}

impl<'a> NoteToken<'a> {
    pub(super) fn label(self, matched_title: Option<&'a str>) -> Cow<'a, str> {
        let title = matched_title.unwrap_or(self.slug);
        match self.anchor {
            Some(anchor) => Cow::Owned(format!("{title}#{anchor}")),
            None => Cow::Borrowed(title),
        }
    }
}

/// Match the stock 40-byte context on either side of a case-insensitive
/// anchor hit, but translate lowercase offsets back into source bytes and
/// extend a clipped excerpt to UTF-8 boundaries.
pub(super) fn attached_note_excerpt(content: &str, anchor: Option<&str>) -> String {
    let compact = content.replace('\n', " ");
    if let Some(anchor) = anchor {
        let folded = compact.to_lowercase();
        let needle = anchor.to_lowercase();
        if needle.is_empty() {
            return compact[..compact.ceil_char_boundary(40.min(compact.len()))].to_owned();
        }
        if let Some(found) = folded.find(&needle) {
            let found_end = found + needle.len();
            let mut folded_offset = 0;
            let mut start = None;
            for (source, character) in compact.char_indices() {
                folded_offset += character.to_lowercase().map(char::len_utf8).sum::<usize>();
                if folded_offset > found {
                    start.get_or_insert(source);
                }
                if folded_offset >= found_end && let Some(start) = start {
                    let end = source + character.len_utf8();
                    let start = compact.floor_char_boundary(start.saturating_sub(40));
                    let end = compact.ceil_char_boundary((end + 40).min(compact.len()));
                    return compact[start..end].to_owned();
                }
            }
        }
    }
    compact.chars().take(100).collect()
}

#[cfg(test)]
mod tests {
    use super::{NoteToken, attached_note_excerpt, note_occurrence, parse_note_token, row_words};

    #[test]
    fn todo_note_tokens_preserve_stock_punctuation_prefix_and_empty_anchor() {
        assert_eq!(
            parse_note_token("@note:plan#phase-1);"),
            Some(NoteToken { slug: "plan", anchor: Some("phase-1") }),
        );
        assert_eq!(parse_note_token("@note:plan#").unwrap().anchor, Some(""));
        assert_eq!(parse_note_token("@note:plan").unwrap().anchor, None);
        assert_eq!(parse_note_token("@note:#phase"), None);
        assert_eq!(parse_note_token("prefix@note:plan"), None);
        assert_eq!(parse_note_token("@Note:plan"), None);
        assert_eq!(parse_note_token("@note:plan#phase-1").unwrap().label(Some("Project plan")), "Project plan#phase-1");
        assert_eq!(parse_note_token("@note:plan").unwrap().label(None), "plan");
    }

    #[test]
    fn todo_note_projection_rechecks_exact_occurrences_and_utf8_ranges() {
        let content = "Café\n@note:plan;\t森 @note:plan;";
        let words: Vec<_> = row_words(content).collect();
        assert_eq!(words.iter().map(|word| word.text).collect::<Vec<_>>(),
            ["Café", "@note:plan;", "森", "@note:plan;"]);
        assert_ne!(words[1].source, words[3].source);
        assert_eq!(note_occurrence(content, words[3].source.clone()), words[3].note);
        assert_eq!(note_occurrence(content, words[3].source.start..words[3].source.end - 1), None);
        assert_eq!(note_occurrence(content, 4..5), None);
    }

    #[test]
    fn todo_note_excerpts_keep_unicode_boundaries_and_stock_ascii_context() {
        let content = format!("{}\nPHASE{}", "a".repeat(55), "b".repeat(55));
        assert_eq!(attached_note_excerpt(&content, Some("phase")),
            format!("{} PHASE{}", "a".repeat(39), "b".repeat(40)));
        let content = format!("{}{} heading{}", "İ".repeat(80), "🙂", "森".repeat(80));
        let hit = attached_note_excerpt(&content, Some("🙂 HEADING"));
        assert!(hit.contains("🙂 heading"));
        assert!(hit.starts_with('İ') && hit.ends_with('森'));
        assert_eq!(attached_note_excerpt(&content, Some("missing")).chars().count(), 100);
        assert_eq!(attached_note_excerpt(&content, Some("")), "İ".repeat(20));
    }
}
