use super::*;
use gpui_kit::component::input::NumberInput;
use multi_launcher::actions::screenshot;
use multi_launcher::platform::protected_clipboard::{ClipboardStamp, current_clipboard_stamp};
use multi_launcher::notes_markdown::MarkdownSection;
use multi_launcher::notes_markdown::callouts::parse_callouts;
use multi_launcher::notes_markdown::links::project_wiki_links_with_rewrites;
use multi_launcher::notes_markdown::publication::{parse_note_image_target, split_note_image_target};
use multi_launcher::notes_markdown::task_list::{
    TaskLabelKind, inline_task_label, parse_task_items, task_label_source_range,
};
use pulldown_cmark::{CodeBlockKind, CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashSet,
    fmt::Write as _,
    fs::File,
    io,
    ops::Range,
    path::{Component, Path, Prefix},
};

#[path = "note_editor_image/clipboard.rs"]
mod clipboard;

const MIN_IMAGE_WIDTH: f32 = 20.0;
const MAX_IMAGE_WIDTH: f32 = 4096.0;
const IMAGE_LINK_PREFIX: &str = "note-image://open/";
const TODO_LINK_PREFIX: &str = "note-todo://preview/";
const TASK_WIKI_PREFIX: &str = "note-task-wiki://preview/";
static TODO_TOKEN: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"@todo:([A-Za-z0-9_-]+)").unwrap());

#[derive(Default)]
pub(super) struct PreviewSourceMap {
    copied: Vec<(Range<usize>, usize)>,
    capped_source_len: usize,
    image_rewrites: Vec<PreviewRewrite>,
    wiki_rewrites: Vec<PreviewRewrite>,
    task_rewrites: Vec<PreviewRewrite>,
    task_label_rewrites: Vec<PreviewRewrite>,
    heading_rewrites: Vec<PreviewRewrite>,
    callout_rewrites: Vec<PreviewRewrite>,
    todo_rewrites: Vec<PreviewRewrite>,
    todo_occurrences: HashMap<String, PreviewTodoOccurrence>,
    literal_todo_labels: HashSet<Range<usize>>,
    task_wiki_targets: HashMap<String, String>,
    pub(super) callouts: Arc<[PreviewCallout]>,
}

#[derive(Clone)]
pub(super) struct PreviewCallout {
    pub(super) quote: Range<usize>,
    pub(super) source: Range<usize>,
    pub(super) kind_source: Option<Range<usize>>,
    pub(super) title_source: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PreviewTodoOccurrence {
    pub(super) id: String,
    pub(super) authored: Range<usize>,
    projected: Range<usize>,
}

struct PreviewRewrite {
    source: Range<usize>,
    output: Range<usize>,
}

impl PreviewSourceMap {
    pub(super) fn todo_occurrence(&self, href: &str) -> Option<&PreviewTodoOccurrence> {
        self.todo_occurrences.get(href)
    }

    pub(super) fn task_wiki_target(&self, href: &str) -> Option<&str> {
        self.task_wiki_targets.get(href).map(String::as_str)
    }

    fn push_copied(copied: &mut Vec<(Range<usize>, usize)>, source: Range<usize>, output: usize) {
        if source.is_empty() { return; }
        if let Some((previous, start)) = copied.last_mut()
            && previous.end == source.start && *start + previous.len() == output
        {
            previous.end = source.end;
        } else {
            copied.push((source, output));
        }
    }

    pub(super) fn project(&self, source: Range<usize>) -> Option<Range<usize>> {
        if source.is_empty() { return None; }
        let mut cursor = source.start;
        let mut begin = None;
        let first = self.copied.partition_point(|(range, _)| range.end <= cursor);
        for (copied, output) in &self.copied[first..] {
            if copied.start > cursor { break; }
            let start = output + (cursor - copied.start);
            let begin = *begin.get_or_insert(start);
            if copied.end >= source.end {
                return Some(begin..output + (source.end - copied.start));
            }
            cursor = copied.end;
        }
        None
    }

    fn copied_source_range(&self, projected: Range<usize>) -> Option<Range<usize>> {
        if projected.is_empty() { return None; }
        let first = self.copied.partition_point(|(source, output)| output + source.len() <= projected.start);
        let (source, output) = self.copied.get(first)?;
        if *output > projected.start || projected.end > output + source.len() { return None; }
        Some(source.start + (projected.start - output)..source.start + (projected.end - output))
    }

    /// Project a whole section of the source used to build the map through
    /// generated Markdown, clipping to the same UTF-8 boundary as the preview.
    /// A section boundary must be in copied text or at an outer rewrite edge.
    pub(super) fn project_section_range(&self, original: &str, source: Range<usize>) -> Option<Range<usize>> {
        original.get(source.clone())?;
        let end = source.end.min(self.capped_source_len);
        if source.start >= end { return None; }
        let project_boundary = |position| {
            let image = project_rewrite_boundary(&self.image_rewrites, position)?;
            let wiki = project_rewrite_boundary(&self.wiki_rewrites, image)?;
            let task = project_rewrite_boundary(&self.task_rewrites, wiki)?;
            let task_label = project_rewrite_boundary(&self.task_label_rewrites, task)?;
            let heading = project_rewrite_boundary(&self.heading_rewrites, task_label)?;
            let callout = project_rewrite_boundary(&self.callout_rewrites, heading)?;
            project_rewrite_boundary(&self.todo_rewrites, callout)
        };
        Some(project_boundary(source.start)?..project_boundary(end)?)
    }
}

fn project_rewrite_boundary(rewrites: &[PreviewRewrite], position: usize) -> Option<usize> {
    let next = rewrites.partition_point(|rewrite| rewrite.source.end < position);
    if let Some(rewrite) = rewrites.get(next) && rewrite.source.start <= position {
        return if rewrite.source.is_empty() {
            Some(rewrite.output.end)
        } else if position == rewrite.source.start {
            Some(rewrite.output.start)
        } else {
            (position == rewrite.source.end).then_some(rewrite.output.end)
        };
    }
    let Some(previous) = next.checked_sub(1).and_then(|ix| rewrites.get(ix)) else {
        return Some(position);
    };
    Some(previous.output.end + (position - previous.source.end))
}

struct PreviewProjection<'a> {
    source: &'a str,
    text: String,
    copied: Vec<(Range<usize>, usize)>,
    rewrites: Vec<PreviewRewrite>,
}

impl PreviewProjection<'_> {
    fn copy(&mut self, range: Range<usize>) {
        PreviewSourceMap::push_copied(&mut self.copied, range.clone(), self.text.len());
        self.text.push_str(&self.source[range]);
    }

    fn record_rewrite(&mut self, source: Range<usize>, output_start: usize) {
        self.rewrites.push(PreviewRewrite { source, output: output_start..self.text.len() });
    }
}

fn emit_literal_label(
    source: &str,
    range: Range<usize>,
    output: &mut String,
    copied: &mut Vec<(Range<usize>, usize)>,
) {
    for (offset, character) in source[range.clone()].char_indices() {
        if character.is_ascii_punctuation() { output.push('\\'); }
        let offset = range.start + offset;
        PreviewSourceMap::push_copied(copied, offset..offset + character.len_utf8(), output.len());
        output.push(character);
    }
}

fn rebase_with_literal_labels(
    map: &mut PreviewSourceMap,
    copied: Vec<(Range<usize>, usize)>,
    literal_copies: Vec<(Range<usize>, usize)>,
) {
    let earlier = std::mem::take(&mut map.copied);
    let mut first = 0;
    for (copied, output) in copied {
        rebase_copied_range(&earlier, &mut first, copied, output, &mut map.copied);
    }
    map.copied.extend(literal_copies);
    map.copied.sort_unstable_by_key(|(source, _)| source.start);
}

// Compose an emitted copied range with the prior projection's copied bytes.
fn rebase_copied_range(
    earlier: &[(Range<usize>, usize)], first: &mut usize,
    copied: Range<usize>, output: usize, final_copies: &mut Vec<(Range<usize>, usize)>,
) {
    while let Some((original, intermediate)) = earlier.get(*first) {
        let end = intermediate + original.len();
        if end <= copied.start { *first += 1; continue; }
        if *intermediate >= copied.end { break; }
        let a = copied.start.max(*intermediate);
        let b = copied.end.min(end);
        PreviewSourceMap::push_copied(final_copies, original.start + (a - intermediate)..original.start + (b - intermediate), output + (a - copied.start));
        if end > copied.end { break; }
        *first += 1;
    }
}

fn image_markup(source: &str, range: Range<usize>) -> Option<(&str, &str)> {
    source.get(range)?.strip_prefix("![")?.strip_suffix(')')?.split_once("](")
}

struct PreviewImageLink<'a> {
    span: Range<usize>,
    label: &'a str,
    label_start: usize,
}

impl<'a> PreviewImageLink<'a> {
    fn new(source: &'a str, span: Range<usize>) -> Option<Self> {
        let (alt, target) = image_markup(source, span.clone())?;
        let (path, _) = split_note_image_target(target);
        let (label, label_start) = if alt.is_empty() {
            (path, span.start + 4 + target.len() - target.trim_start().len())
        } else {
            (alt, span.start + 2)
        };
        (!path.is_empty()).then_some(Self { span, label, label_start })
    }

    fn push_to(self, projected: &mut PreviewProjection<'_>) {
        projected.text.push('[');
        for (offset, ch) in self.label.char_indices() {
            if ch.is_ascii_punctuation() {
                projected.text.push('\\');
            }
            let start = self.label_start + offset;
            projected.copy(start..start + ch.len_utf8());
        }
        let _ = write!(
            projected.text, "]({IMAGE_LINK_PREFIX}{}/{})", self.span.start, self.span.end,
        );
    }
}

struct EnclosingPreviewLink<'a> {
    span: Range<usize>,
    label_end: usize,
    images: Vec<PreviewImageLink<'a>>,
    implicit_reference: Option<CowStr<'a>>,
    formats: Vec<LinkLabelFormat<'a>>,
}

struct LinkLabelFormat<'a> {
    span: Range<usize>,
    marker: &'a str,
}

impl<'a> LinkLabelFormat<'a> {
    fn new(event: &Event<'_>, source: &'a str, span: Range<usize>) -> Option<Self> {
        let text = source.get(span.clone())?;
        let width = match event {
            Event::Start(Tag::Emphasis) => 1,
            Event::Start(Tag::Strong) => 2,
            Event::Start(Tag::Strikethrough) => if text.starts_with("~~") { 2 } else { 1 },
            _ => return None,
        };
        let marker = text.get(..width)?;
        Some(Self { span, marker })
    }
}

impl EnclosingPreviewLink<'_> {
    fn project(self, source: &str, projected: &mut PreviewProjection<'_>, cursor: &mut usize) {
        if self.images.is_empty() {
            return;
        }
        let Some(authored_suffix) = source.get(self.label_end..self.span.end) else { return };
        let suffix = if let Some(id) = self.implicit_reference {
            // Splitting the label would change the lookup key of a collapsed
            // or shortcut reference. Keep the parser's original identifier.
            Cow::Owned(format!("][{id}]"))
        } else if authored_suffix.starts_with("](") || authored_suffix.starts_with("][") {
            Cow::Borrowed(authored_suffix)
        } else {
            return;
        };
        projected.copy(*cursor..self.span.start);
        let output_start = projected.text.len();
        let mut label_cursor = self.span.start + 1;
        for image in self.images {
            Self::push_link_segment(projected, source, label_cursor..image.span.start, &suffix, &self.formats);
            label_cursor = image.span.end;
            image.push_to(projected);
        }
        Self::push_link_segment(projected, source, label_cursor..self.label_end, &suffix, &self.formats);
        *cursor = self.span.end;
        projected.record_rewrite(self.span, output_start);
    }

    fn push_link_segment(
        projected: &mut PreviewProjection<'_>, source: &str, mut segment: Range<usize>, suffix: &str,
        formats: &[LinkLabelFormat<'_>],
    ) {
        // Drop delimiters when this segment has no text inside their span.
        for format in formats.iter().rev() {
            if format.span.start <= segment.end && segment.end <= format.span.start + format.marker.len() {
                segment.end = format.span.start.max(segment.start);
            }
            if format.span.end.saturating_sub(format.marker.len()) <= segment.start && segment.start <= format.span.end {
                segment.start = format.span.end.min(segment.end);
            }
        }
        let label = &source[segment.clone()];
        if label.is_empty() { return; }
        let prefix = formats.iter().filter(|format| format.span.start < segment.start && segment.start < format.span.end);
        let postfix = formats.iter().rev().filter(|format| format.span.start < segment.end && segment.end < format.span.end);
        if prefix.clone().next().is_none() && postfix.clone().next().is_none() {
            projected.text.push('[');
            projected.copy(segment);
            projected.text.push_str(suffix);
            return;
        }
        let trimmed_start = label.trim_start();
        let trimmed = trimmed_start.trim_end();
        if trimmed.is_empty() {
            projected.copy(segment);
            return;
        }
        let trimmed_start = segment.start + label.len() - trimmed_start.len();
        let trimmed_end = trimmed_start + trimmed.len();
        projected.copy(segment.start..trimmed_start);
        projected.text.push('[');
        for format in prefix { projected.text.push_str(format.marker); }
        projected.copy(trimmed_start..trimmed_end);
        for format in postfix { projected.text.push_str(format.marker); }
        projected.text.push_str(suffix);
        projected.copy(trimmed_end..segment.end);
    }
}

#[cfg(test)]
fn project_note_preview(source: &str, slug: &str, images_as_links: bool) -> String {
    project_note_preview_with_source_map(source, slug, images_as_links).0
}

pub(super) fn project_note_preview_with_tasks(
    source: &str, slug: &str, images_as_links: bool, task_lists: bool,
) -> (String, PreviewSourceMap) {
    let (text, map) = project_note_preview_with_source_map(source, slug, images_as_links);
    if !task_lists { return (text, map); }
    promote_missed_task_rows(source, text, map, images_as_links)
}

#[cfg(test)]
pub(super) fn project_rich_note_preview(
    source: &str, slug: &str, images_as_links: bool, task_lists: bool, callouts: bool,
) -> (String, PreviewSourceMap) {
    project_rich_note_preview_with_todos(source, slug, images_as_links, task_lists, callouts, &HashMap::new(), &[])
}

pub(super) fn project_rich_note_preview_with_todos(
    source: &str, slug: &str, images_as_links: bool, task_lists: bool, callouts: bool,
    todo_labels: &HashMap<String, String>,
    literal_headings: &[MarkdownSection],
) -> (String, PreviewSourceMap) {
    let (text, map) = project_note_preview_with_tasks(source, slug, images_as_links, task_lists);
    let (text, map) = if task_lists {
        project_literal_task_labels(source, text, map)
    } else {
        (text, map)
    };
    let (text, map) = project_literal_section_headings(source, text, map, literal_headings);
    let (text, map) = if callouts {
        project_note_preview_with_callouts(source, text, map)
    } else {
        (text, map)
    };
    project_preview_todos(source, text, map, todo_labels)
}

fn heading_title_spans(source: &str, section: &MarkdownSection) -> Option<Vec<Range<usize>>> {
    let heading = &section.heading;
    let written = source.get(heading.byte_range.clone())?;
    let first_line = written.lines().next()?;
    let first = first_line.trim_start();
    let level = usize::from(heading.level);
    let prefix = first.bytes().take_while(|&byte| byte == b'#').count();
    if prefix == level && first[prefix..].starts_with([' ', '\t']) {
        let raw_title = &first[prefix..];
        let title = raw_title.trim_start();
        if !title.starts_with(&heading.title) {
            return None;
        }
        let start = heading.byte_range.start + first_line.len() - first.len()
            + prefix + raw_title.len() - title.len();
        return Some(vec![start..start + heading.title.len()]);
    }
    let mut rows: Vec<_> = written.split_inclusive('\n').scan(heading.byte_range.start, |offset, row| {
        let trimmed = row.trim();
        let start = *offset + row.len() - row.trim_start().len();
        *offset += row.len();
        Some((trimmed, start..start + trimmed.len()))
    }).collect();
    rows.pop()?;
    if rows.iter().map(|(title, _)| *title).collect::<Vec<_>>().join(" ") != heading.title {
        return None;
    }
    Some(rows.into_iter().map(|(_, span)| span).collect())
}

fn project_literal_task_labels(
    source: &str, text: String, mut map: PreviewSourceMap,
) -> (String, PreviewSourceMap) {
    let capped = &source[..map.capped_source_len];
    let tasks = parse_task_items(capped);
    if !tasks.iter().any(|task| task.text.bytes().any(|byte| byte.is_ascii_punctuation())) {
        return (text, map);
    }
    let mut markers = HashSet::new();
    let mut reserved_links = HashSet::new();
    for (event, span) in Parser::new_ext(&text, Options::ENABLE_TASKLISTS).into_offset_iter() {
        match event {
            Event::TaskListMarker(_) => { markers.insert(span); }
            Event::Start(Tag::Link { dest_url, .. }) if dest_url.starts_with(TASK_WIKI_PREFIX) => {
                reserved_links.insert(dest_url.into_string());
            }
            _ => {}
        }
    }
    let mut projected = PreviewProjection {
        source: &text, text: String::new(), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut literal_copies = Vec::new();
    let mut cursor = 0;
    let mut next_wiki = 0;
    let mut expansion_budget = 128 * 1024;
    for task in tasks {
        if (task.line_byte_range.end == capped.len() && capped.len() < source.len())
            || !task.text.bytes().any(|byte| byte.is_ascii_punctuation())
        { continue; }
        let Some(marker) = map.project(task.marker_byte_range.clone()) else { continue; };
        if !markers.contains(&marker) { continue; }
        let Some(label) = task_label_source_range(source, &task) else { continue; };
        let Some(whole) = map.project_section_range(source, label.clone()) else { continue; };
        if whole.start < cursor || label.len() > expansion_budget { continue; }

        projected.copy(cursor..whole.start);
        let output = projected.text.len();
        for part in inline_task_label(&source[label.clone()]) {
            let source_span = label.start + part.source.start..label.start + part.source.end;
            let visible = label.start + part.visible.start..label.start + part.visible.end;
            match part.kind {
                TaskLabelKind::Text => {
                    emit_literal_label(source, visible, &mut projected.text, &mut literal_copies);
                }
                TaskLabelKind::Todo(_) => {
                    PreviewSourceMap::push_copied(&mut literal_copies, visible.clone(), projected.text.len());
                    projected.text.push_str(&source[visible.clone()]);
                    map.literal_todo_labels.insert(visible);
                }
                TaskLabelKind::Wiki(target) if !visible.is_empty() => {
                    let href = loop {
                        let href = format!("{TASK_WIKI_PREFIX}{next_wiki}");
                        next_wiki += 1;
                        if !reserved_links.contains(&href) { break href; }
                    };
                    projected.text.push('[');
                    emit_literal_label(source, visible, &mut projected.text, &mut literal_copies);
                    let _ = write!(projected.text, "]({href})");
                    map.task_wiki_targets.insert(href, target.to_owned());
                }
                TaskLabelKind::Web(target) => {
                    if let Ok(url) = url::Url::parse(target) {
                        projected.text.push('[');
                        emit_literal_label(source, visible, &mut projected.text, &mut literal_copies);
                        let _ = write!(projected.text, "](<{url}>)");
                    } else {
                        emit_literal_label(source, source_span, &mut projected.text, &mut literal_copies);
                    }
                }
                TaskLabelKind::Wiki(_) => {}
            }
        }
        expansion_budget = expansion_budget.saturating_sub(
            (projected.text.len() - output).saturating_sub(whole.len()),
        );
        cursor = whole.end;
        projected.record_rewrite(whole, output);
    }
    if projected.rewrites.is_empty() { return (text, map); }
    projected.copy(cursor..text.len());
    rebase_with_literal_labels(&mut map, projected.copied, literal_copies);
    map.task_label_rewrites = projected.rewrites;
    (projected.text, map)
}

fn project_literal_section_headings(
    source: &str,
    text: String,
    mut map: PreviewSourceMap,
    sections: &[MarkdownSection],
) -> (String, PreviewSourceMap) {
    let mut projected = PreviewProjection {
        source: &text, text: String::new(), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut title_copies = Vec::new();
    let mut cursor = 0;
    let mut escape_budget = 128 * 1024;
    for section in sections {
        let heading = &section.heading;
        if heading.byte_range.end > map.capped_source_len { break; }
        let escapes = heading.title.bytes().filter(u8::is_ascii_punctuation).count();
        if escapes == 0 || escapes > escape_budget { continue; }
        let Some(whole) = map.project_section_range(source, heading.byte_range.clone()) else { continue; };
        let Some(title_spans) = heading_title_spans(source, section) else { continue; };
        if whole.start < cursor { continue; }

        escape_budget -= escapes;
        projected.copy(cursor..whole.start);
        let start = projected.text.len();
        projected.text.extend(std::iter::repeat_n('#', usize::from(heading.level)));
        projected.text.push(' ');
        for (index, title) in title_spans.into_iter().enumerate() {
            if index > 0 { projected.text.push(' '); }
            emit_literal_label(source, title, &mut projected.text, &mut title_copies);
        }
        let written = &source[heading.byte_range.clone()];
        projected.text.push_str(if written.ends_with("\r\n") { "\r\n" }
            else if written.ends_with('\n') { "\n" } else { "" });
        cursor = whole.end;
        projected.record_rewrite(whole, start);
    }
    if projected.rewrites.is_empty() { return (text, map); }
    projected.copy(cursor..text.len());
    rebase_with_literal_labels(&mut map, projected.copied, title_copies);
    map.heading_rewrites = projected.rewrites;
    (projected.text, map)
}

fn project_note_preview_with_callouts(
    source: &str, text: String, mut map: PreviewSourceMap,
) -> (String, PreviewSourceMap) {
    let capped = preview_source(source);
    let canonical = parse_callouts(capped);
    if canonical.is_empty() { return (text, map); }
    // Refuse an opener that the Markdown parser owns as code, HTML or an
    // inner quote inside another container. Splitting it would affect that
    // container even when the eventual root-quote lookup failed.
    let mut depth = 0usize;
    let mut root_is_quote = false;
    let mut quoted_paragraphs = Vec::new();
    for (event, span) in Parser::new_ext(&text, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    root_is_quote = matches!(tag, Tag::BlockQuote(_));
                } else if depth == 1 && root_is_quote && matches!(tag, Tag::Paragraph) {
                    quoted_paragraphs.push(span);
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    let mut projected = PreviewProjection {
        source: &text, text: String::with_capacity(text.len()), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut cursor = 0;
    let mut cards = Vec::new();
    let mut title_copies = Vec::new();
    for card in canonical {
        if card.byte_range.end == capped.len() && capped.len() < source.len() { continue; }
        let authored = &source[card.byte_range.clone()];
        let header_end = card.byte_range.start + authored.find('\n').map_or(authored.len(), |end| end + 1);
        let Some(whole) = map.project_section_range(source, card.byte_range.clone()) else { continue; };
        let Some(header) = map.project_section_range(source, card.byte_range.start..header_end) else { continue; };
        if whole.start != header.start || header.end > whole.end || whole.start < cursor { continue; }
        let line = &text[whole.start..header.end];
        let Some(body) = line.trim_start_matches(' ').strip_prefix('>') else { continue; };
        let body = body.strip_prefix(' ').unwrap_or(body);
        if !body.starts_with("[!") { continue; }
        let marker = whole.start + line.len() - body.len();
        let owner = quoted_paragraphs.partition_point(|range| range.end <= marker);
        if !quoted_paragraphs.get(owner).is_some_and(|range| range.contains(&marker)) { continue; }
        let newline = if source[card.byte_range.start..header_end].ends_with("\r\n") { "\r\n" } else { "\n" };
        projected.copy(cursor..whole.start);
        let header_output = projected.text.len();
        pad_task_boundary(&mut projected.text, newline);
        let quote_start = projected.text.len();
        projected.text.push_str("> ");
        projected.text.push_str(&card.kind.to_ascii_uppercase());
        if !card.title_byte_range.is_empty() {
            projected.text.push(' ');
            emit_literal_label(
                source, card.title_byte_range.clone(), &mut projected.text, &mut title_copies,
            );
        }
        if authored.contains('\n') {
            projected.text.push_str(newline);
            if header.end < whole.end {
                projected.text.push('>');
                projected.text.push_str(newline);
            }
        }
        projected.record_rewrite(header.clone(), header_output);
        projected.copy(header.end..whole.end);
        let quote_end = projected.text.len();
        let quote_span_end = projected.text[..quote_end].trim_end_matches(['\r', '\n']).len();
        if whole.end < text.len() {
            // The suffix belongs to the quote boundary, so ranges for the
            // following block start after the generated separator.
            pad_task_boundary(&mut projected.text, newline);
            if let Some(rewrite) = projected.rewrites.last_mut().filter(|rewrite| rewrite.source.end == whole.end) {
                rewrite.output.end = projected.text.len();
            } else {
                projected.rewrites.push(PreviewRewrite { source: whole.end..whole.end, output: quote_end..projected.text.len() });
            }
        }
        cards.push(PreviewCallout {
            quote: quote_start..quote_span_end,
            source: card.byte_range,
            kind_source: card.kind_byte_range,
            title_source: card.title_byte_range,
        });
        cursor = whole.end;
    }
    if cards.is_empty() { return (text, map); }
    projected.copy(cursor..text.len());
    rebase_with_literal_labels(&mut map, projected.copied, title_copies);
    map.callouts = cards.into();
    map.callout_rewrites = projected.rewrites;
    (projected.text, map)
}

fn project_preview_todos(
    original: &str, text: String, mut map: PreviewSourceMap, labels: &HashMap<String, String>,
) -> (String, PreviewSourceMap) {
    if !text.contains("@todo:") { return (text, map); }
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut blocked = Vec::new();
    let mut existing = HashSet::new();
    for (event, span) in Parser::new_ext(&text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                if dest_url.starts_with(TODO_LINK_PREFIX) {
                    existing.insert(dest_url.to_string());
                }
                blocked.push(span);
            }
            Event::Start(Tag::Image { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock)
                | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_) => blocked.push(span),
            _ => {}
        }
    }
    blocked.sort_by_key(|span| span.start);
    let mut blocked = blocked.into_iter().peekable();
    let mut candidates = Vec::new();
    let mut next_key = 0;
    for token in TODO_TOKEN.captures_iter(&text) {
        let (Some(token), Some(id)) = (token.get(0), token.get(1)) else { continue; };
        let whole = token.range();
        while blocked.peek().is_some_and(|span| span.end <= whole.start) { blocked.next(); }
        if blocked.peek().is_some_and(|span| span.start < whole.end) { continue; }
        let Some(authored) = map.copied_source_range(whole.clone()) else { continue; };
        if authored.end == map.capped_source_len && original.as_bytes().get(authored.end)
            .is_some_and(|next| next.is_ascii_alphanumeric() || matches!(*next, b'_' | b'-'))
        { continue; }
        let href = loop {
            let href = format!("{TODO_LINK_PREFIX}{next_key}");
            next_key += 1;
            if !existing.contains(&href) { break href; }
        };
        let literal = map.literal_todo_labels.contains(&authored);
        candidates.push(PreviewTodoCandidate { token: whole, id: id.range(), authored, href, literal });
    }
    if candidates.is_empty() { return (text, map); }
    let (mut projected, mut occurrences) = emit_preview_todos(&text, &candidates, labels);
    let valid = checked_preview_todos(&projected.text, &occurrences, options);
    if valid.len() != candidates.len() {
        // Emit again in one pass so rejected syntax takes the normal copied
        // source path. Recheck its neighbors before publishing the revised map.
        candidates.retain(|candidate| valid.contains(&candidate.href));
        if candidates.is_empty() { return (text, map); }
        (projected, occurrences) = emit_preview_todos(&text, &candidates, labels);
        if checked_preview_todos(&projected.text, &occurrences, options).len() != candidates.len() {
            return (text, map);
        }
    }
    map.todo_occurrences = occurrences;
    let earlier = std::mem::take(&mut map.copied);
    let mut first = 0;
    for (copied, output) in projected.copied {
        rebase_copied_range(&earlier, &mut first, copied, output, &mut map.copied);
    }
    for card in Arc::make_mut(&mut map.callouts) {
        if let (Some(start), Some(end)) = (
            project_rewrite_boundary(&projected.rewrites, card.quote.start),
            project_rewrite_boundary(&projected.rewrites, card.quote.end),
        ) {
            card.quote = start..end;
        }
    }
    map.todo_rewrites = projected.rewrites;
    (projected.text, map)
}

struct PreviewTodoCandidate {
    token: Range<usize>,
    id: Range<usize>,
    authored: Range<usize>,
    href: String,
    literal: bool,
}

fn emit_preview_todos<'a>(
    text: &'a str,
    candidates: &[PreviewTodoCandidate],
    labels: &HashMap<String, String>,
) -> (PreviewProjection<'a>, HashMap<String, PreviewTodoOccurrence>) {
    let mut projected = PreviewProjection {
        source: text, text: String::with_capacity(text.len()), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut occurrences = HashMap::with_capacity(candidates.len());
    let mut cursor = 0;
    let mut label_budget = 128 * 1024usize;
    for candidate in candidates {
        projected.copy(cursor..candidate.token.start);
        let start = projected.text.len();
        projected.text.push('[');
        let id = &text[candidate.id.clone()];
        let label = labels.get(id).map(String::as_str).filter(|label| {
            if *label == id { return true; }
            // An escaped ASCII byte can double in size. Limit the total
            // expansion caused by watched labels, including repeated IDs.
            let cost = label.len().saturating_mul(2).saturating_sub(id.len());
            if cost > label_budget { return false; }
            label_budget -= cost;
            true
        }).unwrap_or(id);
        if candidate.literal {
            for (offset, character) in text[candidate.token.clone()].char_indices() {
                if character.is_ascii_punctuation() { projected.text.push('\\'); }
                let offset = candidate.token.start + offset;
                projected.copy(offset..offset + character.len_utf8());
            }
        } else if label == id && !id.contains('_') {
            projected.copy(candidate.id.clone());
        } else {
            for character in label.chars() {
                if character.is_ascii_punctuation() {
                    projected.text.push('\\');
                }
                projected.text.push(if matches!(character, '\n' | '\r' | '\t') { ' ' } else { character });
            }
        }
        let href = &candidate.href;
        let _ = write!(projected.text, "]({href})");
        projected.record_rewrite(candidate.token.clone(), start);
        occurrences.insert(href.clone(), PreviewTodoOccurrence {
            id: id.to_owned(), authored: candidate.authored.clone(), projected: start..projected.text.len(),
        });
        cursor = candidate.token.end;
    }
    projected.copy(cursor..text.len());
    (projected, occurrences)
}

fn checked_preview_todos(
    text: &str, occurrences: &HashMap<String, PreviewTodoOccurrence>, options: Options,
) -> HashSet<String> {
    let mut valid = HashSet::new();
    let mut invalid = HashSet::new();
    for (event, span) in Parser::new_ext(text, options).into_offset_iter() {
        let dest_url = match event {
            Event::Start(Tag::Link { dest_url, .. }) => dest_url,
            Event::Start(Tag::Image { dest_url, .. }) => {
                if occurrences.contains_key(dest_url.as_ref()) {
                    invalid.insert(dest_url.to_string());
                }
                continue;
            }
            _ => continue,
        };
        if let Some(occurrence) = occurrences.get(dest_url.as_ref())
            && (span != occurrence.projected || !valid.insert(dest_url.to_string()))
        {
            invalid.insert(dest_url.to_string());
        }
    }
    valid.retain(|href| !invalid.contains(href));
    valid
}

pub(super) fn project_note_preview_with_source_map(source: &str, slug: &str, images_as_links: bool) -> (String, PreviewSourceMap) {
    let source = preview_source(source);
    let mut map = PreviewSourceMap { capped_source_len: source.len(), ..PreviewSourceMap::default() };
    if !images_as_links {
        let text = project_wiki_links_with_rewrites(source, slug,
            |source, output| PreviewSourceMap::push_copied(&mut map.copied, source, output),
            |source, output| map.wiki_rewrites.push(PreviewRewrite { source, output }));
        return (text, map);
    }
    let mut projected = PreviewProjection {
        source, text: String::with_capacity(source.len()), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut cursor = 0;
    let mut enclosing: Option<EnclosingPreviewLink<'_>> = None;
    let mut image_depth = 0usize;
    for (event, span) in Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        if matches!(event, Event::End(TagEnd::Image)) {
            image_depth -= 1;
            continue;
        }
        if matches!(event, Event::Start(Tag::Image { .. })) {
            image_depth += 1;
            if image_depth > 1 { continue; }
        } else if image_depth > 0 {
            continue;
        }
        if matches!(event, Event::End(TagEnd::Link)) {
            if let Some(link) = enclosing.take() {
                link.project(source, &mut projected, &mut cursor);
            }
            continue;
        }
        if let Event::Start(Tag::Link { link_type, ref id, .. }) = event
            && enclosing.is_none() && span.start >= cursor
        {
            enclosing = Some(EnclosingPreviewLink {
                label_end: span.start + 1,
                span,
                images: Vec::new(),
                formats: Vec::new(),
                implicit_reference: matches!(link_type, LinkType::Collapsed | LinkType::Shortcut)
                    .then(|| id.clone()),
            });
            continue;
        }
        let image = matches!(event, Event::Start(Tag::Image { .. }))
            .then(|| PreviewImageLink::new(source, span.clone())).flatten();
        if let Some(link) = &mut enclosing {
            link.label_end = link.label_end.max(span.end);
            if let Some(format) = LinkLabelFormat::new(&event, source, span) {
                link.formats.push(format);
            }
            if let Some(image) = image
                && link.images.last().is_none_or(|previous| previous.span.end <= image.span.start)
            {
                link.images.push(image);
            }
        } else if let Some(image) = image && image.span.start >= cursor {
            projected.copy(cursor..image.span.start);
            let span = image.span.clone();
            let output_start = projected.text.len();
            cursor = image.span.end;
            image.push_to(&mut projected);
            projected.record_rewrite(span, output_start);
        }
    }
    projected.copy(cursor..source.len());
    let mut first = 0;
    let text = project_wiki_links_with_rewrites(&projected.text, slug, |copied, output| {
        rebase_copied_range(&projected.copied, &mut first, copied, output, &mut map.copied);
    }, |source, output| map.wiki_rewrites.push(PreviewRewrite { source, output }));
    map.image_rewrites = projected.rewrites;
    (text, map)
}

fn promote_missed_task_rows(
    original: &str, text: String, mut map: PreviewSourceMap, images_as_links: bool,
) -> (String, PreviewSourceMap) {
    let capped = preview_source(original);
    let whole_lines = if capped.len() < original.len() && !capped.ends_with('\n') {
        capped.rfind('\n').map_or("", |end| &capped[..end + 1])
    } else { capped };
    let tasks = parse_task_items(whole_lines);
    if tasks.is_empty() { return (text, map); }

    let indented_code: Vec<_> = Parser::new_ext(capped, Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES)
        .into_offset_iter()
        .filter_map(|(event, span)| matches!(event, Event::Start(Tag::CodeBlock(CodeBlockKind::Indented))).then_some(span))
        .collect();

    // Work backward so an indented next row is safe only if it will also be
    // promoted. Otherwise the list could absorb that paragraph or code.
    let mut promotions: Vec<(Range<usize>, usize)> = Vec::new();
    for task in tasks.into_iter().rev() {
        if task.line_byte_range.end > map.capped_source_len { continue; }
        let owner = indented_code.partition_point(|span| span.end <= task.marker_byte_range.start);
        if !indented_code.get(owner).is_some_and(|span| {
            span.start <= task.marker_byte_range.start && task.marker_byte_range.end <= span.end
        }) { continue; }
        let Some(marker) = map.project(task.marker_byte_range.clone()) else { continue; };
        let Some(line) = map.project_section_range(original, task.line_byte_range.clone()) else { continue; };
        let Some(bullet) = marker.start.checked_sub(2) else { continue; };
        if bullet < line.start || marker.end > line.end
            || !text.get(line.start..bullet).is_some_and(|indent| indent.bytes().all(|byte| byte == b' '))
            || text.get(bullet..marker.start) != Some(if task.bullet_marker == "-" { "- " } else { "* " })
        { continue; }
        // The image pass has already executed. A raw image opener in this
        // row might become a direct image only after the row is promoted.
        if images_as_links && text[bullet..line.end].contains("![") { continue; }
        let next = text[line.end..].split_inclusive('\n').scan(line.end, |offset, row| {
            let start = *offset;
            *offset += row.len();
            Some((start, row))
        }).find(|(_, row)| !row.trim().is_empty());
        if let Some((start, row)) = next
            && (row.starts_with("  ") || row.starts_with('\t') || row.starts_with(" \t"))
            && !promotions.last().is_some_and(|(line, _)| line.start == start)
        { continue; }
        promotions.push((line, bullet));
    }
    if promotions.is_empty() { return (text, map); }

    let mut projected = PreviewProjection {
        source: &text, text: String::with_capacity(text.len()), copied: Vec::new(), rewrites: Vec::new(),
    };
    let mut cursor = 0;
    for (line, bullet) in promotions.into_iter().rev() {
        projected.copy(cursor..line.start);
        let begin = projected.text.len();
        let newline = if text[line.clone()].ends_with("\r\n") { "\r\n" } else { "\n" };
        pad_task_boundary(&mut projected.text, newline);
        projected.copy(bullet..line.end);
        if line.end < text.len() { pad_task_boundary(&mut projected.text, newline); }
        cursor = line.end;
        // Separator ownership belongs to the complete task line. A heading or
        // a neighboring range ending before it excludes the generated prefix.
        projected.record_rewrite(line, begin);
    }
    projected.copy(cursor..text.len());

    let earlier = std::mem::take(&mut map.copied);
    let mut first = 0;
    for (copied, output) in projected.copied {
        rebase_copied_range(&earlier, &mut first, copied, output, &mut map.copied);
    }
    map.task_rewrites = projected.rewrites;
    (projected.text, map)
}

fn pad_task_boundary(text: &mut String, newline: &str) {
    if text.is_empty() { return; }
    if !text.ends_with('\n') { text.push_str(newline); }
    let line_end = text.len() - if text.ends_with("\r\n") { 2 } else { 1 };
    if !text[..line_end].ends_with('\n') { text.push_str(newline); }
}

pub(super) fn image_preview_link_range(destination: &str) -> Option<Range<usize>> {
    let (start, end) = destination.strip_prefix(IMAGE_LINK_PREFIX)?.split_once('/')?;
    let (start, end) = (start.parse().ok()?, end.parse().ok()?);
    (start < end).then_some(start..end)
}

fn wheel_image_width(rendered: Pixels, delta: Pixels) -> Option<f32> {
    let rendered = f32::from(rendered);
    let delta = f32::from(delta);
    (rendered.is_finite() && rendered > 0.0 && delta.is_finite() && delta != 0.0)
        .then(|| (rendered + delta).clamp(MIN_IMAGE_WIDTH, MAX_IMAGE_WIDTH).round())
}

fn bounded_image_width(width: f32) -> f32 {
    if width.is_nan() {
        MIN_IMAGE_WIDTH
    } else {
        width.clamp(MIN_IMAGE_WIDTH, MAX_IMAGE_WIDTH).round()
    }
}

fn edited_image_width(text: &str) -> Option<f32> {
    let width = text.trim().parse::<f32>().ok()?;
    (!width.is_nan()).then(|| bounded_image_width(width))
}

struct ImageWidthDrag(super::number_drag::NumberDrag);

impl ImageWidthDrag {
    fn new(position: Point<Pixels>, width: f32) -> Self {
        use super::number_drag::{NumberDrag, Precision};
        Self(NumberDrag::new(
            position, f64::from(bounded_image_width(width)), 1., Precision::Auto,
            f64::from(MIN_IMAGE_WIDTH)..=f64::from(MAX_IMAGE_WIDTH),
        ))
    }

    fn update(&mut self, position: Point<Pixels>, pointer_inside: bool, slow: bool, scale_factor: f32) -> Option<f32> {
        self.0.update(position, pointer_inside, slow, scale_factor).map(|width| width as f32)
    }

    fn is_click(&self, position: Point<Pixels>, pointer_inside: bool) -> bool {
        self.0.is_click(position, pointer_inside)
    }
}

pub(super) fn preview_image_width(target: &str) -> Option<Pixels> {
    split_note_image_target(target)
        .1
        .filter(|width| width.is_finite() && *width > 0.0)
        .map(px)
}

struct ImageSizeTarget {
    source: SharedString,
    range: Range<usize>,
    prefix: String,
    path: String,
    width: Option<f32>,
}

impl ImageSizeTarget {
    fn at_projection(source: SharedString, map: &PreviewSourceMap, projected: Range<usize>) -> Option<Self> {
        let range = map.copied_source_range(projected)?;
        Self::at_source(source, range)
    }

    fn at_source(source: SharedString, range: Range<usize>) -> Option<Self> {
        let (alt, target) = image_markup(&source, range.clone())?;
        let (path, width) = split_note_image_target(target);
        if path.is_empty() {
            return None;
        }
        let prefix = format!("![{alt}]({path}");
        let path = path.to_owned();
        Some(Self { source, range, prefix, path, width })
    }

    fn edit(&self, width: Option<f32>) -> Option<PreparedMarkdownEdit> {
        let replacement = match width {
            Some(width) => format!("{}|{width:.0})", self.prefix),
            None => format!("{})", self.prefix),
        };
        PreparedMarkdownEdit::prepare(&self.source, self.range.clone(), replacement).ok()
    }

    fn accept(&mut self, source: SharedString, replacement_len: usize, width: Option<f32>) {
        self.source = source;
        self.range.end = self.range.start + replacement_len;
        self.width = width;
    }
}

pub(super) fn preview_image_source(target: &str, assets: &Path) -> gpui_kit::ImageSource {
    let parsed = parse_note_image_target(target, assets);
    let authored_path = Path::new(&parsed.rel);
    // Markdown destinations must enter GPUI as paths, never as URI resources.
    // Exclude Windows device and network paths from implicit document loads.
    let local = !parsed.rel.is_empty()
        && !parsed.rel.chars().any(char::is_control)
        && authored_path.components().all(|component| match component {
            Component::Prefix(prefix) => matches!(prefix.kind(), Prefix::Disk(_)),
            Component::Normal(part) => !part.to_string_lossy().contains(':'),
            _ => true,
        });
    if local {
        parsed.full.into()
    } else {
        gpui_kit::ImageSource::Custom(Arc::new(|_, _| None))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ImageSizeTarget, ImageWidthDrag, edited_image_width, image_preview_link_range,
        preview_image_source, preview_image_width, project_note_preview, project_note_preview_with_tasks,
        project_note_preview_with_source_map, project_rich_note_preview,
        project_rich_note_preview_with_todos, wheel_image_width,
    };
    use gpui_kit::{ImageSource, Resource, point, px};

    #[test]
    fn rich_task_empty_wiki_target_keeps_visible_alias() {
        let source = "- [ ] [[|Café]] [[peer|]] [[peer|Café]]";
        let (preview, map) = project_rich_note_preview(source, "note", false, true, true);
        let plain: String = pulldown_cmark::Parser::new_ext(
            &preview, pulldown_cmark::Options::ENABLE_TASKLISTS,
        ).filter_map(|event| match event {
            pulldown_cmark::Event::Text(text) => Some(text.to_string()),
            _ => None,
        }).collect();
        assert!(plain.contains("Café  Café"), "{preview}");
        assert_eq!(map.task_wiki_target("note-task-wiki://preview/0"), Some(""));
        assert_eq!(map.task_wiki_target("note-task-wiki://preview/1"), Some("peer"));
        let first = source.find("Café").unwrap();
        let last = source.rfind("Café").unwrap();
        let first_visible = map.project(first..first + "Café".len()).unwrap();
        let last_visible = map.project(last..last + "Café".len()).unwrap();
        assert_ne!(first_visible, last_visible);
        assert_eq!(&preview[first_visible], "Café");
        assert_eq!(&preview[last_visible], "Café");
    }

    #[test]
    fn rich_task_label_keeps_literal_markup_and_exact_link_actions() {
        let source = concat!(
            "- [ ] **plain** [[peer|Café]] [example](https://example.invalid) @todo:item_1\n\n",
            "[authored](note-task-wiki://preview/0) and ordinary @todo:item_1\n",
        );
        let labels = std::collections::HashMap::from([("item_1".into(), "Task title".into())]);
        let (preview, map) = project_rich_note_preview_with_todos(
            source, "note", false, true, true, &labels, &[],
        );
        let plain: String = pulldown_cmark::Parser::new_ext(
            &preview, pulldown_cmark::Options::ENABLE_TASKLISTS,
        ).filter_map(|event| match event {
            pulldown_cmark::Event::Text(text) => Some(text.to_string()),
            _ => None,
        }).collect();
        assert!(plain.contains("**plain** Café example @todo:item_1"), "{preview}");
        assert!(plain.contains("ordinary Task title"));
        assert_eq!(map.task_wiki_target("note-task-wiki://preview/0"), None);
        assert_eq!(map.task_wiki_target("note-task-wiki://preview/1"), Some("peer"));
        assert_eq!(map.todo_occurrences.len(), 2);
        let token = source.find("@todo:item_1").unwrap();
        assert!(map.project(token..token + "@todo:item_1".len()).is_some());
    }

    #[test]
    fn literal_fold_headings_keep_authored_find_ranges_and_leave_body_links_live() {
        let source = concat!(
            "## **Café** [[peer|Label]] @todo:anchor\r\n\r\n",
            "Body @todo:anchor\r\n\r\n",
            "A `setext`\r\n",
            "second & more\r\n",
            "---\r\n\r\n",
            "> [!NOTE] Example\r\n",
            "> Body\r\n",
        );
        let sections = multi_launcher::notes_markdown::sections::analyze_sections(source);
        let labels = std::collections::HashMap::from([("anchor".into(), "Live task".into())]);
        let (preview, map) = project_rich_note_preview_with_todos(
            source, "note", false, true, true, &labels, &sections,
        );
        let titles: String = pulldown_cmark::Parser::new(&preview)
            .filter_map(|event| match event {
                pulldown_cmark::Event::Text(text) => Some(text.to_string()),
                _ => None,
            })
            .collect();
        assert!(titles.contains("**Café** [[peer|Label]] @todo:anchor"));
        assert!(titles.contains("A `setext` second & more"));
        assert_eq!(map.todo_occurrences.len(), 1);
        assert_eq!(map.callouts.len(), 1);

        let begin = source.find("Café").unwrap();
        let café = map.project(begin..begin + "Café".len()).unwrap();
        assert_eq!(&preview[café], "Café");
        for section in sections {
            let projected = map.project_section_range(source, section.heading.byte_range).unwrap();
            assert!(preview[projected].starts_with('#'));
        }
    }

    #[test]
    fn rich_preview_todo_occurrences_preserve_literals_punctuation_and_authored_find() {
        let source = "前 @todo:build, @todo:build! @todo:missing.valid \u{1F331}";
        let label = "*儲存* [display](https://example.test) & ready";
        let labels = [("build".to_owned(), label.to_owned())].into_iter().collect();
        let (preview, map) = project_rich_note_preview_with_todos(source, "note", false, true, true, &labels, &[]);
        let occurrences: Vec<_> = (0..3)
            .map(|index| map.todo_occurrence(&format!("note-todo://preview/{index}")).unwrap())
            .collect();
        assert_eq!(occurrences.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["build", "build", "missing"]);
        assert_eq!(&source[occurrences[0].authored.clone()], "@todo:build");
        assert_ne!(occurrences[0].authored, occurrences[1].authored);
        assert!(preview.contains("), [") && preview.contains(")! [") && preview.contains(").valid"));
        let plain = pulldown_cmark::Parser::new(&preview).filter_map(|event| match event {
            pulldown_cmark::Event::Text(text) => Some(text.to_string()),
            pulldown_cmark::Event::Start(pulldown_cmark::Tag::Emphasis) => panic!("Todo text became Markdown"),
            _ => None,
        }).collect::<String>();
        assert!(plain.contains(label));
        assert_eq!(map.project(occurrences[0].authored.clone()), None);
        let missing = occurrences[2].authored.clone();
        let part = missing.start + "@todo:".len()..missing.end;
        assert_eq!(&preview[map.project(part).unwrap()], "missing");
        assert_eq!(map.project_section_range(source, 0..source.len()), Some(0..preview.len()));
    }

    #[test]
    fn rich_preview_todo_routes_never_admit_an_authored_link_or_reuse_an_occurrence() {
        let source = "[forged](note-todo://preview/0) [old](todo://build) `@todo:code` @todo:build";
        let (preview, map) = project_rich_note_preview(source, "note", false, true, true);
        assert!(preview.contains("`@todo:code`"));
        assert!(map.todo_occurrence("note-todo://preview/0").is_none());
        assert!(map.todo_occurrence("todo://build").is_none());
        let live = map.todo_occurrence("note-todo://preview/1").unwrap();
        let changed = format!("changed {source}");
        let (_, revised) = project_rich_note_preview(&changed, "note", false, true, true);
        assert_ne!(revised.todo_occurrence("note-todo://preview/1"), Some(live));
        assert_eq!(&source[live.authored.clone()], "@todo:build");
    }

    #[test]
    fn rich_preview_todo_rebases_callout_and_excludes_a_capped_partial_id() {
        let source = "> [!NOTE] Header\n> Open @todo:build\n\nAfter";
        let (preview, map) = project_rich_note_preview(source, "note", false, true, true);
        assert!(preview[map.callouts[0].quote.clone()].contains("[build](note-todo://preview/0)"));
        let after = source.find("After").unwrap();
        assert_eq!(&preview[map.project(after..source.len()).unwrap()], "After");

        let prefix = "x".repeat(128 * 1024 - "@todo:b".len());
        let capped = format!("{prefix}@todo:build");
        let (_, map) = project_rich_note_preview(&capped, "note", false, true, true);
        assert!(map.todo_occurrence("note-todo://preview/0").is_none());
    }

    #[test]
    fn rich_preview_todo_keeps_rejected_syntax_and_its_find_mapping() {
        let source = r"\@todo:build, !@todo:build; @todo:build.";
        let labels = [("build".to_owned(), "Compile".to_owned())].into_iter().collect();
        let (preview, map) = project_rich_note_preview_with_todos(source, "note", false, true, true, &labels, &[]);
        assert_eq!(preview, r"\@todo:build, !@todo:build; [Compile](note-todo://preview/2).");
        let prefix_end = source.rfind('@').unwrap();
        assert_eq!(&preview[map.project(0..prefix_end).unwrap()], &source[..prefix_end]);
        assert!(map.todo_occurrence("note-todo://preview/0").is_none());
        assert!(map.todo_occurrence("note-todo://preview/1").is_none());
        assert_eq!(map.todo_occurrence("note-todo://preview/2").unwrap().authored.start, prefix_end);
    }

    #[test]
    fn rich_preview_todo_bounds_repeated_watched_label_expansion() {
        let source = "@todo:build ".repeat(30);
        let label = "*".repeat(32 * 1024);
        let labels = [("build".to_owned(), label)].into_iter().collect();
        let (preview, map) = project_rich_note_preview_with_todos(&source, "note", false, true, true, &labels, &[]);
        assert!(preview.len() < 130 * 1024);
        assert!(preview.contains("[\\*\\*"));
        assert!(preview.contains("[build](note-todo://preview/29)"));
        assert_eq!(map.todo_occurrence("note-todo://preview/29").unwrap().id, "build");
    }

    #[test]
    fn rich_callout_projection_isolates_the_card_and_preserves_body_provenance() {
        let source = "before\r\n  > [!CUSTOM] **題**\r\n> [[頁]] ![絵](a.png) [ref][id]\r\nafter\r\n\r\n[id]: https://example.test\r\n\r\n> [!TIP] Last";
        let (preview, map) = project_rich_note_preview(source, "current", true, true, true);
        assert_eq!(map.callouts.len(), 2);
        let card = &map.callouts[0];
        assert!(preview[card.quote.clone()].starts_with("> NOTE \\*\\*題\\*\\*\r\n>\r\n> [頁]"));
        assert!(preview[card.quote.clone()].ends_with("[ref][id]"));
        assert!(preview.starts_with("before\r\n\r\n> NOTE"));
        assert!(preview.contains("[ref][id]\r\n\r\nafter"));
        assert!(preview.contains("[id]: https://example.test"));
        assert_eq!(&preview[map.callouts[1].quote.clone()], "> TIP Last");
        for visible in ["頁", "絵", "after", "題"] {
            let start = source.find(visible).unwrap();
            assert_eq!(&preview[map.project(start..start + visible.len()).unwrap()], visible);
        }
        let disabled = project_rich_note_preview(source, "current", true, true, false);
        assert!(disabled.1.callouts.is_empty());
        assert!(disabled.0.contains("[!CUSTOM] **題**"));
    }

    #[test]
    fn rich_callout_projection_keeps_ordinary_quotes_and_html_ownership() {
        let source = "> ordinary\nlazy follow-up\n\n<div>\n> [!TIP] literal\n</div>\n\n> also ordinary\n";
        let (preview, map) = project_rich_note_preview(source, "current", false, false, true);
        assert_eq!(preview, source);
        assert!(map.callouts.is_empty());
    }

    #[test]
    fn rich_callout_projection_preserves_a_callout_lookalike_inside_quoted_code() {
        let quote = "> ```\n> [!TIP] example\n> body\n> ```\n";
        let source = format!("{quote}\n> [!NOTE] Actual");
        let (preview, map) = project_rich_note_preview(&source, "current", false, false, true);
        assert_eq!(preview, format!("{quote}\n> NOTE Actual"));
        assert_eq!(map.callouts.len(), 1);
    }

    #[test]
    fn find_projection_preserves_exact_repeated_unicode_after_wiki_and_image_rewrites() {
        let source = "[[検索]] ![検索!](assets/pic.png) [before ![検索](assets/other.png) 検索](https://example.test) 検索";
        let (text, map) = project_note_preview_with_source_map(source, "current", true);
        let original = source.match_indices("検索").map(|(start, word)| start..start + word.len());
        let mapped: Vec<_> = original.map(|range| map.project(range).unwrap()).collect();
        assert_eq!(mapped, text.match_indices("検索").map(|(start, word)| start..start + word.len()).collect::<Vec<_>>());
        let hidden = source.find("assets/pic.png").unwrap();
        assert_eq!(map.project(hidden..hidden + "assets/pic.png".len()), None);
        let alt = source.find("検索!").unwrap();
        let escaped = map.project(alt..alt + "検索!".len()).unwrap();
        assert_eq!(&text[escaped], "検索\\!");
    }

    #[test]
    fn find_projection_excludes_cap_tail_and_wiki_markup() {
        let source = format!("[[検索]]{}検索", "a".repeat(256 * 1024));
        let (text, map) = project_note_preview_with_source_map(&source, "current", false);
        assert_eq!(&text[map.project(2..2 + "検索".len()).unwrap()], "検索");
        assert_eq!(map.project(0..2), None);
        assert_eq!(map.project(source.len() - "検索".len()..source.len()), None);
    }

    #[test]
    fn task_row_projection_promotes_isolated_indentation_and_preserves_fold_edges_and_images() {
        use pulldown_cmark::{Event, Options, Parser, Tag};

        let image = "![猫](assets/note.png|42)";
        let source = format!("# Fold\r\n    - [X] Café [[Other|表示]] [outside][ref]\r\n# Next\r\n\r\n{image}\r\n\r\n[ref]: https://example.test/ref\r\n");
        let (text, map) = project_note_preview_with_tasks(&source, "current", false, true);
        let task_start = source.find("    - ").unwrap();
        let next_heading = source.find("# Next").unwrap();
        let body = map.project_section_range(&source, task_start..next_heading).unwrap();
        assert_eq!(&text[map.project_section_range(&source, 0..task_start).unwrap()], "# Fold\r\n");
        assert_eq!(&text[body.clone()], "\r\n- [X] Café [Other|表示](note://other) [outside][ref]\r\n\r\n");
        assert!(text[body.end..].starts_with("# Next"));
        assert_eq!(map.project(task_start..task_start + 4), None);
        assert_eq!(map.copied_source_range(body.start..body.start + 2), None);

        let marker = source.find("[X]").unwrap();
        let marker_projection = map.project(marker..marker + 3).unwrap();
        assert_eq!(&text[marker_projection.clone()], "[X]");
        let mut rendered_marker = None;
        let mut outside_definition_resolves = false;
        for (event, range) in Parser::new_ext(&text, Options::ENABLE_TASKLISTS).into_offset_iter() {
            match event {
                Event::TaskListMarker(true) => rendered_marker = Some(range.start),
                Event::Start(Tag::Link { dest_url, .. }) if dest_url.as_ref() == "https://example.test/ref" => outside_definition_resolves = true,
                _ => {}
            }
        }
        assert_eq!(rendered_marker, Some(marker_projection.start));
        assert!(outside_definition_resolves);
        let image_start = text.find(image).unwrap();
        let target = ImageSizeTarget::at_projection(source.clone().into(), &map, image_start..image_start + image.len()).unwrap();
        assert_eq!(&source[target.range], image);
        let (linked, _) = project_note_preview_with_tasks(&source, "current", true, true);
        let image_ranges: Vec<_> = Parser::new(&linked).filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, .. }) => image_preview_link_range(&dest_url),
            _ => None,
        }).collect();
        assert_eq!(image_ranges.len(), 1);
        assert_eq!(&source[image_ranges[0].clone()], image);
    }

    #[test]
    fn task_row_projection_keeps_parsed_tasks_fences_and_unproved_adjacent_code() {
        let source = "- [ ] real\n  - [X] nested\n\n```\n    - [ ] fenced\n```\n\n    - [ ] ambiguous\n    accompanying code\n\n# Tail\n    - [ ] ![pic](assets/a.png)\n";
        let plain = project_note_preview_with_tasks(source, "current", true, false).0;
        let (with_tasks, map) = project_note_preview_with_tasks(source, "current", true, true);
        assert_eq!(with_tasks, plain);
        assert!(map.task_rewrites.is_empty());

        let isolated = "    - [ ] one\n    * [X] two\n\n# Tail\n";
        let (promoted, map) = project_note_preview_with_tasks(isolated, "current", false, true);
        assert_eq!(map.task_rewrites.len(), 2);
        assert!(promoted.starts_with("- [ ] one\n\n* [X] two\n\n"));
        assert_eq!(project_note_preview_with_tasks(isolated, "current", false, false).0, isolated);

        let crossed = "[[opening\n    - [ ] inside wiki syntax\nending]]";
        let (baseline, _) = project_note_preview_with_tasks(crossed, "current", false, false);
        let (preview, map) = project_note_preview_with_tasks(crossed, "current", false, true);
        assert_eq!(preview, baseline);
        assert!(map.task_rewrites.is_empty());
    }

    #[test]
    fn task_row_projection_preserves_setext_headings_and_paragraph_continuations() {
        for source in ["Heading\n    - [ ] item\n---\n", "Paragraph\n    - [ ] still part of the paragraph\n"] {
            let (text, map) = project_note_preview_with_tasks(source, "current", false, true);
            assert_eq!(text, source);
            assert!(map.task_rewrites.is_empty());
        }
    }

    #[test]
    fn section_projection_spans_composed_wiki_image_and_reference_rewrites() {
        let wiki = "[[Other|表示]]";
        let image = "![猫](assets/cat.png)";
        let wrapped_image = "![犬](assets/dog.png)";
        let enclosing = format!("[before {wrapped_image} after][ref]");
        let source = format!("# Fold\n\né {wiki} {image}\n\n{enclosing}\n\n# Next\n\n[ref]: note://other");
        let (projected, map) = project_note_preview_with_source_map(&source, "current", true);
        let original_span = |part: &str| {
            let start = source.find(part).unwrap();
            start..start + part.len()
        };
        let body = source.find("é ").unwrap()..source.find("# Next").unwrap();
        let output_body = projected.find("é ").unwrap()..projected.find("# Next").unwrap();
        assert_eq!(map.project_section_range(&source, body), Some(output_body));

        let wiki_span = original_span(wiki);
        let rewritten_wiki = map.project_section_range(&source, wiki_span.clone()).unwrap();
        assert_eq!(&projected[rewritten_wiki], "[Other|表示](note://other)");
        assert_eq!(map.project_section_range(&source, wiki_span.start + 2..wiki_span.end), None);

        let image_span = original_span(image);
        let rewritten_image = map.project_section_range(&source, image_span.clone()).unwrap();
        assert_eq!(&projected[rewritten_image], format!("[猫](note-image://open/{}/{})", image_span.start, image_span.end));
        assert_eq!(map.project_section_range(&source, image_span.start..image_span.end - 1), None);

        let enclosing_span = original_span(&enclosing);
        let rewritten_reference = map.project_section_range(&source, enclosing_span.clone()).unwrap();
        let inner_span = original_span(wrapped_image);
        assert_eq!(&projected[rewritten_reference], format!("[before ][ref][犬](note-image://open/{}/{})[ after][ref]", inner_span.start, inner_span.end));
        assert_eq!(map.project_section_range(&source, inner_span), None);
        let label = original_span("犬");
        assert_eq!(&projected[map.project(label).unwrap()], "犬");
        let next = original_span("# Next");
        assert_eq!(map.project_section_range(&source, next.clone()), map.project(next));
    }

    #[test]
    fn section_projection_clips_at_preview_cap_without_splitting_unicode() {
        let wiki = "[[Another]]\n\n";
        let before_cap = 128 * 1024 - 1;
        let source = format!("{wiki}{}é終", "x".repeat(before_cap - wiki.len()));
        let (projected, map) = project_note_preview_with_source_map(&source, "current", false);
        let section = map.project_section_range(&source, wiki.len()..source.len()).unwrap();
        assert_eq!(section.end, projected.len());
        assert_eq!(projected[section].len(), before_cap - wiki.len());
        assert!(projected.ends_with('x'));
        assert_eq!(map.project_section_range(&source, before_cap..source.len()), None);
        assert_eq!(map.project_section_range(&source, before_cap + 1..source.len()), None);
    }
    use std::path::Path;

    #[test]
    fn note_preview_images_use_local_resources_even_with_width_suffixes() {
        let assets = Path::new("test-notes").join("assets");
        let source = preview_image_source("assets/sub/fixture.png|320", &assets);
        assert!(matches!(
            source,
            ImageSource::Resource(Resource::Path(path)) if *path == assets.join("sub/fixture.png")
        ));
        assert_eq!(
            preview_image_width("assets/sub/fixture.png|320"),
            Some(px(320.0))
        );
        for suffix in ["", "|wide", "|NaN", "|-3", "|0"] {
            assert_eq!(preview_image_width(&format!("assets/fixture.png{suffix}")), None);
        }
        for destination in ["https://example.test/image.png", r"\\server\share\image.png"] {
            assert!(matches!(
                preview_image_source(destination, &assets),
                ImageSource::Custom(_)
            ));
        }
    }

    #[test]
    fn preview_reset_updates_only_the_target_after_wiki_link_projection() {
        let image = "![猫](assets/sample.png|320)";
        let source = format!("é {image}\r\n[[Another note]] {image}");
        let (projection, map) = project_note_preview_with_source_map(&source, "current", false);
        let start = projection.rfind(image).unwrap();
        let target = ImageSizeTarget::at_projection(source.clone().into(), &map, start..start + image.len()).unwrap();
        let edit = target.edit(None).unwrap();
        assert_eq!(
            edit.apply(&source).unwrap().source,
            format!("é {image}\r\n[[Another note]] ![猫](assets/sample.png)")
        );
        assert!(edit.apply(&format!("{source}\nchanged")).is_err());
        let link_start = projection.find("[Another").unwrap();
        assert!(ImageSizeTarget::at_projection(source.clone().into(), &map, link_start..start + image.len()).is_none());
        assert_eq!(target.edit(Some(400.0)).unwrap().apply(&source).unwrap().source,
            format!("é {image}\r\n[[Another note]] ![猫](assets/sample.png|400)"));
    }

    #[test]
    fn image_wheel_uses_rendered_width_and_stock_bounds() {
        assert_eq!(wheel_image_width(px(180.0), px(39.7)), Some(220.0));
        assert_eq!(wheel_image_width(px(36.0), px(-40.0)), Some(20.0));
        assert_eq!(wheel_image_width(px(4080.0), px(40.0)), Some(4096.0));
        assert_eq!(wheel_image_width(px(180.0), px(0.0)), None);
        assert_eq!(wheel_image_width(px(0.0), px(40.0)), None);
    }

    #[test]
    fn image_width_drag_matches_stock_threshold_direction_shift_and_range() {
        let mut click = ImageWidthDrag::new(point(px(10.0), px(10.0)), 100.0);
        assert_eq!(click.update(point(px(14.0), px(10.0)), true, false, 1.0), None);
        assert!(click.is_click(point(px(14.0), px(10.0)), true));
        assert_eq!(click.update(point(px(15.0), px(10.0)), true, false, 1.0), None);
        assert_eq!(click.update(point(px(16.0), px(10.0)), true, false, 1.0), None);
        assert!(click.is_click(point(px(16.0), px(10.0)), true));
        assert_eq!(click.update(point(px(17.0), px(10.0)), true, false, 1.0), None);
        assert!(!click.is_click(point(px(16.0), px(10.0)), true));
        assert_eq!(click.update(point(px(19.0), px(10.0)), true, false, 1.0), Some(103.0));

        let mut release = ImageWidthDrag::new(point(px(0.0), px(0.0)), 100.0);
        assert_eq!(release.update(point(px(4.0), px(0.0)), true, false, 1.0), None);
        assert!(!release.is_click(point(px(7.0), px(0.0)), true));

        assert_eq!(release.0.sampled_values(), (100.0, 100.0));

        let mut diagonal = ImageWidthDrag::new(point(px(0.0), px(0.0)), 100.0);
        assert_eq!(diagonal.update(point(px(7.0), px(0.0)), true, false, 1.0), Some(107.0));
        assert_eq!(diagonal.update(point(px(13.0), px(6.0)), true, false, 1.0), None);
        assert_eq!(diagonal.0.sampled_values(), (107.0, 107.0));

        let mut upward = ImageWidthDrag::new(point(px(10.0), px(10.0)), 100.0);
        assert_eq!(upward.update(point(px(10.0), px(3.0)), true, false, 1.0), Some(107.0));

        let mut slow = ImageWidthDrag::new(point(px(0.0), px(0.0)), 100.0);
        assert_eq!(slow.update(point(px(10.0), px(0.0)), true, true, 1.0), Some(101.0));

        let mut bounded = ImageWidthDrag::new(point(px(0.0), px(0.0)), 4094.0);
        assert_eq!(bounded.update(point(px(10.0), px(0.0)), true, false, 1.0), Some(4096.0));
        assert_eq!(bounded.update(point(px(20.0), px(0.0)), true, false, 1.0), None);
        assert_eq!(bounded.update(point(px(5.0), px(0.0)), true, false, 1.0), None);
        // At scale 1, egui smart aim prefers 4095 in the inclusive range
        // 4093..=4095. The precise drag value still returns to its origin.
        assert_eq!(bounded.update(point(px(0.0), px(0.0)), true, false, 1.0), Some(4095.0));
        assert_eq!(bounded.0.sampled_values(), (4094.0, 4095.0));
    }

    #[test]
    fn image_width_text_clamps_valid_edits_and_ignores_transient_invalid_values() {
        assert_eq!(edited_image_width("321"), Some(321.0));
        assert_eq!(edited_image_width("3"), Some(20.0));
        assert_eq!(edited_image_width("5000"), Some(4096.0));
        assert_eq!(edited_image_width(""), None);
        assert_eq!(edited_image_width("-"), None);
        assert_eq!(edited_image_width("NaN"), None);
    }

    #[test]
    fn image_menu_hints_resolve_width_then_reset_only_in_the_original_popup() {
        use super::{IMAGE_MENU_SURFACE, ImageMenuControl, TargetKind, TargetMetadata, scoped_jump};
        use multi_launcher::launcher::jump_mode::{HintMap, HintSession, MatchOutcome};

        let generation = 17;
        let targets = [ImageMenuControl::Reset, ImageMenuControl::Width].map(|control| {
            let (name, label, kind) = control.metadata();
            let id = scoped_jump::target_id(IMAGE_MENU_SURFACE, generation, name);
            TargetMetadata::new(id, label, kind, control as u64)
        });
        assert_eq!(ImageMenuControl::Width.metadata().2, TargetKind::Slider);
        assert_eq!(ImageMenuControl::Reset.metadata().2, TargetKind::Button);
        let map = HintMap::assign(targets).unwrap();
        for (hint, control) in [('A', ImageMenuControl::Width), ('B', ImageMenuControl::Reset)] {
            let MatchOutcome::Completed(id) = HintSession::new(map.clone()).push_char(hint) else {
                panic!("expected image menu hint {hint}");
            };
            assert_eq!(ImageMenuControl::from_target(&id, generation), Some(control));
            assert_eq!(ImageMenuControl::from_target(&id, generation + 1), None);
        }
        let foreign = scoped_jump::target_id("note-image-viewer", generation, "reset");
        assert_eq!(ImageMenuControl::from_target(&foreign, generation), None);
    }

    #[test]
    fn image_menu_reset_rejects_a_replaced_source_and_changes_only_the_selected_image() {
        let image = "![Fixture](assets/fixture.png|180)";
        let source = format!("{image}\n{image}");
        let target = ImageSizeTarget::at_source(source.clone().into(), image.len() + 1..source.len()).unwrap();
        let reset = target.edit(None).unwrap();
        assert!(reset.apply(&source.replace("180", "240")).is_err());
        assert_eq!(reset.apply(&source).unwrap().source, format!("{image}\n![Fixture](assets/fixture.png)"));
    }

    #[test]
    fn successive_live_image_width_edits_keep_the_exact_markdown_range() {
        let image = "![Cat](assets/cat.png|320)";
        let source = format!("before\n{image}\nafter");
        let start = source.find(image).unwrap();
        let mut target = ImageSizeTarget::at_source(source.clone().into(), start..start + image.len()).unwrap();

        for width in [400.0, 512.0] {
            let edit = target.edit(Some(width)).unwrap();
            let applied = edit.apply(&target.source).unwrap();
            target.accept(applied.source.into(), edit.replacement().len(), Some(width));
        }

        assert_eq!(target.range.end - target.range.start, "![Cat](assets/cat.png|512)".len());
        assert_eq!(
            target.edit(Some(640.0)).unwrap().apply(&target.source).unwrap().source,
            "before\n![Cat](assets/cat.png|640)\nafter",
        );
    }

    #[test]
    fn images_as_links_preserves_exact_attachment_targets_and_code() {
        use pulldown_cmark::{Event, Parser, Tag};
        let source = "é [[Alpha]] ![Cat *one*](assets/cat.png|320)\r\n\r\n![](assets/dog.png|40)\r\n\r\n`![Code](assets/skip.png)`";
        let projected = project_note_preview(source, "current", true);
        let links = Parser::new(&projected)
            .filter_map(|event| match event {
                Event::Start(Tag::Link { dest_url, .. }) => image_preview_link_range(dest_url.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(links.len(), 2);
        assert_eq!(&source[links[0].clone()], "![Cat *one*](assets/cat.png|320)");
        assert_eq!(&source[links[1].clone()], "![](assets/dog.png|40)");
        assert!(projected.contains("Cat \\*one\\*"));
        assert!(projected.contains("assets\\/dog\\.png"));
        assert!(projected.contains("`![Code](assets/skip.png)`"));
        let unchanged = project_note_preview(source, "current", false);
        assert!(unchanged.contains("![Cat *one*](assets/cat.png|320)"));
    }

    #[test]
    fn wrapped_images_as_links_keep_surrounding_link_text_and_exact_image_spans() {
        use pulldown_cmark::{Event, Parser, Tag};
        let source = "[![Cat](assets/cat.png|320)](https://example.test/cat)\n\n[before ![Dog](assets/dog.png) after](note://other)";
        let projected = project_note_preview(source, "current", true);
        let links = Parser::new(&projected).filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(links.len(), 4);
        assert_eq!(&source[image_preview_link_range(&links[0]).unwrap()], "![Cat](assets/cat.png|320)");
        assert_eq!(links[1], "note://other");
        assert_eq!(&source[image_preview_link_range(&links[2]).unwrap()], "![Dog](assets/dog.png)");
        assert_eq!(links[3], "note://other");
        assert!(projected.contains("[before ](note://other)"));
        assert!(projected.contains("[ after](note://other)"));
    }

    #[test]
    fn image_inside_reference_link_preserves_destination_and_title() {
        use pulldown_cmark::{Event, Parser, Tag};
        let source = "[before ![Dog](assets/dog.png) after][ref]\n\n[ref]: note://other \"Title\"";
        let projected = project_note_preview(source, "current", true);
        let links = Parser::new(&projected).filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, title, .. }) => Some((dest_url.to_string(), title.to_string())),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(links.len(), 3);
        assert_eq!(links[0], ("note://other".into(), "Title".into()));
        assert_eq!(&source[image_preview_link_range(&links[1].0).unwrap()], "![Dog](assets/dog.png)");
        assert_eq!(links[2], links[0]);
    }

    #[test]
    fn link_text_retains_nested_formatting_across_an_image() {
        use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
        let source = "[**bold _soft ![Cat](assets/cat.png) soft_ bold**](note://other)\n\n[~~left ![Dog](assets/dog.png) right~~](note://other)\n\n[**![Bird](assets/bird.png)**](note://other)";
        let projected = project_note_preview(source, "current", true);
        let mut marks = (false, false, false);
        let mut text = Vec::new();
        let mut attachment_count = 0;
        for event in Parser::new_ext(&projected, Options::ENABLE_STRIKETHROUGH) {
            match event {
                Event::Start(Tag::Strong) => marks.0 = true,
                Event::End(TagEnd::Strong) => marks.0 = false,
                Event::Start(Tag::Emphasis) => marks.1 = true,
                Event::End(TagEnd::Emphasis) => marks.1 = false,
                Event::Start(Tag::Strikethrough) => marks.2 = true,
                Event::End(TagEnd::Strikethrough) => marks.2 = false,
                Event::Start(Tag::Link { dest_url, .. }) if image_preview_link_range(&dest_url).is_some() => {
                    attachment_count += 1;
                }
                Event::Text(value) if !value.trim().is_empty() => {
                    text.push((value.trim().to_owned(), marks));
                }
                _ => {}
            }
        }
        assert_eq!(attachment_count, 3);
        for (word, style) in [
            ("bold", (true, false, false)),
            ("soft", (true, true, false)),
            ("left", (false, false, true)),
            ("right", (false, false, true)),
        ] {
            assert!(text.contains(&(word.to_owned(), style)), "{word}: {projected}");
        }
        assert_eq!(text.iter().filter(|(word, _)| word == "soft").count(), 2);
        assert!(text.iter().all(|(word, _)| !word.contains('*')));
    }
}

pub(super) enum ImageOrigin {
    Upload,
    Screenshot,
}

#[derive(Clone)]
struct PasteTarget {
    source: SharedString,
    selection: Range<usize>,
    reversed: bool,
    stamp: ClipboardStamp,
}

impl PasteTarget {
    fn matches(&self, source: &str, selection: Range<usize>, reversed: bool, stamp: Option<ClipboardStamp>) -> bool {
        self.source.as_ref() == source && self.selection == selection
            && self.reversed == reversed && stamp == Some(self.stamp)
    }
}

struct StagedImage {
    file: tempfile::NamedTempFile,
    destination: PathBuf,
    edit: PreparedMarkdownEdit,
    no_clobber: bool,
}

enum PasteResult {
    Text(String),
    Image(StagedImage),
}

impl StagedImage {
    fn prepare(path: &Path, source: &str, selection: Range<usize>) -> Result<Self, String> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Selected image has no usable filename.")?;
        let edit =
            PreparedMarkdownEdit::prepare(source, selection, format!("![{name}](assets/{name})"))
                .map_err(|error| error.to_string())?;
        let assets = note::assets_dir();
        let destination = assets.join(name);
        if std::fs::canonicalize(path).ok().is_some_and(|path| {
            std::fs::canonicalize(&destination)
                .as_ref()
                .is_ok_and(|target| target == &path)
        }) {
            return Err(
                "The selected file is already in the note assets. Choose it from Insert image."
                    .into(),
            );
        }
        let stage = || -> io::Result<_> {
            let mut source = File::open(path)?;
            if !source.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a regular image file",
                ));
            }
            let mut file = tempfile::NamedTempFile::new_in(assets)?;
            io::copy(&mut source, file.as_file_mut())?;
            file.as_file().sync_all()?;
            Ok(file)
        };
        let file = stage().map_err(|error| format!("Failed to copy image: {error}"))?;
        Ok(Self {
            file,
            destination,
            edit,
            no_clobber: false,
        })
    }

    fn capture(
        source: &str,
        selection: Range<usize>,
        cancelled: &AtomicBool,
    ) -> Result<Option<Self>, String> {
        let image = match screenshot::capture_region_cancellable(cancelled) {
            Ok(image) => image,
            Err(error) if screenshot::is_cancel_or_timeout(&error) => return Ok(None),
            Err(error) => return Err(format!("Screenshot failed: {error}")),
        };
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let filename = format!(
            "multi_launcher_{}.png",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        let edit = PreparedMarkdownEdit::prepare(
            source,
            selection,
            format!("![{filename}](assets/{filename})"),
        )
        .map_err(|error| error.to_string())?;
        let assets = note::assets_dir();
        let destination = assets.join(filename);
        let mut file =
            tempfile::NamedTempFile::new_in(assets).map_err(|error| error.to_string())?;
        image::DynamicImage::ImageRgba8(image)
            .write_to(file.as_file_mut(), image::ImageFormat::Png)
            .map_err(|error| format!("Failed to encode screenshot: {error}"))?;
        file.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        Ok(Some(Self {
            file,
            destination,
            edit,
            no_clobber: false,
        }))
    }

    fn clipboard_image(
        image: &image::RgbaImage,
        source: &str,
        selection: Range<usize>,
        assets: &Path,
    ) -> Result<Self, String> {
        let mut file = tempfile::Builder::new()
            .prefix("note-image-")
            .suffix(".tmp")
            .tempfile_in(assets)
            .map_err(|error| format!("Could not stage note image: {error}"))?;
        let stem = file.path().file_stem().and_then(|stem| stem.to_str())
            .ok_or("Could not name the staged note image.")?;
        let filename = format!("{stem}.png");
        let edit = PreparedMarkdownEdit::prepare(source, selection, format!("![{filename}](assets/{filename})"))
            .map_err(|error| error.to_string())?;
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(file.as_file_mut()),
            image.as_raw(), image.width(), image.height(), image::ColorType::Rgba8,
        ).map_err(|error| format!("Could not encode note image: {error}"))?;
        file.as_file().sync_all().map_err(|error| format!("Could not stage note image: {error}"))?;
        Ok(Self { file, destination: assets.join(filename), edit, no_clobber: true })
    }

    fn install(self) -> Result<PreparedMarkdownEdit, String> {
        let result = if self.no_clobber {
            self.file.persist_noclobber(&self.destination)
        } else {
            self.file.persist(&self.destination)
        };
        result.map_err(|error| format!("Failed to copy image: {}", error.error))?;
        Ok(self.edit)
    }
}

const IMAGE_MENU_SURFACE: &str = "note-preview-image-size";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImageMenuControl {
    Width,
    Reset,
}

impl ImageMenuControl {
    fn metadata(self) -> (&'static str, &'static str, TargetKind) {
        match self {
            Self::Width => ("width", "Image width", TargetKind::Slider),
            Self::Reset => ("reset", "Reset size", TargetKind::Button),
        }
    }

    fn from_target(id: &TargetId, generation: u64) -> Option<Self> {
        [Self::Width, Self::Reset].into_iter().find(|control| {
            *id == scoped_jump::target_id(IMAGE_MENU_SURFACE, generation, control.metadata().0)
        })
    }
}

pub(super) struct ImageMenuJump {
    jump: scoped_jump::ScopedJump,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    pub(super) presentation: u64,
    popup: FocusHandle,
    anchor: FocusHandle,
    anchor_revision: u64,
    width: FocusHandle,
    reset: FocusHandle,
    target: Rc<RefCell<ImageSizeTarget>>,
}

impl Owner {
    pub(in crate::gpui_frontend) fn focused_image_menu(
        &self, window: &Window, cx: &App,
    ) -> Option<Entity<NoteEditor>> {
        self.editors.values().find(|editor| {
            let view = editor.read(cx);
            view.host.window_id() == window.window_handle().window_id()
                && view.markdown_menu.as_ref().and_then(|menu| menu.preview_image.as_ref())
                    .is_some_and(|image| image.popup.contains_focused(window, cx))
        }).cloned()
    }
}

impl NoteEditor {
    // A generic external action must reject PopupMenu. Only this exact popup can
    // edit its captured image while it owns focus in the current editor host.
    fn image_menu_current(
        &self, expected: Option<gpui_kit::EntityId>, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.markdown_menu.as_ref() else { return false };
        let Some(image) = menu.preview_image.as_ref() else { return false };
        Some(menu.menu.entity_id()) == expected
            && menu.mount.matches(&self.mount)
            && image.presentation == self.presentation_epoch
            && image.popup.contains_focused(window, cx)
            && self.preview_image_menu_available()
            && self.host_current(window, cx)
            && self.root.upgrade().is_some_and(|root| {
                !root.read(cx).root_menu_or_dialog_open(&window.context_stack())
            })
    }

    fn image_menu_row(
        &mut self, generation: u64, control: ImageMenuControl, row: AnyElement, cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(image) = self.markdown_menu.as_mut().and_then(|menu| menu.preview_image.as_mut())
            .filter(|image| image.jump.generation == generation) else { return row };
        // Kit renders the two retained rows in menu order. Start a new draft
        // for every Width render and publish only after both rows are laid out.
        if control == ImageMenuControl::Width {
            image.draft = image.jump.begin();
        }
        let (name, label, kind) = control.metadata();
        let row = image.jump.wrap(row, name.into(), label, kind, control as u64, image.draft.clone(), cx);
        if control == ImageMenuControl::Reset && let Some(draft) = image.draft.take() {
            let publisher = image.jump.publish(draft, cx, move |view, frame, window, cx, changed| {
                let Some(image) = view.markdown_menu.as_mut().and_then(|menu| menu.preview_image.as_mut())
                    .filter(|image| image.jump.generation == generation) else { return };
                let controller = &mut image.jump.controller;
                let repaint = if view.host.window_id() != window.window_handle().window_id()
                    || view.presentation_epoch != image.presentation
                    || !image.popup.contains_focused(window, cx)
                {
                    controller.retire()
                } else {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                };
                if repaint { cx.notify(); }
            });
            return div().relative().child(row).child(publisher).into_any_element();
        }
        row
    }

    pub(in crate::gpui_frontend) fn handle_image_menu_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let id = self.markdown_menu.as_ref().map(|menu| menu.menu.entity_id());
        if !self.image_menu_current(id, window, cx)
            || !scoped_jump::host_matches(self.native, self.host.window_id() == window.window_handle().window_id(),
                self.presentation == note_editor_host::Presentation::Popout
                    || self.visibility.visible.load(Ordering::Acquire), window.is_window_active(), receipt)
        {
            return false;
        }
        let Some(image) = self.markdown_menu.as_mut().and_then(|menu| menu.preview_image.as_mut()) else { return false };
        let jump = &mut image.jump;
        if jump.controller.should_process_key_down(receipt) {
            let frame = jump.frame.borrow();
            let retired = jump.controller.reconcile_frame(frame.as_ref());
            let outcome = jump.controller.process_key_down(receipt, frame.as_ref(), jump.generation);
            if let Some(id) = outcome.selected_target
                && frame.as_ref().is_some_and(|frame| frame.has_target(&id))
                && let Some(control) = ImageMenuControl::from_target(&id, jump.generation)
            {
                match control {
                    ImageMenuControl::Width => image.width.focus(window, cx),
                    ImageMenuControl::Reset => image.reset.focus(window, cx),
                }
            }
            if retired || outcome.repaint { cx.notify(); }
            if outcome.consumed { return true; }
        }
        if receipt.modifiers != Modifiers::default() { return false; }
        let reset = matches!(receipt.virtual_key, 0x0D | 0x20) && image.reset.is_focused(window);
        if !reset && receipt.virtual_key != 0x1B { return false; }
        if receipt.held { return true; }
        // Replacing image Markdown reparses its node and retires its focus handle.
        // Only an unchanged Escape can safely return to the original image.
        let anchor = if !reset && image.anchor_revision == self.link_revision.load(Ordering::Acquire) {
            image.anchor.clone()
        } else {
            self.preview.read(cx).focus_handle().clone()
        };
        let target = image.target.clone();
        if reset {
            self.apply_preview_image_size(&mut target.borrow_mut(), None, window, cx);
        }
        self.markdown_menu = None;
        anchor.focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn open_preview_image(
        &mut self,
        span: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.preview_image_target(span, window, cx) else { return false };
        self.open_image_target(target, window, cx)
    }

    pub(super) fn open_preview_image_link(
        &mut self,
        span: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preview_image_menu_available() || !self.current(window, cx) {
            return false;
        }
        let source = self.body.read(cx).value();
        if span.end > preview_source(&source).len() || source != self.preview_source
        {
            return false;
        }
        let Some(target) = ImageSizeTarget::at_source(source, span) else { return false };
        self.open_image_target(target, window, cx)
    }

    fn open_image_target(&mut self, target: ImageSizeTarget, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let source = preview_image_source(&target.path, &note::notes_dir().join("assets"));
        let gpui_kit::ImageSource::Resource(gpui_kit::Resource::Path(path)) = source else {
            return false;
        };
        let popout = self.presentation == note_editor_host::Presentation::Popout;
        let result = self.root.update(cx, |root, cx| root.open_note_image_viewer(path.to_path_buf(), popout, window, cx));
        if let Ok(Err(error)) = result {
            self.message = Some(error);
            cx.notify();
        }
        true
    }

    pub(super) fn preview_image_menu_available(&self) -> bool {
        self.open && !self.pending && !self.transition_pending && self.decision.is_none()
            && matches!(self.mode, NoteViewMode::Preview | NoteViewMode::Split)
            && self.settings.rich_preview_enabled()
    }

    fn preview_image_target(
        &self,
        span: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ImageSizeTarget> {
        if self.images_as_links || !self.preview_image_menu_available() || self.markdown_menu.is_some() || !self.current(window, cx)
            || !preview_projection_current(self.preview.read(cx).rendered_text().source(), &self.preview_projection)
        {
            return None;
        }
        let source = self.body.read(cx).value();
        if source != self.preview_source {
            return None;
        }
        ImageSizeTarget::at_projection(source, &self.preview_source_map, span)
    }

    fn apply_preview_image_size(
        &self,
        target: &mut ImageSizeTarget,
        width: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = target.edit(width) else { return false };
        self.body.update(cx, |input, cx| {
            if input.value().as_str() != edit.expected_source()
                || input.marked_text_range(window, cx).is_some()
            {
                return false;
            }
            if &edit.expected_source()[edit.range()] != edit.replacement() {
                input.set_selected_range_with_direction(edit.range(), false, cx);
                input.replace(edit.replacement().to_owned(), window, cx);
                target.accept(input.value(), edit.replacement().len(), width);
            }
            true
        })
    }

    pub(super) fn resize_preview_image(
        &self,
        span: Range<usize>,
        rendered_width: Pixels,
        delta: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(width) = wheel_image_width(rendered_width, delta) else { return false };
        let Some(mut target) = self.preview_image_target(span, window, cx) else {
            return false;
        };
        self.apply_preview_image_size(&mut target, Some(width), window, cx)
    }

    pub(super) fn open_preview_image_menu(
        &mut self,
        span: Range<usize>,
        rendered_width: Pixels,
        position: Point<Pixels>,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.preview_image_target(span, window, cx) else {
            return false;
        };
        let initial_width = bounded_image_width(
            target.width.filter(|width| width.is_finite() && *width > 0.0)
                .unwrap_or_else(|| f32::from(rendered_width)),
        );
        let width_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!("{initial_width:.0}"))
                .min(f64::from(MIN_IMAGE_WIDTH))
                .max(f64::from(MAX_IMAGE_WIDTH))
        });
        let target = Rc::new(RefCell::new(target));
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let Some(root) = self.root.upgrade() else { return false };
        let jump = scoped_jump::ScopedJump::new(IMAGE_MENU_SURFACE, root.read(cx).search_jump_mode.fresh());
        let generation = jump.generation;
        let presentation = self.presentation_epoch;
        let menu_id = Rc::new(Cell::new(None::<gpui_kit::EntityId>));
        let popup_focus = Rc::new(RefCell::new(None::<FocusHandle>));
        let action_menu_id = menu_id.clone();
        let apply_owner = owner.clone();
        let apply_target = target.clone();
        let apply = Rc::new(move |width, window: &mut Window, app: &mut App| -> bool {
            apply_owner.update(app, |view, cx| {
                let expected_menu = action_menu_id.get();
                if !view.image_menu_current(expected_menu, window, cx) {
                    return false;
                }
                view.apply_preview_image_size(&mut apply_target.borrow_mut(), width, window, cx)
            })
            .unwrap_or(false)
        });
        let width_apply = apply.clone();
        let enter_owner = owner.clone();
        let enter_menu_id = menu_id.clone();
        let enter_focus = popup_focus.clone();
        let input_subscription = window.subscribe(&width_input, cx,
            move |input, event: &InputEvent, window, app| {
                if matches!(event, InputEvent::Focus) {
                    input.update(app, |input, cx| input.select_all(window, cx));
                    return;
                }
                if !matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    return;
                }
                let is_enter = matches!(event, InputEvent::PressEnter { .. });
                if let Some(width) = edited_image_width(&input.read(app).value()) {
                    let accepted = width_apply(Some(width), window, app);
                    if is_enter && accepted {
                        input.update(app, |input, cx| {
                            input.set_value(format!("{width:.0}"), window, cx);
                        });
                    }
                }
                if is_enter {
                    let expected_menu = enter_menu_id.get();
                    let still_current = enter_owner.update(app, |view, cx| {
                        view.image_menu_current(expected_menu, window, cx)
                    }).unwrap_or(false);
                    if still_current
                        && let Some(focus) = enter_focus.borrow().as_ref()
                    {
                        focus.focus(window, app);
                    }
                }
            });
        let step_apply = apply.clone();
        let step_target = target.clone();
        let step_input = width_input.clone();
        let step_subscription = window.subscribe(&width_input, cx,
            move |_, event: &gpui_kit::component::input::NumberInputEvent, window, app| {
                use gpui_kit::component::input::{NumberInputEvent, StepAction};
                let NumberInputEvent::Step(action) = event;
                let current = step_target
                    .borrow()
                    .width
                    .map(bounded_image_width)
                    .unwrap_or(initial_width);
                let width = match action {
                    StepAction::Increment => (current + 1.0).min(MAX_IMAGE_WIDTH),
                    StepAction::Decrement => (current - 1.0).max(MIN_IMAGE_WIDTH),
                };
                if step_apply(Some(width), window, app) {
                    step_input.update(app, |input, cx| {
                        input.set_value(format!("{width:.0}"), window, cx);
                    });
                }
            });
        let drag = Rc::new(RefCell::new(None::<ImageWidthDrag>));
        let activation_drag = drag.clone();
        let drag_activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                activation_drag.borrow_mut().take();
                if let Some(image) = view.markdown_menu.as_mut().and_then(|menu| menu.preview_image.as_mut())
                    && image.jump.generation == generation && image.jump.controller.retire()
                {
                    cx.notify();
                }
            }
        });
        let popup_owner = owner.clone();
        let popup_menu_id = menu_id.clone();
        let popup_target = target.clone();
        let popup_input = width_input.clone();
        let popup_apply = apply.clone();
        let reset_apply = apply.clone();
        let preview_focus = self.preview.read(cx).focus_handle().clone();
        let reset = cx.focus_handle();
        let reset_focus = reset.clone();
        let reset_owner = owner.clone();
        let popup = PopupMenu::build(window, cx, move |menu, _, _| {
            // Kit restores this handle after pointer Reset unless the user
            // already moved focus outside the menu. Image nodes are transient.
            menu.action_context(preview_focus)
                .item(PopupMenuItem::element(move |_, app| {
                    let start_drag = drag.clone();
                    let start_owner = popup_owner.clone();
                    let start_input = popup_input.clone();
                    let start_target = popup_target.clone();
                    let start_menu_id = popup_menu_id.clone();

                    let move_drag = drag.clone();
                    let move_apply = popup_apply.clone();
                    let move_input = popup_input.clone();
                    let release_drag = drag.clone();
                    let release_input = popup_input.clone();
                    let release_owner = popup_owner.clone();
                    let release_menu_id = popup_menu_id.clone();
                    let pointer_capture = super::number_drag::number_drag_area(
                        move |event, window, app| {
                            if start_input.read(app).focus_handle(app).is_focused(window) {
                                return;
                            }
                            let expected_menu = start_menu_id.get();
                            let did_start = start_owner.update(app, |view, cx| {
                                if !view.image_menu_current(expected_menu, window, cx) {
                                    return false;
                                }
                                let width = start_target.borrow().width.unwrap_or(initial_width);
                                *start_drag.borrow_mut() = Some(ImageWidthDrag::new(event.position, width));
                                true
                            }).unwrap_or(false);
                            if did_start {
                                window.prevent_default();
                                app.stop_propagation();
                            }
                        },
                        move |event, inside, window, app| {
                            if event.pressed_button != Some(MouseButton::Left) {
                                move_drag.borrow_mut().take();
                                return;
                            }
                            let width = move_drag.borrow_mut().as_mut().and_then(|drag| {
                                drag.update(event.position, inside, event.modifiers.shift, window.scale_factor())
                            });
                            let Some(width) = width else { return };
                            if move_apply(Some(width), window, app) {
                                move_input.update(app, |input, cx| {
                                    input.set_value(format!("{width:.0}"), window, cx);
                                });
                            }
                        },
                        move |event, inside, window, app| {
                            let clicked = release_drag.borrow_mut().take()
                                .is_some_and(|drag| drag.is_click(event.position, inside));
                            if clicked {
                                let expected_menu = release_menu_id.get();
                                let _ = release_owner.update(app, |view, cx| {
                                    if !view.image_menu_current(expected_menu, window, cx) {
                                        return;
                                    }
                                    release_input.update(cx, |input, cx| {
                                        input.focus(window, cx);
                                        input.select_all(window, cx);
                                    });
                                });
                            }
                        },
                    );
                    let width = NumberInput::new(&popup_input)
                        .accessibility_label("Image width")
                        .stepper(false)
                        .w(px(94.0));
                    let row = div()
                        .relative()
                        .cursor_col_resize()
                        .child(width)
                        .child(pointer_capture);
                    popup_owner.update(app, |view, cx| {
                        view.image_menu_row(generation, ImageMenuControl::Width, row.into_any_element(), cx)
                    }).unwrap_or_else(|_| div().into_any_element())
                }).disabled(true))
                .item(PopupMenuItem::element(move |_, app| {
                    let theme = appearance::current(app);
                    let color = appearance::to_hsla(theme.palette.focus);
                    let row = div().id("note-image-reset").track_focus(&reset_focus)
                        .flex().items_center()
                        .min_h(px(jump_mode::jump_badge_height(theme.metrics)))
                        .pr(px(jump_mode::jump_badge_width(1, theme.metrics) + 4.0))
                        .border_1().border_color(gpui::transparent_black())
                        .focus(move |style| style.border_color(color))
                        .child("Reset size");
                    reset_owner.update(app, |view, cx| {
                        view.image_menu_row(generation, ImageMenuControl::Reset, row.into_any_element(), cx)
                    }).unwrap_or_else(|_| div().into_any_element())
                }).on_click(move |_, window, cx| {
                    reset_apply(None, window, cx);
                }))
        });
        menu_id.set(Some(popup.entity_id()));
        *popup_focus.borrow_mut() = Some(popup.focus_handle(cx));
        let owner = cx.weak_entity();
        let dismiss = window.subscribe(&popup, cx, move |dismissed, _: &DismissEvent, _, app| {
            let _ = owner.update(app, |view, cx| {
                if view.markdown_menu.as_ref().is_some_and(|open| open.menu == dismissed) {
                    view.markdown_menu = None;
                    cx.notify();
                }
            });
        });
        self.markdown_menu = Some(MarkdownMenu {
            position, menu: popup.clone(), mount, _dismiss: dismiss,
            navigation: None,
            preview_image: Some(ImageMenuJump {
                jump, draft: None, presentation, popup: popup.focus_handle(cx), anchor: focus,
                anchor_revision: self.link_revision.load(Ordering::Acquire),
                width: width_input.focus_handle(cx), reset, target,
            }),
            _input: Some((input_subscription, step_subscription)),
            _drag_activation: Some(drag_activation),
        });
        popup.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    /// Acquire a single checked payload. Text is inserted by the input's normal
    /// paste transaction, without asking the toolkit to read the clipboard again.
    pub(super) fn handle_image_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.body.focus_handle(cx).is_focused(window) {
            return true;
        }
        if !self.markdown_menu_available() || !self.current(window, cx) || window.has_active_prompt()
            || self.body.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        {
            return true;
        }
        let probe = match clipboard::probe() {
            Ok(clipboard::Probe::Empty) => return true,
            Ok(probe) => probe,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return true;
            }
        };
        let (stamp, is_image) = match probe {
            clipboard::Probe::Text(stamp) => (stamp, false),
            clipboard::Probe::Image(stamp) => (stamp, true),
            clipboard::Probe::Empty => return true,
        };
        if is_image && (self.image_upload_in_progress || self.export_in_progress) {
            self.message = Some("Wait for the current note operation before pasting an image.".into());
            cx.notify();
            return true;
        }
        let Some(native) = self.native else { return true; };
        let Some(permit) = self.admission.admit() else { return true; };
        let input = self.body.read(cx);
        let input_target = input.paste_target();
        let target = PasteTarget {
            source: input.value(),
            selection: input.selected_range(),
            reversed: input.is_selection_reversed(),
            stamp,
        };
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let revision = self.link_revision.clone();
        let expected_revision = revision.load(Ordering::Acquire);
        let presentation = self.presentation_epoch;
        let admission = self.admission.clone();
        let worker_target = target.clone();
        if is_image { self.image_upload_in_progress = true; }
        let job = cx.background_executor().spawn(async move {
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                worker_mount.is_current() && revision.load(Ordering::Acquire) == expected_revision
                    && !admission.is_fenced() && native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            });
            let result = (|| {
                if !current() { return Ok(None); }
                let content = clipboard::read(probe, current.clone())?;
                if !current() || current_clipboard_stamp() != Some(stamp) { return Ok(None); }
                let result = match content {
                    clipboard::Content::Text(text) => PasteResult::Text(text),
                    clipboard::Content::Image(decoded) => PasteResult::Image(StagedImage::clipboard_image(
                        decoded.image(), &worker_target.source, worker_target.selection.clone(), &note::assets_dir(),
                    )?),
                };
                if !current() || current_clipboard_stamp() != Some(stamp) { return Ok(None); }
                Ok(Some(result))
            })();
            (permit, result)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (_permit, result) = job.await;
            if is_image {
                let _ = weak.update(cx, |view, cx| { view.image_upload_in_progress = false; cx.notify(); });
            }
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount) || !view.markdown_menu_available()
                        || view.presentation_epoch != presentation
                        || view.link_revision.load(Ordering::Acquire) != expected_revision
                        || !view.body.focus_handle(cx).is_focused(window) || window.has_active_prompt()
                        || !view.current(window, cx)
                    { return; }
                    match result {
                        Ok(Some(result)) => {
                            let changed = view.body.update(cx, |input, cx| {
                                if !input.is_editable()
                                    || input.paste_target() != input_target
                                    || !target.matches(&input.value(), input.selected_range(), input.is_selection_reversed(), current_clipboard_stamp())
                                    || input.marked_text_range(window, cx).is_some()
                                { return Ok(false); }
                                match result {
                                    PasteResult::Text(text) => input.paste_plain_text(text, window, cx),
                                    PasteResult::Image(staged) => {
                                        let edit = staged.install()?;
                                        input.set_selected_range_with_direction(edit.range(), target.reversed, cx);
                                        input.replace(edit.replacement().to_owned(), window, cx);
                                    }
                                }
                                Ok(true)
                            });
                            match changed {
                                Ok(true) => view.message = None,
                                Ok(false) => return,
                                Err(error) => view.message = Some(error),
                            }
                        }
                        Ok(None) => return,
                        Err(error) => view.message = Some(error),
                    }
                    cx.notify();
                });
            });
        }).detach();
        true
    }

    pub(super) fn start_image_insert(
        &mut self,
        origin: ImageOrigin,
        source: SharedString,
        selection: Range<usize>,
        reversed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.body.read(cx);
        if self.image_upload_in_progress
            || self.export_in_progress
            || input.value() != source
            || input.selected_range() != selection
            || !self.markdown_menu_available()
            || !self.current(window, cx)
        {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let picker = matches!(origin, ImageOrigin::Upload).then(|| {
            rfd::FileDialog::new()
                .set_parent(&*window)
                .add_filter("Image", &["png", "jpg", "jpeg", "gif", "bmp", "webp"])
        });
        let capture = if picker.is_none() {
            let capture = self.root.update(cx, |root, _| {
                root.ensure_screenshot_settings_reconciled()?;
                if root.ocr_session.is_some() || root.color_pick.is_busy() || root.image_crop_screenshot.is_some() {
                    return Err("Another capture is active. Wait for it to finish.".into());
                }
                root.screenshot_countdown.begin_note_region()
            });
            match capture {
                Ok(Ok(capture)) => Some(capture),
                Ok(Err(error)) => {
                    self.message = Some(error);
                    cx.notify();
                    return;
                }
                Err(_) => return,
            }
        } else {
            None
        };
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let revision = self.link_revision.clone();
        let expected_revision = revision.load(Ordering::Acquire);
        let presentation = self.presentation_epoch;
        let admission = self.admission.clone();
        let worker_selection = selection.clone();
        self.image_upload_in_progress = true;
        let job = cx.background_executor().spawn(async move {
            let current = || {
                worker_mount.is_current()
                    && revision.load(Ordering::Acquire) == expected_revision
                    && !admission.is_fenced()
                    && native_window_is_valid(native)
            };
            let result = if current() && current_foreground_identity() == Some(native.identity) {
                if let Some(picker) = picker {
                    match picker.pick_file() {
                        Some(path) if current() => {
                            StagedImage::prepare(&path, &source, worker_selection).map(Some)
                        }
                        _ => Ok(None),
                    }
                } else if let Some(cancelled) = &capture {
                    StagedImage::capture(&source, worker_selection, cancelled)
                } else {
                    Ok(None)
                }
            } else {
                Ok(None)
            };
            (permit, capture, result)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (_permit, capture, result) = job.await;
            let _ = weak.update(cx, |view, _| view.image_upload_in_progress = false);
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if capture
                        .as_ref()
                        .is_some_and(|cancelled| cancelled.load(Ordering::Acquire))
                        || !mount.matches(&view.mount)
                        || !view.markdown_menu_available()
                        || view.presentation_epoch != presentation
                        || view.link_revision.load(Ordering::Acquire) != expected_revision
                        || !view.current(window, cx)
                    {
                        return;
                    }
                    match result {
                        Ok(Some(staged)) => {
                            let changed = view.body.update(cx, |input, cx| {
                                if input.value().as_str() != staged.edit.expected_source()
                                    || input.selected_range() != selection
                                    || input.is_selection_reversed() != reversed
                                    || input.marked_text_range(window, cx).is_some()
                                {
                                    return Ok(false);
                                }
                                let edit = staged.install()?;
                                input.set_selected_range_with_direction(
                                    edit.range(),
                                    reversed,
                                    cx,
                                );
                                input.replace(edit.replacement().to_owned(), window, cx);
                                Ok(true)
                            });
                            match changed {
                                Ok(true) => {
                                    *view.image_query.borrow_mut() = SharedString::default();
                                    view.message = None;
                                }
                                Ok(false) => return,
                                Err(error) => view.message = Some(error),
                            }
                        }
                        Ok(None) => return,
                        Err(error) => view.message = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod clipboard_paste_tests {
    use super::*;

    struct Fixture;
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[::core::prelude::v1::test]
    fn supplied_text_paste_and_guarded_delete_use_the_live_input_target() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(size(px(320.), px(180.)), |_, _| Fixture);
        handle.update(&mut app, |_, window, cx| {
            let input = cx.new(|cx| TextareaState::new(window, cx));
            input.update(cx, |state, cx| {
                state.set_value("é🦀 tail", window, cx);
                state.set_selected_range_with_direction(2..6, true, cx);
                let before_paste = state.paste_target();
                state.paste_plain_text("λ".into(), window, cx);
                assert_eq!(state.value(), "éλ tail");
                assert!(!state.delete_selection_if_current(&before_paste, window, cx));

                state.set_selected_range(0..2, cx);
                let selected = state.paste_target();
                assert_eq!(state.copyable_selected_text().as_deref(), Some("é"));
                state.set_selected_range(2..4, cx);
                assert!(!state.delete_selection_if_current(&selected, window, cx));
                let current = state.paste_target();
                state.set_readonly(true, cx);
                assert!(!state.delete_selection_if_current(&current, window, cx));
                state.set_readonly(false, cx);
                assert!(state.delete_selection_if_current(&current, window, cx));
                assert_eq!(state.value(), "é tail");
            });
        }).unwrap();
    }

    #[::core::prelude::v1::test]
    fn paste_target_requires_same_unicode_source_selection_direction_and_stamp() {
        let stamp = ClipboardStamp::from_sequence(17).unwrap();
        let target = PasteTarget {
            source: "é🦀 text".into(), selection: 2..6, reversed: true, stamp,
        };
        assert!(target.matches("é🦀 text", 2..6, true, Some(stamp)));
        assert!(!target.matches("é🦀 changed", 2..6, true, Some(stamp)));
        assert!(!target.matches("é🦀 text", 0..2, true, Some(stamp)));
        assert!(!target.matches("é🦀 text", 2..6, false, Some(stamp)));
        assert!(!target.matches("é🦀 text", 2..6, true, ClipboardStamp::from_sequence(18)));
        assert!(!target.matches("é🦀 text", 2..6, true, None));
    }

    #[::core::prelude::v1::test]
    fn clipboard_png_is_staged_then_installed_without_overwriting() {
        let assets = tempfile::tempdir().unwrap();
        let pixels = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]));
        let staged = StagedImage::clipboard_image(&pixels, "é🦀 text", 2..6, assets.path()).unwrap();
        let destination = staged.destination.clone();
        assert!(!destination.exists());
        let edit = staged.install().unwrap();
        assert_eq!(edit.expected_source(), "é🦀 text");
        assert_eq!(edit.range(), 2..6);
        assert!(edit.replacement().starts_with("![note-image-"));
        assert_eq!(image::open(&destination).unwrap().to_rgba8(), pixels);

        let staged = StagedImage::clipboard_image(&pixels, "", 0..0, assets.path()).unwrap();
        let collision = staged.destination.clone();
        std::fs::write(&collision, b"existing asset").unwrap();
        assert!(staged.install().is_err());
        assert_eq!(std::fs::read(collision).unwrap(), b"existing asset");
    }
}
