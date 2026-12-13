//! Exact provider admission for stock generated-text and Emoji copy results.
use multi_launcher::actions::Action;
use multi_launcher::commands::ActivationSource;
use std::collections::{HashMap, HashSet};

pub(super) fn classify<'a>(provider: &str, action: &'a Action) -> Option<&'a str> {
    let stock_description = match provider {
        "text_case" => action
            .desc
            .strip_prefix("Text Case-")
            .is_some_and(|case| !case.is_empty()),
        "emoji" => action.desc == "Emoji",
        "asciiart" => action.desc == "AsciiArt",
        "lorem" => action.desc == "Lorem",
        _ => false,
    };
    if !stock_description || action.args.is_some() {
        return None;
    }

    // These are provider-generated literal strings; parsing the clipboard
    // action can reinterpret outputs such as `clear` or `copy:0` as commands.
    let text = action.action.strip_prefix("clipboard:")?;
    (text == action.label).then_some(action.label.as_str())
}

pub(super) fn is_current(
    provider: &str,
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::{
        asciiart::AsciiArtPlugin,
        emoji::EmojiPlugin,
        lorem::LoremPlugin,
        text_case::TextCasePlugin,
    };

    let is_exact_row = |plugin: &dyn Plugin| {
        super::search_providers::search_routed([plugin], query, enabled, capabilities)
            .iter()
            .any(|(name, row)| name == provider && row == action)
    };
    match provider {
        "text_case" => is_exact_row(&TextCasePlugin),
        "emoji" => is_exact_row(&EmojiPlugin::default()),
        "asciiart" => is_exact_row(&AsciiArtPlugin::default()),
        "lorem" => is_exact_row(&LoremPlugin),
        _ => false,
    }
}

pub(super) fn explicit_copy(
    provider: &str,
    source: ActivationSource,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<String> {
    if !matches!(source, ActivationSource::Enter | ActivationSource::Click) {
        return None;
    }
    if enabled.is_some_and(|enabled| !enabled.contains(provider))
        || !multi_launcher::settings::provider_search_capability_enabled(capabilities, provider)
    {
        return None;
    }
    // The caller resolves this row against the live query and result generation
    // before reaching the effect. Copy the published literal directly; never
    // invoke the generator again while activating the row.
    classify(provider, action).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{classify, explicit_copy, is_current};
    use multi_launcher::{
        actions::Action,
        commands::ActivationSource,
        plugin::Plugin,
        plugins::{emoji::EmojiPlugin, text_case::TextCasePlugin},
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn stock_rows_keep_unicode_payloads_and_provider_order() {
        let text_case = TextCasePlugin;
        let case_rows = text_case.search("case hello world");
        assert_eq!(
            case_rows
                .iter()
                .take(7)
                .map(|row| row.desc.as_str())
                .collect::<Vec<_>>(),
            [
                "Text Case-Uppercase",
                "Text Case-Lowercase",
                "Text Case-Capitalized",
                "Text Case-Camel",
                "Text Case-Pascal",
                "Text Case-Snake",
                "Text Case-Screaming",
            ]
        );
        assert_eq!(
            classify("text_case", &case_rows[0]).as_deref(),
            Some("HELLO WORLD")
        );
        assert_eq!(
            classify("text_case", &case_rows[1]).as_deref(),
            Some("hello world")
        );

        let unicode_case = text_case.search("case upper straße café").remove(0);
        assert_eq!(
            classify("text_case", &unicode_case).as_deref(),
            Some("STRASSE CAFÉ")
        );

        let emoji = EmojiPlugin::default();
        let emoji_rows = emoji.search("emoji list");
        assert_eq!(
            emoji_rows
                .iter()
                .take(5)
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["😀", "😃", "😄", "😉", "😍"]
        );
        assert_eq!(classify("emoji", &emoji_rows[0]).as_deref(), Some("😀"));
        let thumbs_up = emoji.search("emoji thumbs").remove(0);
        assert_eq!(thumbs_up.label, "👍");
        assert_eq!(classify("emoji", &thumbs_up).as_deref(), Some("👍"));

        assert!(classify("emoji", &case_rows[0]).is_none());
        assert!(classify("text_case", &thumbs_up).is_none());
    }

    #[test]
    fn text_case_command_like_outputs_stay_literal_copy_text() {
        let text_case = TextCasePlugin;
        for (query, expected) in [
            ("case lower clear", "clear"),
            ("case lower copy:0", "copy:0"),
        ] {
            let action = text_case
                .search(query)
                .into_iter()
                .find(|action| action.desc == "Text Case-Lowercase")
                .expect("the stock Lowercase result is published");
            assert_eq!(action.label, expected);
            assert_eq!(action.action, format!("clipboard:{expected}"));
            assert_eq!(classify("text_case", &action).as_deref(), Some(expected));
            assert_eq!(
                explicit_copy("text_case", ActivationSource::Enter, &action, None, None)
                .as_deref(),
                Some(expected),
                "command-like text remains the literal stock row payload"
            );
        }
    }

    #[test]
    fn ascii_and_lorem_stock_rows_keep_the_exact_multiline_copy_payload() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{asciiart::AsciiArtPlugin, lorem::LoremPlugin};

        let ascii = AsciiArtPlugin::default()
            .search("ascii Parity")
            .into_iter()
            .next()
            .expect("stock ASCII Art row");
        assert_eq!(ascii.desc, "AsciiArt");
        assert!(ascii.label.contains('\n'));
        assert!(ascii.label.contains(' '));
        assert_eq!(
            classify("asciiart", &ascii),
            Some(ascii.label.as_str()),
            "the published ASCII art including its alignment whitespace is the copy text"
        );
        assert_eq!(ascii.action.strip_prefix("clipboard:"), Some(ascii.label.as_str()));

        let lorem = LoremPlugin
            .search("lorem p 2")
            .into_iter()
            .next()
            .expect("stock Lorem paragraph row");
        assert_eq!(lorem.desc, "Lorem");
        assert!(lorem.label.contains("\n\n"));
        assert_eq!(
            classify("lorem", &lorem),
            Some(lorem.label.as_str()),
            "the published paragraph separation is retained exactly"
        );
        assert_eq!(lorem.action.strip_prefix("clipboard:"), Some(lorem.label.as_str()));

        let exact_whitespace = Action {
            label: "  α\n\nβ  ".into(),
            desc: "Lorem".into(),
            action: "clipboard:  α\n\nβ  ".into(),
            args: None,
        };
        assert_eq!(classify("lorem", &exact_whitespace), Some("  α\n\nβ  "));
        assert_eq!(
            explicit_copy("lorem", ActivationSource::Enter, &exact_whitespace, None, None)
                .as_deref(),
            Some("  α\n\nβ  ")
        );
    }

    #[test]
    fn generated_text_admission_uses_stock_syntax_and_capabilities() {
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::{asciiart::AsciiArtPlugin, lorem::LoremPlugin};

        let ascii = AsciiArtPlugin::default();
        let lorem = LoremPlugin;
        let enabled = HashSet::from(["asciiart".to_owned(), "lorem".to_owned()]);
        let capabilities = HashMap::from([
            ("asciiart".to_owned(), vec!["search".to_owned()]),
            ("lorem".to_owned(), vec!["search".to_owned()]),
        ]);
        let ascii_row = ascii.search("ascii Parity").remove(0);
        let lorem_row = lorem.search("lorem p 2").remove(0);

        assert!(is_current(
            "asciiart", "ascii Parity", &ascii_row, Some(&enabled), Some(&capabilities)
        ));
        assert!(is_current(
            "lorem", "lorem p 2", &lorem_row, Some(&enabled), Some(&capabilities)
        ));
        assert!(!is_current(
            "lorem", "lorem p 3", &lorem_row, Some(&enabled), Some(&capabilities)
        ));
        assert!(!is_current(
            "asciiart", "ascii Parity", &ascii_row, Some(&HashSet::new()), Some(&capabilities)
        ));
        let denied_lorem_capability = HashMap::from([("lorem".to_owned(), Vec::new())]);
        assert!(!is_current(
            "lorem",
            "lorem p 2",
            &lorem_row,
            Some(&enabled),
            Some(&denied_lorem_capability),
        ));
        assert!(is_current(
            "lorem",
            "lorem p 2",
            &lorem_row,
            Some(&enabled),
            Some(&HashMap::new()),
        ));
        assert!(
            explicit_copy("lorem", ActivationSource::Enter, &lorem_row, Some(&enabled), Some(&capabilities))
                .as_deref()
                == Some(lorem_row.label.as_str())
        );
        for source in [ActivationSource::Dashboard, ActivationSource::Gesture] {
            assert!(explicit_copy("lorem", source, &lorem_row, Some(&enabled), Some(&capabilities)).is_none());
        }
        assert!(explicit_copy(
            "lorem",
            ActivationSource::Click,
            &lorem_row,
            Some(&HashSet::new()),
            Some(&capabilities),
        ).is_none());
        assert!(is_current("asciiart", "ascii Parity", &ascii_row, None, None));
    }

    #[test]
    fn admission_rechecks_exact_row_provider_query_and_capabilities() {
        let text_case = TextCasePlugin;
        let case_query = "case hello world";
        let case_row = text_case.search(case_query).remove(0);
        let emoji = EmojiPlugin::default();
        let emoji_query = "emoji thumbs";
        let emoji_row = emoji.search(emoji_query).remove(0);

        assert!(is_current("text_case", case_query, &case_row, None, None));
        assert!(is_current("emoji", emoji_query, &emoji_row, None, None));
        assert_eq!(
            explicit_copy("text_case", ActivationSource::Enter, &case_row, None, None)
                .as_deref(),
            Some("HELLO WORLD")
        );
        assert_eq!(
            explicit_copy("emoji", ActivationSource::Click, &emoji_row, None, None)
            .as_deref(),
            Some("👍")
        );
        for source in [ActivationSource::Dashboard, ActivationSource::Gesture] {
            assert!(explicit_copy("emoji", source, &emoji_row, None, None).is_none());
        }
        assert!(!is_current("emoji", emoji_query, &case_row, None, None));
        assert!(!is_current(
            "text_case",
            "case different text",
            &case_row,
            None,
            None
        ));
        assert!(!is_current("other", case_query, &case_row, None, None));
        assert!(explicit_copy("emoji", ActivationSource::Click, &case_row, None, None).is_none());
        let mut with_args = emoji_row.clone();
        with_args.args = Some("forged".into());
        assert!(classify("emoji", &with_args).is_none());
        assert!(
            explicit_copy(
                "emoji",
                ActivationSource::Click,
                &with_args,
                None,
                None
            )
            .is_none()
        );

        let disabled_provider = HashSet::from(["text_case_disabled".to_owned()]);
        assert!(!is_current(
            "text_case",
            case_query,
            &case_row,
            Some(&disabled_provider),
            None,
        ));
        assert!(
            explicit_copy(
                "text_case",
                ActivationSource::Enter,
                &case_row,
                Some(&disabled_provider),
                None
            )
            .is_none()
        );

        let disabled_search = HashMap::from([("emoji".to_owned(), Vec::new())]);
        assert!(!is_current(
            "emoji",
            emoji_query,
            &emoji_row,
            None,
            Some(&disabled_search),
        ));
        assert!(
            explicit_copy(
                "emoji",
                ActivationSource::Click,
                &emoji_row,
                None,
                Some(&disabled_search)
            )
            .is_none()
        );
    }
}
