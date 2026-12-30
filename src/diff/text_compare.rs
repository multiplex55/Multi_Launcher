//! Pure text projection, alignment, intraline highlighting and navigation.
use regex::Regex;
use similar::{Algorithm, DiffOp, capture_diff_slices};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexReplacement {
    pub pattern: String,
    pub replacement: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextComparisonRules {
    pub revision: u64,
    pub line_ending_equivalence: bool,
    pub ignore_leading_whitespace: bool,
    pub ignore_trailing_whitespace: bool,
    pub ignore_all_whitespace: bool,
    pub ignore_blank_lines: bool,
    pub case_sensitive: bool,
    pub unimportant_sections: Vec<String>,
    pub replacements: Vec<RegexReplacement>,
}
impl Default for TextComparisonRules {
    fn default() -> Self {
        Self {
            revision: 0,
            line_ending_equivalence: true,
            ignore_leading_whitespace: false,
            ignore_trailing_whitespace: false,
            ignore_all_whitespace: false,
            ignore_blank_lines: false,
            case_sensitive: true,
            unimportant_sections: vec![],
            replacements: vec![],
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompiledRules {
    revision: u64,
    rules: TextComparisonRules,
    unimportant: Vec<Regex>,
    replacements: Vec<(Regex, String)>,
}
impl CompiledRules {
    pub fn compile(rules: &TextComparisonRules) -> Result<Self, Vec<String>> {
        let mut errors = vec![];
        let unimportant = rules
            .unimportant_sections
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match Regex::new(p) {
                Ok(r) => Some(r),
                Err(e) => {
                    errors.push(format!("unimportant expression {} (`{}`): {}", i + 1, p, e));
                    None
                }
            })
            .collect();
        let replacements = rules
            .replacements
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match Regex::new(&p.pattern) {
                Ok(r) => Some((r, p.replacement.clone())),
                Err(e) => {
                    errors.push(format!(
                        "replacement expression {} (`{}`): {}",
                        i + 1,
                        p.pattern,
                        e
                    ));
                    None
                }
            })
            .collect();
        if errors.is_empty() {
            Ok(Self {
                revision: rules.revision,
                rules: rules.clone(),
                unimportant,
                replacements,
            })
        } else {
            Err(errors)
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedLine {
    pub source_line: usize,
    pub raw: String,
    pub key: String,
    pub significance_key: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextProjection {
    pub lines: Vec<ProjectedLine>,
}

/// A half-open range of zero-based source line coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IgnoredLineRange {
    pub start: usize,
    pub end: usize,
}

/// Validate and coalesce overlapping or adjacent source-line ranges.
pub fn normalize_ignored_ranges(
    ranges: &[IgnoredLineRange],
    source_line_count: usize,
) -> Result<Vec<IgnoredLineRange>, String> {
    let mut ordered = ranges.to_vec();
    ordered.sort_unstable();
    let mut normalized: Vec<IgnoredLineRange> = Vec::with_capacity(ordered.len());
    for range in ordered {
        if range.start >= range.end || range.end > source_line_count {
            return Err(format!(
                "ignored line range {}..{} is outside the {source_line_count} source lines",
                range.start + 1,
                range.end + 1
            ));
        }
        if let Some(last) = normalized.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            normalized.push(range);
        }
    }
    Ok(normalized)
}

pub fn line_is_ignored(ranges: &[IgnoredLineRange], source_line: usize) -> bool {
    ranges
        .binary_search_by(|range| {
            if source_line < range.start {
                std::cmp::Ordering::Greater
            } else if source_line >= range.end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// A user supplied, presentation-only constraint saying that two source lines
/// must occupy the same aligned row. Line numbers are zero based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ManualTextAlignment {
    pub left_line: usize,
    pub right_line: usize,
}

pub fn validate_manual_alignments(
    anchors: &[ManualTextAlignment],
    left_lines: usize,
    right_lines: usize,
) -> Result<Vec<ManualTextAlignment>, String> {
    let mut ordered = anchors.to_vec();
    ordered.sort_by_key(|a| a.left_line);
    for (i, anchor) in ordered.iter().enumerate() {
        if anchor.left_line >= left_lines || anchor.right_line >= right_lines {
            return Err(format!(
                "manual alignment ({}, {}) is out of bounds (left {}, right {})",
                anchor.left_line + 1,
                anchor.right_line + 1,
                left_lines,
                right_lines
            ));
        }
        if let Some(previous) = i.checked_sub(1).and_then(|i| ordered.get(i)) {
            if previous.left_line == anchor.left_line {
                return Err(format!(
                    "duplicate left anchor at line {}",
                    anchor.left_line + 1
                ));
            }
            if previous.right_line == anchor.right_line {
                return Err(format!(
                    "duplicate right anchor at line {}",
                    anchor.right_line + 1
                ));
            }
            if previous.right_line > anchor.right_line {
                return Err(format!(
                    "crossing manual anchors: left lines {} and {} map to right lines {} and {}",
                    previous.left_line + 1,
                    anchor.left_line + 1,
                    previous.right_line + 1,
                    anchor.right_line + 1
                ));
            }
        }
    }
    Ok(ordered)
}

/// Rule order is deterministic: line endings, enabled trim/whitespace options,
/// case folding, then replacements in user order. Earlier overlapping
/// replacements therefore consume text before later rules. Unimportant regexes
/// are applied last only to `significance_key`.
pub fn project(text: &str, c: &CompiledRules) -> TextProjection {
    let mut out = vec![];
    for (source_line, raw) in split_lines(text, c.rules.line_ending_equivalence)
        .into_iter()
        .enumerate()
    {
        let mut key = raw.clone();
        if c.rules.ignore_leading_whitespace {
            key = key.trim_start().into()
        }
        if c.rules.ignore_trailing_whitespace {
            key = key.trim_end().into()
        }
        if c.rules.ignore_all_whitespace {
            key = key.chars().filter(|x| !x.is_whitespace()).collect()
        }
        if !c.rules.case_sensitive {
            key = key.to_lowercase()
        }
        for (re, repl) in &c.replacements {
            key = re.replace_all(&key, repl.as_str()).into_owned()
        }
        if c.rules.ignore_blank_lines && key.trim().is_empty() {
            continue;
        }
        let mut significance_key = key.clone();
        for re in &c.unimportant {
            significance_key = re.replace_all(&significance_key, "").into_owned()
        }
        out.push(ProjectedLine {
            source_line,
            raw,
            key,
            significance_key,
        });
    }
    TextProjection { lines: out }
}
fn split_lines(text: &str, equivalent: bool) -> Vec<String> {
    if text.is_empty() {
        return vec![];
    }
    if equivalent {
        text.lines().map(str::to_owned).collect()
    } else {
        text.split_inclusive('\n').map(str::to_owned).collect()
    }
}

pub fn source_line_count(text: &str, _line_ending_equivalence: bool) -> usize {
    // Both split modes use LF boundaries. CR affects line contents only.
    text.bytes().filter(|&byte| byte == b'\n').count()
        + usize::from(!text.is_empty() && !text.ends_with('\n'))
}

/// Expands otherwise invisible characters for display only. The returned text
/// must never be written back to a document or used as a comparison key.
pub fn visible_whitespace(text: &str, show_line_ending: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            ' ' => out.push('·'),
            '\t' => out.push_str("→   "),
            '\r' => {}
            '\n' => {
                if show_line_ending {
                    out.push('↵')
                }
            }
            _ => out.push(ch),
        }
    }
    if show_line_ending && !text.ends_with(['\n', '\r']) {
        out.push('¶');
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffRowKind {
    Equal,
    Modified,
    Deleted,
    Inserted,
    /// Source content excluded by an explicit whole-line ignore annotation.
    Ignored,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeImportance {
    Equal,
    Unimportant,
    Important,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntralineRange {
    pub grapheme_start: usize,
    pub grapheme_end: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignedDiffRow {
    pub id: u64,
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: DiffRowKind,
    pub importance: ChangeImportance,
    pub left_ranges: Vec<IntralineRange>,
    pub right_ranges: Vec<IntralineRange>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub id: u64,
    pub start_row: usize,
    pub end_row: usize,
    pub important: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NavigationIndex {
    pub all_difference_rows: Vec<usize>,
    pub important_difference_rows: Vec<usize>,
    pub hunk_boundaries: Vec<usize>,
    pub row_to_hunk: Vec<Option<usize>>,
    /// Deterministic row/side/range order, independent from hunk navigation.
    pub intraline_ranges: Vec<IntralineLocation>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntralineLocation {
    pub row: usize,
    pub side: crate::diff::model::DiffSide,
    pub range: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextComparisonResult {
    pub left_source_id: u64,
    pub right_source_id: u64,
    pub left_revision: u64,
    pub right_revision: u64,
    pub rules_revision: u64,
    pub annotation_revision: u64,
    pub rows: Vec<AlignedDiffRow>,
    pub hunks: Vec<DiffHunk>,
    pub navigation: NavigationIndex,
    pub raw_equal: bool,
    pub equal_under_rules: bool,
}
impl TextComparisonResult {
    pub fn is_stale(
        &self,
        left_source_id: u64,
        right_source_id: u64,
        left_revision: u64,
        right_revision: u64,
        rules_revision: u64,
        annotation_revision: u64,
    ) -> bool {
        self.left_source_id != left_source_id
            || self.right_source_id != right_source_id
            || self.left_revision != left_revision
            || self.right_revision != right_revision
            || self.rules_revision != rules_revision
            || self.annotation_revision != annotation_revision
    }
    pub fn difference_number(&self, row: usize, important_only: bool) -> Option<(usize, usize)> {
        let v = if important_only {
            &self.navigation.important_difference_rows
        } else {
            &self.navigation.all_difference_rows
        };
        v.binary_search(&row).ok().map(|i| (i + 1, v.len()))
    }
    pub fn navigate(
        &self,
        current: Option<usize>,
        direction: NavigationDirection,
        important_only: bool,
        wrap: bool,
    ) -> Option<usize> {
        let v = if important_only {
            &self.navigation.important_difference_rows
        } else {
            &self.navigation.all_difference_rows
        };
        if v.is_empty() {
            return None;
        }
        match direction {
            NavigationDirection::First => v.first().copied(),
            NavigationDirection::Last => v.last().copied(),
            NavigationDirection::Next => {
                let c = current.unwrap_or(usize::MAX);
                v.iter()
                    .copied()
                    .find(|x| *x > c)
                    .or_else(|| wrap.then(|| v[0]))
            }
            NavigationDirection::Previous => {
                let c = current.unwrap_or(usize::MAX);
                v.iter()
                    .rev()
                    .copied()
                    .find(|x| *x < c)
                    .or_else(|| wrap.then(|| *v.last().unwrap()))
            }
        }
    }
    pub fn navigate_intraline(
        &self,
        current: Option<IntralineLocation>,
        direction: NavigationDirection,
        wrap: bool,
    ) -> Option<IntralineLocation> {
        let values = &self.navigation.intraline_ranges;
        if values.is_empty() {
            return None;
        }
        let position = current.and_then(|c| values.iter().position(|x| *x == c));
        match direction {
            NavigationDirection::First => values.first().copied(),
            NavigationDirection::Last => values.last().copied(),
            NavigationDirection::Next => position
                .and_then(|i| values.get(i + 1).copied())
                .or_else(|| {
                    current.and_then(|c| {
                        values.iter().copied().find(|x| {
                            (x.row, side_order(x.side), x.range)
                                > (c.row, side_order(c.side), c.range)
                        })
                    })
                })
                .or_else(|| wrap.then(|| values[0])),
            NavigationDirection::Previous => position
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| values.get(i).copied())
                .or_else(|| {
                    current.and_then(|c| {
                        values.iter().rev().copied().find(|x| {
                            (x.row, side_order(x.side), x.range)
                                < (c.row, side_order(c.side), c.range)
                        })
                    })
                })
                .or_else(|| wrap.then(|| *values.last().unwrap())),
        }
    }
}
fn side_order(side: crate::diff::model::DiffSide) -> u8 {
    match side {
        crate::diff::model::DiffSide::Left => 0,
        crate::diff::model::DiffSide::Right => 1,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowProjectionMode {
    #[default]
    All,
    DifferencesOnly,
    IdenticalOnly,
}

pub const MAX_ROW_PROJECTION_CONTEXT: usize = 20;

/// A presentation-only row map. Entries are logical indices into `rows`; the
/// comparison and its stable row/hunk identities remain untouched.
pub fn row_projection(
    result: &TextComparisonResult,
    mode: RowProjectionMode,
    context: usize,
) -> Vec<usize> {
    if mode == RowProjectionMode::All {
        return (0..result.rows.len()).collect();
    }
    let mut keep = vec![false; result.rows.len()];
    match mode {
        RowProjectionMode::All => unreachable!(),
        RowProjectionMode::DifferencesOnly => {
            for h in &result.hunks {
                let start = h.start_row.saturating_sub(context);
                let end = h.end_row.saturating_add(context).min(result.rows.len());
                keep[start..end].fill(true);
            }
        }
        RowProjectionMode::IdenticalOnly => {
            for (row_index, row) in result.rows.iter().enumerate() {
                if row.kind == DiffRowKind::Equal {
                    keep[row_index] = true;
                }
            }
        }
    }
    keep.into_iter()
        .enumerate()
        .filter_map(|(i, yes)| {
            (yes && (mode != RowProjectionMode::IdenticalOnly
                || result.rows[i].kind != DiffRowKind::Ignored))
                .then_some(i)
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindScope {
    Both,
    Left,
    Right,
    CurrentSide,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMatch {
    pub row: usize,
    pub side: crate::diff::model::DiffSide,
}

pub fn find_matches(
    result: &TextComparisonResult,
    left: &str,
    right: &str,
    needle: &str,
    scope: FindScope,
    active: crate::diff::model::DiffSide,
    case_sensitive: bool,
    projection: Option<&[usize]>,
) -> Vec<FindMatch> {
    if needle.is_empty() {
        return vec![];
    }
    let wanted = |side| match scope {
        FindScope::Both => true,
        FindScope::Left => side == crate::diff::model::DiffSide::Left,
        FindScope::Right => side == crate::diff::model::DiffSide::Right,
        FindScope::CurrentSide => side == active,
    };
    let query = if case_sensitive {
        needle.to_owned()
    } else {
        needle.to_lowercase()
    };
    let allowed = |row: usize| projection.is_none_or(|p| p.binary_search(&row).is_ok());
    let lines = |text: &str, n: usize| text.lines().nth(n).unwrap_or("").to_owned();
    let mut out = vec![];
    for (row, aligned) in result.rows.iter().enumerate().filter(|(i, _)| allowed(*i)) {
        for (side, line) in [
            (crate::diff::model::DiffSide::Left, aligned.left),
            (crate::diff::model::DiffSide::Right, aligned.right),
        ] {
            if wanted(side)
                && line.is_some_and(|n| {
                    let text = lines(
                        if side == crate::diff::model::DiffSide::Left {
                            left
                        } else {
                            right
                        },
                        n,
                    );
                    if case_sensitive {
                        text.contains(&query)
                    } else {
                        text.to_lowercase().contains(&query)
                    }
                })
            {
                out.push(FindMatch { row, side });
            }
        }
    }
    out
}

pub fn navigate_match(
    matches: &[FindMatch],
    current: Option<usize>,
    forward: bool,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if forward {
        current
            .and_then(|c| (c + 1 < matches.len()).then_some(c + 1))
            .or(Some(0))
    } else {
        current
            .and_then(|c| c.checked_sub(1))
            .or(Some(matches.len() - 1))
    }
}

/// Convert a y-coordinate in an aggregated overview to a logical row.
pub fn overview_row(y: f32, height: f32, row_count: usize) -> Option<usize> {
    if row_count == 0 || height <= 0.0 {
        return None;
    }
    Some((((y.clamp(0.0, height) / height) * row_count as f32).floor() as usize).min(row_count - 1))
}

#[derive(Debug, Clone, Copy)]
pub enum NavigationDirection {
    Next,
    Previous,
    First,
    Last,
}

pub fn compare(
    left: &str,
    right: &str,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    intraline_limit: usize,
) -> TextComparisonResult {
    compare_with_alignments(
        left,
        right,
        left_revision,
        right_revision,
        c,
        intraline_limit,
        &[],
    )
    .expect("an unconstrained comparison is always valid")
}

pub fn compare_with_alignments(
    left: &str,
    right: &str,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    intraline_limit: usize,
    anchors: &[ManualTextAlignment],
) -> Result<TextComparisonResult, String> {
    compare_with_annotations(
        left,
        right,
        0,
        0,
        left_revision,
        right_revision,
        c,
        intraline_limit,
        anchors,
        &[],
        &[],
        0,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compare_with_annotations(
    left: &str,
    right: &str,
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    intraline_limit: usize,
    anchors: &[ManualTextAlignment],
    left_ignored: &[IgnoredLineRange],
    right_ignored: &[IgnoredLineRange],
    annotation_revision: u64,
) -> Result<TextComparisonResult, String> {
    let left_count = split_lines(left, c.rules.line_ending_equivalence).len();
    let right_count = split_lines(right, c.rules.line_ending_equivalence).len();
    let left_ignored = normalize_ignored_ranges(left_ignored, left_count)?;
    let right_ignored = normalize_ignored_ranges(right_ignored, right_count)?;
    compare_projected_annotations(
        left,
        right,
        left_source_id,
        right_source_id,
        left_revision,
        right_revision,
        c,
        intraline_limit,
        anchors,
        &left_ignored,
        &right_ignored,
        annotation_revision,
        project(left, c).lines,
        project(right, c).lines,
    )
}

/// Compares using the existing rules projection while removing anchors whose
/// endpoints have become excluded by those rules. Explicitly ignored anchors
/// and malformed anchors remain errors. The removed anchors are returned so
/// the model can update annotation ownership and explain the change.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_with_annotations_pruning_excluded_anchors(
    left: &str,
    right: &str,
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    intraline_limit: usize,
    anchors: &[ManualTextAlignment],
    left_ignored: &[IgnoredLineRange],
    right_ignored: &[IgnoredLineRange],
    annotation_revision: u64,
) -> Result<(TextComparisonResult, Vec<ManualTextAlignment>), String> {
    let left_count = split_lines(left, c.rules.line_ending_equivalence).len();
    let right_count = split_lines(right, c.rules.line_ending_equivalence).len();
    let left_ignored = normalize_ignored_ranges(left_ignored, left_count)?;
    let right_ignored = normalize_ignored_ranges(right_ignored, right_count)?;
    let anchors = validate_manual_alignments(anchors, left_count, right_count)?;
    for anchor in &anchors {
        if line_is_ignored(&left_ignored, anchor.left_line)
            || line_is_ignored(&right_ignored, anchor.right_line)
        {
            return Err(format!(
                "manual alignment at lines {} and {} uses an ignored source line; restore the line before aligning it",
                anchor.left_line + 1,
                anchor.right_line + 1
            ));
        }
    }
    let left_projection = project(left, c).lines;
    let right_projection = project(right, c).lines;
    let mut excluded = Vec::new();
    let mut retained = Vec::with_capacity(anchors.len());
    for anchor in anchors {
        let left_present = left_projection
            .binary_search_by_key(&anchor.left_line, |line| line.source_line)
            .is_ok();
        let right_present = right_projection
            .binary_search_by_key(&anchor.right_line, |line| line.source_line)
            .is_ok();
        if left_present && right_present {
            retained.push(anchor);
        } else {
            excluded.push(anchor);
        }
    }
    let result = compare_projected_annotations(
        left,
        right,
        left_source_id,
        right_source_id,
        left_revision,
        right_revision,
        c,
        intraline_limit,
        &retained,
        &left_ignored,
        &right_ignored,
        annotation_revision,
        left_projection,
        right_projection,
    )?;
    Ok((result, excluded))
}

#[allow(clippy::too_many_arguments)]
fn compare_projected_annotations(
    left: &str,
    right: &str,
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    intraline_limit: usize,
    anchors: &[ManualTextAlignment],
    left_ignored: &[IgnoredLineRange],
    right_ignored: &[IgnoredLineRange],
    annotation_revision: u64,
    left_projection: Vec<ProjectedLine>,
    right_projection: Vec<ProjectedLine>,
) -> Result<TextComparisonResult, String> {
    let left_count = split_lines(left, c.rules.line_ending_equivalence).len();
    let right_count = split_lines(right, c.rules.line_ending_equivalence).len();
    let lp: Vec<_> = left_projection
        .into_iter()
        .filter(|line| !line_is_ignored(left_ignored, line.source_line))
        .collect();
    let rp: Vec<_> = right_projection
        .into_iter()
        .filter(|line| !line_is_ignored(right_ignored, line.source_line))
        .collect();
    let anchors = validate_manual_alignments(anchors, left_count, right_count)?;
    for anchor in &anchors {
        if line_is_ignored(left_ignored, anchor.left_line)
            || line_is_ignored(right_ignored, anchor.right_line)
        {
            return Err(format!(
                "manual alignment at lines {} and {} uses an ignored source line; restore the line before aligning it",
                anchor.left_line + 1,
                anchor.right_line + 1
            ));
        }
    }
    let lk: Vec<_> = lp.iter().map(|x| x.key.as_str()).collect();
    let rk: Vec<_> = rp.iter().map(|x| x.key.as_str()).collect();
    let mut rows = vec![];
    let mut old_start = 0;
    let mut new_start = 0;
    for anchor in anchors.iter().copied() {
        let old_anchor = lp
            .iter()
            .position(|l| l.source_line == anchor.left_line)
            .ok_or_else(|| {
                format!(
                    "left anchor line {} is excluded by comparison rules",
                    anchor.left_line + 1
                )
            })?;
        let new_anchor = rp
            .iter()
            .position(|l| l.source_line == anchor.right_line)
            .ok_or_else(|| {
                format!(
                    "right anchor line {} is excluded by comparison rules",
                    anchor.right_line + 1
                )
            })?;
        append_ops(
            &mut rows,
            &lp,
            &rp,
            old_start,
            old_anchor,
            new_start,
            new_anchor,
            intraline_limit,
        );
        let kind = if lp[old_anchor].raw == rp[new_anchor].raw {
            DiffRowKind::Equal
        } else {
            DiffRowKind::Modified
        };
        push_row(
            &mut rows,
            Some(&lp[old_anchor]),
            Some(&rp[new_anchor]),
            kind,
            intraline_limit,
        );
        old_start = old_anchor + 1;
        new_start = new_anchor + 1;
    }
    append_ops(
        &mut rows,
        &lp,
        &rp,
        old_start,
        lp.len(),
        new_start,
        rp.len(),
        intraline_limit,
    );
    reinsert_ignored_rows(
        &mut rows,
        left,
        right,
        c.rules.line_ending_equivalence,
        left_ignored,
        right_ignored,
    );
    Ok(finish_comparison(
        left,
        right,
        left_source_id,
        right_source_id,
        left_revision,
        right_revision,
        c,
        annotation_revision,
        lk,
        rk,
        rows,
    ))
}

fn reinsert_ignored_rows(
    rows: &mut Vec<AlignedDiffRow>,
    left: &str,
    right: &str,
    line_ending_equivalence: bool,
    left_ignored: &[IgnoredLineRange],
    right_ignored: &[IgnoredLineRange],
) {
    #[derive(Clone, Copy)]
    struct Insertion {
        before_row: usize,
        side: crate::diff::model::DiffSide,
        source_line: usize,
    }
    let mut side_insertions: [Vec<Insertion>; 2] = [Vec::new(), Vec::new()];
    for (side_index, (side, text, ranges)) in [
        (crate::diff::model::DiffSide::Left, left, left_ignored),
        (crate::diff::model::DiffSide::Right, right, right_ignored),
    ]
    .into_iter()
    .enumerate()
    {
        let source_line_count = split_lines(text, line_ending_equivalence).len();
        let mut row_cursor = 0;
        // Ranges are normalized and visited in source order, so each cursor only advances.
        // Each row is inspected at most once per side, plus one check per ignored line.
        for source_line in ranges
            .iter()
            .flat_map(|range| range.start..range.end)
            .filter(|line| *line < source_line_count)
        {
            while row_cursor < rows.len() {
                let coordinate = match side {
                    crate::diff::model::DiffSide::Left => rows[row_cursor].left,
                    crate::diff::model::DiffSide::Right => rows[row_cursor].right,
                };
                if coordinate.is_some_and(|line| line >= source_line) {
                    break;
                }
                row_cursor += 1;
            }
            side_insertions[side_index].push(Insertion {
                before_row: row_cursor,
                side,
                source_line,
            });
        }
    }
    let insertion_key = |insertion: &Insertion| {
        (
            insertion.before_row,
            match insertion.side {
                crate::diff::model::DiffSide::Left => 0,
                crate::diff::model::DiffSide::Right => 1,
            },
            insertion.source_line,
        )
    };
    let mut left_insertions = side_insertions[0].iter().copied().peekable();
    let mut right_insertions = side_insertions[1].iter().copied().peekable();
    let mut insertions = Vec::with_capacity(side_insertions[0].len() + side_insertions[1].len());
    loop {
        match (left_insertions.peek(), right_insertions.peek()) {
            (Some(left), Some(right)) if insertion_key(left) <= insertion_key(right) => {
                insertions.push(left_insertions.next().unwrap());
            }
            (Some(_), Some(_)) => {
                insertions.push(right_insertions.next().unwrap());
            }
            (Some(_), None) => insertions.push(left_insertions.next().unwrap()),
            (None, Some(_)) => insertions.push(right_insertions.next().unwrap()),
            (None, None) => break,
        }
    }
    let mut merged = Vec::with_capacity(rows.len() + insertions.len());
    let mut insertions = insertions.into_iter().peekable();
    for before_row in 0..=rows.len() {
        while insertions
            .peek()
            .is_some_and(|insertion| insertion.before_row == before_row)
        {
            let insertion = insertions.next().unwrap();
            merged.push(AlignedDiffRow {
                id: 0,
                left: (insertion.side == crate::diff::model::DiffSide::Left)
                    .then_some(insertion.source_line),
                right: (insertion.side == crate::diff::model::DiffSide::Right)
                    .then_some(insertion.source_line),
                kind: DiffRowKind::Ignored,
                importance: ChangeImportance::Equal,
                left_ranges: Vec::new(),
                right_ranges: Vec::new(),
            });
        }
        if let Some(row) = rows.get(before_row) {
            merged.push(row.clone());
        }
    }
    *rows = merged;
}

fn append_ops(
    rows: &mut Vec<AlignedDiffRow>,
    lp: &[ProjectedLine],
    rp: &[ProjectedLine],
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
    intraline_limit: usize,
) {
    let lk: Vec<_> = lp[old_start..old_end]
        .iter()
        .map(|x| x.key.as_str())
        .collect();
    let rk: Vec<_> = rp[new_start..new_end]
        .iter()
        .map(|x| x.key.as_str())
        .collect();
    let ops = capture_diff_slices(Algorithm::Myers, &lk, &rk);
    for op in ops {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for z in 0..len {
                    let old_index = old_start + old_index;
                    let new_index = new_start + new_index;
                    let kind = if lp[old_index + z].raw == rp[new_index + z].raw {
                        DiffRowKind::Equal
                    } else {
                        DiffRowKind::Modified
                    };
                    push_row(
                        rows,
                        Some(&lp[old_index + z]),
                        Some(&rp[new_index + z]),
                        kind,
                        intraline_limit,
                    )
                }
            }
            DiffOp::Delete {
                old_index,
                old_len,
                new_index: _,
            } => {
                let old_index = old_start + old_index;
                for z in 0..old_len {
                    push_row(
                        rows,
                        Some(&lp[old_index + z]),
                        None,
                        DiffRowKind::Deleted,
                        intraline_limit,
                    )
                }
            }
            DiffOp::Insert {
                old_index: _,
                new_index,
                new_len,
            } => {
                let new_index = new_start + new_index;
                for z in 0..new_len {
                    push_row(
                        rows,
                        None,
                        Some(&rp[new_index + z]),
                        DiffRowKind::Inserted,
                        intraline_limit,
                    )
                }
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let old_index = old_start + old_index;
                let new_index = new_start + new_index;
                let paired = old_len.min(new_len);
                for z in 0..paired {
                    push_row(
                        rows,
                        Some(&lp[old_index + z]),
                        Some(&rp[new_index + z]),
                        DiffRowKind::Modified,
                        intraline_limit,
                    )
                }
                for z in paired..old_len {
                    push_row(
                        rows,
                        Some(&lp[old_index + z]),
                        None,
                        DiffRowKind::Deleted,
                        intraline_limit,
                    )
                }
                for z in paired..new_len {
                    push_row(
                        rows,
                        None,
                        Some(&rp[new_index + z]),
                        DiffRowKind::Inserted,
                        intraline_limit,
                    )
                }
            }
        }
    }
}

fn finish_comparison(
    left: &str,
    right: &str,
    left_source_id: u64,
    right_source_id: u64,
    left_revision: u64,
    right_revision: u64,
    c: &CompiledRules,
    annotation_revision: u64,
    lk: Vec<&str>,
    rk: Vec<&str>,
    mut rows: Vec<AlignedDiffRow>,
) -> TextComparisonResult {
    for (i, r) in rows.iter_mut().enumerate() {
        r.id = stable_id(&(r.left, r.right, r.kind, i));
    }
    let mut hunks = vec![];
    let mut i = 0;
    while i < rows.len() {
        if matches!(rows[i].kind, DiffRowKind::Equal | DiffRowKind::Ignored) {
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && !matches!(rows[i].kind, DiffRowKind::Equal | DiffRowKind::Ignored) {
            i += 1
        }
        let important = rows[start..i]
            .iter()
            .any(|r| r.importance == ChangeImportance::Important);
        hunks.push(DiffHunk {
            id: stable_id(&(start, i, rows[start].left, rows[start].right)),
            start_row: start,
            end_row: i,
            important,
        });
    }
    let mut nav = NavigationIndex {
        row_to_hunk: vec![None; rows.len()],
        ..Default::default()
    };
    for (hi, h) in hunks.iter().enumerate() {
        nav.hunk_boundaries.push(h.start_row);
        for row in h.start_row..h.end_row {
            nav.row_to_hunk[row] = Some(hi);
            nav.all_difference_rows.push(row);
            if rows[row].importance == ChangeImportance::Important {
                nav.important_difference_rows.push(row)
            }
        }
    }
    for (row, value) in rows.iter().enumerate() {
        for range in 0..value.left_ranges.len() {
            nav.intraline_ranges.push(IntralineLocation {
                row,
                side: crate::diff::model::DiffSide::Left,
                range,
            });
        }
        for range in 0..value.right_ranges.len() {
            nav.intraline_ranges.push(IntralineLocation {
                row,
                side: crate::diff::model::DiffSide::Right,
                range,
            });
        }
    }
    TextComparisonResult {
        left_source_id,
        right_source_id,
        left_revision,
        right_revision,
        rules_revision: c.revision,
        annotation_revision,
        raw_equal: left == right,
        equal_under_rules: lk == rk,
        rows,
        hunks,
        navigation: nav,
    }
}

fn push_row(
    rows: &mut Vec<AlignedDiffRow>,
    l: Option<&ProjectedLine>,
    r: Option<&ProjectedLine>,
    kind: DiffRowKind,
    limit: usize,
) {
    let importance = match (l, r) {
        (Some(a), Some(b)) if a.raw == b.raw => ChangeImportance::Equal,
        (Some(a), Some(b)) if a.significance_key == b.significance_key => {
            ChangeImportance::Unimportant
        }
        _ => ChangeImportance::Important,
    };
    let (mut lr, mut rr) = (vec![], vec![]);
    if kind == DiffRowKind::Modified
        && let (Some(a), Some(b)) = (l, r)
        && a.raw.len() <= limit
        && b.raw.len() <= limit
    {
        (lr, rr) = intraline(&a.raw, &b.raw)
    }
    rows.push(AlignedDiffRow {
        id: 0,
        left: l.map(|x| x.source_line),
        right: r.map(|x| x.source_line),
        kind,
        importance,
        left_ranges: lr,
        right_ranges: rr,
    })
}
fn intraline(a: &str, b: &str) -> (Vec<IntralineRange>, Vec<IntralineRange>) {
    let ag: Vec<&str> = a.graphemes(true).collect();
    let bg: Vec<&str> = b.graphemes(true).collect();
    let mut ar = vec![];
    let mut br = vec![];
    for op in capture_diff_slices(Algorithm::Myers, &ag, &bg) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => ar.push(range(a, &ag, old_index, old_len)),
            DiffOp::Insert {
                new_index, new_len, ..
            } => br.push(range(b, &bg, new_index, new_len)),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                ar.push(range(a, &ag, old_index, old_len));
                br.push(range(b, &bg, new_index, new_len))
            }
        }
    }
    (ar, br)
}
fn range(s: &str, g: &[&str], start: usize, len: usize) -> IntralineRange {
    let byte_start = g[..start].iter().map(|x| x.len()).sum();
    let byte_end = byte_start + g[start..start + len].iter().map(|x| x.len()).sum::<usize>();
    debug_assert!(s.is_char_boundary(byte_start) && s.is_char_boundary(byte_end));
    IntralineRange {
        grapheme_start: start,
        grapheme_end: start + len,
        byte_start,
        byte_end,
    }
}
fn stable_id<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_anchor_validation_rejects_duplicates_bounds_and_crossing() {
        let a = |l, r| ManualTextAlignment {
            left_line: l,
            right_line: r,
        };
        assert!(
            validate_manual_alignments(&[a(0, 0), a(0, 1)], 3, 3)
                .unwrap_err()
                .contains("duplicate left")
        );
        assert!(
            validate_manual_alignments(&[a(3, 0)], 3, 3)
                .unwrap_err()
                .contains("out of bounds")
        );
        assert!(
            validate_manual_alignments(&[a(0, 2), a(2, 0)], 3, 3)
                .unwrap_err()
                .contains("crossing")
        );
    }

    #[test]
    fn anchors_constrain_segments_without_mutating_sources() {
        let left = "start\nalpha\nbeta\nend".to_owned();
        let right = "start\nbeta\nalpha\nend".to_owned();
        let before = (left.clone(), right.clone());
        let c = CompiledRules::compile(&TextComparisonRules::default()).unwrap();
        let result = compare_with_alignments(
            &left,
            &right,
            1,
            1,
            &c,
            4096,
            &[ManualTextAlignment {
                left_line: 1,
                right_line: 2,
            }],
        )
        .unwrap();
        assert!(
            result
                .rows
                .iter()
                .any(|r| r.left == Some(1) && r.right == Some(2))
        );
        assert_eq!((left, right), before);
    }

    #[test]
    fn visible_whitespace_is_presentation_only() {
        let source = "a b\tc";
        assert_eq!(visible_whitespace(source, true), "a·b→   c¶");
        assert_eq!(source, "a b\tc");
    }

    #[test]
    fn ignored_lines_keep_raw_equality_separate_from_effective_comparison() {
        let c = CompiledRules::compile(&TextComparisonRules::default()).unwrap();
        let range = |start, end| IgnoredLineRange { start, end };

        let one_sided = compare_with_annotations(
            "keep\nextra\nend",
            "keep\nend",
            10,
            11,
            2,
            3,
            &c,
            4096,
            &[],
            &[range(1, 2)],
            &[],
            1,
        )
        .unwrap();
        assert!(one_sided.equal_under_rules);
        assert!(!one_sided.raw_equal);
        assert!(one_sided.rows.iter().any(|row| {
            row.kind == DiffRowKind::Ignored && row.left == Some(1) && row.right.is_none()
        }));
        assert!(one_sided.navigation.all_difference_rows.is_empty());

        let both_sides = compare_with_annotations(
            "keep\nold\nend",
            "keep\nnew\nend",
            10,
            11,
            2,
            3,
            &c,
            4096,
            &[],
            &[range(1, 2)],
            &[range(1, 2)],
            1,
        )
        .unwrap();
        assert!(both_sides.equal_under_rules);
        assert!(!both_sides.raw_equal);
        assert_eq!(
            both_sides
                .rows
                .iter()
                .filter(|row| row.kind == DiffRowKind::Ignored)
                .count(),
            2
        );

        let one_side_only = compare_with_annotations(
            "keep\nold\nend",
            "keep\nnew\nend",
            10,
            11,
            2,
            3,
            &c,
            4096,
            &[],
            &[range(1, 2)],
            &[],
            1,
        )
        .unwrap();
        assert!(!one_side_only.equal_under_rules);
        assert!(one_side_only.rows.iter().any(|row| {
            row.right == Some(1)
                && matches!(row.kind, DiffRowKind::Inserted | DiffRowKind::Modified)
                && row.kind != DiffRowKind::Ignored
        }));

        let real_change_after_gap = compare_with_annotations(
            "keep\nnoise\nleft",
            "keep\nother\nright",
            10,
            11,
            2,
            3,
            &c,
            4096,
            &[],
            &[range(1, 2)],
            &[range(1, 2)],
            1,
        )
        .unwrap();
        assert!(!real_change_after_gap.equal_under_rules);
        assert_eq!(real_change_after_gap.hunks.len(), 1);
        let final_difference = real_change_after_gap
            .rows
            .iter()
            .position(|row| row.left == Some(2) && row.right == Some(2))
            .unwrap();
        assert_eq!(
            real_change_after_gap.navigation.row_to_hunk[final_difference],
            Some(0)
        );
        assert!(
            real_change_after_gap
                .navigation
                .all_difference_rows
                .contains(&final_difference)
        );
    }

    #[test]
    fn ignored_lines_ranges_normalize_and_anchor_endpoints_are_rejected() {
        let normalized = normalize_ignored_ranges(
            &[
                IgnoredLineRange { start: 3, end: 4 },
                IgnoredLineRange { start: 1, end: 3 },
                IgnoredLineRange { start: 7, end: 8 },
            ],
            8,
        )
        .unwrap();
        assert_eq!(
            normalized,
            [
                IgnoredLineRange { start: 1, end: 4 },
                IgnoredLineRange { start: 7, end: 8 }
            ]
        );
        assert!(normalize_ignored_ranges(&[IgnoredLineRange { start: 4, end: 4 }], 8).is_err());
        assert!(normalize_ignored_ranges(&[IgnoredLineRange { start: 0, end: 9 }], 8).is_err());

        let rules = CompiledRules::compile(&TextComparisonRules::default()).unwrap();
        let error = compare_with_annotations(
            "a\nb",
            "a\nb",
            1,
            2,
            0,
            0,
            &rules,
            10,
            &[ManualTextAlignment {
                left_line: 1,
                right_line: 1,
            }],
            &[IgnoredLineRange { start: 1, end: 2 }],
            &[],
            1,
        )
        .unwrap_err();
        assert!(error.contains("ignored source line"));
    }

    #[test]
    fn ignored_lines_remain_distinct_from_regex_unimportant_rows_and_cover_empty_text() {
        let rules = TextComparisonRules {
            unimportant_sections: vec!["noise|other".into()],
            ..Default::default()
        };
        let compiled = CompiledRules::compile(&rules).unwrap();
        let mixed = compare_with_annotations(
            "noise\nignored\nleft",
            "other\nignored\nright",
            4,
            5,
            0,
            0,
            &compiled,
            100,
            &[],
            &[IgnoredLineRange { start: 1, end: 2 }],
            &[IgnoredLineRange { start: 1, end: 2 }],
            1,
        )
        .unwrap();
        assert!(mixed.rows.iter().any(|row| {
            row.kind == DiffRowKind::Modified && row.importance == ChangeImportance::Unimportant
        }));
        assert_eq!(
            mixed
                .rows
                .iter()
                .filter(|row| row.kind == DiffRowKind::Ignored)
                .count(),
            2
        );

        let empty =
            compare_with_annotations("", "", 1, 2, 0, 0, &compiled, 100, &[], &[], &[], 0).unwrap();
        assert!(empty.raw_equal);
        assert!(empty.equal_under_rules);
        assert!(empty.rows.is_empty());

        let all_ignored = compare_with_annotations(
            "a\nb\n",
            "a\nc\n",
            1,
            2,
            0,
            0,
            &CompiledRules::compile(&TextComparisonRules::default()).unwrap(),
            100,
            &[],
            &[IgnoredLineRange { start: 0, end: 2 }],
            &[IgnoredLineRange { start: 0, end: 2 }],
            1,
        )
        .unwrap();
        assert!(all_ignored.equal_under_rules);
        assert!(all_ignored.hunks.is_empty());
        assert!(all_ignored.navigation.all_difference_rows.is_empty());
        assert!(
            all_ignored
                .rows
                .iter()
                .all(|row| row.kind == DiffRowKind::Ignored)
        );
    }

    #[test]
    fn ignored_lines_reinsertion_handles_large_ranges_in_source_order() {
        const PAIRS: usize = 8_192;
        let mut source_lines = Vec::with_capacity(PAIRS * 2);
        let mut ignored = Vec::with_capacity(PAIRS);
        for pair in 0..PAIRS {
            source_lines.push(format!("noise-{pair}"));
            source_lines.push(format!("visible-{pair}"));
            ignored.push(IgnoredLineRange {
                start: pair * 2,
                end: pair * 2 + 1,
            });
        }
        let source = source_lines.join("\n");
        let compiled = CompiledRules::compile(&TextComparisonRules::default()).unwrap();

        let comparison = compare_with_annotations(
            &source,
            &source,
            20,
            21,
            0,
            0,
            &compiled,
            100,
            &[],
            &ignored,
            &ignored,
            1,
        )
        .unwrap();

        assert!(comparison.raw_equal);
        assert!(comparison.equal_under_rules);
        assert!(comparison.hunks.is_empty());
        assert!(comparison.navigation.all_difference_rows.is_empty());
        assert_eq!(comparison.rows.len(), PAIRS * 3);
        assert_eq!(
            comparison
                .rows
                .iter()
                .filter(|row| row.kind == DiffRowKind::Ignored)
                .count(),
            PAIRS * 2
        );
        for side in [
            crate::diff::model::DiffSide::Left,
            crate::diff::model::DiffSide::Right,
        ] {
            let mut previous = None;
            for row in &comparison.rows {
                let source_line = match side {
                    crate::diff::model::DiffSide::Left => row.left,
                    crate::diff::model::DiffSide::Right => row.right,
                };
                if let Some(source_line) = source_line {
                    assert!(previous.is_none_or(|previous| source_line > previous));
                    previous = Some(source_line);
                }
            }
            assert_eq!(previous, Some(PAIRS * 2 - 1));
        }
    }

    #[test]
    fn projection_does_not_mutate() {
        let s = " A \n\nB".to_string();
        let mut r = TextComparisonRules::default();
        r.ignore_blank_lines = true;
        r.ignore_leading_whitespace = true;
        r.ignore_trailing_whitespace = true;
        let c = CompiledRules::compile(&r).unwrap();
        let p = project(&s, &c);
        assert_eq!(s, " A \n\nB");
        assert_eq!(
            p.lines.iter().map(|x| x.source_line).collect::<Vec<_>>(),
            [0, 2]
        )
    }
    #[test]
    fn unicode_ranges_are_boundaries() {
        let c = CompiledRules::compile(&TextComparisonRules::default()).unwrap();
        let d = compare("a👨‍👩‍👧x", "a👨‍👩‍👧y", 1, 2, &c, 100);
        for x in d.rows[0].left_ranges.iter().chain(&d.rows[0].right_ranges) {
            assert!(
                if d.rows[0].left_ranges.contains(x) {
                    "a👨‍👩‍👧x"
                } else {
                    "a👨‍👩‍👧y"
                }
                .is_char_boundary(x.byte_start)
            )
        }
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    fn compared(left: &str, right: &str) -> TextComparisonResult {
        compare(
            left,
            right,
            0,
            0,
            &CompiledRules::compile(&Default::default()).unwrap(),
            4096,
        )
    }
    #[test]
    fn context_projection_merges_nearby_hunks_and_clamps_boundaries() {
        let c = compared("a\nb\nc\nd\ne\nf", "A\nb\nc\nD\ne\nF");
        assert_eq!(
            row_projection(&c, RowProjectionMode::DifferencesOnly, 0),
            vec![0, 3, 5]
        );
        assert_eq!(
            row_projection(&c, RowProjectionMode::DifferencesOnly, 1),
            vec![0, 1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn m3c_identical_projection_excludes_ignored_rows_and_keeps_results_unchanged() {
        let compiled = CompiledRules::compile(&TextComparisonRules::default()).unwrap();
        let c = compare_with_annotations(
            "same\nnoise\nleft",
            "same\nnoise\nright",
            1,
            2,
            3,
            4,
            &compiled,
            100,
            &[],
            &[IgnoredLineRange { start: 1, end: 2 }],
            &[IgnoredLineRange { start: 1, end: 2 }],
            5,
        )
        .unwrap();
        let before = c.clone();
        let identical = row_projection(&c, RowProjectionMode::IdenticalOnly, 0);
        assert!(!identical.is_empty());
        assert!(
            identical
                .iter()
                .all(|&row| c.rows[row].kind == DiffRowKind::Equal)
        );
        let context = row_projection(&c, RowProjectionMode::IdenticalOnly, 1);
        assert!(
            context
                .iter()
                .all(|&row| c.rows[row].kind == DiffRowKind::Equal)
        );
        assert_eq!(c.rows, before.rows);
        assert_eq!(c.hunks, before.hunks);
        assert_eq!(c.navigation, before.navigation);

        let no_identical = compared("left", "right");
        assert!(row_projection(&no_identical, RowProjectionMode::IdenticalOnly, 0).is_empty());
        assert!(
            row_projection(&no_identical, RowProjectionMode::IdenticalOnly, usize::MAX).is_empty()
        );
    }
    #[test]
    fn projection_preserves_row_and_hunk_identity() {
        let c = compared("a\nb\nc", "a\nB\nc");
        let p = row_projection(&c, RowProjectionMode::DifferencesOnly, 0);
        assert_eq!(c.rows[p[0]].id, c.rows[1].id);
        assert_eq!(
            c.hunks[c.navigation.row_to_hunk[p[0]].unwrap()].id,
            c.hunks[0].id
        );
    }
    #[test]
    fn find_scopes_case_and_wrapping_are_independent() {
        let c = compared("Needle\nx", "needle\ny");
        let sensitive = find_matches(
            &c,
            "Needle\nx",
            "needle\ny",
            "Needle",
            FindScope::Both,
            crate::diff::model::DiffSide::Left,
            true,
            None,
        );
        assert_eq!(sensitive.len(), 1);
        let insensitive = find_matches(
            &c,
            "Needle\nx",
            "needle\ny",
            "needle",
            FindScope::CurrentSide,
            crate::diff::model::DiffSide::Right,
            false,
            None,
        );
        assert_eq!(insensitive.len(), 1);
        assert_eq!(navigate_match(&insensitive, None, true), Some(0));
        assert_eq!(navigate_match(&insensitive, Some(0), true), Some(0));
        assert_eq!(navigate_match(&insensitive, Some(0), false), Some(0));
        assert_eq!(
            c.navigate(None, NavigationDirection::First, false, true),
            Some(0)
        );
    }
    #[test]
    fn overview_maps_coordinates() {
        assert_eq!(overview_row(0.0, 100.0, 10), Some(0));
        assert_eq!(overview_row(99.0, 100.0, 10), Some(9));
        assert_eq!(overview_row(1.0, 0.0, 10), None);
    }

    #[::core::prelude::v1::test]
    fn source_line_count_matches_both_split_modes() {
        for text in ["", "\r", "a\rb", "\n", "\r\n", "a\r\nb\r\n", "a\n\n", "\n\r", "a\nb", "🙂\r\n\nlast"] {
            for equivalent in [false, true] {
                assert_eq!(source_line_count(text, equivalent), split_lines(text, equivalent).len(), "{text:?}");
            }
        }
    }
}
