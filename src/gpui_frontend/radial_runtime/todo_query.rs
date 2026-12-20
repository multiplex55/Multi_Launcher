//! Read-only Todo search projection. The selected row retains its source
//! snapshot through the launcher handoff.
use super::super::{
    LauncherResultOrigin, LauncherSearchResult, search_providers, todo_links, todo_view,
};
use super::*;
use multi_launcher::plugins::todo::{CheckedTodoOwner, CheckedTodoSnapshot};

type NoteOwner = multi_launcher::plugins::note::NotePlugin;
type NoteSlot = Arc<std::sync::Mutex<Option<Arc<NoteOwner>>>>;

pub(in crate::gpui_frontend) struct Request {
    query: String,
    slot: search_providers::TodoOwnerSlot,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    notes: Option<(NoteSlot, Arc<NoteOwner>)>,
    enabled: Option<std::collections::HashSet<String>>,
    caps: Option<HashMap<String, Vec<String>>>,
}

pub(in crate::gpui_frontend) struct Projection {
    source: Request,
    direct: Vec<(Action, todo_view::TodoSearchEntry)>,
    links: Option<todo_links::Projection>,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) enum Selection {
    Edit(Action, todo_view::TodoSearchEntry),
    Link(Arc<todo_links::Receipt>),
}

impl Request {
    pub(in crate::gpui_frontend) fn capture(root: &RootWindow, query: &str) -> Option<Self> {
        if !root.todo_edit_search_enabled() {
            return None;
        }
        Self::capture_sources(
            query,
            root.todo_owner.clone(),
            root.search_catalog.providers.notes_owner(),
            root.enabled_plugins.clone(),
            root.enabled_capabilities.clone(),
        )
    }

    fn capture_sources(
        query: &str,
        todo_slot: search_providers::TodoOwnerSlot,
        note_slot: NoteSlot,
        enabled: Option<std::collections::HashSet<String>>,
        caps: Option<HashMap<String, Vec<String>>>,
    ) -> Option<Self> {
        let notes = if todo_links::is_query(query) {
            let owner = note_slot.lock().ok()?.clone()?;
            Some((note_slot, owner))
        } else {
            None
        };
        let (owner, snapshot) = todo_view::pinned_todo_snapshot(&todo_slot)?;
        Some(Self {
            query: query.into(),
            slot: todo_slot,
            owner,
            snapshot,
            notes,
            enabled,
            caps,
        })
    }

    fn current(&self) -> bool {
        self.snapshot.actionable
            && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
            && self.notes.as_ref().is_none_or(|(slot, owner)| {
                slot.lock()
                    .ok()
                    .and_then(|slot| slot.clone())
                    .is_some_and(|current| Arc::ptr_eq(&current, owner))
            })
            && self.slot.lock().ok().is_some_and(|slot| {
                matches!(slot.as_ref(),
                Some(Ok(owner)) if Arc::ptr_eq(owner, &self.owner))
            })
    }

    pub(in crate::gpui_frontend) fn project(self) -> Result<Projection, String> {
        if !self.current() {
            return Err("Todo source changed".into());
        }
        let effective = multi_launcher::common::query::split_action_filters(&self.query).0;
        let mut direct = Vec::new();
        let mut links = None;
        if todo_links::is_query(&self.query) {
            links = Some(
                todo_links::Request::pinned(&self.query, self.owner.clone(), self.snapshot.clone())
                    .project()
                    .ok_or_else(|| "Todo Links source is unavailable or changed".to_owned())?,
            );
        } else if let Some(filter) = multi_launcher::plugins::todo::todo_edit_filter(&effective) {
            let entries = todo_view::todo_search_rows_for_snapshot(
                self.owner.clone(),
                self.snapshot.clone(),
                filter,
            );
            let actions: Vec<_> = entries.iter().map(|(action, _)| action.clone()).collect();
            let routed = search_providers::search_routed(
                [&search_providers::TodoEditRows(&actions)
                    as &dyn multi_launcher::plugin::Plugin],
                &self.query,
                self.enabled.as_ref(),
                self.caps.as_ref(),
            );
            for (_, action) in routed {
                if let Some((_, entry)) = entries.iter().find(|(candidate, _)| candidate == &action)
                {
                    direct.push((action, entry.clone()));
                }
            }
        } else {
            return Err("Unsupported Todo query".into());
        }
        let projection = Projection {
            source: self,
            direct,
            links,
        };
        if !projection.current() {
            return Err("Todo source changed".into());
        }
        Ok(projection)
    }
}

impl Projection {
    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.source.current()
            && self
                .links
                .as_ref()
                .is_none_or(|links| links.radial_current())
    }

    pub(in crate::gpui_frontend) fn durable_current(&self, current: impl Fn() -> bool) -> bool {
        self.source
            .owner
            .durable_snapshot_current(&self.source.snapshot, || self.current() && current())
            .unwrap_or(false)
    }

    pub(in crate::gpui_frontend) fn rows(&self) -> Vec<(String, Action)> {
        self.direct
            .iter()
            .map(|(action, _)| ("todo".into(), action.clone()))
            .chain(
                self.links
                    .iter()
                    .flat_map(|links| links.radial_rows().iter())
                    .map(|row| ("todo".into(), row.action.clone())),
            )
            .collect()
    }

    pub(in crate::gpui_frontend) fn select(&self, row: &LauncherSearchResult) -> Option<Selection> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "todo") {
            return None;
        }
        let mut matches = self
            .direct
            .iter()
            .filter(|(action, _)| action == &row.action)
            .map(|(action, entry)| Selection::Edit(action.clone(), entry.clone()))
            .chain(
                self.links
                    .iter()
                    .flat_map(|links| links.radial_rows().iter())
                    .filter(|link| link.action == row.action)
                    .map(|link| Selection::Link(link.clone())),
            );
        let selected = matches.next()?;
        matches.next().is_none().then_some(selected)
    }
}

impl Selection {
    pub(in crate::gpui_frontend) fn action(&self) -> &Action {
        match self {
            Self::Edit(action, _) => action,
            Self::Link(link) => &link.action,
        }
    }

    /// Only stock edit, note-open and query-set destinations are admitted.
    pub(in crate::gpui_frontend) fn matches_binding(&self, binding: &FrozenBinding) -> bool {
        let FrozenBinding::Runtime {
            target: ActionTarget::Generic { action },
            selected_action,
            action_id,
            identity: None,
        } = binding
        else {
            return false;
        };
        if action != self.action()
            || selected_action != self.action()
            || *action_id != action_ids::RESULT_EXECUTE
            || action.args.is_some()
        {
            return false;
        }
        match self {
            Self::Edit(_, entry) => {
                let (_, snapshot, id) = entry.pinned_parts();
                matches!(multi_launcher::commands::parse_action(action),
                    Ok(Command::Todo(multi_launcher::commands::TodoCommand::Edit { index }))
                    if snapshot.entries.get(index).is_some_and(|todo| todo.id == id))
            }
            Self::Link(link) => match link.radial_destination() {
                todo_links::Destination::Note(note) => {
                    action
                        .action
                        .strip_prefix("link:open:")
                        .and_then(|raw| multi_launcher::linking::parse_link_id(raw).ok())
                        .is_some_and(|link| {
                            link.target_type == multi_launcher::linking::LinkTarget::Note
                                && link.target_id == note.slug
                                && link.anchor.is_none()
                        })
                        && matches!(
                            multi_launcher::commands::parse_action(action),
                            Ok(Command::Link(
                                multi_launcher::commands::LinkCommand::Open { .. }
                            ))
                        )
                }
                todo_links::Destination::Set(query) => {
                    (action.action == format!("query:{query}")
                        && matches!(multi_launcher::commands::parse_action(action),
                            Ok(Command::Query(multi_launcher::commands::QueryCommand::Set { query: parsed, argument: None })) if parsed == *query))
                        || (action
                            .action
                            .strip_prefix("link:open:")
                            .and_then(|raw| multi_launcher::linking::parse_link_id(raw).ok())
                            .is_some_and(|link| {
                                link.target_type == multi_launcher::linking::LinkTarget::Todo
                                    && link.anchor.is_none()
                                    && *query == format!("todo links id:{}", link.target_id)
                            })
                            && matches!(
                                multi_launcher::commands::parse_action(action),
                                Ok(Command::Link(
                                    multi_launcher::commands::LinkCommand::Open { .. }
                                ))
                            ))
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::platform::app_data::AppDataRoot;

    #[::core::prelude::v1::test]
    fn capture_requires_a_live_note_owner_only_for_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(
            dir.path().join(multi_launcher::plugins::todo::TODO_FILE),
            "[]",
        )
        .unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let todos = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let notes: NoteSlot = Arc::new(std::sync::Mutex::new(None));
        let capture =
            |query| Request::capture_sources(query, todos.clone(), notes.clone(), None, None);
        assert!(capture("todo edit task").is_some());
        assert!(capture("todo links id:one").is_none());
        *notes.lock().unwrap() = Some(Arc::new(NoteOwner::new()));
        let links = capture("todo links id:one").unwrap();
        assert!(links.current());
        *notes.lock().unwrap() = Some(Arc::new(NoteOwner::new()));
        assert!(!links.current());
        assert!(capture("todo edit task").unwrap().current());
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn direct_projection_pins_filtered_edit_and_retires_on_source_change() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(
            dir.path().join(multi_launcher::plugins::todo::TODO_FILE),
            r#"[
            {"id":"one","text":"Review package","done":false,"priority":2,"tags":["Home"]},
            {"id":"two","text":"Other task","done":false,"priority":1}
        ]"#,
        )
        .unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let slot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let request = |query: &str| Request {
            query: query.into(),
            slot: slot.clone(),
            owner: owner.clone(),
            snapshot: snapshot.clone(),
            notes: None,
            enabled: None,
            caps: None,
        };
        let projection = request("todo edit #home").project().unwrap();
        assert_eq!(projection.rows().len(), 1);
        assert!(
            request("todo edit #home !kind:todo")
                .project()
                .unwrap()
                .rows()
                .is_empty()
        );
        assert!(!projection.durable_current(|| false));
        assert!(projection.durable_current(|| true));
        let row = LauncherSearchResult {
            action: projection.rows()[0].1.clone(),
            origin: LauncherResultOrigin::Provider("todo".into()),
            display_label: None,
            hide_description: false,
        };
        let selected = projection.select(&row).unwrap();
        let mut binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic {
                action: row.action.clone(),
            },
            selected_action: row.action.clone(),
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        };
        assert!(selected.matches_binding(&binding));
        if let FrozenBinding::Runtime {
            selected_action, ..
        } = &mut binding
        {
            selected_action.action = "todo:edit:1".into();
        }
        assert!(!selected.matches_binding(&binding));
        let basis = owner.edit_basis(&snapshot, "one").unwrap();
        owner
            .edit(
                &basis,
                &multi_launcher::plugins::todo::CheckedTodoEdit {
                    text: "Changed".into(),
                    priority: 2,
                    tags: "Home".into(),
                },
                || true,
            )
            .unwrap();
        assert!(!projection.current());
        assert!(!projection.durable_current(|| true));
        assert!(request("todo edit #home").project().is_err());
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn links_projection_keeps_exact_target_and_rejects_retired_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(
            dir.path().join(multi_launcher::plugins::todo::TODO_FILE),
            r#"[
            {"id":"one","text":"Source","done":false,"entity_refs":[{"kind":"todo","id":"two"}]},
            {"id":"two","text":"Target","done":false}
        ]"#,
        )
        .unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let slot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let request = |query: &str| Request {
            query: query.into(),
            slot: slot.clone(),
            owner: owner.clone(),
            snapshot: snapshot.clone(),
            notes: None,
            enabled: None,
            caps: None,
        };
        let projection = request("todo links id:one").project().unwrap();
        let action = projection
            .rows()
            .into_iter()
            .find(|(_, action)| action.action.starts_with("link:open:link://todo/"))
            .unwrap()
            .1;
        assert!(
            request("todo links id:one !kind:links")
                .project()
                .unwrap()
                .rows()
                .is_empty()
        );
        let row = LauncherSearchResult {
            action: action.clone(),
            origin: LauncherResultOrigin::Provider("todo".into()),
            display_label: None,
            hide_description: false,
        };
        let selected = projection.select(&row).unwrap();
        let mut binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic {
                action: action.clone(),
            },
            selected_action: action,
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        };
        assert!(selected.matches_binding(&binding));
        if let FrozenBinding::Runtime {
            target: ActionTarget::Generic { action },
            ..
        } = &mut binding
        {
            action.action.push('x');
        }
        assert!(!selected.matches_binding(&binding));
        assert!(!projection.durable_current(|| false));
        let basis = owner.edit_basis(&snapshot, "two").unwrap();
        owner
            .edit(
                &basis,
                &multi_launcher::plugins::todo::CheckedTodoEdit {
                    text: "Changed".into(),
                    priority: 0,
                    tags: String::new(),
                },
                || true,
            )
            .unwrap();
        assert!(!projection.current());
        assert!(!projection.durable_current(|| true));
        owner.shutdown();
    }
}
