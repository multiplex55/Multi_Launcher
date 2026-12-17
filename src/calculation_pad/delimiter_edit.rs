//! Pure delimiter-edit proposals shared by Calculation Pad editor frontends.

use std::ops::Range;

/// A compact edit proposal using UTF-8 byte offsets in the original source.
///
/// Applying `Replace` requires replacing `range` with `replacement` and then
/// positioning the caret at `caret`. `MoveCaret` leaves source text untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DelimiterEdit {
    Replace {
        range: Range<usize>,
        replacement: String,
        caret: usize,
    },
    MoveCaret {
        caret: usize,
    },
}

/// Propose the stock Calculation Pad edit for a typed delimiter.
///
/// Opening delimiters wrap the selected source text. A matching closing
/// delimiter advances over the existing character only when the selection is
/// empty. `None` leaves input handling to the caller. This intentionally does
/// not inspect comments or other lexical context.
pub fn smart_delimiter_edit(
    source: &str,
    selection: Range<usize>,
    typed: char,
) -> Option<DelimiterEdit> {
    match typed {
        '(' | '[' => {
            let selected = source.get(selection.clone())?;
            if source.len().checked_add(2)? > crate::calculation_pad::MAX_ADMITTED_DOCUMENT_BYTES
            {
                return None;
            }
            let closing = if typed == '(' { ')' } else { ']' };
            let caret = selection
                .start
                .checked_add(1)?
                .checked_add(selected.len())?;
            let mut replacement = String::with_capacity(selected.len().checked_add(2)?);
            replacement.push(typed);
            replacement.push_str(selected);
            replacement.push(closing);
            Some(DelimiterEdit::Replace {
                range: selection,
                replacement,
                caret,
            })
        }
        ')' | ']' if selection.is_empty() => {
            let caret = selection.start;
            source.get(caret..)?.starts_with(typed).then(|| DelimiterEdit::MoveCaret {
                caret: caret + typed.len_utf8(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{DelimiterEdit, smart_delimiter_edit};

    #[test]
    fn opening_delimiters_wrap_selected_utf8_bytes_and_place_caret_inside() {
        let source = "雪 + 2";
        assert_eq!(
            smart_delimiter_edit(source, 0..3, '('),
            Some(DelimiterEdit::Replace {
                range: 0..3,
                replacement: "(雪)".into(),
                caret: 4,
            })
        );

        let source = "preαβpost";
        assert_eq!(
            smart_delimiter_edit(source, 3..7, '['),
            Some(DelimiterEdit::Replace {
                range: 3..7,
                replacement: "[αβ]".into(),
                caret: 8,
            })
        );
    }

    #[test]
    fn matching_closing_delimiter_advances_only_for_an_empty_selection() {
        assert_eq!(
            smart_delimiter_edit("a) ]", 1..1, ')'),
            Some(DelimiterEdit::MoveCaret { caret: 2 })
        );
        assert_eq!(smart_delimiter_edit("a]", 1..1, ')'), None);
        assert_eq!(smart_delimiter_edit("a)", 0..1, ')'), None);
        assert_eq!(smart_delimiter_edit("a", 1..1, ']'), None);
    }

    #[test]
    fn delimiter_edit_does_not_apply_comment_lexing_or_handle_other_input() {
        assert_eq!(
            smart_delimiter_edit("# comment", 2..3, '('),
            Some(DelimiterEdit::Replace {
                range: 2..3,
                replacement: "(c)".into(),
                caret: 4,
            })
        );
        assert_eq!(smart_delimiter_edit("value", 0..0, 'x'), None);
    }

    #[test]
    fn opening_delimiter_obeys_the_stock_absolute_byte_limit() {
        let max = crate::calculation_pad::MAX_ADMITTED_DOCUMENT_BYTES;
        let source = "x".repeat(max - 2);
        assert_eq!(
            smart_delimiter_edit(&source, source.len()..source.len(), '('),
            Some(DelimiterEdit::Replace {
                range: source.len()..source.len(),
                replacement: "()".into(),
                caret: source.len() + 1,
            })
        );

        let source = "x".repeat(max - 1);
        assert_eq!(
            smart_delimiter_edit(&source, source.len()..source.len(), '('),
            None
        );
    }
}
