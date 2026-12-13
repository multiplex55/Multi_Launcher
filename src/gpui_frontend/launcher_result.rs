//! Display text policy for ordinary launcher results.
use multi_launcher::actions::Action;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeneratedTextKind {
    AsciiArt,
    Lorem,
}

pub(super) fn generated_text_kind(
    provider: &str,
    action: &Action,
) -> Option<GeneratedTextKind> {
    super::text_emoji_search::classify(provider, action)?;
    match provider {
        "asciiart" => Some(GeneratedTextKind::AsciiArt),
        "lorem" => Some(GeneratedTextKind::Lorem),
        _ => None,
    }
}

pub(super) fn uses_compact_list_row(
    list: bool,
    generated_text: Option<GeneratedTextKind>,
) -> bool {
    list && generated_text.is_none()
}

pub(super) fn ascii_art_visual_line(line: &str) -> String {
    line.chars()
        .map(|character| if character == ' ' { '\u{00a0}' } else { character })
        .collect()
}

pub(super) fn ascii_art_caption(description: &str) -> String {
    format!(": {description}")
}

pub(super) fn lorem_paragraph_display(
    paragraph: &str,
    description: Option<&str>,
) -> String {
    match description {
        Some(description) => format!("{paragraph} : {description}"),
        None => paragraph.to_owned(),
    }
}

pub(super) fn list_description(description: &str, full_path: bool) -> String {
    if full_path {
        description.to_owned()
    } else {
        description
            .split_whitespace()
            .take(7)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GeneratedTextKind, ascii_art_caption, ascii_art_visual_line, generated_text_kind,
        list_description, lorem_paragraph_display, uses_compact_list_row,
    };
    use multi_launcher::plugin::Plugin;

    #[test]
    fn list_description_compacts_words_and_preserves_requested_full_path() {
        let text = "one  two\tthree four five six seven eight nine";
        assert_eq!(
            list_description(text, false),
            "one two three four five six seven"
        );
        assert_eq!(list_description(text, true), text);
        assert_eq!(list_description("", false), "");
    }

    #[test]
    fn generated_text_rows_keep_content_height_without_changing_other_list_rows() {
        let ascii = multi_launcher::plugins::asciiart::AsciiArtPlugin::default()
            .search("ascii Parity")
            .remove(0);
        let lorem = multi_launcher::plugins::lorem::LoremPlugin
            .search("lorem p 2")
            .remove(0);

        assert_eq!(
            generated_text_kind("asciiart", &ascii),
            Some(GeneratedTextKind::AsciiArt)
        );
        assert_eq!(
            generated_text_kind("lorem", &lorem),
            Some(GeneratedTextKind::Lorem)
        );
        assert!(uses_compact_list_row(true, None));
        assert!(!uses_compact_list_row(true, Some(GeneratedTextKind::AsciiArt)));
        assert!(!uses_compact_list_row(true, Some(GeneratedTextKind::Lorem)));
        assert!(!uses_compact_list_row(false, None));

        assert_eq!(ascii_art_visual_line("  x  "), "\u{00a0}\u{00a0}x\u{00a0}\u{00a0}");
    }

    #[test]
    fn generated_text_presentation_requires_an_exact_stock_literal_row() {
        let mut ascii = multi_launcher::plugins::asciiart::AsciiArtPlugin::default()
            .search("ascii Parity")
            .remove(0);
        ascii.label.push_str(" stale");
        assert_eq!(generated_text_kind("asciiart", &ascii), None);

        let lorem = multi_launcher::plugins::lorem::LoremPlugin
            .search("lorem p 2")
            .remove(0);
        assert_eq!(generated_text_kind("asciiart", &lorem), None);
        assert_eq!(generated_text_kind("lorem", &lorem), Some(GeneratedTextKind::Lorem));
    }

    #[test]
    fn generated_text_captions_follow_stock_spacing_without_changing_the_payload() {
        let published = "  first line\n\nsecond line  ";
        let paragraphs = published.split("\n\n").collect::<Vec<_>>();

        assert_eq!(paragraphs, ["  first line", "second line  "]);
        assert_eq!(ascii_art_caption("AsciiArt"), ": AsciiArt");
        assert_eq!(lorem_paragraph_display(paragraphs[0], None), "  first line");
        assert_eq!(
            lorem_paragraph_display(paragraphs[1], Some("Lorem")),
            "second line   : Lorem",
            "the presentation suffix follows the unmodified paragraph bytes"
        );
        assert_eq!(published, "  first line\n\nsecond line  ");
    }
}
