//! Read-only tag counts from the shared Notes and checked Todo owners.
use super::*;
use multi_launcher::plugins::todo::{CheckedTodoOwner, CheckedTodoSnapshot};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    tag: String,
    notes: usize,
    todos: usize,
}

fn rows<'a>(
    notes: impl IntoIterator<Item = &'a [String]>,
    todos: impl IntoIterator<Item = &'a [String]>,
) -> Vec<Row> {
    let mut counts = BTreeMap::<String, (usize, usize)>::new();
    for tags in notes {
        for tag in tags {
            counts.entry(tag.to_lowercase()).or_default().0 += 1;
        }
    }
    for tags in todos {
        for tag in tags {
            counts.entry(tag.to_lowercase()).or_default().1 += 1;
        }
    }
    counts.into_iter().take(10).map(|(tag, (notes, todos))| Row { tag, notes, todos }).collect()
}

#[derive(Clone, Copy)]
enum SourceKind {
    Notes,
    Todos,
}

fn query(kind: SourceKind, tag: &str) -> String {
    let source = match kind {
        SourceKind::Notes => "note",
        SourceKind::Todos => "todo",
    };
    format!("{source} list #{tag}")
}

#[derive(Clone)]
struct Target {
    layout: u64,
    notes: u64,
    owner: Arc<CheckedTodoOwner>,
    todos: Arc<CheckedTodoSnapshot>,
}

impl Target {
    fn matches(&self, other: &Self) -> bool {
        self.layout == other.layout && self.notes == other.notes
            && Arc::ptr_eq(&self.owner, &other.owner) && Arc::ptr_eq(&self.todos, &other.todos)
    }
}

#[derive(Default)]
pub(super) struct UiState {
    request: u64,
    target: Option<Target>,
    result: Option<Result<Vec<Row>, String>>,
}

impl UiState {
    fn clear(&mut self) {
        if self.target.is_some() || self.result.is_some() {
            self.request = self.request.wrapping_add(1);
            self.target = None;
            self.result = None;
        }
    }

    fn accepts(&self, request: u64, target: &Target) -> bool {
        self.request == request && self.target.as_ref().is_some_and(|current| current.matches(target))
    }
}

fn may_publish(request: u64, current_request: u64, target_matches: bool, visible_and_current: bool) -> bool {
    request == current_request && target_matches && visible_and_current
}

fn is_exact_slot(layout: u64, expected: u64, slots: &[Slot], identity: &SlotIdentity) -> bool {
    layout == expected && slots.iter().any(|slot|
        &slot.identity == identity && matches!(slot.widget, Widget::ContextLinks))
}

#[derive(Clone)]
struct Origin {
    slot: SlotIdentity,
    epoch: u64,
    revision: u64,
    request: u64,
    target: Target,
    row: Row,
}

impl RootWindow {
    fn context_links_visible(&self, cx: &App) -> bool {
        self.dashboard_body_owned(cx)
            && self.root_visibility.visible.load(Ordering::Acquire)
            && !self.restart_admission.is_fenced()
            && self.dashboard_source.snapshot().is_some_and(|layout| {
                layout.slots.iter().any(|slot| matches!(slot.widget, Widget::ContextLinks))
            })
    }

    fn context_links_target_current(&self, target: &Target, cx: &App) -> bool {
        self.context_links_visible(cx)
            && note::note_version() == target.notes
            && self.search_catalog.providers.notes_error.lock().ok().is_some_and(|error| error.is_none())
            && self.dashboard_source.snapshot().is_some_and(|layout| layout.generation == target.layout)
            && self.todo_owner.lock().ok().and_then(|slot| slot.clone())
                .and_then(Result::ok).is_some_and(|owner| {
                    Arc::ptr_eq(&owner, &target.owner) && Arc::ptr_eq(&owner.snapshot(), &target.todos)
                })
    }

    pub(in super::super) fn refresh_dashboard_context_links(&mut self, cx: &mut Context<Self>) {
        if !self.context_links_visible(cx) {
            self.dashboard_ui.context_links.clear();
            return;
        }
        self.ensure_notes_owner(cx);
        let Some(layout) = self.dashboard_source.snapshot() else { return; };
        let Some(Ok(owner)) = self.todo_owner.lock().ok().and_then(|slot| slot.clone()) else {
            self.dashboard_ui.context_links.clear();
            return;
        };
        let todos = owner.snapshot();
        let notes_ready = self.search_catalog.providers.notes_owner().lock().ok()
            .is_some_and(|owner| owner.is_some());
        let notes_error = self.search_catalog.providers.notes_error.lock().ok()
            .and_then(|error| error.clone());
        if !notes_ready || notes_error.is_some() || !todos.actionable {
            self.dashboard_ui.context_links.clear();
            return;
        }
        let target = Target { layout: layout.generation, notes: note::note_version(), owner, todos };
        if self.dashboard_ui.context_links.target.as_ref().is_some_and(|old| old.matches(&target)) {
            return;
        }
        let state = &mut self.dashboard_ui.context_links;
        state.request = state.request.wrapping_add(1);
        let request = state.request;
        state.target = Some(target.clone());
        state.result = None;
        let task_target = target.clone();
        let task = cx.background_executor().spawn(async move {
            let (version, notes) = note::note_cache_snapshot_with_version().map_err(|e| e.to_string())?;
            if version != task_target.notes {
                return Ok(None);
            }
            Ok(Some(rows(notes.iter().map(|n| n.tags.as_slice()),
                task_target.todos.entries.iter().map(|t| t.tags.as_slice()))))
        });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let state = &root.dashboard_ui.context_links;
                if !state.accepts(request, &target) {
                    return;
                }
                if !may_publish(request, state.request, state.target.as_ref().is_some_and(|t| t.matches(&target)),
                    root.context_links_target_current(&target, cx)) {
                    root.dashboard_ui.context_links.clear();
                    return;
                }
                root.dashboard_ui.context_links.result = match result {
                    Ok(Some(rows)) => Some(Ok(rows)),
                    Ok(None) => { root.dashboard_ui.context_links.clear(); None }
                    Err(error) => Some(Err(error)),
                };
                cx.notify();
            });
        }).detach();
    }

    fn context_links_origin_current(&self, origin: &Origin, window: &Window, cx: &App) -> bool {
        self.dashboard_action_current(origin.target.layout, &origin.slot, origin.epoch, origin.revision, window, cx)
            && self.context_links_target_current(&origin.target, cx)
            && self.dashboard_ui.context_links.accepts(origin.request, &origin.target)
            && self.dashboard_source.snapshot().is_some_and(|layout|
                is_exact_slot(layout.generation, origin.target.layout, &layout.slots, &origin.slot))
            && self.dashboard_ui.context_links.result.as_ref().and_then(|result| result.as_ref().ok())
                .is_some_and(|rows| rows.contains(&origin.row))
    }

    pub(super) fn dashboard_context_links_tile(
        &self, slot: &Slot, generation: u64, epoch: u64, revision: u64, cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut tile = div().flex().flex_col().gap_1();
        let todos = self.todo_owner.lock().ok().and_then(|slot| slot.clone());
        let notes_error = self.search_catalog.providers.notes_error.lock().ok().and_then(|e| e.clone());
        if let Some(error) = notes_error {
            return tile.child(Label::new(format!("Could not load Notes: {error}"))).into_any_element();
        }
        match todos {
            Some(Err(error)) => return tile.child(Label::new(format!("Could not load Todos: {error}"))).into_any_element(),
            Some(Ok(owner)) => {
                if let Some(status) = &owner.snapshot().status {
                    return tile.child(Label::new(status.clone())).into_any_element();
                }
            }
            None => return tile.child(Label::new("Loading Todos…")).into_any_element(),
        }
        let state = &self.dashboard_ui.context_links;
        let Some(target) = state.target.as_ref().filter(|target|
            target.layout == generation && self.context_links_target_current(target, cx)) else {
            return tile.child(Label::new("Loading context links…")).into_any_element();
        };
        let rows = match &state.result {
            Some(Ok(rows)) => rows,
            Some(Err(error)) => return tile.child(Label::new(format!("Could not load context links: {error}"))).into_any_element(),
            None => return tile.child(Label::new("Loading context links…")).into_any_element(),
        };
        if rows.is_empty() {
            return tile.child(Label::new("No context links yet.")).into_any_element();
        }
        for (index, row) in rows.iter().enumerate() {
            let mut line = div().id(SharedString::from(format!("context-links-row-{index}")))
                .flex().items_center().gap_1().child(Label::new(format!("#{}", row.tag)));
            for kind in [SourceKind::Notes, SourceKind::Todos] {
                let (label, id) = match kind {
                    SourceKind::Notes => (format!("notes: {}", row.notes), "context-links-notes"),
                    SourceKind::Todos => (format!("todos: {}", row.todos), "context-links-todos"),
                };
                let origin = Origin { slot: slot.identity.clone(), epoch, revision, request: state.request,
                    target: target.clone(), row: row.clone() };
                let query = query(kind, &row.tag);
                line = line.child(Button::new(id).label(label).small().tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if window.has_active_dialog(cx) || !root.context_links_origin_current(&origin, window, cx) {
                            return;
                        }
                        if !root.dashboard_source.claim(|layout|
                            is_exact_slot(layout.generation, origin.target.layout, &layout.slots, &origin.slot))
                        {
                            return;
                        }
                        let Some(permit) = root.restart_admission.admit() else { return; };
                        if let Err(error) = root.apply_query_set_outcome(CommandOutcome::query(query.clone()), permit, window, cx) {
                            root.launcher_search_error = Some(error);
                            cx.notify();
                        }
                    })));
            }
            tile = tile.child(line);
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn counts_fold_case_sort_limit_and_preserve_source_occurrences() {
        let notes = vec![vec!["Z".into(), "Alpha".into(), "alpha".into()]];
        let todos = vec![vec!["ALPHA".into(), "Beta".into()]];
        let result = rows(notes.iter().map(Vec::as_slice), todos.iter().map(Vec::as_slice));
        assert_eq!(result[0], Row { tag: "alpha".into(), notes: 2, todos: 1 });
        assert_eq!(result[1], Row { tag: "beta".into(), notes: 0, todos: 1 });
        assert_eq!(result[2], Row { tag: "z".into(), notes: 1, todos: 0 });
        let tags: Vec<_> = (0..12).rev().map(|i| format!("{i:02}")).collect();
        let limited = rows([tags.as_slice()], []);
        assert_eq!(limited.len(), 10);
        assert_eq!(limited[9].tag, "09");
    }

    #[::core::prelude::v1::test]
    fn empty_and_exact_queries() {
        assert!(rows([], []).is_empty());
        assert_eq!(query(SourceKind::Notes, "two words"), "note list #two words");
        assert_eq!(query(SourceKind::Todos, "work"), "todo list #work");
    }

    #[::core::prelude::v1::test]
    fn stale_or_hidden_work_cannot_publish() {
        assert!(may_publish(2, 2, true, true));
        assert!(!may_publish(1, 2, true, true));
        assert!(!may_publish(2, 2, false, true));
        assert!(!may_publish(2, 2, true, false));
    }

    #[::core::prelude::v1::test]
    fn duplicate_slots_remain_distinct_and_generation_is_required() {
        let identity = |occurrence| SlotIdentity::Id {
            id: "links".into(), widget: "context_links".into(), occurrence,
        };
        let slot = |occurrence| Slot {
            identity: identity(occurrence), widget: Widget::ContextLinks,
            overflow: OverflowMode::Clip, row: 0, col: 0, col_span: 1, row_span: 1,
        };
        let slots = [slot(0), slot(1)];
        assert!(is_exact_slot(4, 4, &slots, &identity(1)));
        assert!(!is_exact_slot(4, 3, &slots, &identity(1)));
        assert!(!is_exact_slot(4, 4, &slots[..1], &identity(1)));
    }
}
