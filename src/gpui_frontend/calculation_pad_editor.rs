//! Source editor behavior shared with the Pad's canonical syntax analysis.

use std::ops::Range;

use multi_launcher::calculation_pad;

/// Editor selections must use UTF-8 boundaries and keep CRLF pairs together.
pub(super) fn valid_selection(source: &str, selection: &Range<usize>) -> bool {
    source.get(selection.clone()).is_some()
        && [selection.start, selection.end].into_iter().all(|byte| {
            !(byte > 0 && source.as_bytes().get(byte - 1) == Some(&b'\r')
                && source.as_bytes().get(byte) == Some(&b'\n'))
        })
}

/// The insertion and caret for a plain Enter, when indentation needs handling.
pub(super) fn smart_enter(source: &str, selection: Range<usize>) -> Option<(String, usize)> {
    if !valid_selection(source, &selection) { return None; }
    let prefix = source.get(..selection.start)?;
    let line = &prefix[prefix.rfind('\n').map_or(0, |offset| offset + 1)..];
    let indent = line.len() - line.trim_start_matches(' ').len();
    let add_level = calculation_pad::editor_loop_header(line.trim());
    let crlf = source.contains("\r\n");
    if indent == 0 && !add_level && !crlf {
        return None;
    }
    let newline = if crlf { "\r\n" } else { "\n" };
    let insertion = format!("{newline}{}", " ".repeat(indent + usize::from(add_level) * 4));
    let caret = selection.start.checked_add(insertion.len())?;
    Some((insertion, caret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use calculation_pad::matching_delimiters;

    #[::core::prelude::v1::test]
    fn enter_preserves_indent_and_indents_headers() {
        let source = "for x in [1]:";
        assert_eq!(smart_enter(source, source.len()..source.len()), Some(("\n    ".into(), source.len() + 5)));
        let source = "    if x:";
        assert_eq!(smart_enter(source, source.len()..source.len()), Some(("\n        ".into(), source.len() + 9)));
        assert_eq!(smart_enter("a = 1", 5..5), None);
    }

    #[::core::prelude::v1::test]
    fn enter_uses_selection_start_and_preserves_crlf_and_utf8() {
        let source = "α\r\n    雪 = 1\r\nend";
        let start = source.find('雪').unwrap();
        let end = source.find("end").unwrap();
        assert_eq!(smart_enter(source, start..end), Some(("\r\n    ".into(), start + 6)));
        assert_eq!(smart_enter(source, 1..1), None);
        assert_eq!(smart_enter(source, end..start), None);
        assert_eq!(smart_enter(source, 3..3), None);
        assert!(!valid_selection(source, &(2..3)));
        assert!(!valid_selection(source, &(3..4)));
        assert_eq!(smart_enter("a\r\nb", 4..4), Some(("\r\n".into(), 6)));
    }

    #[::core::prelude::v1::test]
    fn pairs_use_source_analysis_and_caret_priority() {
        let source = "α([1]) # (ignored)\n{name[0]}";
        assert_eq!(matching_delimiters(source, 2), Some((2, 6)));
        assert_eq!(matching_delimiters(source, 3), Some((3, 5)));
        assert_eq!(matching_delimiters(source, 7), Some((2, 6)));
        assert_eq!(matching_delimiters(source, source.find("(ignored)").unwrap()), None);
        assert_eq!(matching_delimiters(source, source.find('[').unwrap() + 1), Some((3, 5)));
        assert_eq!(matching_delimiters(source, 1), None);
        assert_eq!(matching_delimiters("([)]", 0), None);
    }
}
