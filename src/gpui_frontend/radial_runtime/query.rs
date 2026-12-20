use super::*;
use crate::gpui_frontend::{LauncherResultOrigin, LauncherSearchResult};
use multi_launcher::radial::dynamic::MutableResultCatalogVersions;
use multi_launcher::radial::model::QueryRunMode;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

/// Only rank once every routed provider can supply a terminal projection.
/// Returning an error leaves the original launcher and its provider receipts intact.
fn terminal_provider_rows(root: &RootWindow, query: &str) -> Result<TerminalRows, String> {
    if query.trim().is_empty() {
        return Ok(TerminalRows { rows: Vec::new(), history: None });
    }
    let effective = super::super::plugin_editor::effective_membership(
        root.enabled_plugins.as_ref(), root.plugin_membership_pending,
    );
    if let Some(owner) = pending_owner(
        query, root.enabled_plugins.as_ref(), effective.as_deref(),
        root.enabled_capabilities.as_ref(), root.mkmacro_search_enabled(),
    ) {
        return Err(format!("{owner} requires its launcher owner receipt"));
    }
    project_terminal_rows(root.search_catalog.providers.plugins(), query,
        effective.as_deref(), root.enabled_capabilities.as_ref(),
        root.plugin_membership_pending.map(|plugin| plugin.id()),
        |plugin, effective| root.search_catalog.providers.retained_projection(plugin, effective))
}

/// Foreground Search can append rows after the metadata provider pass or
/// suspend publication for an owner. These routes cannot be ranked from
/// metadata alone, including when the current owner has no rows.
fn pending_owner(
    query: &str, configured: Option<&HashSet<String>>, effective: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>, named_macros: bool,
) -> Option<&'static str> {
    use super::super::{calculator_search, file_search, missing_search, mkmacro, search_providers,
        tempfile_search, timer_search, todo_links, window_search};
    let (filtered, _) = multi_launcher::common::query::split_action_filters(query);
    let enabled = |name: &str| effective.is_none_or(|set| set.contains(name))
        && multi_launcher::settings::provider_search_capability_enabled(caps, name);
    if named_macros && mkmacro::named::is_named_query(query) { return Some("Macro"); }
    if todo_links::enabled(effective, caps) {
        if todo_links::is_query(query) || todo_links::bare_query(query)
            || multi_launcher::plugins::todo::todo_edit_filter(&filtered).is_some() {
            return Some("Todo");
        }
    }
    if enabled("notes") && search_providers::note_relationship_query(&filtered) {
        return Some("Note relationships");
    }
    if enabled("timer") && timer_search::requires_owner(query) { return Some("Timer"); }
    if missing_search::enabled(effective, caps) && missing_search::query_is_missing(query) {
        return Some("Missing");
    }
    if tempfile_search::enabled(effective, caps) && tempfile_search::supported_query(query) {
        return Some("Temporary files");
    }
    if file_search::enabled(configured, caps) && file_search::typed_query(query) {
        return Some("File Search");
    }
    if window_search::enabled(configured, caps) && window_search::query_is_windows(query) {
        return Some("Windows");
    }
    if configured.is_none_or(|set| set.contains("calculator"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "calculator")
        && calculator_search::eligible_query(query) {
        return Some("Calculator");
    }
    None
}

struct TerminalRows {
    rows: Vec<(String, Action)>,
    history: Option<super::super::history_search::Projection>,
}

fn project_terminal_rows<'a>(
    plugins: impl IntoIterator<Item = &'a dyn multi_launcher::plugin::Plugin>, query: &str,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>, excluded: Option<&str>,
    mut project: impl FnMut(&dyn multi_launcher::plugin::Plugin, &str) -> Result<Vec<Action>, String>,
) -> Result<TerminalRows, String> {
    let google = query.trim().to_lowercase().starts_with("g ")
        .then(|| HashSet::from(["web_search".to_owned()]));
    let mut history = None;
    let rows = multi_launcher::plugin::project_filtered_plugins_with_origin(
        plugins.into_iter().filter(|plugin| Some(plugin.name()) != excluded),
        query, google.as_ref().or(enabled), caps,
        |plugin, effective| {
            if plugin.name() == "history" {
                let (rows, projection) = super::super::history_search::Projection::isolated(effective)?;
                history = projection;
                Ok(rows)
            } else {
                project(plugin, effective)
            }
        },
    )?;
    if history.as_ref().is_some_and(|projection| !projection.is_current()) {
        return Err("History changed during read-only search".into());
    }
    Ok(TerminalRows { rows, history })
}

fn first_ranked<T>(rows: impl IntoIterator<Item = T>, freeze: impl FnOnce(T) -> Option<T>) -> Option<T> {
    freeze(rows.into_iter().next()?)
}

fn query_revision(revision: u64, origin: &LauncherResultOrigin) -> u64 {
    let mut stamp = std::collections::hash_map::DefaultHasher::new();
    revision.hash(&mut stamp);
    std::mem::discriminant(origin).hash(&mut stamp);
    match origin {
        LauncherResultOrigin::Indexed { generation, index } => { generation.hash(&mut stamp); index.hash(&mut stamp); }
        LauncherResultOrigin::Provider(name) => name.hash(&mut stamp),
        _ => {}
    }
    stamp.finish()
}

fn screen_draw_published(
    query: &str, action: &Action, busy: bool, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    super::super::screen_draw_capture::search_available(action, busy)
        && super::super::screen_draw_toolbar::current_provider(
            query, action, enabled, caps,
        )
}

/// Apply the same publication gates as foreground Search. Unknown owners
/// must supply their own receipt before they can participate in ranking.
fn publication_allowed(
    root: &RootWindow, query: &str, provider: &str, action: &Action,
) -> Result<bool, String> {
    use super::super::{
        self as frontend, base_convert_search, batch_rename, calendar_view, color_pick,
        clipboard_history, dashboard_editor, diff_view, duplicate_finder, explorer_tabs,
        folder_size, gesture_editor, hotfolder, multi_manager, ocr_selection,
        search_replace, settings_navigation,
        tempfile_search, timer_view, todo_view, unit_convert_search,
    };
    let enabled = root.enabled_plugins.as_ref();
    let caps = root.enabled_capabilities.as_ref();
    Ok(match provider {
        "history" => true, // compose_with_history checks the captured receipt
        "screen_draw" => screen_draw_published(query, action, root.screen_draw_host.is_busy(), enabled, caps),
        "ocr" => ocr_selection::current_provider(query, action, enabled, caps),
        "color_picker" => color_pick::current_provider(&root.search_catalog.providers.color_picker, query, action, enabled, caps),
        "base_convert" => base_convert_search::classify(provider, action).is_some(),
        "unit_convert" => unit_convert_search::classify(provider, action).is_some(),
        "dropcalc" => frontend::calculator_search::classify_dropcalc(provider, query, action, enabled, caps).is_some(),
        "clipboard" => clipboard_history::current_provider(query, action, enabled, caps),
        "tempfile" => tempfile_search::publication_allows(query, action, false, enabled, caps),
        "timer" => timer_view::current_provider(query, action, enabled, caps),
        "todo" => todo_view::current_provider(query, action, enabled, caps),
        "calendar" => calendar_view::current_provider(query, action, enabled, caps),
        "mouse_gestures" => gesture_editor::current_provider(query, action, enabled, caps),
        "favorites" => frontend::favorite_search::is_launchable(action)
            || frontend::is_supported_launcher_search_action(action),
        "settings" if action.action == "settings:search" =>
            settings_navigation::current_provider(query, action, enabled, caps).is_some(),
        "settings" if action.action == "dashboard:settings" =>
            dashboard_editor::current_provider(query, action, enabled, caps),
        "diff" => diff_view::provider_is_current(query, action, enabled, caps),
        "batch_rename" => batch_rename::provider_is_current(query, action, enabled, caps),
        "search_replace" => search_replace::provider_is_current(query, action, enabled, caps),
        "explorer_tabs" => explorer_tabs::provider_is_current(query, action, enabled, caps),
        "hotfolder" => hotfolder::provider_is_current(query, action, enabled, caps),
        "duplicate_finder" => duplicate_finder::current_provider(query, action, enabled, caps),
        "MultiManager" => multi_manager::current_provider(query, action, enabled, caps),
        "folder_size" => folder_size::current_provider(query, action, enabled, caps),
        #[cfg(windows)]
        "file_operations" => frontend::file_operations_center::provider_is_current(query, action, enabled, caps),
        #[cfg(windows)]
        "file_lock" => frontend::file_lock::current_provider(query, action, enabled, caps),
        #[cfg(windows)]
        "zip_extractor" => frontend::zip_provider_is_current(provider, query, action, enabled, caps),
        #[cfg(windows)]
        "downloads_triage" => frontend::is_downloads_triage_opener(action),
        name if super::super::external_launch::AssociationKind::from_provider_name(name).is_some() =>
            super::super::external_launch::provider_association_by_name(name, action).is_some(),
        "hash_generator" | "settings" | "help" | "activity" | "notification_inbox"
        | "json_utility" | "xml_toolkit" | "regex_tester" | "markdown_studio"
        | "diagram_studio" | "qr" | "table_utility" | "csv" | "screenshot"
        | "pinboard" | "crop" | "recording" | "image_compare" | "brightness"
        | "volume" | "convert_panel" | "text_case" | "emoji" | "asciiart" | "lorem"
        | "random" => frontend::provider_action_is_publishable(
            &root.search_catalog.providers, provider, query, action, enabled, caps,
        ),
        _ => return Err(format!("{provider} requires its launcher publication receipt")),
    })
}

impl RootWindow {
    pub(super) fn radial_terminal_first(&self, query: &str) -> Result<LauncherSearchResult, String> {
        let projected = terminal_provider_rows(self, query)?;
        let empty = projected.rows.is_empty();
        let mut rows = Vec::new();
        for (provider, action) in projected.rows {
            if publication_allowed(self, query, &provider, &action)? {
                rows.push((provider, action));
            }
        }
        let first = first_ranked(self.search_catalog.compose_with_history(query, rows, empty, projected.history.as_ref()), |row| {
            matches!(&row.origin, LauncherResultOrigin::Saved | LauncherResultOrigin::Indexed { .. }
                | LauncherResultOrigin::CachedCommand | LauncherResultOrigin::Provider(_)).then_some(row)
        });
        if projected.history.as_ref().is_some_and(|history| !history.is_current()) {
            return Err("History changed during read-only search".into());
        }
        first.ok_or_else(|| "No executable first launcher result is available".to_owned())
    }

    pub(super) fn freeze_radial_first(&self, query: &str) -> Result<(ResolvedDeferredSelection, LauncherSearchResult), String> {
        let revision = self.search_catalog.canonical_revision;
        let versions = MutableResultCatalogVersions::current();
        let row = self.radial_terminal_first(query)?;
        let command = parse_action(&row.action).map_err(|error| error.to_string())?;
        let association = super::super::external_launch::provider_association(&row.origin, &row.action);
        let executable = supported(&command) || association.is_some() || row.saved_url().is_some();
        if !executable || catalog_command(&command) {
            return Err("The first launcher result has no checked radial execution route".into());
        }
        let catalog = &self.search_catalog;
        let context = ActionTargetResolverContext::new(&catalog.folder_aliases_lc,
            &catalog.bookmark_aliases_lc, catalog.saved_actions());
        let resolved = ActionTargetResolver.resolve(&row.action, &context);
        let context = multi_launcher::universal_actions::ActionResolutionContext::new(
            multi_launcher::universal_actions::ActionSurface::RadialMenu, query);
        let primary = UniversalActionRegistry.resolve(&resolved, &context).into_iter()
            .find(|action| action.id == action_ids::RESULT_EXECUTE && action.is_available())
            .ok_or_else(|| "The first launcher result has no available primary action".to_owned())?;
        let requirement = multi_launcher::radial::handoff::interaction_requirement(&primary);
        if revision != catalog.canonical_revision || versions != MutableResultCatalogVersions::current() {
            return Err("Launcher catalogs changed during read-only search".into());
        }
        let selection = ResolvedDeferredSelection {
            binding: FrozenBinding::Runtime { target: resolved.target, selected_action: row.action.clone(),
                action_id: primary.id, identity: None },
            requirement,
            origin: DeferredDispatchOrigin::Query { query: query.to_owned(), mode: QueryRunMode::ExecuteFirst,
                selected_action: Some(row.action.clone()), provider_revision: Some(query_revision(revision, &row.origin)),
                result_catalog_versions: Some(versions), explanation: None },
        };
        Ok((selection, row))
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, HashSet};
    struct Unfinished;
    impl multi_launcher::plugin::Plugin for Unfinished {
        fn name(&self) -> &str { "unfinished" }
        fn description(&self) -> &str { "Test nonterminal provider" }
        fn capabilities(&self) -> &[&str] { &["search"] }
        fn search(&self, _: &str) -> Vec<super::Action> { panic!("nonterminal provider must not be called") }
    }

    #[::core::prelude::v1::test]
    fn incomplete_provider_set_never_returns_partial_terminal_rows() {
        use multi_launcher::plugin::Plugin;
        use super::project_terminal_rows;
        let providers: [&dyn Plugin; 2] = [&Unfinished, &multi_launcher::plugins_builtin::WebSearchPlugin];
        let project = |plugin: &dyn Plugin, query: &str| {
            if plugin.name() == "web_search" {
                Ok(Plugin::search(&multi_launcher::plugins_builtin::WebSearchPlugin, query))
            } else {
                Err(format!("{} requires a retained projection", plugin.name()))
            }
        };
        assert!(project_terminal_rows(providers, "a", None, None, None, project).err().unwrap().contains("unfinished"));
        let google = project_terminal_rows(providers, "g rust", None, None, None, project).unwrap();
        assert_eq!(google.rows.len(), 1);
        assert_eq!(google.rows[0].0, "web_search");
        assert!(project_terminal_rows(providers, "anything", Some(&Default::default()), None, None, project).unwrap().rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn installed_projection_matches_foreground_routing_for_default_queries() {
        use crate::gpui_frontend::search_providers;
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for query in ["notepad", "g rust", "kind:https g rust", "xml", "activity", "check missing"] {
            let projected = super::project_terminal_rows(providers.plugins(), query, None, None, None,
                |plugin, effective| providers.retained_projection(plugin, effective));
            if query == "check missing" {
                assert!(projected.is_err());
                continue;
            }
            let actual = projected.unwrap().rows;
            let expected = search_providers::search_routed(providers.plugins(), query, None, None);
            assert_eq!(actual, expected, "{query}");
        }
        let disabled = Default::default();
        let projected = super::project_terminal_rows(providers.plugins(), "xml", Some(&disabled), None, None,
            |plugin, effective| providers.retained_projection(plugin, effective)).unwrap();
        assert!(projected.rows.is_empty());
    }

    #[::core::prelude::v1::test]
    fn retained_composition_preserves_canonical_saved_identity() {
        use crate::gpui_frontend::{LauncherResultOrigin, tests::completion_catalog};
        use multi_launcher::actions::Action;
        let saved = Action {
            label: "Notepad".into(), desc: "Saved reference".into(),
            action: "https://example.com/notepad".into(), args: None,
        };
        let catalog = completion_catalog(vec![saved.clone()], true, None);
        let projected = super::project_terminal_rows(catalog.providers.plugins(), "app Notepad", None, None, None,
            |plugin, query| catalog.providers.retained_projection(plugin, query)).unwrap();
        let rows = catalog.compose_with_history("app Notepad", projected.rows, true, projected.history.as_ref());
        assert_eq!(rows[0].action, saved);
        assert_eq!(rows[0].origin, LauncherResultOrigin::Saved);
    }

    #[::core::prelude::v1::test]
    fn foreground_owner_additions_cannot_be_ranked_from_metadata() {
        use crate::gpui_frontend::search_providers::{self, TimerMutationRows, TodoEditRows};
        use multi_launcher::plugin::Plugin;
        let timer_row = Action {
            label: "Pause timer 42".into(), desc: "Timer".into(),
            action: "timer:pause:42".into(), args: None,
        };
        let todo_row = Action {
            label: "Edit task".into(), desc: "Todo".into(),
            action: "todo:edit:fixture".into(), args: None,
        };
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (query, owner, extra) in [
            ("timer pause 42", "Timer", &timer_row),
            ("todo edit task", "Todo", &todo_row),
        ] {
            let metadata = search_providers::search_routed(providers.plugins(), query, None, None);
            let timer = [timer_row.clone()];
            let todo = [todo_row.clone()];
            let augmented = if owner == "Timer" {
                search_providers::search_routed([&TimerMutationRows(&timer) as &dyn Plugin], query, None, None)
            } else {
                search_providers::search_routed([&TodoEditRows(&todo) as &dyn Plugin], query, None, None)
            };
            assert!(!metadata.iter().any(|(_, row)| row == extra));
            assert!(augmented.iter().any(|(_, row)| row == extra));
            assert_eq!(super::pending_owner(query, None, None, None, false), Some(owner));
        }
        let disabled = HashSet::new();
        assert_eq!(super::pending_owner("timer pause 42", Some(&disabled), Some(&disabled), None, false), None);
        assert_eq!(super::pending_owner("todo edit task", Some(&disabled), Some(&disabled), None, false), None);
        for query in ["tmp list", "tmp rm test", "fs name", "check missing", "= 2+2", "todo links"] {
            assert!(super::pending_owner(query, None, None, None, false).is_some(), "{query}");
        }
        assert_eq!(super::pending_owner("notepad", None, None, None, false), None);
    }

    #[::core::prelude::v1::test]
    fn screen_draw_publication_respects_live_busy_state() {
        use crate::gpui_frontend::search_providers::ScreenDrawBare;
        use multi_launcher::plugin::Plugin;
        let action = Plugin::search(&ScreenDrawBare, "sd toolbar").pop().unwrap();
        assert!(super::screen_draw_published("sd toolbar", &action, false, None, None));
        assert!(!super::screen_draw_published("sd toolbar", &action, true, None, None));
        let disabled = HashSet::new();
        assert!(!super::screen_draw_published("sd toolbar", &action, false, Some(&disabled), None));
    }

    #[::core::prelude::v1::test]
    fn unfreezable_first_does_not_select_the_second() {
        assert_eq!(super::first_ranked([1, 2], |row| (row == 2).then_some(row)), None);
        assert_eq!(super::first_ranked([2, 1], |row| Some(row)), Some(2));
    }

    #[::core::prelude::v1::test]
    fn terminal_source_receipt_changes_with_origin_and_index_generation() {
        use super::{LauncherResultOrigin as Origin, query_revision};
        assert_ne!(query_revision(1, &Origin::Saved), query_revision(2, &Origin::Saved));
        assert_ne!(query_revision(1, &Origin::Saved), query_revision(1, &Origin::Indexed { generation: 1, index: 0 }));
        assert_ne!(query_revision(1, &Origin::Indexed { generation: 1, index: 0 }), query_revision(1, &Origin::Indexed { generation: 2, index: 0 }));
    }
}
