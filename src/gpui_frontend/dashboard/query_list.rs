//! The local read-only Folder list is the first supported Query List provider.
//! Keep stock token filtering, but do not broaden `f` into a provider search.
use super::*;
use multi_launcher::common::query::{QueryFilters, apply_action_filters, split_action_filters};

const UNSUPPORTED: &str = "Query List currently supports only f list queries.";
const DISABLED: &str = "Folders search is disabled in plugin settings.";
const UNAVAILABLE: &str = "Folders search is unavailable.";

fn parse(query: &str) -> Option<(String, QueryFilters)> {
    let (clean, filters) = split_action_filters(query.trim());
    let mut tokens = clean.split_whitespace();
    if !tokens.next()?.eq_ignore_ascii_case("f") || !tokens.next()?.eq_ignore_ascii_case("list") {
        return None;
    }
    Some((clean, filters))
}

pub(super) fn read<T>(
    config: &QueryListConfig,
    enabled: bool,
    search: impl FnOnce(&str, &str) -> Result<(Vec<Action>, T), &'static str>,
) -> Result<(Vec<Action>, T), String> {
    let (query, filters) = parse(&config.query).ok_or(UNSUPPORTED)?;
    if !enabled {
        return Err(DISABLED.into());
    }
    let (actions, receipt) = search("folders", &query).map_err(|_| UNAVAILABLE)?;
    // Stock distinguishes no provider matches from a nonempty cache with Count 0.
    // Cap the visible rows (and their authority) only when constructing controls.
    Ok((apply_action_filters(actions, &filters), receipt))
}

pub(super) fn caption(config: &QueryListConfig, enabled: bool, installed: bool) -> &'static str {
    if config.query.trim().is_empty() {
        "Set a query in settings to show results."
    } else if parse(&config.query).is_none() {
        UNSUPPORTED
    } else if !enabled {
        DISABLED
    } else if !installed {
        UNAVAILABLE
    } else {
        "No results."
    }
}

fn description<'a>(config: &QueryListConfig, action: &'a Action) -> Option<&'a str> {
    config.show_desc.then_some(&action.desc)
}

pub(super) fn result_row(
    config: &QueryListConfig,
    index: usize,
    action: &Action,
    button: Button,
) -> AnyElement {
    div()
        .flex()
        .flex_shrink_0()
        .gap_2()
        .items_center()
        .child(button.flex_shrink_0())
        .when_some(description(config, action), |row, text| {
            row.child(
                Label::new(text.to_owned())
                    .id(("query-list-description", index))
                    .text_sm()
                    .whitespace_nowrap()
                    .flex_shrink_0(),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Action, DISABLED, QueryListConfig, UNAVAILABLE, UNSUPPORTED, caption, description, read,
    };
    use multi_launcher::dashboard::widgets::RefreshMode;
    use std::time::Duration;

    #[test]
    fn query_list_only_admits_explicit_read_grammar_and_applies_stock_filters() {
        let mut config = QueryListConfig::default();
        for query in [
            "",
            "  ",
            "f",
            "f hello",
            "f listX",
            "folders list",
            "f rm",
            "F ADD C:/test",
            "o list alpha",
            "q f list",
        ] {
            config.query = query.into();
            let result = read::<()>(&config, true, |_, _| panic!("provider invoked for {query}"));
            assert_eq!(result.unwrap_err(), UNSUPPORTED);
            assert_eq!(
                caption(&config, true, true),
                if query.trim().is_empty() {
                    "Set a query in settings to show results."
                } else {
                    UNSUPPORTED
                }
            );
        }
        config.query = " F\t LisT   MuxQueryList !kind:other ".into();
        assert_eq!(
            read::<()>(&config, false, |_, _| panic!("disabled provider")).unwrap_err(),
            DISABLED
        );
        assert_eq!(
            read::<()>(&config, true, |_, _| Err("missing")).unwrap_err(),
            UNAVAILABLE
        );
        let row = |label: &str| Action {
            label: label.into(),
            action: label.into(),
            desc: label.into(),
            args: None,
        };
        let (rows, receipt) = read(&config, true, |name, query| {
            assert_eq!((name, query), ("folders", "F LisT MuxQueryList"));
            Ok((vec![row("other"), row("Alpha"), row("Beta")], 7))
        })
        .unwrap();
        assert_eq!(receipt, 7);
        assert_eq!(rows, [row("Alpha"), row("Beta")]);
        assert_eq!(description(&config, &rows[1]), Some("Beta"));
        config.show_desc = false;
        assert_eq!(description(&config, &rows[1]), None);
        assert_eq!(caption(&config, false, true), DISABLED);
        assert_eq!(caption(&config, true, false), UNAVAILABLE);
        assert_eq!(caption(&config, true, true), "No results.");
        config.query = "f list".into();
        config.count = 0;
        let (matches, _) = read(&config, true, |_, _| Ok((vec![row("Alpha")], ()))).unwrap();
        assert_eq!(
            matches.len(),
            1,
            "Count caps actual buttons, not the matching cache"
        );
    }

    #[test]
    fn query_list_schedule_tracks_stock_milliseconds_manual_and_throttle() {
        let mut config = QueryListConfig {
            refresh_ms: 1,
            ..Default::default()
        };
        assert_eq!(config.interval(), Duration::from_millis(250));
        assert_eq!(
            config.refresh_wait(Duration::from_millis(120), false),
            Some(Duration::from_millis(130))
        );
        config.manual_refresh_only = true;
        assert_eq!(config.refresh_wait(Duration::from_secs(99), false), None);
        assert_eq!(
            config.refresh_wait(Duration::ZERO, true),
            Some(Duration::ZERO)
        );
        assert_eq!(config.refresh_tooltip(), "Manual refresh only.");
        config.refresh_mode = RefreshMode::Throttled;
        config.refresh_ms = 12_500;
        config.refresh_throttle_secs = 7.5;
        assert_eq!(
            config.refresh_wait(Duration::from_secs(6), true),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            config.refresh_wait(Duration::from_secs(6), false),
            Some(Duration::from_millis(6500))
        );
    }
}
