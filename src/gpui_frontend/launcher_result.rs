//! Display text policy for ordinary launcher results.
use multi_launcher::actions::Action;
use multi_launcher::gui::theme::SemanticPalette;
use multi_launcher::settings::ThemeColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListRowInteraction {
    Idle,
    Hovered,
    Pressed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ListRowVisuals {
    pub fill: ThemeColor,
    pub border: ThemeColor,
    pub text: ThemeColor,
    pub secondary_text: ThemeColor,
}

/// Hover changes the frame of a keyboard selection without replacing its fill.
/// Grid and generated-content cells have a frameless resting appearance.
pub(super) fn list_row_visuals(
    palette: SemanticPalette,
    compact: bool,
    selected: bool,
    interaction: ListRowInteraction,
) -> ListRowVisuals {
    let (fill, border) = match interaction {
        ListRowInteraction::Idle if !compact => (
            palette.panel_surface,
            ThemeColor { a: 0, ..palette.control_border },
        ),
        ListRowInteraction::Idle => (palette.control_fill, palette.control_border),
        ListRowInteraction::Hovered => (palette.control_hover_fill, palette.control_hover_border),
        ListRowInteraction::Pressed => (palette.control_active_fill, palette.focus),
    };
    ListRowVisuals {
        fill: if selected { palette.selection_fill } else { fill },
        border,
        text: if selected { palette.selection_border } else { palette.primary_text },
        secondary_text: ThemeColor {
            a: (f32::from(palette.primary_text.a) * 0.6).round() as u8,
            ..palette.primary_text
        },
    }
}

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
        GeneratedTextKind, ListRowInteraction, ascii_art_caption, ascii_art_visual_line, generated_text_kind,
        list_description, list_row_visuals, lorem_paragraph_display, uses_compact_list_row,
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
    fn list_rows_follow_the_resolved_theme_for_selection_and_interaction() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::settings::ThemeSettings;
        let palette = resolve_theme(&ThemeSettings::default(), SystemAppearance::Dark).palette;
        let idle = list_row_visuals(palette, true, false, ListRowInteraction::Idle);
        let hovered = list_row_visuals(palette, true, false, ListRowInteraction::Hovered);
        let pressed = list_row_visuals(palette, true, false, ListRowInteraction::Pressed);
        let selected = list_row_visuals(palette, true, true, ListRowInteraction::Idle);
        let selected_hover = list_row_visuals(palette, true, true, ListRowInteraction::Hovered);
        assert_eq!((idle.fill, idle.border), (palette.control_fill, palette.control_border));
        assert_eq!((hovered.fill, hovered.border), (palette.control_hover_fill, palette.control_hover_border));
        assert_eq!((pressed.fill, pressed.border), (palette.control_active_fill, palette.focus));
        assert_eq!((selected.fill, selected.text), (palette.selection_fill, palette.selection_border));
        assert_eq!((selected_hover.fill, selected_hover.border), (palette.selection_fill, palette.control_hover_border));
        assert_eq!(idle.text, palette.primary_text);
        assert_eq!(idle.secondary_text, selected.secondary_text);
        assert!(idle.secondary_text.a < idle.text.a);
    }

    #[test]
    fn hover_tracks_the_theme_across_results_without_replacing_keyboard_selection() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use ListRowInteraction::*;
        for appearance in [SystemAppearance::Dark, SystemAppearance::Light] {
            let palette = resolve_theme(&Default::default(), appearance).palette;
            for (list, kind) in [
                (true, None), (false, None),
                (true, Some(GeneratedTextKind::AsciiArt)), (false, Some(GeneratedTextKind::Lorem)),
            ] {
                let compact = uses_compact_list_row(list, kind);
                let visuals = |selected, state| list_row_visuals(palette, compact, selected, state);
                if !compact {
                    assert_eq!(visuals(false, Idle).fill, palette.panel_surface);
                    assert_eq!(visuals(false, Idle).border.a, 0);
                }
                assert_eq!(visuals(false, Hovered).fill, palette.control_hover_fill);
                assert_eq!(visuals(false, Pressed).fill, palette.control_active_fill);
                assert_eq!(visuals(true, Hovered).border, palette.control_hover_border);
                for state in [Idle, Hovered, Pressed] {
                    assert_eq!(visuals(true, state).fill, palette.selection_fill);
                }
            }
        }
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
