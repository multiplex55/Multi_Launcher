//! Checked local Note rows for the stock standalone Link Search command.

use super::search_providers::{NoteSnapshot, NoteSnapshots};
use multi_launcher::actions::Action;
use multi_launcher::commands::{Command, LinkCommand, parse_action};
use multi_launcher::linking::{LinkResolverCatalog, LinkTarget, parse_link_id};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::link::{
    LinkPlugin, LinkSearchRequest, catalog_for_notes, classify_link_search_query,
    project_link_search_actions,
};
use multi_launcher::plugins::note::{self, Note};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct LocalNoteRow {
    action: Action,
    note: Arc<Note>,
}

struct Projection {
    query: String,
    version: u64,
    retry: Option<Action>,
    rows_by_action: HashMap<String, Vec<LocalNoteRow>>,
}

struct VersionedCatalog {
    version: u64,
    catalog: LinkResolverCatalog,
}

#[derive(Default)]
struct State {
    catalog: Option<VersionedCatalog>,
    projection: Option<Projection>,
}

/// A local Note receipt bound to the complete Link Search row and its snapshot.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct NoteReceipt {
    pub(super) query: String,
    pub(super) version: u64,
    pub(super) action: Action,
    pub(super) note: Arc<Note>,
}

pub(super) enum Row {
    Query,
    Note(NoteReceipt),
}

/// Owns the version-matched Note catalog cache and exact Link result receipts.
pub(super) struct LinkSearch {
    snapshots: Arc<NoteSnapshots>,
    state: Mutex<State>,
}

impl LinkSearch {
    pub(super) fn new(snapshots: Arc<NoteSnapshots>) -> Self {
        Self {
            snapshots,
            state: Mutex::new(State::default()),
        }
    }
}

impl Plugin for LinkSearch {
    fn name(&self) -> &str {
        LinkPlugin.name()
    }

    fn description(&self) -> &str {
        LinkPlugin.description()
    }

    fn capabilities(&self) -> &[&str] {
        LinkPlugin.capabilities()
    }

    fn commands(&self) -> Vec<Action> {
        LinkPlugin.commands()
    }

    fn search(&self, query: &str) -> Vec<Action> {
        self.clear_projection();

        let request = classify_link_search_query(query);
        match request {
            LinkSearchRequest::Unmatched => Vec::new(),
            LinkSearchRequest::Usage => guidance(request),
            LinkSearchRequest::Resolve(id) if outside_stock_catalog(id) => guidance(request),
            LinkSearchRequest::Resolve(link_id) if non_note_target(link_id) => Vec::new(),
            LinkSearchRequest::Resolve(_) => self.search_resolved(query, request),
        }
    }
}

impl LinkSearch {
    fn search_resolved(&self, query: &str, request: LinkSearchRequest<'_>) -> Vec<Action> {
        let Some(snapshot) = self.snapshots.current() else {
            return Vec::new();
        };
        if note::note_version() != snapshot.version {
            return Vec::new();
        }

        let Ok(mut state) = self.state.lock() else {
            return Vec::new();
        };
        if state
            .catalog
            .as_ref()
            .is_none_or(|catalog| catalog.version != snapshot.version)
        {
            let catalog = catalog_for_notes(snapshot.by_slug.values().map(Arc::as_ref));
            if note::note_version() != snapshot.version {
                state.catalog = None;
                return Vec::new();
            }
            state.catalog = Some(VersionedCatalog {
                version: snapshot.version,
                catalog,
            });
        }

        let Some(catalog) = state.catalog.as_ref() else {
            return Vec::new();
        };
        let projected = project_local_note_rows(request, &snapshot, &catalog.catalog);
        if note::note_version() != snapshot.version {
            state.catalog = None;
            return Vec::new();
        }

        let (actions, rows_by_action) = projected;
        state.projection = Some(Projection {
            query: query.to_owned(),
            version: snapshot.version,
            retry: actions
                .iter()
                .find(|row| row.action == "query:link ")
                .cloned(),
            rows_by_action,
        });
        actions
    }

    /// Recheck the exact projected row without performing I/O or resolving the link again.
    pub(super) fn current_row(
        &self,
        raw_query: &str,
        action: &Action,
        enabled_plugins: Option<&std::collections::HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Row> {
        if !provider_enabled(enabled_plugins, capabilities) {
            return None;
        }
        let (effective_query, filters) =
            multi_launcher::common::query::split_action_filters(raw_query);
        if !multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(action),
            &filters,
        ) {
            return None;
        }
        let request = classify_link_search_query(&effective_query);
        if request == LinkSearchRequest::Usage
            || matches!(request, LinkSearchRequest::Resolve(id) if outside_stock_catalog(id))
        {
            return guidance(request).contains(action).then_some(Row::Query);
        }
        let snapshot = self.snapshots.current()?;
        if note::note_version() != snapshot.version {
            return None;
        }
        let state = self.state.lock().ok()?;
        let projection = state.projection.as_ref()?;
        if projection.query != effective_query || projection.version != snapshot.version {
            return None;
        }
        let row = if projection.retry.as_ref() == Some(action) {
            Row::Query
        } else {
            Row::Note(note_receipt_from_projection(
                projection,
                &effective_query,
                action,
                &snapshot,
            )?)
        };
        (note::note_version() == snapshot.version).then_some(row)
    }

    pub(super) fn current_note_open(
        &self,
        results: &super::LauncherSearchResults,
        generation: u64,
        index: usize,
        query: &str,
        expected: &Arc<NoteReceipt>,
        enabled: Option<&std::collections::HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        let Some(row) = results.resolve_result(generation, index, query) else {
            return false;
        };
        let super::LauncherResultOrigin::LinkNote(published) = row.origin else {
            return false;
        };
        if !Arc::ptr_eq(&published, expected) || row.action != expected.action {
            return false;
        }
        matches!(
            self.current_row(query, &row.action, enabled, capabilities),
            Some(Row::Note(current))
                if current.query == expected.query
                    && current.version == expected.version
                    && Arc::ptr_eq(&current.note, &expected.note)
        )
    }

    fn clear_projection(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.projection = None;
        }
    }
}

// Stock Link Search indexes Notes and Todos only. Other parsed targets get
// retry guidance without consulting a Note snapshot or opening a destination.
fn outside_stock_catalog(id: &str) -> bool {
    parse_link_id(id).is_ok_and(|link| {
        matches!(
            link.target_type,
            LinkTarget::Bookmark | LinkTarget::Layout | LinkTarget::File
        )
    })
}

fn guidance(request: LinkSearchRequest<'_>) -> Vec<Action> {
    project_link_search_actions(request, &LinkResolverCatalog::default())
        .into_iter()
        .filter(|action| action.action == "query:link " && action.args.is_none())
        .collect()
}

fn non_note_target(link_id: &str) -> bool {
    parse_link_id(link_id).is_ok_and(|link| link.target_type != LinkTarget::Note)
}

pub(super) fn needs_note_snapshot(effective_query: &str) -> bool {
    matches!(
        classify_link_search_query(effective_query),
        LinkSearchRequest::Resolve(id) if !non_note_target(id)
    )
}

fn project_local_note_rows(
    request: LinkSearchRequest<'_>,
    snapshot: &NoteSnapshot,
    catalog: &LinkResolverCatalog,
) -> (Vec<Action>, HashMap<String, Vec<LocalNoteRow>>) {
    let candidates = project_link_search_actions(request, catalog);
    let mut actions = Vec::new();
    let mut rows_by_action: HashMap<String, Vec<LocalNoteRow>> = HashMap::new();

    for action in candidates {
        if action.action == "query:link " {
            actions.push(action);
            continue;
        }

        if action.args.is_some() {
            continue;
        }
        let Ok(Command::Link(LinkCommand::Open { id })) = parse_action(&action) else {
            continue;
        };
        let Ok(link) = parse_link_id(&id) else {
            continue;
        };
        if link.target_type != LinkTarget::Note {
            continue;
        }
        let Some(note) = snapshot.by_slug.get(&link.target_id) else {
            continue;
        };
        if note.slug != link.target_id {
            continue;
        }

        rows_by_action
            .entry(action.action.clone())
            .or_default()
            .push(LocalNoteRow {
                action: action.clone(),
                note: note.clone(),
            });
        actions.push(action);
    }

    (actions, rows_by_action)
}

pub(super) fn provider_enabled(
    enabled_plugins: Option<&std::collections::HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled_plugins.is_none_or(|enabled| enabled.contains("link"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "link")
}

fn note_receipt_from_projection(
    projection: &Projection,
    effective_query: &str,
    action: &Action,
    snapshot: &NoteSnapshot,
) -> Option<NoteReceipt> {
    if projection.query != effective_query || projection.version != snapshot.version {
        return None;
    }
    let projected = projection
        .rows_by_action
        .get(&action.action)?
        .iter()
        .find(|row| row.action == *action)?;
    let current = snapshot.by_slug.get(&projected.note.slug)?;
    if !Arc::ptr_eq(current, &projected.note) || current.slug != projected.note.slug {
        return None;
    }

    Some(NoteReceipt {
        query: effective_query.to_owned(),
        version: snapshot.version,
        action: projected.action.clone(),
        note: projected.note.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Projection, note_receipt_from_projection, project_local_note_rows, provider_enabled,
    };
    use crate::gpui_frontend::search_providers::NoteSnapshot;
    use multi_launcher::actions::Action;
    use multi_launcher::linking::{EntityKey, LinkResolverCatalog, LinkTarget};
    use multi_launcher::plugins::link::{classify_link_search_query, project_link_search_actions};
    use multi_launcher::plugins::note::Note;
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn note(slug: &str, path: &str, content: &str) -> Note {
        Note {
            title: "Parity Link Note".into(),
            path: PathBuf::from(path),
            content: content.into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: slug.into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }
    }

    fn snapshot(version: u64, note: Note) -> NoteSnapshot {
        NoteSnapshot {
            version,
            by_slug: HashMap::from([(note.slug.clone(), Arc::new(note))]),
        }
    }

    fn catalog(slug: &str, anchor: Option<&str>) -> LinkResolverCatalog {
        let key = EntityKey::new(LinkTarget::Note, slug);
        let mut catalog = LinkResolverCatalog::default();
        catalog.add_target(key.clone());
        if let Some(anchor) = anchor {
            // The production builder owns body-to-anchor parsing. This fixture
            // supplies the expected catalog entry without copying that logic.
            catalog.add_anchor(key, anchor);
        }
        catalog
    }

    fn local_note_projection(
        query: &str,
        version: u64,
        note: Note,
        catalog: &LinkResolverCatalog,
    ) -> (Vec<Action>, Projection, NoteSnapshot) {
        let snapshot = snapshot(version, note);
        let request = classify_link_search_query(query);
        let (actions, rows_by_action) = project_local_note_rows(request, &snapshot, catalog);
        let projection = Projection {
            query: query.into(),
            version,
            retry: None,
            rows_by_action,
        };
        (actions, projection, snapshot)
    }

    #[test]
    fn link_search_root_publication_composition_and_checked_open_use_one_note_snapshot() {
        use crate::gpui_frontend::{
            LauncherResultOrigin, LauncherSearchResults, ResolvedQueryResultsLayout,
            provider_action_is_publishable, search_providers::search_routed,
            tests::completion_catalog,
        };
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::link::LinkPlugin;

        let enabled = HashSet::from(["link".to_owned()]);
        let denied = HashMap::from([("link".to_owned(), Vec::new())]);
        let catalog = completion_catalog(Vec::new(), true, Some(&enabled));
        let providers = &catalog.providers;
        let fixture = note(
            "parity-link-note",
            r"C:\fixture\parity-link-note.md",
            "# Method",
        );
        providers.install_test_link_note(fixture.clone());
        assert_eq!(
            providers.cached_commands(Some(&enabled)),
            LinkPlugin.commands()
        );
        let routed = |query: &str| search_routed(providers.plugins(), query, Some(&enabled), None);
        let published = |query: &str| {
            let rows = routed(query);
            assert_eq!(rows.len(), 1);
            let (provider, action) = &rows[0];
            assert_eq!(provider, "link");
            let admitted = |candidate: &Action, caps: Option<&HashMap<String, Vec<String>>>| {
                provider_action_is_publishable(
                    providers,
                    provider,
                    query,
                    candidate,
                    Some(&enabled),
                    caps,
                )
            };
            assert!(admitted(action, None));
            assert!(!admitted(action, Some(&denied)));
            let mut forged = action.clone();
            forged.label.push('!');
            assert!(!admitted(&forged, None));
            let composed = catalog.compose(query, rows, false);
            assert_eq!(composed.len(), 1);
            composed
        };

        for query in [
            "link", "link link://note/parity-link-note#missing",
            "link link://bookmark/b1", "link link://layout/l1", "link link://file/file-a",
        ] {
            let rows = published(query);
            assert_eq!(rows[0].action.action, "query:link ");
            assert_eq!(
                rows[0].origin,
                LauncherResultOrigin::Provider("link".into())
            );
        }
        assert!(routed("link link://todo/42").is_empty());
        let query = "kind:link link link://note/parity-link-note#method";
        assert!(
            search_routed(providers.plugins(), query, Some(&enabled), Some(&denied)).is_empty()
        );
        let rows = published(query);
        let LauncherResultOrigin::LinkNote(receipt) = rows[0].origin.clone() else {
            panic!("a valid local anchor must retain its checked Link origin");
        };
        assert_eq!(receipt.note.as_ref(), &fixture);
        assert_eq!(
            rows[0].action.action,
            "link:open:link://note/parity-link-note#method"
        );
        assert!(!crate::gpui_frontend::is_supported_launcher_search_action(
            &rows[0].action
        ));
        let mut results = LauncherSearchResults::default();
        results.replace(
            query.to_owned(),
            rows,
            ResolvedQueryResultsLayout::default(),
            2,
        );
        let generation = results.generation;
        let current = |generation, query: &str, caps: Option<&HashMap<String, Vec<String>>>| {
            providers.link.current_note_open(
                &results,
                generation,
                0,
                query,
                &receipt,
                Some(&enabled),
                caps,
            )
        };
        assert!(current(generation, query, None));
        assert!(!current(generation.wrapping_add(1), query, None));
        assert!(!current(generation, "link link://note/other", None));
        assert!(!current(generation, query, Some(&denied)));
        // A replacement publication with identical visible text still revokes the old Arc.
        providers.install_test_link_note(fixture);
        assert!(!current(generation, query, None));
    }

    #[test]
    fn unsupported_targets_need_no_note_snapshot_and_bind_the_exact_retry() {
        use super::{LinkSearch, NoteSnapshots, Row, needs_note_snapshot};
        use multi_launcher::plugin::Plugin;

        let provider = LinkSearch::new(Arc::new(NoteSnapshots::default()));
        for id in ["link://bookmark/b1", "link://layout/l1", "link://file/file-a"] {
            let query = format!("link {id}");
            assert!(!needs_note_snapshot(&query));
            let rows = provider.search(&query);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].label, format!("Invalid or broken link id: {id}"));
            assert!(matches!(provider.current_row(&query, &rows[0], None, None), Some(Row::Query)));
            assert!(provider.current_row("link", &rows[0], None, None).is_none());
        }
    }

    #[test]
    fn stock_usage_and_broken_targets_remain_query_only() {
        let usage = project_link_search_actions(
            classify_link_search_query("link"),
            &LinkResolverCatalog::default(),
        );
        assert_eq!(usage[0].label, "Usage: link <id>");
        assert_eq!(usage[0].action, "query:link ");

        let note = note(
            "parity-link-note",
            r"C:\fixture\parity-link-note.md",
            "# Method",
        );
        let snapshot = snapshot(7, note);
        for (query, catalog, expected) in [
            (
                "link link://note/missing",
                LinkResolverCatalog::default(),
                "Invalid or broken link id: link://note/missing",
            ),
            (
                "link link://note/parity-link-note#missing",
                catalog("parity-link-note", None),
                "Invalid or broken link id: link://note/parity-link-note#missing",
            ),
        ] {
            let request = classify_link_search_query(query);
            let candidates = project_link_search_actions(request, &catalog);
            let (actions, rows) = project_local_note_rows(request, &snapshot, &catalog);
            assert_eq!(candidates[0].label, expected);
            assert_eq!(actions, candidates);
            assert!(rows.is_empty());
        }
    }

    #[test]
    fn valid_local_note_anchor_binds_the_exact_stock_action_and_path() {
        let note = note(
            "parity-link-note",
            r"C:\fixture\parity-link-note.md",
            "# Method",
        );
        let query = "link link://note/parity-link-note#method";
        let (actions, projection, note_snapshot) = local_note_projection(
            query,
            11,
            note,
            &catalog("parity-link-note", Some("method")),
        );
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].action,
            "link:open:link://note/parity-link-note#method"
        );

        let link_only = HashSet::from(["link".to_owned()]);
        assert!(provider_enabled(Some(&link_only), None));
        let receipt = note_receipt_from_projection(&projection, query, &actions[0], &note_snapshot)
            .expect("current exact Link row should carry its local Note receipt");
        assert_eq!(receipt.version, 11);
        assert_eq!(receipt.query, query);
        assert_eq!(receipt.action, actions[0]);
        assert_eq!(
            receipt.note.path,
            PathBuf::from(r"C:\fixture\parity-link-note.md")
        );
        assert!(Arc::ptr_eq(
            &receipt.note,
            note_snapshot.by_slug.get("parity-link-note").unwrap()
        ));
    }

    #[test]
    fn stale_version_identity_and_changed_action_refuse_receipts() {
        let query = "link link://note/parity-link-note#method";
        let original = note(
            "parity-link-note",
            r"C:\fixture\parity-link-note.md",
            "# Method",
        );
        let (actions, projection, note_snapshot) = local_note_projection(
            query,
            13,
            original,
            &catalog("parity-link-note", Some("method")),
        );
        let action = &actions[0];
        assert!(note_receipt_from_projection(&projection, query, action, &note_snapshot).is_some());
        assert!(
            note_receipt_from_projection(
                &projection,
                "link link://note/other",
                action,
                &note_snapshot
            )
            .is_none()
        );

        let newer = snapshot(
            14,
            note("parity-link-note", r"C:\fixture\replacement.md", "# Method"),
        );
        assert!(note_receipt_from_projection(&projection, query, action, &newer).is_none());

        let replaced_identity = snapshot(
            13,
            note("parity-link-note", r"C:\fixture\replacement.md", "# Method"),
        );
        assert!(
            note_receipt_from_projection(&projection, query, action, &replaced_identity).is_none()
        );

        let mut changed_action = action.clone();
        changed_action.label.push_str(" changed");
        assert!(
            note_receipt_from_projection(&projection, query, &changed_action, &note_snapshot)
                .is_none()
        );
    }

    #[test]
    fn link_admission_is_independent_of_notes_search_and_rejects_disabled_link() {
        let notes_only = HashSet::from(["notes".to_owned()]);
        let link_only = HashSet::from(["link".to_owned()]);
        let disabled_link = HashMap::from([("link".to_owned(), Vec::new())]);

        assert!(!provider_enabled(Some(&notes_only), None));
        assert!(provider_enabled(Some(&link_only), None));
        assert!(!provider_enabled(Some(&link_only), Some(&disabled_link)));
    }

    #[test]
    fn todo_targets_are_not_admitted_as_generic_link_actions() {
        let request = classify_link_search_query("link link://todo/42");
        let mut catalog = LinkResolverCatalog::default();
        catalog.add_target(EntityKey::new(LinkTarget::Todo, "42"));
        let snapshot = snapshot(
            17,
            note("parity-link-note", r"C:\fixture\note.md", "# Method"),
        );

        let candidates = project_link_search_actions(request, &catalog);
        assert_eq!(candidates[0].action, "link:open:link://todo/42");
        let (actions, rows) = project_local_note_rows(request, &snapshot, &catalog);
        assert!(actions.is_empty());
        assert!(rows.is_empty());
    }
}
