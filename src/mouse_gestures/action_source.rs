//! List queries used by the gesture binding editor before falling back to commands.
use crate::actions::Action;

pub fn list_query_prefix(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    match name {
        "folders" => Some(("f list", Some("f"))),
        "bookmarks" => Some(("bm list", Some("bm"))),
        "clipboard" => Some(("cb list", Some("cb"))),
        "emoji" => Some(("emoji list", Some("emoji"))),
        "note" | "notes" => Some(("note list", Some("note search"))),
        "processes" => Some(("ps", Some("pss"))),
        "todo" => Some(("todo list", Some("todo"))),
        "snippets" => Some(("cs list", Some("cs"))),
        _ => None,
    }
}

pub fn resolve_action_source(
    name: &str,
    filter: &str,
    mut search: impl FnMut(&str) -> Vec<Action>,
    commands: impl FnOnce() -> Vec<Action>,
) -> Vec<Action> {
    if let Some((primary, alternate)) = list_query_prefix(name) {
        let filter = filter.trim();
        for prefix in [Some(primary), alternate].into_iter().flatten() {
            let query = if filter.is_empty() { prefix.to_owned() } else { format!("{prefix} {filter}") };
            let actions = search(&query);
            if actions.iter().any(|action| !action.action.trim_start().starts_with("query:")) {
                return actions;
            }
        }
    }
    commands()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(value: &str) -> Action {
        Action { label: value.into(), desc: String::new(), action: value.into(), args: None }
    }

    #[test]
    fn retries_alternate_and_falls_back_to_commands() {
        let mut queries = Vec::new();
        let rows = resolve_action_source("folders", " abc ", |query| {
            queries.push(query.to_owned());
            if query == "f abc" { vec![action("folder:open")] } else { vec![action("query:f")] }
        }, || vec![action("fallback")]);
        assert_eq!(queries, ["f list abc", "f abc"]);
        assert_eq!(rows, [action("folder:open")]);
        let rows = resolve_action_source("unknown", "", |_| panic!("unmapped search"), || vec![action("fallback")]);
        assert_eq!(rows, [action("fallback")]);
    }
}
