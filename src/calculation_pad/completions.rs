//! Shared source classifier for Calculation Pad editor completions.

use std::ops::Range;

/// One completion candidate, with all ranges and cursor positions measured in
/// UTF-8 byte offsets into the original source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalculationPadSuggestion {
    pub label: String,
    pub insertion: String,
    pub replacement: Range<usize>,
    pub cursor: usize,
}

/// Find the stock ordered completion candidates at a source caret.
///
/// The caller owns whether to display the candidates and how the selected
/// insertion is applied. This classifier only reads source and preserves the
/// stock replacement, insertion, caret, ordering, and eight-item limit.
pub fn completion_suggestions(source: &str, caret: usize) -> Vec<CalculationPadSuggestion> {
    let Some(prefix) = source.get(..caret) else {
        return Vec::new();
    };
    let analysis = super::SourceAnalysis::new(source);
    let protected = analysis.protected.iter().find(|span| {
        span.range.start <= caret
            && (caret < span.range.end
                || caret == span.range.end
                    && match span.kind {
                        super::ProtectedKind::Comment => true,
                        super::ProtectedKind::Braced => {
                            !source[span.range.clone()].ends_with('}')
                        }
                        super::ProtectedKind::Quoted => {
                            !source[span.range.clone()].ends_with('"')
                        }
                    })
    });
    if protected.is_some_and(|span| span.kind != super::ProtectedKind::Braced) {
        return Vec::new();
    }
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let line = &prefix[line_start..];
    if line.trim_start().starts_with('#') || line.trim_start().starts_with("//") {
        return Vec::new();
    }
    let braced = protected
        .filter(|span| span.kind == super::ProtectedKind::Braced)
        .map(|span| span.range.start - line_start);
    let start = braced.unwrap_or_else(|| {
        line.char_indices()
            .rev()
            .find_map(|(index, ch)| {
                (!(ch.is_alphanumeric() || ch == '_')).then_some(index + ch.len_utf8())
            })
            .unwrap_or(0)
    });
    let fragment = &line[start..];
    if fragment.is_empty() {
        return Vec::new();
    }
    let end = if braced.is_some() {
        source[caret..]
            .find('}')
            .filter(|end| !source[caret..caret + end].contains('\n'))
            .map_or(caret, |end| caret + end + 1)
    } else {
        caret
            + source[caret..]
                .chars()
                .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                .map(char::len_utf8)
                .sum::<usize>()
    };
    let replacement = line_start + start..end;
    let mut output = Vec::new();
    let scope = super::editor_function_scope(source, caret);
    let callback_position = super::parameter_hint_at(source, replacement.start)
        .is_some_and(|hint| hint.callback && hint.argument == 1);
    if callback_position && braced.is_none() {
        return scope
            .declarations
            .iter()
            .filter(|function| {
                function.valid
                    && function.line < scope.owner_line
                    && function.name.starts_with(fragment)
                    && function.name != fragment
            })
            .take(8)
            .map(|function| CalculationPadSuggestion {
                label: function.name.clone(),
                insertion: function.name.clone(),
                replacement: replacement.clone(),
                cursor: replacement.start + function.name.len(),
            })
            .collect();
    }
    for name in super::editor_bindings(source, caret, &scope) {
        if name.starts_with(fragment) && name != fragment {
            let cursor = replacement.start + name.len();
            output.push(CalculationPadSuggestion {
                label: name.clone(),
                insertion: name,
                replacement: replacement.clone(),
                cursor,
            });
        }
    }
    if braced.is_none() {
        for function in scope
            .declarations
            .iter()
            .filter(|function| function.valid && function.line < scope.owner_line)
        {
            if function.name.starts_with(fragment) && function.name != fragment {
                let has_call = source[end..].trim_start().starts_with('(');
                let insertion = if has_call {
                    function.name.clone()
                } else {
                    format!("{}()", function.name)
                };
                let cursor = replacement.start + function.name.len() + usize::from(!has_call);
                output.push(CalculationPadSuggestion {
                    label: format!("{}()", function.name),
                    insertion,
                    replacement: replacement.clone(),
                    cursor,
                });
            }
        }
        for function in super::FUNCTIONS {
            let name = function.name;
            if name.starts_with(fragment) && name != fragment {
                let suffix = source[caret..]
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                    .map(char::len_utf8)
                    .sum::<usize>();
                let end = caret + suffix;
                let has_call = source[end..].trim_start().starts_with('(');
                let insertion = if has_call {
                    name.to_owned()
                } else {
                    format!("{name}()")
                };
                let cursor = replacement.start + name.len() + usize::from(!has_call);
                output.push(CalculationPadSuggestion {
                    label: name.to_owned(),
                    insertion,
                    replacement: replacement.start..end,
                    cursor,
                });
            }
        }
    }
    output.truncate(8);
    output
}

#[cfg(test)]
mod tests {
    use super::completion_suggestions;

    #[test]
    fn completion_preserves_unicode_byte_ranges_and_existing_call_parentheses() {
        let source = "雪 + squareroot(9)";
        let caret = source.find("squareroot").unwrap() + 2;
        let suggestion = completion_suggestions(source, caret)
            .into_iter()
            .find(|suggestion| suggestion.label == "sqrt")
            .unwrap();
        assert_eq!(suggestion.replacement, source.find("squareroot").unwrap()..source.find("squareroot").unwrap() + 10);
        assert_eq!(suggestion.insertion, "sqrt");
        assert_eq!(suggestion.cursor, suggestion.replacement.start + "sqrt".len());
    }

    #[test]
    fn callback_completion_respects_user_function_shadowing() {
        let source = "fn scale(value) = value * 2\nmap([1], sc";
        let suggestions = completion_suggestions(source, source.len());
        assert!(suggestions.iter().any(|suggestion| suggestion.insertion == "scale"));
        assert!(suggestions.iter().all(|suggestion| !suggestion.insertion.ends_with("()")));

        let shadowed =
            "fn scale(value) = value * 2\nfn map(vector, scale) = vector + scale\nmap(1, sc";
        let suggestions = completion_suggestions(shadowed, shadowed.len());
        assert!(suggestions.iter().any(|suggestion| suggestion.insertion == "scale()"));
    }

    #[test]
    fn comments_and_out_of_range_carets_have_no_completions() {
        assert!(completion_suggestions("# round(1,", 10).is_empty());
        assert!(completion_suggestions("round(1,", 100).is_empty());
    }
}
