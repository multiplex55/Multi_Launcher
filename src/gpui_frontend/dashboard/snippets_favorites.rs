//! Favorite snippets are projected from the dashboard's existing watched favorites.
use super::*;
use multi_launcher::plugins::fav::FavEntry;
use multi_launcher::plugins::snippets::SnippetSearchSnapshot;

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    settings_epoch: u64,
    settings_signal: Arc<AtomicU64>,
    stamp: (u64, u64),
    index: usize,
    occurrence: usize,
    entry: FavEntry,
}

impl Origin {
    pub(in crate::gpui_frontend) fn action_current(&self, action: &Action) -> bool {
        invocation(&self.entry).action == *action && self.layout_current()
    }

    pub(in crate::gpui_frontend) fn host_revision_current(&self, revision: u64) -> bool {
        self.revision == revision
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.settings_signal.load(Ordering::Acquire) == self.settings_epoch && self.source.claim(|snapshot| {
            snapshot.generation == self.generation
                && stamp_current(self.stamp, snapshot.pinned_favorites_stamp,
                    self.source.pinned_favorites_epoch.load(Ordering::Acquire))
                && snapshot.slots.iter().any(|slot| slot.identity == self.slot
                    && matches!(&slot.widget, Widget::SnippetsFavorites { config, .. }
                        if snapshot.pinned_favorites.as_ref().is_some_and(|rows|
                            matching(rows, self.index, self.occurrence, &self.entry, config.count))))
        })
    }
}

fn favorite(entry: &FavEntry) -> bool {
    let action = entry.action.to_lowercase();
    action.starts_with("clipboard:") || action.starts_with("snippet:") || action.starts_with("query:cs")
}

fn rows(entries: &[FavEntry], count: usize) -> Vec<(usize, usize, &FavEntry)> {
    entries.iter().enumerate().filter(|(_, entry)| favorite(entry)).take(count)
        .map(|(index, entry)| {
            let occurrence = entries[..index].iter().filter(|previous| *previous == entry).count();
            (index, occurrence, entry)
        }).collect()
}

fn matching(entries: &[FavEntry], index: usize, occurrence: usize, entry: &FavEntry, count: usize) -> bool {
    rows(entries, count).iter().any(|(i, n, row)| *i == index && *n == occurrence && *row == entry)
}

fn stamp_current(painted: (u64, u64), published: Option<(u64, u64)>, epoch: u64) -> bool {
    published == Some(painted) && painted.1 == epoch
}

fn invocation(entry: &FavEntry) -> WidgetAction {
    WidgetAction {
        action: Action { label: entry.label.clone(), desc: "Fav".into(),
            action: entry.action.clone(), args: entry.args.clone() },
        query_override: Some("fav".into()),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Route {
    Snippet(String),
    Copy(String),
    Query,
}

fn route(action: &Action) -> Option<Route> {
    if action.args.is_some() { return None; }
    if let Some(alias) = multi_launcher::plugins::snippets::decode_snippet_run_action(&action.action) {
        return Some(Route::Snippet(alias));
    }
    match multi_launcher::commands::parse_action(action).ok()? {
        Command::Clipboard(multi_launcher::commands::ClipboardCommand::SetText { text })
            if !text.contains('\0') && action.action.strip_prefix("clipboard:") == Some(text.as_str()) =>
                Some(Route::Copy(text)),
        Command::Query(QueryCommand::Set { .. }) if manual_outcome(action).is_some() => Some(Route::Query),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{FavEntry, Route, invocation, matching, route, rows, stamp_current};
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use std::sync::Mutex;

    fn entry(label: &str, action: &str) -> FavEntry {
        FavEntry { label: label.into(), action: action.into(), args: None }
    }

    #[test]
    fn stock_filter_count_order_and_duplicate_receipts() {
        let entries = vec![entry("skip", "url:x"), entry("first", "SNIPPET:bad"),
            entry("same", "snippet:run:a"), entry("same", "snippet:run:a"),
            entry("query", "QuErY:Cs list"), entry("copy", "clipboard:hello")];
        let projected = rows(&entries, 3);
        assert_eq!(projected.iter().map(|(i, n, _)| (*i, *n)).collect::<Vec<_>>(),
            vec![(1, 0), (2, 0), (3, 1)]);
        assert!(rows(&entries, 0).is_empty());
        assert!(matching(&entries, 3, 1, &entries[3], 3));
        assert!(!matching(&entries, 3, 0, &entries[3], 3));
        assert!(!matching(&entries, 3, 1, &entries[3], 2));
        let mut changed = entries.clone();
        changed[3].args = Some("changed".into());
        assert!(!matching(&changed, 3, 1, &entries[3], 3));
        assert!(stamp_current((4, 8), Some((4, 8)), 8));
        assert!(!stamp_current((4, 8), Some((4, 8)), 9));
        assert!(!stamp_current((4, 8), Some((5, 8)), 8));
    }

    #[test]
    fn stock_config_defaults_and_invalid_live_update() {
        use super::super::{DashboardLayout, Widget, WidgetRegistry, project, retain_widget_runtime_config};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(&path, br#"{"slots":[{"id":"fav","widget":"snippets_favorites","row":0,"col":0,"settings":{}}]}"#).unwrap();
        let mut layout = DashboardLayout::load(&path, &WidgetRegistry::with_defaults()).unwrap();
        let mut previous = project(&layout);
        assert!(matches!(&previous[0].widget, Widget::SnippetsFavorites { config, .. } if config.count == 6));
        layout.slots[0].settings = serde_json::json!({"count": 2});
        let mut next = project(&layout);
        retain_widget_runtime_config(&previous, &mut next);
        previous = next;
        layout.slots[0].settings = serde_json::json!({"count": "invalid"});
        let mut next = project(&layout);
        retain_widget_runtime_config(&previous, &mut next);
        assert!(matches!(&next[0].widget, Widget::SnippetsFavorites { config, .. } if config.count == 2));
    }

    #[test]
    fn only_checked_typed_routes_keep_stock_action() {
        let fav = entry("label", "snippet:run:a%20b");
        let action = invocation(&fav);
        assert_eq!(action.action.desc, "Fav");
        assert_eq!(action.action.action, fav.action);
        assert_eq!(action.query_override.as_deref(), Some("fav"));
        assert_eq!(route(&action.action), Some(Route::Snippet("a b".into())));
        let classify = |s: &str| route(&invocation(&entry("label", s)).action);
        assert_eq!(classify("clipboard:hello"), Some(Route::Copy("hello".into())));
        assert_eq!(classify("query:cs list"), Some(Route::Query));
        for invalid in ["snippet:run:%GG", "snippet:remove:a", "SNIPPET:run:a",
            "clipboard:clear", "clipboard:copy:1", "clipboard:dialog", "clipboard:a\0b"] {
            assert_eq!(classify(invalid), None, "{invalid:?}");
        }
        let mut with_args = action.action;
        with_args.args = Some("unexpected".into());
        assert_eq!(route(&with_args), None);
    }

    #[derive(Default)]
    struct Clipboard(Mutex<Vec<String>>);
    impl ClipboardBackend for Clipboard {
        fn read_text(&self) -> Result<String, ClipboardError> { panic!("unexpected clipboard read") }
        fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
            self.0.lock().unwrap().push(text.to_owned());
            Ok(())
        }
        fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
            if !current() { return Ok(false); }
            self.write_text(text)?;
            Ok(true)
        }
    }

    #[test]
    fn favorite_copy_checks_authority_at_writer_without_reading() {
        use crate::gpui_frontend::external_launch::copy_if_current;
        let backend = Clipboard::default();
        assert!(copy_if_current(&backend, "hello", &|| false).is_err());
        assert!(copy_if_current(&backend, "hello", &|| true).is_ok());
        assert_eq!(*backend.0.lock().unwrap(), vec!["hello"]);
    }

    #[test]
    fn favorite_copy_revoked_while_acquiring_writer_preserves_clipboard() {
        use crate::gpui_frontend::external_launch::copy_if_current;
        use std::sync::atomic::{AtomicBool, Ordering};
        struct RevokedWriter {
            current: AtomicBool,
            clipboard: Clipboard,
        }
        impl ClipboardBackend for RevokedWriter {
            fn read_text(&self) -> Result<String, ClipboardError> { panic!("unexpected clipboard read") }
            fn write_text(&self, text: &str) -> Result<(), ClipboardError> { self.clipboard.write_text(text) }
            fn write_text_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                self.current.store(false, Ordering::Release);
                if !current() { return Ok(false); }
                self.write_text(text)?;
                Ok(true)
            }
            fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
                self.write_text_if(text, current)
            }
        }
        let backend = RevokedWriter {
            current: AtomicBool::new(true),
            clipboard: Clipboard(Mutex::new(vec!["original".into()])),
        };
        assert!(copy_if_current(&backend, "replacement", &|| backend.current.load(Ordering::Acquire)).is_err());
        assert_eq!(*backend.clipboard.0.lock().unwrap(), vec!["original"]);
    }
}

impl RootWindow {
    pub(super) fn dashboard_snippets_favorites_tile(
        &self, slot: &Slot, config: &SnippetsFavoritesConfig, generation: u64, epoch: u64,
        revision: u64, favorites: Option<&Arc<Vec<FavEntry>>>, stamp: Option<(u64, u64)>, cx: &Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let mut card = div().id("dashboard-favorite-snippets").flex_shrink_0().flex().flex_col()
            .items_start().gap(px(metrics.item_spacing_y)).pt(px(metrics.item_spacing_y))
            .border_t_1().border_color(appearance::to_hsla(theme.palette.control_border))
            .child(Label::new("Favorite snippets").text_size(px(metrics.body_text_size)));
        if config.count == 0 {
            return card.child(Label::new("No favorite snippets yet.")).into_any_element();
        }
        let Some((favorites, stamp)) = favorites.zip(stamp) else {
            return card.child(Label::new("Favorites unavailable.")).into_any_element();
        };
        let projected = rows(favorites, config.count);
        if projected.is_empty() {
            return card.child(Label::new("No favorite snippets yet.")).into_any_element();
        }
        for (index, occurrence, entry) in projected {
            let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                generation, epoch, revision, stamp, index, occurrence, entry: entry.clone(),
                settings_epoch: self.favorite_effect_settings_epoch.load(Ordering::Acquire),
                settings_signal: self.favorite_effect_settings_epoch.clone() };
            let supported = self.favorite_snippet_route_available(&invocation(entry).action);
            card = card.child(Button::new(("dashboard-favorite-snippet", index)).label(entry.label.clone())
                .small().h(px(metrics.row_min_height)).px(px(metrics.button_padding_x)).max_w_full()
                .tab_stop(true).disabled(!supported)
                .when(!supported, |button| button.tooltip("This favorite action is unavailable here."))
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_favorite_snippet(origin.clone(), window, cx);
                })));
        }
        card.into_any_element()
    }

    fn favorite_snippet_route_available(&self, action: &Action) -> bool {
        if self.plugin_membership_pending.is_some() || self.plugin_membership_uncertain { return false; }
        match route(action) {
            Some(Route::Snippet(alias)) => self.snippets_membership_enabled()
                && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "snippets")
                && self.search_catalog.providers.snippets_owner().is_some_and(|owner| {
                    let snapshot = owner.snapshot();
                    snapshot.healthy && super::super::snippets::exact_named_index(
                        &snapshot.entries, &snapshot.entries, &alias).is_some()
                }),
            Some(Route::Copy(_)) => self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("clipboard"))
                && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "clipboard"),
            Some(Route::Query) => true,
            None => false,
        }
    }

    fn activate_favorite_snippet(&mut self, origin: Origin, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !Arc::ptr_eq(&self.dashboard_source, &origin.source)
            || !self.dashboard_action_current(origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx)
            || !origin.layout_current() { return; }
        let invocation = invocation(&origin.entry);
        if !self.favorite_snippet_route_available(&invocation.action) { return; }
        match route(&invocation.action) {
            Some(Route::Snippet(alias)) => {
                let Some(owner) = self.search_catalog.providers.snippets_owner() else { return; };
                let snapshot: SnippetSearchSnapshot = owner.snapshot();
                if !snapshot.healthy { return; }
                let Some(entry) = super::super::snippets::exact_named_index(&snapshot.entries, &snapshot.entries, &alias)
                    .and_then(|index| snapshot.entries.get(index)).cloned() else { return; };
                let Some(query) = invocation.query_override else { return; };
                self.start_dashboard_snippet_run(invocation.action, entry, snapshot,
                    super::DashboardSnippetOrigin::Favorite(origin), query, window, cx);
            }
            Some(Route::Copy(text)) => self.start_dashboard_favorite_copy(invocation.action, text, origin, window, cx),
            Some(Route::Query) => {
                let Some(outcome) = manual_outcome(&invocation.action) else { return; };
                if let Some(permit) = self.restart_admission.admit() && origin.layout_current() {
                    let _ = self.apply_query_set_outcome(outcome, permit, window, cx);
                }
            }
            None => {}
        }
    }
}
