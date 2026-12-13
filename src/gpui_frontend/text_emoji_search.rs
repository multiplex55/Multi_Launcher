//! Exact provider admission for stock Text Case and Emoji copy results.
use multi_launcher::actions::Action;
use multi_launcher::commands::ActivationSource;
use std::collections::{HashMap, HashSet};

pub(super) fn classify(provider: &str, action: &Action) -> Option<String> {
    let stock_description = match provider {
        "text_case" => action
            .desc
            .strip_prefix("Text Case-")
            .is_some_and(|case| !case.is_empty()),
        "emoji" => action.desc == "Emoji",
        _ => false,
    };
    if !stock_description || action.args.is_some() {
        return None;
    }

    // These are provider-generated literal strings; parsing the clipboard
    // action can reinterpret outputs such as `clear` or `copy:0` as commands.
    let text = action.action.strip_prefix("clipboard:")?;
    (text == action.label).then(|| action.label.clone())
}

pub(super) fn is_current(
    provider: &str,
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let text_case = multi_launcher::plugins::text_case::TextCasePlugin;
    let emoji = multi_launcher::plugins::emoji::EmojiPlugin::default();
    let plugin: &dyn multi_launcher::plugin::Plugin = match provider {
        "text_case" => &text_case,
        "emoji" => &emoji,
        _ => return false,
    };

    super::search_providers::search_routed([plugin], query, enabled, capabilities)
        .iter()
        .any(|(name, row)| name == provider && row == action)
}

pub(super) fn explicit_copy(
    provider: &str,
    source: ActivationSource,
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<String> {
    if !matches!(source, ActivationSource::Enter | ActivationSource::Click) {
        return None;
    }
    let text = classify(provider, action)?;
    is_current(provider, query, action, enabled, capabilities).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::{classify, explicit_copy, is_current};
    use multi_launcher::{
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
                explicit_copy(
                    "text_case",
                    ActivationSource::Enter,
                    query,
                    &action,
                    None,
                    None,
                )
                .as_deref(),
                Some(expected),
                "command-like text remains the literal stock row payload"
            );
        }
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
            explicit_copy(
                "text_case",
                ActivationSource::Enter,
                case_query,
                &case_row,
                None,
                None
            )
            .as_deref(),
            Some("HELLO WORLD")
        );
        assert_eq!(
            explicit_copy(
                "emoji",
                ActivationSource::Click,
                emoji_query,
                &emoji_row,
                None,
                None
            )
            .as_deref(),
            Some("👍")
        );
        for source in [ActivationSource::Dashboard, ActivationSource::Gesture] {
            assert!(explicit_copy("emoji", source, emoji_query, &emoji_row, None, None).is_none());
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
        assert!(
            explicit_copy(
                "emoji",
                ActivationSource::Click,
                emoji_query,
                &case_row,
                None,
                None
            )
            .is_none()
        );
        assert!(
            explicit_copy(
                "text_case",
                ActivationSource::Enter,
                "case different text",
                &case_row,
                None,
                None
            )
            .is_none()
        );
        let mut with_args = emoji_row.clone();
        with_args.args = Some("forged".into());
        assert!(classify("emoji", &with_args).is_none());
        assert!(
            explicit_copy(
                "emoji",
                ActivationSource::Click,
                emoji_query,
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
                case_query,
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
                emoji_query,
                &emoji_row,
                None,
                Some(&disabled_search)
            )
            .is_none()
        );
    }
}
