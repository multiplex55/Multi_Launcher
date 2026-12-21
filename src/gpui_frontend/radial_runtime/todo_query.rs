//! Read-only Todo search projection. The selected row retains its source
//! snapshot through the launcher handoff.
use super::super::{
    LauncherResultOrigin, LauncherSearchResult, search_providers, todo_links, todo_view,
};
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use multi_launcher::plugins::todo::{CheckedTodoOwner, CheckedTodoSnapshot};

type NoteOwner = multi_launcher::plugins::note::NotePlugin;
type NoteSlot = Arc<std::sync::Mutex<Option<Arc<NoteOwner>>>>;

pub(in crate::gpui_frontend) struct Request {
    query: String,
    membership: Option<(Arc<AtomicU64>, u64)>,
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
        let mut request = Self::capture_sources(
            query,
            root.todo_owner.clone(),
            root.search_catalog.providers.notes_owner(),
            root.enabled_plugins.clone(),
            root.enabled_capabilities.clone(),
        )?;
        request.membership = Some((root.todo_membership_epoch.clone(), root.todo_membership_epoch.load(Ordering::Acquire)));
        Some(request)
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
            membership: None,
            slot: todo_slot,
            owner,
            snapshot,
            notes,
            enabled,
            caps,
        })
    }

    fn current(&self) -> bool {
        self.membership.as_ref().is_none_or(|(epoch, revision)| epoch.load(Ordering::Acquire) == *revision)
            && self.snapshot.actionable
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
            let projection = todo_links::Request::pinned(&self.query, self.owner.clone(), self.snapshot.clone()).with_membership(self.membership.clone())
                .project()
                .ok_or_else(|| "Todo Links source is unavailable or changed".to_owned())?;
            if !projection.radial_complete() {
                return Err("A Todo Links result has no checked destination".into());
            }
            links = Some(projection);
        } else if let Some(filter) = multi_launcher::plugins::todo::todo_edit_filter(&effective) {
            let entries = todo_view::todo_search_rows_for_snapshot(
                self.owner.clone(),
                self.snapshot.clone(),
                filter,
            );
            // Route the complete stock list before checking identities. An
            // unidentifiable row must not disappear and promote a later row.
            let actions: Vec<_> = multi_launcher::plugins::todo::todo_edit_rows(
                filter, &self.snapshot.entries, &fuzzy_matcher::skim::SkimMatcherV2::default(),
            ).into_iter().map(|(_, action)| action).collect();
            let routed = search_providers::search_routed(
                [&search_providers::TodoEditRows(&actions)
                    as &dyn multi_launcher::plugin::Plugin],
                &self.query,
                self.enabled.as_ref(),
                self.caps.as_ref(),
            );
            for (_, action) in routed {
                let (_, entry) = entries.iter().find(|(candidate, _)| candidate == &action)
                    .ok_or_else(|| "Todo result has no unique source".to_owned())?;
                let mut entry = entry.clone();
                if let Some((epoch, revision)) = &self.membership { entry.bind_membership(epoch, *revision); }
                direct.push((action, entry));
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
    pub(in crate::gpui_frontend) fn root_current(&self, root: &RootWindow, query: &str) -> bool {
        self.source.query == query && root.todo_edit_search_enabled()
            && Arc::ptr_eq(&self.source.slot, &root.todo_owner)
            && self.source.notes.as_ref().is_none_or(|(slot, _)|
                Arc::ptr_eq(slot, &root.search_catalog.providers.notes_owner()))
            && self.current()
    }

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
                    if snapshot.entries.get(index).is_some_and(|todo| todo.id == id)
                        && snapshot.entries.iter().filter(|todo| todo.id == id).count() == 1)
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
    fn unresolved_stock_link_is_an_error_instead_of_an_empty_result() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(multi_launcher::plugins::todo::TODO_FILE),
            r#"[{"id":"source","text":"Source","done":false,"entity_refs":[{"kind":"note","id":"missing-g20-unique-note"}]}]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let notes: NoteSlot = Arc::new(std::sync::Mutex::new(Some(Arc::new(NoteOwner::new()))));
        let request = Request::capture_sources("todo links id:source", slot, notes, None, None).unwrap();
        assert!(request.project().is_err());
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn designer_selection_rejects_duplicate_rows_and_replaced_owner() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(multi_launcher::plugins::todo::TODO_FILE),
            r#"[{"id":"one","text":"Review package","done":false,"priority":2}]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let notes: NoteSlot = Arc::new(std::sync::Mutex::new(None));
        let epoch = Arc::new(AtomicU64::new(0));
        let mut request = Request::capture_sources("todo edit review", slot.clone(), notes, None, None).unwrap();
        request.membership = Some((epoch.clone(), 0));
        let mut projection = request.project().unwrap();
        let row = LauncherSearchResult {
            action: projection.rows()[0].1.clone(),
            origin: LauncherResultOrigin::Provider("todo".into()),
            display_label: None, hide_description: false,
        };
        let selected = projection.select(&row).unwrap();
        let binding = FrozenBinding::Runtime {
            target: ActionTarget::Generic { action: row.action.clone() },
            selected_action: row.action.clone(), action_id: action_ids::RESULT_EXECUTE, identity: None,
        };
        assert!(selected.matches_binding(&binding));
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!projection.current());
        assert!(!projection.durable_current(|| true));
        projection.direct.push(projection.direct[0].clone());
        assert!(projection.select(&row).is_none());
        *slot.lock().unwrap() = None;
        assert!(!projection.current());
        assert!(!projection.durable_current(|| true));
        owner.shutdown();
    }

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
        let membership = Arc::new(AtomicU64::new(0));
        let request = |query: &str| Request {
            query: query.into(),
            membership: Some((membership.clone(), membership.load(Ordering::Acquire))),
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
        let membership = Arc::new(AtomicU64::new(0));
        let request = |query: &str| Request {
            query: query.into(),
            membership: Some((membership.clone(), membership.load(Ordering::Acquire))),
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
