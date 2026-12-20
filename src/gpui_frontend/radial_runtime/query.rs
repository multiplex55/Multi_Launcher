use super::*;
use crate::gpui_frontend::{LauncherResultOrigin, LauncherSearchResult, search_providers};
use multi_launcher::radial::dynamic::MutableResultCatalogVersions;
use multi_launcher::radial::model::QueryRunMode;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

/// Only rank once every routed provider can supply a terminal projection.
/// Returning an error leaves the original launcher and its provider receipts intact.
fn terminal_provider_rows(root: &RootWindow, query: &str) -> Result<Vec<(String, Action)>, String> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let effective = super::super::plugin_editor::effective_membership(
        root.enabled_plugins.as_ref(), root.plugin_membership_pending,
    );
    project_terminal_rows(root.search_catalog.providers.plugins(), query,
        effective.as_deref(), root.enabled_capabilities.as_ref(),
        root.plugin_membership_pending.map(|plugin| plugin.id()))
}

fn project_terminal_rows<'a>(
    plugins: impl IntoIterator<Item = &'a dyn multi_launcher::plugin::Plugin>, query: &str,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>, excluded: Option<&str>,
) -> Result<Vec<(String, Action)>, String> {
    let plugins = plugins.into_iter().collect::<Vec<_>>();
    let google = query.trim().to_lowercase().starts_with("g ")
        .then(|| HashSet::from(["web_search".to_owned()]));
    let membership = google.as_ref().or(enabled);
    let mut unavailable = plugins.iter().copied()
        .filter(|plugin| Some(plugin.name()) != excluded)
        .filter(|plugin| multi_launcher::plugin::plugin_admitted_for_search(
            *plugin, query, membership, caps,
        ))
        .filter(|plugin| search_providers::WebProvider::from_name(plugin.name()).is_none())
        .map(|plugin| plugin.name().to_owned()).collect::<Vec<_>>();
    if !unavailable.is_empty() {
        unavailable.sort();
        return Err(format!("Read-only terminal search is unavailable for: {}", unavailable.join(", ")));
    }
    Ok(search_providers::search_routed_excluding(
        plugins, query, enabled, caps, excluded,
    ))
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

impl RootWindow {
    pub(super) fn radial_terminal_first(&self, query: &str) -> Result<LauncherSearchResult, String> {
        let rows = terminal_provider_rows(self, query)?;
        let empty = rows.is_empty();
        let rows = rows.into_iter().filter(|(provider, action)| {
            super::super::external_launch::provider_association_by_name(provider, action).is_some()
        }).collect();
        first_ranked(self.search_catalog.compose_with_history(query, rows, empty, None), |row| {
            matches!(&row.origin, LauncherResultOrigin::Saved | LauncherResultOrigin::Indexed { .. }
                | LauncherResultOrigin::CachedCommand | LauncherResultOrigin::Provider(_)).then_some(row)
        }).ok_or_else(|| "No executable first launcher result is available".to_owned())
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
        assert!(project_terminal_rows(providers, "a", None, None, None).unwrap_err().contains("unfinished"));
        let google = project_terminal_rows(providers, "g rust", None, None, None).unwrap();
        assert_eq!(google.len(), 1);
        assert_eq!(google[0].0, "web_search");
        assert!(project_terminal_rows(providers, "anything", Some(&Default::default()), None, None).unwrap().is_empty());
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
