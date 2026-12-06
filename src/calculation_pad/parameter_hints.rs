//! Shared source classifier for Calculation Pad parameter hints.

/// The active function parameter at a source caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalculationPadParameterHint {
    pub signature: String,
    /// Zero-based active argument index.
    pub argument: usize,
    /// Name of the active parameter when the signature provides one.
    pub parameter: Option<String>,
    /// Whether this call resolved to a built-in vector callback.
    /// User-defined functions that shadow built-ins keep this false.
    pub callback: bool,
}

/// Find the innermost recognized function call at the caret without evaluating
/// the source. Comments, protected spans, and function declaration headers are
/// handled by the same source analysis used by the stock editor.
pub fn parameter_hint_at(
    source: &str,
    caret: usize,
) -> Option<CalculationPadParameterHint> {
    let prefix = source.get(..caret)?;
    let analysis = super::SourceAnalysis::new(prefix);
    if analysis.protected.iter().any(|span| {
        span.kind == super::ProtectedKind::Comment && span.range.end == caret
    }) {
        return None;
    }
    let last = analysis.rows.len().checked_sub(1)?;
    let row = &analysis.rows[analysis.rows[last].owner.unwrap_or(last)];
    let line = row.text.as_str();
    let scope = super::editor_function_scope(source, caret);
    if scope.in_declaration_header {
        return None;
    }

    let mut stack: Vec<(Option<(String, Option<Vec<String>>, bool)>, usize)> = Vec::new();
    let mut protected_spans = analysis.protected.iter().peekable();
    for (index, ch) in line.char_indices() {
        let protected = row.offsets.get(index).and_then(|offset| *offset).is_some_and(|offset| {
            while protected_spans.peek().is_some_and(|span| span.range.end <= offset) {
                protected_spans.next();
            }
            protected_spans.peek().is_some_and(|span| span.range.contains(&offset))
        });
        if protected {
            continue;
        }
        match ch {
            '(' => {
                let before = line[..index].trim_end();
                let start = before
                    .char_indices()
                    .rev()
                    .find_map(|(pos, c)| {
                        (!(c.is_alphanumeric() || c == '_')).then_some(pos + c.len_utf8())
                    })
                    .unwrap_or(0);
                let name = &before[start..];
                let user = scope.declarations.iter().find(|function| {
                    function.valid && function.line < scope.owner_line && function.name == name
                });
                let signature = user
                    .map(|function| {
                        (
                            format!("{}({})", function.name, function.parameters.join(", ")),
                            Some(function.parameters.clone()),
                            false,
                        )
                    })
                    .or_else(|| {
                        super::function_signature_help(name).map(|signature| {
                            (
                                signature.to_owned(),
                                None,
                                super::is_vector_callback(name),
                            )
                        })
                    });
                stack.push((signature, 0));
            }
            '[' => stack.push((None, 0)),
            ')' | ']' => {
                stack.pop();
            }
            ',' => {
                if let Some((_, index)) = stack.last_mut() {
                    *index += 1;
                }
            }
            _ => {}
        }
    }

    stack
        .into_iter()
        .rev()
        .find_map(|(signature, argument)| {
            signature.map(|(signature, parameters, callback)| {
                let parameter = if let Some(parameters) = parameters {
                    parameters.get(argument).cloned()
                } else if callback && argument >= 2 {
                    Some("extra_args...".into())
                } else {
                    let overload = if argument > 0 {
                        signature.rsplit("  ·  ").next().unwrap_or(&signature)
                    } else {
                        signature.as_str()
                    };
                    overload
                        .split_once('(')
                        .and_then(|(_, rest)| rest.split_once(')'))
                        .and_then(|(parameters, _)| parameters.split(',').nth(argument))
                        .map(|parameter| {
                            parameter.trim().trim_matches(['[', ']']).trim().to_owned()
                        })
                };
                CalculationPadParameterHint {
                    signature,
                    argument,
                    parameter,
                    callback,
                }
            })
        })
}

#[cfg(test)]
mod tests {
    use super::parameter_hint_at;

    #[test]
    fn nested_extract_fixture_hints_the_active_outer_argument() {
        let source = "extract(extract(239, 1, 5), 1, ";
        let hint = parameter_hint_at(source, source.len()).unwrap();
        assert_eq!(hint.signature, "extract(value, start, count)");
        assert_eq!(hint.argument, 2);
        assert_eq!(hint.parameter.as_deref(), Some("count"));
    }

    #[test]
    fn extract_text_in_trailing_comment_has_no_parameter_hint() {
        let source = "extract(extract(239, 1, 5), 1, 2)\n# extract(1,";
        assert!(parameter_hint_at(source, source.len()).is_none());
    }
}
