use crate::actions::Action;
use crate::linking::{
    EntityKey, LinkResolverCatalog, LinkTarget, TracingLinkTelemetry, resolve_link,
};
use crate::plugin::Plugin;
use crate::plugins::note::{Note, load_notes};
use crate::plugins::todo::load_todos_or_last_good;

pub struct LinkPlugin;

/// The stock Link command's interpretation of a search query.
///
/// Keeping command matching separate from catalog construction lets each
/// frontend supply the canonical catalog snapshot it owns without copying the
/// stock command's matching rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSearchRequest<'a> {
    Unmatched,
    Usage,
    Resolve(&'a str),
}

/// Classify a Link search query using the stock command's matching behavior.
///
/// The command head is recognized case-insensitively, while payload extraction
/// intentionally retains the stock lowercase `strip_prefix("link")` rule.
pub fn classify_link_search_query(query: &str) -> LinkSearchRequest<'_> {
    let query = query.trim_start();
    if !query.eq_ignore_ascii_case("link") && !query.to_ascii_lowercase().starts_with("link ") {
        return LinkSearchRequest::Unmatched;
    }

    let rest = query.strip_prefix("link").unwrap_or("").trim();
    if rest.is_empty() {
        LinkSearchRequest::Usage
    } else {
        LinkSearchRequest::Resolve(rest)
    }
}

/// Project a classified Link query into the stock launcher result rows.
///
/// The caller supplies a catalog built from its authoritative snapshot. The
/// returned action payloads are the same ones used by the egui plugin.
pub fn project_link_search_actions(
    request: LinkSearchRequest<'_>,
    catalog: &LinkResolverCatalog,
) -> Vec<Action> {
    match request {
        LinkSearchRequest::Unmatched => Vec::new(),
        LinkSearchRequest::Usage => vec![Action {
            label: "Usage: link <id>".into(),
            desc: "Link".into(),
            action: "query:link ".into(),
            args: None,
        }],
        LinkSearchRequest::Resolve(rest) => {
            let telemetry = TracingLinkTelemetry;
            match resolve_link(rest, catalog, &telemetry) {
                Ok(resolved) => vec![Action {
                    label: format!("Open {}", resolved.location),
                    desc: "Link".into(),
                    action: format!("link:open:{}", resolved.location),
                    args: None,
                }],
                Err(_) => vec![Action {
                    label: format!("Invalid or broken link id: {rest}"),
                    desc: "Link".into(),
                    action: "query:link ".into(),
                    args: None,
                }],
            }
        }
    }
}

/// Build the stock Note target and heading index from one canonical snapshot.
pub fn catalog_for_notes<'a>(notes: impl IntoIterator<Item = &'a Note>) -> LinkResolverCatalog {
    let mut catalog = LinkResolverCatalog::default();
    for note in notes {
        let key = EntityKey::new(LinkTarget::Note, note.slug.clone());
        catalog.add_target(key.clone());
        for line in note.content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix('#') {
                let anchor = rest.trim().to_ascii_lowercase().replace(' ', "-");
                if !anchor.is_empty() {
                    catalog.add_anchor(key.clone(), anchor);
                }
            }
        }
    }
    catalog
}

impl LinkPlugin {
    fn build_catalog(
        notes: &[Note],
        todos: &[crate::plugins::todo::TodoEntry],
    ) -> LinkResolverCatalog {
        let mut catalog = catalog_for_notes(notes);
        for t in todos {
            catalog.add_target(EntityKey::new(LinkTarget::Todo, t.id.clone()));
        }
        catalog
    }
}

impl Plugin for LinkPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let request = classify_link_search_query(query);
        match request {
            LinkSearchRequest::Unmatched => Vec::new(),
            LinkSearchRequest::Usage => {
                project_link_search_actions(request, &LinkResolverCatalog::default())
            }
            LinkSearchRequest::Resolve(_) => {
                let notes = load_notes().unwrap_or_default();
                let todos = load_todos_or_last_good(crate::plugins::todo::TODO_FILE);
                let catalog = Self::build_catalog(&notes, &todos);
                project_link_search_actions(request, &catalog)
            }
        }
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Resolve canonical link IDs (prefix: `link`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![Action {
            label: "link".into(),
            desc: "Link".into(),
            action: "query:link ".into(),
            args: None,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::todo::TodoEntry;

    fn test_catalog() -> LinkResolverCatalog {
        let notes = vec![Note {
            title: "Alpha".into(),
            path: "alpha.md".into(),
            content: "# Introduction Section".into(),
            tags: Vec::new(),
            links: Vec::new(),
            slug: "alpha".into(),
            alias: None,
            aliases: Vec::new(),
            entity_refs: Vec::new(),
        }];
        let todos = vec![TodoEntry {
            id: "42".into(),
            text: "Review links".into(),
            done: false,
            priority: 1,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        }];
        LinkPlugin::build_catalog(&notes, &todos)
    }

    fn project(query: &str, catalog: &LinkResolverCatalog) -> Vec<Action> {
        project_link_search_actions(classify_link_search_query(query), catalog)
    }

    #[test]
    fn bare_link_projects_the_stock_usage_row() {
        let actions = project("link", &LinkResolverCatalog::default());
        assert_eq!(
            actions,
            vec![Action {
                label: "Usage: link <id>".into(),
                desc: "Link".into(),
                action: "query:link ".into(),
                args: None,
            }]
        );
    }

    #[test]
    fn valid_note_anchor_projects_the_exact_stock_open_action() {
        let actions = project(
            "link link://note/alpha#introduction-section",
            &test_catalog(),
        );
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].label,
            "Open link://note/alpha#introduction-section"
        );
        assert_eq!(
            actions[0].action,
            "link:open:link://note/alpha#introduction-section"
        );
        assert_eq!(actions[0].desc, "Link");
        assert_eq!(actions[0].args, None);
    }

    #[test]
    fn stock_catalog_projects_todo_identifiers_without_changing_the_action() {
        let actions = project("link link://todo/42", &test_catalog());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].label, "Open link://todo/42");
        assert_eq!(actions[0].action, "link:open:link://todo/42");
    }

    #[test]
    fn missing_target_and_broken_anchor_project_the_stock_retry_row() {
        let catalog = test_catalog();
        for (query, expected_label) in [
            (
                "link link://note/missing",
                "Invalid or broken link id: link://note/missing",
            ),
            (
                "link link://note/alpha#missing",
                "Invalid or broken link id: link://note/alpha#missing",
            ),
        ] {
            let actions = project(query, &catalog);
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].label, expected_label);
            assert_eq!(actions[0].action, "query:link ");
            assert_eq!(actions[0].desc, "Link");
            assert_eq!(actions[0].args, None);
        }
    }

    #[test]
    fn command_head_matching_preserves_case_insensitive_recognition_and_extraction() {
        assert_eq!(
            classify_link_search_query(" LINK "),
            LinkSearchRequest::Usage
        );
        assert_eq!(
            classify_link_search_query("LINK link://note/alpha"),
            LinkSearchRequest::Usage
        );
        assert_eq!(
            classify_link_search_query("linked link://note/alpha"),
            LinkSearchRequest::Unmatched
        );
    }

    #[test]
    fn link_command_completion_keeps_the_stock_identifier_and_query_action() {
        let plugin = LinkPlugin;
        assert_eq!(plugin.name(), "link");
        assert_eq!(plugin.capabilities(), ["search"]);
        assert_eq!(
            plugin.commands(),
            vec![Action {
                label: "link".into(),
                desc: "Link".into(),
                action: "query:link ".into(),
                args: None,
            }]
        );
    }
}
