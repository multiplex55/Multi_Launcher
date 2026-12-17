//! Syntax highlighting shared by the Calculation Pad frontends.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Presentation classes for the canonical Pad source classifier.
pub enum SyntaxKind {
    Text,
    Number,
    Name,
    Call,
    Keyword,
    Constant,
    Operator,
    Comment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// A syntax class and its UTF-8 byte range in the authoritative source.
pub struct SyntaxSpan {
    pub range: Range<usize>,
    pub kind: SyntaxKind,
}

/// Classify the original source without projecting, formatting, or editing it.
pub fn syntax_spans(source: &str) -> Vec<SyntaxSpan> {
    let mut spans = Vec::new();
    let analysis = crate::calculation_pad::SourceAnalysis::new(source);
    let functions = crate::calculation_pad::editor_function_scope(source, source.len());
    let callbacks = crate::calculation_pad::editor_callback_ranges(source);
    let mut protected_spans = analysis.protected.iter().peekable();
    let mut offset = 0;
    for (line_index, line) in source.split_inclusive('\n').enumerate() {
        let mut pos = 0;
        while pos < line.len() {
            let start = pos;
            if protected_spans.peek().is_some_and(|span| span.range.start == offset + pos) {
                let protected = protected_spans.next().unwrap();
                pos = protected.range.end - offset;
                let kind = match protected.kind {
                    crate::calculation_pad::ProtectedKind::Comment => SyntaxKind::Comment,
                    crate::calculation_pad::ProtectedKind::Braced => SyntaxKind::Name,
                    crate::calculation_pad::ProtectedKind::Quoted => SyntaxKind::Text,
                };
                spans.push(SyntaxSpan { range: offset + start..offset + pos, kind });
                continue;
            }
            let ch = line[pos..].chars().next().unwrap();
            pos += ch.len_utf8();
            let kind = if ch == '{' {
                if let Some(end) = line[pos..].find('}') {
                    pos += end + 1;
                }
                SyntaxKind::Name
            } else if ch.is_ascii_digit()
                || ch == '.' && line[pos..].starts_with(|c: char| c.is_ascii_digit())
            {
                while let Some(next) = line[pos..].chars().next() {
                    if !(next.is_ascii_alphanumeric() || matches!(next, '.' | '_')) {
                        break;
                    }
                    pos += next.len_utf8();
                }
                SyntaxKind::Number
            } else if ch.is_alphabetic() || ch == '_' {
                while let Some(next) = line[pos..].chars().next() {
                    if !(next.is_alphanumeric() || next == '_') {
                        break;
                    }
                    pos += next.len_utf8();
                }
                let token = &line[start..pos];
                let token_range = offset + start..offset + pos;
                let physical_owner = analysis.rows.get(line_index).map_or(line_index, |row| row.owner.unwrap_or(line_index));
                let owner_line = functions.declarations.iter()
                    .find(|function| function.body_ranges.iter().any(|range| range.contains(&token_range.start)))
                    .map_or(physical_owner, |function| function.line);
                let contextual_control = analysis.rows.get(line_index).is_some_and(|row| {
                    row.owner.is_none()
                        && crate::calculation_pad::editor_control_keyword(&row.text) == Some(token)
                        && token_range.start == row.range.start + row.text.len() - row.text.trim_start().len()
                });
                if contextual_control || matches!(token, "for" | "in") || functions.declarations.iter().any(|function| function.keyword_range == token_range) {
                    SyntaxKind::Keyword
                } else if functions.declarations.iter().any(|function| function.parameter_ranges.contains(&token_range)) {
                    SyntaxKind::Name
                } else if matches!(token, "true" | "false" | "PI" | "E") {
                    SyntaxKind::Constant
                } else if matches!(token, "and" | "or" | "xor" | "shl" | "shr" | "mod")
                    && !line[pos..].trim_start().starts_with('(')
                {
                    SyntaxKind::Operator
                } else if callbacks.contains(&token_range)
                    || functions.declarations.iter().any(|function| function.name_range == token_range)
                    || line[pos..].trim_start().starts_with('(')
                        && (crate::calculation_pad::function_signature_help(token).is_some()
                            || functions.declarations.iter().any(|function| function.valid && function.line < owner_line && function.name == token))
                {
                    SyntaxKind::Call
                } else {
                    SyntaxKind::Name
                }
            } else if "+-*/%^=<>!&|~".contains(ch) {
                SyntaxKind::Operator
            } else {
                SyntaxKind::Text
            };
            spans.push(SyntaxSpan {
                range: offset + start..offset + pos,
                kind,
            });
        }
        offset += line.len();
    }
    spans
}
