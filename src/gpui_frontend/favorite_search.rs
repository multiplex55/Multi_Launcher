//! Narrow Search projection and live execution checks for saved Favorites.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::fav::{FavBrowsePlugin, FavPlugin};

pub(super) struct Provider {
    watched: std::sync::Mutex<Option<FavPlugin>>,
}
impl Provider {
    pub(super) fn removal_targets(&self, query: &str) -> HashMap<String, multi_launcher::plugins::fav::FavoriteRowTarget> {
        if multi_launcher::common::strip_prefix_ci(query.trim(), "fav rm").is_none() {
            return HashMap::new();
        }
        self.watched.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref().map(|plugin| plugin.search_removal_targets(query)).unwrap_or_default()
    }

    pub fn new(watch: bool) -> Self {
        Self {
            watched: std::sync::Mutex::new(watch.then(FavPlugin::new)),
        }
    }

    /// Swap the watcher after a verified membership change. The caller retires
    /// the previous watcher off the UI thread.
    pub(super) fn replace_watcher(&self, watcher: Option<FavPlugin>) -> Option<FavPlugin> {
        std::mem::replace(
            &mut *self.watched.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
            watcher,
        )
    }
}
impl Plugin for Provider {
    fn name(&self) -> &str {
        "favorites"
    }
    fn description(&self) -> &str {
        "Run saved favorite commands (prefix: `fav`)"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn commands(&self) -> Vec<Action> {
        multi_launcher::plugins::fav::favorite_commands()
    }
    fn search(&self, query: &str) -> Vec<Action> {
        let watched = self.watched.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        project(query, watched.as_ref().map(|fav| fav as &dyn Plugin))
    }
}
fn project(query: &str, watched: Option<&dyn Plugin>) -> Vec<Action> {
    let browse = FavBrowsePlugin.search(query);
    if !browse.is_empty() {
        return browse;
    }
    let query = query.trim();
    if multi_launcher::common::strip_prefix_ci(query, "fav add").is_some() {
        return Vec::new();
    }
    let removing = multi_launcher::common::strip_prefix_ci(query, "fav rm").is_some();
    watched
        .map(|fav| {
            fav.search(query)
                .into_iter()
                .filter(|action| if removing { removal_label(action).is_some() } else { is_supported(action) })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn removal_label(action: &Action) -> Option<String> {
    if action.args.is_some() || action.desc != "Fav" || !action.action.starts_with("fav:remove:") {
        return None;
    }
    let Command::Storage(StorageCommand::FavoriteRemove(label)) = parse_action(action).ok()? else {
        return None;
    };
    (!label.trim().is_empty() && action.label == format!("Remove fav {label}")).then_some(label)
}

pub(super) fn is_launchable(action: &Action) -> bool {
    is_executable(action) || association(action).is_some()
}

pub(super) fn is_supported(action: &Action) -> bool {
    is_launchable(action) || query_set(action, ActivationSource::Enter).is_some()
}

/// A saved Query Set only updates Search. Query Execute is never admitted here.
pub(super) fn query_set(action: &Action, source: ActivationSource) -> Option<CommandOutcome> {
    if action.desc != "Fav" || !action.action.starts_with("query:") {
        return None;
    }
    let Command::Query(command @ QueryCommand::Set { .. }) = parse_action(action).ok()? else {
        return None;
    };
    let outcome = handle_query(&command, source);
    query_set_outcome_text(&outcome)?;
    Some(outcome)
}

#[cfg(windows)]
fn local_favorite(action: &Action) -> bool {
    action.desc == "Fav"
        && multi_launcher::actions::exec::ordinary_local_path_is_admissible(std::path::Path::new(
            &action.action,
        ))
}

#[cfg(windows)]
fn is_executable(action: &Action) -> bool {
    local_favorite(action) && external_launch::saved_external(action).is_some()
}

#[cfg(not(windows))]
fn is_executable(_: &Action) -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Association {
    Document,
    Folder,
    Url,
}

// Favorites store literal targets without a type. Keep Search free of filesystem
// access and check the required object kind in the worker before claiming the gate.
pub(super) fn association(
    action: &Action,
) -> Option<(Association, multi_launcher::commands::ExternalCommand)> {
    #[cfg(windows)]
    {
        if local_favorite(action) && action.args.is_none() {
            if let Some(command) = external_launch::saved_document(action) {
                return Some((Association::Document, command));
            }
            if let Some(command) = saved_folder::candidate(action) {
                return Some((Association::Folder, command));
            }
        }

        saved_url(action).map(|command| (Association::Url, command))
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        None
    }
}

#[cfg(windows)]
fn saved_url(action: &Action) -> Option<multi_launcher::commands::ExternalCommand> {
    if action.desc != "Fav" || action.args.is_some() {
        return None;
    }
    let command = external_launch::saved_url(action)?;
    if command.args.is_some()
        || command
            .target
            .chars()
            .any(|ch| matches!(ch, '{' | '}' | '<' | '>'))
    {
        return None;
    }

    // Inspect a parsed view only for userinfo; keep the original target for the
    // checked OS association. A configured Favorite must be a public literal URL.
    let parsed = url::Url::parse(&command.target).ok()?;
    let authority = command.target.split_once("://")?.1.split(['/', '?', '#']).next()?;
    (parsed.username().is_empty() && parsed.password().is_none() && !authority.contains('@'))
        .then_some(command)
}

#[derive(Clone)]
pub(super) struct AssociationOrigin {
    index: usize,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    command_epoch: u64,
    command_signal: Arc<AtomicU64>,
    favorites_version: u64,
}

impl AssociationOrigin {
    pub(super) fn capture(
        results: &LauncherSearchResults,
        index: usize,
        command_signal: Arc<AtomicU64>,
    ) -> Self {
        Self {
            index,
            generation: results.generation,
            generation_signal: results.generation_signal.clone(),
            command_epoch: command_signal.load(Ordering::Acquire),
            command_signal,
            favorites_version: multi_launcher::plugins::fav::fav_version(),
        }
    }

    // Store changes revoke an unclaimed launch. Once the worker returns, the
    // Search publication and activation still own its success or failure UI.
    pub(super) fn presentation_current(&self) -> bool {
        self.generation_signal.load(Ordering::Acquire) == self.generation
            && self.command_signal.load(Ordering::Acquire) == self.command_epoch
    }

    pub(super) fn current(&self) -> bool {
        self.presentation_current()
            && multi_launcher::plugins::fav::fav_version() == self.favorites_version
    }

    pub(super) fn matches(
        &self,
        results: &LauncherSearchResults,
        query: &str,
        action: &Action,
    ) -> bool {
        self.current() && results.resolve_result(self.generation, self.index, query)
            .is_some_and(|row| row.action == *action
                && matches!(row.origin, LauncherResultOrigin::Provider(name) if name == "favorites"))
    }
}

fn check_membership(action: &Action, path: &str) -> anyhow::Result<()> {
    let entries = multi_launcher::plugins::fav::load_favs(path)?;
    anyhow::ensure!(
        entries.iter().any(|entry| entry.label == action.label
            && entry.action == action.action
            && entry.args == action.args),
        "Favorite changed or no longer exists"
    );
    Ok(())
}

/// Call off the UI thread with the captured Search origin's current predicate.
/// The persisted entry and one-shot gate are checked before returning the outcome.
pub(super) fn claim_query(
    action: &Action,
    source: ActivationSource,
    path: &str,
    gate: &external_launch::EffectGate,
    current: impl Fn() -> bool,
) -> anyhow::Result<CommandOutcome> {
    anyhow::ensure!(current(), "Favorite is no longer current");
    let Some(outcome) = query_set(action, source) else {
        anyhow::bail!("Favorite is not a supported Query Set");
    };
    check_membership(action, path)?;
    anyhow::ensure!(gate.claim(&current) && current(), "Favorite is no longer current");
    Ok(outcome)
}

pub(super) fn claim_association(
    action: &Action,
    command: &multi_launcher::commands::ExternalCommand,
    path: &str,
    gate: &external_launch::EffectGate,
    current: impl Fn() -> bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(current(), "Favorite is no longer current");
    let Some((kind, expected)) = association(action) else {
        anyhow::bail!("Invalid favorite association");
    };
    anyhow::ensure!(expected == *command, "Favorite target changed");
    #[cfg(windows)]
    {
        check_membership(action, path)?;
        let target = std::path::Path::new(&command.target);
        match kind {
            Association::Document => multi_launcher::actions::exec::checked_local_file(target)?,
            Association::Folder => multi_launcher::actions::exec::checked_local_directory(target)?,
            Association::Url => {}
        }
    }
    #[cfg(not(windows))]
    let _ = (kind, path);
    anyhow::ensure!(
        gate.claim(&current) && current(),
        "Favorite is no longer current"
    );
    Ok(())
}

#[cfg(windows)]
pub(super) fn checked_launch_with(
    action: &Action,
    path: &str,
    launch: impl FnOnce(&str, Option<&str>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(is_executable(action), "Unsupported favorite target");
    check_membership(action, path)?;
    multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&action.action))?;
    launch(&action.action, action.args.as_deref())
}

#[cfg(not(windows))]
pub(super) fn checked_launch_with(
    _: &Action,
    _: &str,
    _: impl FnOnce(&str, Option<&str>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::bail!("Favorite executables require Windows")
}

#[cfg(test)]
mod query_tests {
    use super::{claim_query, query_set, AssociationOrigin};
    use super::super::{external_launch::EffectGate, ActivationSource, Action, QueryPolicy};
    use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

    fn favorite(command: &str, args: Option<&str>) -> Action {
        Action {
            label: "Saved".into(),
            desc: "Fav".into(),
            action: command.into(),
            args: args.map(str::to_owned),
        }
    }

    #[test]
    fn only_single_line_query_set_is_admitted_without_execution() {
        let row = favorite("query:note search", Some(r#"{"query":"alpha"}"#));
        let outcome = query_set(&row, ActivationSource::Enter).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("note search alpha".into()));
        assert!(outcome.activate_first_result.is_none());
        assert!(query_set(&favorite("queryexec:note", None), ActivationSource::Enter).is_none());
        assert!(query_set(&favorite("query:note\nother", None), ActivationSource::Enter).is_none());
        let mut other = row;
        other.desc = "Other".into();
        assert!(query_set(&other, ActivationSource::Enter).is_none());
    }

    #[test]
    fn query_claim_rechecks_exact_persisted_entry_current_origin_and_gate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("favorites.json");
        let path = path.to_str().unwrap();
        let row = favorite("query:note list", None);
        let store = serde_json::json!([{ "label": "Saved", "action": "query:note list" }]);
        std::fs::write(path, serde_json::to_vec(&store).unwrap()).unwrap();
        let gate = EffectGate::default();
        assert!(claim_query(&row, ActivationSource::Click, path, &gate, || false).is_err());
        assert!(!gate.is_entered());
        let mut changed = row.clone();
        changed.args = Some("different".into());
        assert!(claim_query(&changed, ActivationSource::Click, path, &gate, || true).is_err());
        assert!(!gate.is_entered());
        assert_eq!(claim_query(&row, ActivationSource::Click, path, &gate, || true).unwrap().query,
            QueryPolicy::Set("note list".into()));
        assert!(claim_query(&row, ActivationSource::Click, path, &gate, || true).is_err());
        std::fs::write(path, "[]").unwrap();
        assert!(claim_query(&row, ActivationSource::Click, path, &EffectGate::default(), || true).is_err());
    }

    #[test]
    fn query_origin_retires_on_search_or_command_generation_change() {
        let search = Arc::new(AtomicU64::new(5));
        let command = Arc::new(AtomicU64::new(8));
        let origin = AssociationOrigin {
            index: 0,
            generation: 5,
            generation_signal: search.clone(),
            command_epoch: 8,
            command_signal: command.clone(),
            favorites_version: multi_launcher::plugins::fav::fav_version(),
        };
        assert!(origin.presentation_current());
        search.store(6, Ordering::Release);
        assert!(!origin.presentation_current());
        search.store(5, Ordering::Release);
        command.store(9, Ordering::Release);
        assert!(!origin.presentation_current());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::{
        LauncherSearchResults, ResolvedQueryResultsLayout, external_launch::EffectGate,
        tests::completion_catalog,
    };
    use super::{
        Association, AssociationOrigin, Provider, association, checked_launch_with,
        claim_association, is_executable, project,
    };
    use multi_launcher::actions::Action;
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::fav::FavEntry;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    struct Fixture(Vec<Action>);
    impl Plugin for Fixture {
        fn name(&self) -> &str {
            "favorites"
        }
        fn description(&self) -> &str {
            "fixture"
        }
        fn capabilities(&self) -> &[&str] {
            &["search"]
        }
        fn search(&self, _: &str) -> Vec<Action> {
            self.0.clone()
        }
    }

    #[test]
    fn favorite_watcher_starts_after_cold_enable_and_reloads_on_reenable() {
        use multi_launcher::plugins::fav::FavPlugin;
        use std::time::{Duration, Instant};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fav.json");
        let path = path.to_str().unwrap();
        let write = |label: &str| {
            let data = serde_json::json!([{ "label": label, "action": "https://example.com" }]);
            std::fs::write(path, serde_json::to_vec(&data).unwrap()).unwrap();
        };
        let label = |provider: &Provider| {
            #[cfg(windows)]
            {
                provider.search("fav list").into_iter().next().map(|action| action.label)
            }
            #[cfg(not(windows))]
            {
                // Non-Windows builds intentionally reject native launch targets.
                let watcher = provider.watched.lock().unwrap();
                watcher.as_ref().and_then(|watcher| watcher.search("fav list").into_iter().next())
                    .map(|action| action.label)
            }
        };

        write("First");
        let provider = Provider::new(false);
        assert_eq!(label(&provider), None);
        assert!(provider.replace_watcher(Some(FavPlugin::new_for_path(path))).is_none());
        assert_eq!(label(&provider).as_deref(), Some("First"));
        write("Changed");
        let deadline = Instant::now() + Duration::from_secs(5);
        while label(&provider).as_deref() != Some("Changed") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(label(&provider).as_deref(), Some("Changed"));
        drop(provider.replace_watcher(None));
        assert_eq!(label(&provider), None);
        write("While disabled");
        assert!(provider.replace_watcher(Some(FavPlugin::new_for_path(path))).is_none());
        assert_eq!(label(&provider).as_deref(), Some("While disabled"));
        drop(provider.replace_watcher(None));
    }

    #[test]
    fn favorite_removal_projection_filters_watched_rows_and_rejects_ambiguous_or_stale_targets() {
        use super::super::{LauncherResultOrigin, search_providers};
        use multi_launcher::plugins::fav::{FavPlugin, save_favs};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fav.json");
        let path = path.to_str().unwrap();
        let row = |label: &str, action: &str| FavEntry {
            label: label.into(), action: action.into(), args: None,
        };
        let mut entries = vec![row("Amber", "query:one"), row("Cobalt", "query:two")];
        save_favs(path, &entries).unwrap();
        let enabled = std::collections::HashSet::from(["favorites".to_owned()]);
        let catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        drop(catalog.providers.replace_favorites_watcher(Some(FavPlugin::new_for_path(path))));
        let project = |query: &str| {
            let actions = search_providers::search_routed(catalog.providers.plugins(), query, Some(&enabled), None);
            catalog.compose(query, actions, false).into_iter().filter_map(|row| match row.origin {
                LauncherResultOrigin::FavoriteRemove(target) => Some((row.action, target)),
                _ => None,
            }).collect::<Vec<_>>()
        };
        assert_eq!(project("fav rm").len(), 2);
        let rows = project("FAV RM Amb");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.action, "fav:remove:Amber");
        assert_eq!(rows[0].1.entry(), &entries[0]);
        assert!(project("fav list").is_empty());
        let mut forged = rows[0].0.clone();
        forged.args = Some("extra".into());
        assert!(super::removal_label(&forged).is_none());
        entries[0].action = "query:updated".into();
        save_favs(path, &entries).unwrap();
        assert_ne!(project("fav rm Amb")[0].1, rows[0].1);
        entries.push(row("AMBER", "query:duplicate"));
        save_favs(path, &entries).unwrap();
        assert!(project("fav rm Amb").is_empty());
    }

    #[test]
    fn favorite_projection_keeps_browse_and_rejects_unrelated_and_unsupported_rows() {
        let executable = Action {
            label: "Editor".into(),
            desc: "Fav".into(),
            action: r"C:\Apps\Editor.exe".into(),
            args: None,
        };
        let unsupported = Action {
            action: "ftp://example.com".into(),
            ..executable.clone()
        };
        let provider = Fixture(vec![executable.clone(), unsupported]);
        assert_eq!(
            project("fav list", Some(&provider)),
            vec![executable.clone()]
        );
        assert_eq!(project("fav ed", Some(&provider)), vec![executable]);
        assert!(project("fav rm edit", Some(&provider)).is_empty());
        assert!(
            project("fav", Some(&provider))[0]
                .action
                .starts_with("fav:dialog:")
        );
        assert!(
            project("fav add name", Some(&provider))[0]
                .action
                .starts_with("fav:dialog:")
        );
        let commands = Provider::new(false).commands();
        assert!(
            commands
                .iter()
                .any(|action| action.label == "fav list" && action.action == "query:fav list")
        );
        assert!(commands.iter().any(|action| action.label == "fav rm" && action.action == "query:fav rm "));
    }

    fn favorite(label: &str, path: &str) -> Action {
        Action {
            label: label.into(),
            desc: "Fav".into(),
            action: path.into(),
            args: None,
        }
    }

    #[test]
    fn favorite_document_list_and_filter_keep_exact_provider_row_and_generation() {
        let amber = favorite("Amber", r"C:\Docs\Amber.txt");
        let cobalt = favorite("Cobalt", r"C:\Docs\Cobalt.PDF");
        assert_list_and_filter(amber, cobalt);
    }

    #[test]
    fn favorite_folder_list_and_filter_keep_exact_provider_row_and_generation() {
        let amber = favorite("Amber", r"C:\Saved\Amber Folder");
        let cobalt = favorite("Cobalt", r"C:\Saved\Cobalt Folder");
        assert_list_and_filter(amber, cobalt);
    }

    #[test]
    fn favorite_url_list_and_filter_keep_exact_provider_row_and_generation() {
        let amber = favorite(
            "Amber",
            "http://127.0.0.1:8123/a%2Fb?q=Silver%20Lake&x=1%2f2",
        );
        let cobalt = favorite(
            "Cobalt",
            "https://example.test/search?q=Mixed%2FCase&next=%2f",
        );
        assert_list_and_filter(amber, cobalt);
    }

    #[test]
    fn saved_query_projection_keeps_exact_provider_identity_and_excludes_execute() {
        let timer = favorite("Parity Timer", "query:timer");
        let xml = favorite("Parity XML", "query:xml");
        let provider = Fixture(vec![timer.clone(), xml.clone(), favorite("Unsafe", "queryexec:timer")]);
        let catalog = completion_catalog(Vec::new(), true, None);
        for (query, expected) in [("fav list", vec![timer, xml.clone()]), ("fav XML", vec![xml])] {
            let rows = project(query, Some(&provider)).into_iter()
                .map(|action| ("favorites".into(), action)).collect();
            let results = catalog.compose(query, rows, false);
            assert_eq!(results.len(), expected.len());
            for action in expected {
                assert!(results.iter().any(|row| row.action == action
                    && matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "favorites")));
            }
        }
    }

    fn assert_list_and_filter(amber: Action, cobalt: Action) {
        let provider = Fixture(vec![
            amber.clone(),
            cobalt.clone(),
            Action {
                args: Some("--flag".into()),
                ..cobalt.clone()
            },
            Action {
                desc: "Other".into(),
                ..cobalt.clone()
            },
        ]);
        let catalog = completion_catalog(Vec::new(), true, None);
        let mut results = LauncherSearchResults::default();
        let epoch = Arc::new(AtomicU64::new(1));
        let install = |results: &mut LauncherSearchResults, query: &str| {
            let rows = project(query, Some(&provider))
                .into_iter()
                .map(|action| ("favorites".into(), action))
                .collect();
            results.replace(
                query.into(),
                catalog.compose(query, rows, false),
                ResolvedQueryResultsLayout::default(),
                2,
            );
        };
        install(&mut results, "fav list");
        assert_eq!(results.actions.len(), 2);
        let origin = AssociationOrigin::capture(&results, 1, epoch.clone());
        assert!(origin.matches(&results, "fav list", &cobalt));
        assert!(!origin.matches(&results, "fav list", &amber));
        assert!(!origin.matches(&results, "fav Cobalt", &cobalt));
        install(&mut results, "fav Cobalt");
        assert_eq!(results.actions.len(), 1);
        assert!(!origin.current());
        let origin = AssociationOrigin::capture(&results, 0, epoch.clone());
        assert!(origin.matches(&results, "fav Cobalt", &cobalt));
        epoch.fetch_add(1, Ordering::Release);
        assert!(!origin.current());
    }

    #[test]
    fn favorite_document_presentation_expires_on_new_activation_or_republication() {
        let mut results = LauncherSearchResults::default();
        let epoch = Arc::new(AtomicU64::new(1));
        let publish = |results: &mut LauncherSearchResults| {
            results.replace(
                "fav list".into(),
                vec![super::super::LauncherSearchResult {
                    action: favorite("Amber", r"C:\Docs\Amber.txt"),
                    origin: super::super::LauncherResultOrigin::Provider("favorites".into()),
                    display_label: None,
                    hide_description: false,
                }],
                ResolvedQueryResultsLayout::default(),
                2,
            );
        };
        publish(&mut results);
        let mut origin = AssociationOrigin::capture(&results, 0, epoch.clone());
        origin.favorites_version = origin.favorites_version.wrapping_sub(1);
        assert!(!origin.current());
        assert!(origin.presentation_current());
        // A second activation claims the epoch even if single-flight rejects it.
        epoch.fetch_add(1, Ordering::Release);
        assert!(!origin.presentation_current());
        let origin = AssociationOrigin::capture(&results, 0, epoch);
        assert!(origin.presentation_current());
        publish(&mut results);
        assert!(!origin.presentation_current());
    }

    #[test]
    fn favorite_document_rejects_nonlocal_and_unsupported_targets() {
        assert!(matches!(
            association(&favorite("Folder", r"C:\Docs")),
            Some((Association::Folder, _))
        ));
        for target in [
            r"\\server\share\report.txt",
            r"\\?\C:\report.txt",
            r"C:report.txt",
            r"C:\Docs\..\report.txt",
            r"C:\Docs\report.txt:stream.txt",
            r"C:\Docs\NUL.txt",
            r"C:\Docs\report.lnk",
            "report.txt",
        ] {
            assert!(association(&favorite("Report", target)).is_none(), "{target}");
        }
    }

    #[test]
    fn favorite_url_admits_only_exact_literal_http_without_credentials_or_arguments() {
        let literal = "HTTPS://Example.test:443/a%2Fb?q=Silver%20Lake&x=1%2f2#Exact";
        let action = favorite("Search", literal);
        let (kind, command) = association(&action).expect("literal HTTP(S) Favorite");
        assert_eq!(kind, Association::Url);
        assert_eq!(command.target, literal);
        assert!(command.args.is_none());

        for target in [
            "ftp://example.test/resource",
            "file:///C:/resource.txt",
            "mailto:person@example.test",
            "javascript:alert(1)",
            "https:example.test/path",
            "example.test/path",
            "https://",
            "https:///example.test",
            "https://user:secret@example.test/path",
            "https://@example.test/path",
            "https://example.test/{query}",
            "https://example.test/%",
            "query:fav list",
            "fav:remove:Search",
        ] {
            assert!(association(&favorite("Unsupported", target)).is_none(), "{target}");
        }

        assert!(
            association(&Action {
                args: Some(String::new()),
                ..action.clone()
            })
            .is_none()
        );
        assert!(
            association(&Action {
                args: Some("--extra".into()),
                ..action
            })
            .is_none()
        );
        assert!(
            association(&Action {
                desc: "Other".into(),
                ..favorite("Search", literal)
            })
            .is_none()
        );
    }

    #[test]
    fn favorite_url_claim_rechecks_exact_store_staleness_and_one_shot_gate() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fav.json");
        let path = store.to_str().unwrap();
        let target = "http://127.0.0.1:8123/lookup?q=Blue%20Lake&path=%2Fowned";
        let action = favorite("Loopback", target);
        let (kind, command) = association(&action).unwrap();
        assert_eq!(kind, Association::Url);
        assert_eq!(command.target, target);
        let entry = FavEntry {
            label: action.label.clone(),
            action: action.action.clone(),
            args: None,
        };
        let write = |entries: &[FavEntry]| {
            std::fs::write(&store, serde_json::to_vec(entries).unwrap()).unwrap()
        };
        let gate = EffectGate::default();
        for changed in [
            FavEntry {
                label: "Changed label".into(),
                ..entry.clone()
            },
            FavEntry {
                action: "http://127.0.0.1:8123/other".into(),
                ..entry.clone()
            },
            FavEntry {
                args: Some("--extra".into()),
                ..entry.clone()
            },
        ] {
            write(&[changed]);
            assert!(claim_association(&action, &command, path, &gate, || true).is_err());
        }
        write(&[entry.clone()]);
        assert!(claim_association(&action, &command, path, &gate, || false).is_err());
        assert!(!gate.is_entered());
        let mut changed = command.clone();
        changed.target.push_str("&added=1");
        assert!(claim_association(&action, &changed, path, &gate, || true).is_err());
        claim_association(&action, &command, path, &gate, || true).unwrap();
        assert!(gate.is_entered());
        assert!(claim_association(&action, &command, path, &gate, || true).is_err());
    }

    #[test]
    fn favorite_folder_claim_requires_exact_membership_live_directory_and_unused_gate() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fav.json");
        let path = store.to_str().unwrap();
        let folder = dir.path().join("Amber Folder");
        let action = favorite("Amber", folder.to_str().unwrap());
        let (kind, command) = association(&action).unwrap();
        assert_eq!(kind, Association::Folder);
        assert_eq!(command.target, action.action);
        assert!(command.args.is_none());
        assert!(
            association(&Action {
                args: Some(String::new()),
                ..action.clone()
            })
            .is_none()
        );
        let mut entry = FavEntry {
            label: action.label.clone(),
            action: action.action.clone(),
            args: None,
        };
        let save = |entry: &FavEntry| {
            std::fs::write(&store, serde_json::to_vec(&[entry]).unwrap()).unwrap();
        };
        save(&entry);
        let gate = EffectGate::default();
        let claim = || claim_association(&action, &command, path, &gate, || true);
        assert!(
            claim().unwrap_err().to_string().contains("Cannot inspect folder path")
        );
        std::fs::create_dir(&folder).unwrap();
        entry.args = Some("--changed".into());
        save(&entry);
        assert!(claim().is_err());
        entry.args = None;
        save(&entry);
        let mut replaced = command.clone();
        replaced.target = dir.path().to_str().unwrap().into();
        assert!(claim_association(&action, &replaced, path, &gate, || true).is_err());
        std::fs::remove_dir(&folder).unwrap();
        std::fs::write(&folder, "replacement").unwrap();
        assert!(
            claim().unwrap_err().to_string().contains("Folder object has the wrong type")
        );
        std::fs::remove_file(&folder).unwrap();
        std::fs::create_dir(&folder).unwrap();
        assert!(claim_association(&action, &command, path, &gate, || false).is_err());
        claim().unwrap();
        assert!(claim().is_err());
    }

    #[test]
    fn favorite_document_claim_rechecks_exact_membership_file_and_one_shot_gate() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("fav.json");
        let path = store.to_str().unwrap();
        let file = dir.path().join("Amber.txt");
        std::fs::write(&file, "favorite").unwrap();
        let action = favorite("Amber", file.to_str().unwrap());
        let (kind, command) = association(&action).unwrap();
        assert_eq!(kind, Association::Document);
        let entry = FavEntry {
            label: action.label.clone(),
            action: action.action.clone(),
            args: None,
        };
        let changed = [
            FavEntry {
                label: "amber".into(),
                ..entry.clone()
            },
            FavEntry {
                action: r"C:\Other.txt".into(),
                ..entry.clone()
            },
            FavEntry {
                args: Some("changed".into()),
                ..entry.clone()
            },
        ];
        let write = |entries: &[FavEntry]| {
            std::fs::write(&store, serde_json::to_vec(entries).unwrap()).unwrap()
        };
        let claim = |gate: &EffectGate| claim_association(&action, &command, path, gate, || true);
        let gate = EffectGate::default();
        write(&changed);
        assert!(claim(&gate).is_err());
        write(&[changed[1].clone(), entry.clone()]);
        assert!(claim_association(&action, &command, path, &gate, || false).is_err());
        let revoked = EffectGate::default();
        assert!(revoked.revoke_pending());
        assert!(claim(&revoked).is_err());
        claim(&gate).unwrap();
        assert!(claim(&gate).is_err());
        write(&[]);
        assert!(claim(&EffectGate::default()).is_err());
        write(&[entry]);
        std::fs::remove_file(&file).unwrap();
        assert!(claim(&EffectGate::default()).is_err());
        std::fs::create_dir(&file).unwrap();
        assert!(claim(&EffectGate::default()).is_err());
    }

    #[test]
    fn favorite_execution_rechecks_exact_store_and_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("favorite.exe");
        std::fs::write(&exe, b"test").unwrap();
        let store = dir.path().join("fav.json");
        let path = store.to_str().unwrap();
        let action = Action {
            label: "Favorite".into(),
            desc: "Fav".into(),
            action: exe.to_str().unwrap().into(),
            args: Some("--exact value".into()),
        };
        let entry = multi_launcher::plugins::fav::FavEntry {
            label: action.label.clone(),
            action: action.action.clone(),
            args: action.args.clone(),
        };
        std::fs::write(&store, serde_json::to_vec(&vec![entry]).unwrap()).unwrap();
        assert!(is_executable(&action));
        let mut launched = false;
        checked_launch_with(&action, path, |target, args| {
            launched = true;
            assert_eq!(target, action.action);
            assert_eq!(args, action.args.as_deref());
            Ok(())
        })
        .unwrap();
        assert!(launched);
        let mut changed = action.clone();
        changed.args = None;
        assert!(
            checked_launch_with(&changed, path, |_, _| panic!("changed favorite launched"))
                .is_err()
        );
        std::fs::remove_file(&exe).unwrap();
        assert!(
            checked_launch_with(&action, path, |_, _| panic!("missing executable launched"))
                .is_err()
        );
        std::fs::write(&store, b"{").unwrap();
        assert!(
            checked_launch_with(&action, path, |_, _| panic!("malformed favorite launched"))
                .is_err()
        );
        std::fs::remove_file(&store).unwrap();
        assert!(
            checked_launch_with(&action, path, |_, _| panic!("missing favorite launched")).is_err()
        );
        assert!(!is_executable(&Action {
            action: r"C:\Apps\Doc.txt".into(),
            ..action.clone()
        }));
        assert!(!is_executable(&Action {
            action: r"\\server\share\x.exe".into(),
            ..action.clone()
        }));
    }
}
