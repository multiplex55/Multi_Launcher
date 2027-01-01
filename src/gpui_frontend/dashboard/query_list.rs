//! Explicit Query List providers. The stored query never becomes a command.
use super::*;
use multi_launcher::common::query::{QueryFilters, apply_action_filters, split_action_filters};

const UNSUPPORTED: &str = "Query List supports f list, bm list, o list, note list/open/search/backlinks/mentions, todo edit, = expressions, case, conv/convert, ts/tsm, date, emoji, ascii, g, red, rs/osrs, weather, wiki and yt.";
const BOOKMARKS_DISABLED: &str = "Bookmarks search is disabled in plugin settings.";
const BOOKMARKS_UNAVAILABLE: &str = "Bookmarks search is unavailable.";
const DISABLED: &str = "Folders search is disabled in plugin settings.";
const UNAVAILABLE: &str = "Folders search is unavailable.";
const OMNI_DISABLED: &str = "Omni Search is disabled in plugin settings.";
const OMNI_UNAVAILABLE: &str = "Omni Search results are unavailable.";
const NOTES_DISABLED: &str = "Notes search is disabled in plugin settings.";
const NOTES_UNAVAILABLE: &str = "Notes search is unavailable.";
const TODOS_DISABLED: &str = "Todo search is disabled in plugin settings.";
const TODOS_UNAVAILABLE: &str = "Todo search is unavailable.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Bookmarks,
    Folders,
    Omni,
    Notes,
    Todos,
    Static(&'static str),
    Web(search_providers::WebProvider),
}

impl Route {
    pub(super) fn engine(self) -> &'static str {
        match self {
            Self::Bookmarks => "bookmarks",
            Self::Folders => "folders",
            Self::Omni => "omni_search",
            Self::Notes => "notes",
            Self::Todos => "todo",
            Self::Static(id) => id,
            Self::Web(provider) => provider.plugin().name(),
        }
    }

    fn disabled(self) -> &'static str {
        match self {
            Self::Bookmarks => BOOKMARKS_DISABLED,
            Self::Folders => DISABLED,
            Self::Omni => OMNI_DISABLED,
            Self::Notes => NOTES_DISABLED,
            Self::Todos => TODOS_DISABLED,
            Self::Static(_) | Self::Web(_) => "Provider search is disabled in plugin settings.",
        }
    }

    fn unavailable(self) -> &'static str {
        match self {
            Self::Bookmarks => BOOKMARKS_UNAVAILABLE,
            Self::Folders => UNAVAILABLE,
            Self::Omni => OMNI_UNAVAILABLE,
            Self::Notes => NOTES_UNAVAILABLE,
            Self::Todos => TODOS_UNAVAILABLE,
            Self::Static(_) | Self::Web(_) => "Provider search is unavailable.",
        }
    }
}

fn parse(query: &str) -> Option<(Route, String, QueryFilters)> {
    let (clean, filters) = split_action_filters(query.trim());
    if clean.starts_with('=') && super::super::calculator_search::scalar_expression(&clean).is_some() {
        return Some((Route::Static("calculator"), clean, filters));
    }
    let mut tokens = clean.split_whitespace();
    let provider = tokens.next()?;
    let web = match provider.to_ascii_lowercase().as_str() {
        "g" => Some("web_search"), "red" => Some("reddit"),
        "rs" | "osrs" => Some("runescape_search"), "weather" => Some("weather"),
        "wiki" => Some("wikipedia"), "yt" => Some("youtube"), _ => None,
    }.and_then(search_providers::WebProvider::from_name);
    if let Some(web) = web {
        return Some((Route::Web(web), clean, filters));
    }
    if provider.eq_ignore_ascii_case("case") || provider.eq_ignore_ascii_case("conv")
        || provider.eq_ignore_ascii_case("convert")
    {
        let id = if provider.eq_ignore_ascii_case("case") { "text_case" } else { "unit_convert" };
        return Some((Route::Static(id), clean, filters));
    }
    let static_id = match provider.to_ascii_lowercase().as_str() {
        "ts" | "tsm" => Some("timestamp"),
        "date" => Some("date_arithmetic"),
        "emoji" => Some("emoji"),
        "ascii" => Some("asciiart"),
        _ => None,
    };
    if let Some(id) = static_id {
        return Some((Route::Static(id), clean, filters));
    }
    let verb = tokens.next()?;
    let (route, prefix) = match (provider.to_ascii_lowercase().as_str(), verb.to_ascii_lowercase().as_str()) {
        ("bm", "list") => (Route::Bookmarks, "bm list"),
        ("f", "list") => (Route::Folders, "f list"),
        ("o", "list") => (Route::Omni, "o list"),
        ("note" | "notes", "list") => (Route::Notes, "note list"),
        ("note" | "notes", "open") => (Route::Notes, "note open"),
        ("note" | "notes", "search") => (Route::Notes, "note search"),
        ("note" | "notes", "backlinks") => (Route::Notes, "note backlinks"),
        ("note" | "notes", "mentions") => (Route::Notes, "note mentions"),
        ("todo", "edit") => (Route::Todos, "todo edit"),
        _ => return None,
    };
    // split_action_filters joins the original raw tokens with one space.
    // Normalize just the prefix so quoted search terms remain byte-exact.
    let original_prefix_len = provider.len() + 1 + verb.len();
    let mut wire = clean;
    wire.replace_range(..original_prefix_len, prefix);
    Some((route, wire, filters))
}

pub(super) fn route(query: &str) -> Option<Route> {
    parse(query).map(|(route, _, _)| route)
}

pub(super) fn read<T>(
    config: &QueryListConfig,
    enabled: bool,
    search: impl FnOnce(&str, &str) -> Result<(Vec<Action>, T), &'static str>,
) -> Result<(Vec<Action>, T), String> {
    let (route, query, filters) = parse(&config.query).ok_or(UNSUPPORTED)?;
    if !enabled {
        return Err(route.disabled().into());
    }
    let (actions, receipt) = search(route.engine(), &query).map_err(|_| route.unavailable())?;
    // Stock distinguishes no provider matches from a nonempty cache with Count 0.
    // Cap the visible rows (and their authority) only when constructing controls.
    Ok((apply_action_filters(actions, &filters), receipt))
}

pub(super) fn caption(config: &QueryListConfig, enabled: bool, installed: bool) -> &'static str {
    if config.query.trim().is_empty() {
        return "Set a query in settings to show results.";
    }
    let Some(route) = route(&config.query) else {
        return UNSUPPORTED;
    };
    if !enabled {
        route.disabled()
    } else if !installed {
        route.unavailable()
    } else {
        "No results."
    }
}

fn description<'a>(config: &QueryListConfig, action: &'a Action) -> Option<&'a str> {
    config.show_desc.then_some(&action.desc)
}

#[derive(Clone, Copy)]
pub(super) enum BadgeSide { Left, Right }

fn badge_bounds(
    visible: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    inside: Bounds<Pixels>,
    scale: f32,
    side: BadgeSide,
) -> Option<Bounds<Pixels>> {
    if !jump_mode::bounds_are_contained_by(&inside, &visible.intersect(&clip)) {
        return None;
    }
    let snap_up = |x: Pixels| px((x.as_f32() * scale).ceil() / scale);
    let width = snap_up(inside.size.width);
    let x = match side {
        BadgeSide::Right => snap_up(visible.right() + px(2.)),
        BadgeSide::Left => -snap_up(-visible.left() + px(2.) + width),
    };
    let adjacent = Bounds {
        origin: point(x, snap_up(inside.top())),
        size: size(width, snap_up(inside.size.height)),
    };
    if jump_mode::bounds_are_contained_by(&adjacent, &clip) {
        return Some(adjacent);
    }
    Some(inside)
}

/// Paint in the card's own layer and mask. The absolute canvas adds no
/// hitbox and leaves eligibility tied to the original button measurement.
pub(super) fn jump_badge(
    core: &scoped_jump::ScopedJump,
    id: &multi_launcher::launcher::jump_mode::TargetId,
    side: BadgeSide,
) -> Option<AnyElement> {
    let hint = core.controller.hint_for(id)?.clone();
    let frame = core.frame.clone();
    let generation = core.generation;
    let id = id.clone();
    Some(canvas(
        |_, _, _| (),
        move |_, _, window, app| {
            let frame = frame.borrow();
            let Some(target) = frame.as_ref()
                .filter(|frame| frame.generation == generation && frame.matches_active_session)
                .and_then(|frame| frame.target_geometry(&id)) else { return; };
            let theme = appearance::current(app);
            let Some(position) = jump_mode::jump_badge_placement(target, &hint, theme.metrics)
                else { return; };
            let inside = Bounds {
                origin: target.bounds.origin + point(px(position.left), px(position.top)),
                size: size(px(position.width), px(position.height)),
            };
            let Some(bounds) = badge_bounds(target.visible_bounds, window.content_mask().bounds,
                inside, window.scale_factor(), side) else { return; };
            let run = gpui::TextRun {
                len: hint.as_str().len(),
                font: window.text_style().font(),
                color: appearance::to_hsla(theme.palette.primary_text),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(hint.as_str().to_owned().into(),
                px(theme.metrics.small_text_size), &[run], None);
            let fill = appearance::to_hsla(theme.palette.accent);
            window.paint_quad(gpui::quad(bounds, px(3.), fill, px(0.), fill, gpui::BorderStyle::Solid));
            let origin = bounds.origin + point((bounds.size.width - line.width()) / 2., px(0.));
            let _ = line.paint(origin, bounds.size.height, gpui::TextAlign::Left, None, window, app);
        },
    ).absolute().size(px(0.)).into_any_element())
}

pub(super) fn result_row(
    config: &QueryListConfig,
    index: usize,
    action: &Action,
    button: AnyElement,
    badge: Option<AnyElement>,
) -> AnyElement {
    div()
        .relative()
        .flex()
        .flex_shrink_0()
        .gap_2()
        .items_center()
        // The Jump measurement wrapper and the unwrapped button must keep
        // the same intrinsic width in the two-axis result viewport.
        .child(div().flex_shrink_0().child(button))
        .when_some(description(config, action), |row, text| {
            row.child(
                Label::new(text.to_owned())
                    .id(("query-list-description", index))
                    .text_sm()
                    .whitespace_nowrap()
                    .flex_shrink_0(),
            )
        })
        // The badge is paint-only and must remain above the adjacent description.
        .children(badge)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Action, DISABLED, QueryListConfig, UNAVAILABLE, UNSUPPORTED, caption, description, read,
    };
    use multi_launcher::dashboard::widgets::RefreshMode;
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn web_queries_preserve_stock_terms_filters_and_provider_identity() {
        for (seed, name, wire) in [
            (" g 東京 café !kind:other ", "web_search", "g 東京 café"),
            (" RED  café 東京 ", "reddit", "RED café 東京"),
            (" rs café ", "runescape_search", "rs café"),
            (" OSRS café ", "runescape_search", "OSRS café"),
            (" weather 東京 ", "weather", "weather 東京"),
            (" wiki café ", "wikipedia", "wiki café"),
            (" yt café ", "youtube", "yt café"),
        ] {
            let config = QueryListConfig { query: seed.into(), ..Default::default() };
            let Some(super::Route::Web(provider)) = super::route(seed) else { panic!("missing web route"); };
            assert_eq!(provider.plugin().name(), name);
            let (rows, ()) = read(&config, true, |id, query| {
                assert_eq!((id, query), (name, wire));
                Ok((provider.plugin().search(query), ()))
            }).unwrap();
            assert_eq!(rows.len(), 1, "{seed}");
            assert!(rows[0].action.starts_with("https://"));
            assert!(read::<()>(&config, false, |_, _| panic!("disabled provider")).is_err());
        }
        for seed in ["google foo", "redd foo", "wikiX foo", "o list https://example.test", "https://example.test"] {
            assert!(!matches!(super::route(seed), Some(super::Route::Web(_))), "{seed}");
        }
        let config = QueryListConfig { query: "g test kind:clipboard".into(), ..Default::default() };
        let Some(super::Route::Web(provider)) = super::route(&config.query) else { panic!("missing web route"); };
        let (rows, ()) = read(&config, true, |_, query| Ok((provider.plugin().search(query), ()))).unwrap();
        assert!(rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn additional_static_prefixes_keep_literal_terms_and_filters() {
        for (input, engine, wire) in [
            (" =12+3 kind:calculator ", "calculator", "=12+3"),
            (" = 12 + 3 !kind:other ", "calculator", "= 12 + 3"),
            (" Ts 1700000000 kind:timestamp ", "timestamp", "Ts 1700000000"),
            ("tSm 12345", "timestamp", "tSm 12345"),
            (" DaTe 2026-10-05 + 30 days ", "date_arithmetic", "DaTe 2026-10-05 + 30 days"),
            (" EMOJI list \"Café Alpha\" !id:other ", "emoji", "EMOJI list \"Café Alpha\""),
            (" ASCII Hello World ", "asciiart", "ASCII Hello World"),
        ] {
            let config = QueryListConfig { query: input.into(), count: 1, ..Default::default() };
            let _ = read(&config, true, |name, query| {
                assert_eq!((name, query), (engine, wire));
                Ok((Vec::new(), ()))
            }).unwrap();
            assert_eq!(config.query, input);
        }
        for input in ["=", "= history", "=list", "calc list", "calc pad", "tsx 12", "tsmfoo 12", "dates today", "emojiX smile", "asciiart Hello", "unknown ts 12"] {
            assert!(super::route(input).is_none(), "{input}");
        }
    }

    #[test]
    fn static_searches_keep_filters_and_never_admit_other_prefixes() {
        let config = QueryListConfig { query: " CaSe Hello !kind:other ".into(), ..Default::default() };
        let (rows, ()) = read(&config, true, |provider, query| {
            assert_eq!(provider, "text_case");
            assert_eq!(query, "CaSe Hello");
            Ok((vec![Action { label: "Hello".into(), desc: "Case".into(),
                action: "clipboard:Hello".into(), args: None }], ()))
        }).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(super::route("conv 1 m to cm").map(super::Route::engine), Some("unit_convert"));
        assert!(super::route("cases something").is_none());
        assert!(read::<()>(&config, false, |_, _| panic!("disabled")).is_err());
    }

    #[test]
    fn query_list_badge_clears_button_only_when_the_snapped_badge_fits_the_card() {
        use gpui_kit::{Bounds, point, px, size};
        let rect = |x, y, w, h| Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        let visible = rect(12., 7., 95., 28.);
        let inside = rect(91.5, 7., 15.5, 21.);
        for scale in [1., 1.25, 1.5, 2.] {
            let clip = rect(0., 0., 180., 40.);
            let right = super::badge_bounds(visible, clip, inside, scale, super::BadgeSide::Right).unwrap();
            assert!(right.left() >= visible.right() + px(2.));
            assert!(crate::gpui_frontend::jump_mode::bounds_are_contained_by(&right, &clip));
            let tight = rect(0., 0., right.right().as_f32() - 0.1, 40.);
            assert_eq!(super::badge_bounds(visible, tight, inside, scale, super::BadgeSide::Right), Some(inside));
            for side in [super::BadgeSide::Right, super::BadgeSide::Left] {
                assert!(super::badge_bounds(visible, rect(0., 0., 90., 40.), inside, scale, side).is_none());
                assert!(super::badge_bounds(visible, rect(108., 0., 60., 40.), inside, scale, side).is_none());
            }
            let left = super::BadgeSide::Left;
            assert_eq!(super::badge_bounds(visible, clip, inside, scale, left), Some(inside));
            let wide = rect(-20., 0., 200., 40.);
            let badge = super::badge_bounds(visible, wide, inside, scale, left).unwrap();
            assert!(badge.right() <= visible.left() - px(2.));
            assert!(crate::gpui_frontend::jump_mode::bounds_are_contained_by(&badge, &wide));
        }
    }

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
            "o",
            "o alpha",
            "o listings",
            "omni_search list",
            "o rm beta",
            "q f list",
            "bm",
            "bm add https://example.test",
            "BM rm Research",
            "bm remove Research",
            "bm listX",
            "bookmarks list",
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
            assert_eq!((name, query), ("folders", "f list MuxQueryList"));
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
    fn query_list_bookmark_read_preserves_terms_filters_and_membership_feedback() {
        let config = QueryListConfig {
            query: " bM   LiSt  Research !kind:other ".into(),
            ..Default::default()
        };
        assert_eq!(caption(&config, false, true), super::BOOKMARKS_DISABLED);
        assert_eq!(caption(&config, true, false), super::BOOKMARKS_UNAVAILABLE);
        assert_eq!(read::<()>(&config, false, |_, _| panic!("disabled provider")).unwrap_err(),
            super::BOOKMARKS_DISABLED);
        assert_eq!(read::<()>(&config, true, |_, _| Err("missing")).unwrap_err(),
            super::BOOKMARKS_UNAVAILABLE);
        let (rows, _) = read(&config, true, |engine, wire| {
            assert_eq!((engine, wire), ("bookmarks", "bm list Research"));
            let row = |desc: &str| Action {
                label: "Research".into(), action: "https://example.test".into(), desc: desc.into(), args: None,
            };
            Ok((vec![row("Bookmark"), row("other")], ()))
        }).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].desc, "Bookmark");
    }

    #[test]
    fn query_list_omni_only_normalizes_route_and_keeps_filters_and_terms() {
        let mut config = QueryListConfig {
            query: "  O\tLiSt   \"Café Alpha\" kind:muxdoc ".into(),
            ..Default::default()
        };
        let literal = config.query.clone();
        let (rows, _) = read(&config, true, |name, query| {
            assert_eq!((name, query), ("omni_search", "o list \"Café Alpha\""));
            let row = |desc: &str| Action {
                label: desc.into(),
                action: desc.into(),
                desc: desc.into(),
                args: None,
            };
            Ok((vec![row("other"), row("muxdoc")], ()))
        })
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].desc, "muxdoc");
        assert_eq!(config.query, literal);
        config.query = "o list".into();
        assert_eq!(caption(&config, false, true), super::OMNI_DISABLED);
        assert_eq!(caption(&config, true, false), super::OMNI_UNAVAILABLE);
        let _ = read(&config, true, |name, query| {
            assert_eq!((name, query), ("omni_search", "o list"));
            Ok((Vec::new(), ()))
        })
        .unwrap();
    }

    #[test]
    fn query_list_notes_and_todo_edit_use_checked_read_routes() {
        let row = |label: &str, kind: &str| Action {
            label: label.into(),
            action: label.into(),
            desc: kind.into(),
            args: None,
        };
        for (query, engine, wire) in [
            (" NoTeS\tLiSt  #Work kind:note ", "notes", "note list #Work"),
            ("NOTE open Café", "notes", "note open Café"),
            ("note search \"Café Alpha\"", "notes", "note search \"Café Alpha\""),
            ("notes backlinks Source", "notes", "note backlinks Source"),
            ("note mentions Source", "notes", "note mentions Source"),
            (" ToDo  EDIT  Review kind:todo ", "todo", "todo edit Review"),
        ] {
            let config = QueryListConfig { query: query.into(), ..Default::default() };
            let (rows, ()) = read(&config, true, |provider, query| {
                assert_eq!((provider, query), (engine, wire));
                Ok((vec![row("result", if engine == "notes" { "Note" } else { "Todo" })], ()))
            }).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(config.query, query);
            assert!(read::<()>(&config, false, |_, _| panic!("disabled provider")).is_err());
            assert!(read::<()>(&config, true, |_, _| Err("missing")).is_err());
        }
        for query in ["note new title", "note rm title", "note reload", "note tags",
            "todo add title", "todo rm 0", "todo list", "todo editX title", "notes listX"] {
            let config = QueryListConfig { query: query.into(), ..Default::default() };
            assert_eq!(read::<()>(&config, true, |_, _| panic!("unsafe route {query}")).unwrap_err(), UNSUPPORTED);
        }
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
