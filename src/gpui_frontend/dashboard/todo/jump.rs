//! Bind stock Dashboard target names to the exact painted Todo controls.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use multi_launcher::plugins::todo::CheckedTodoOwner;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Header {
    Status,
    Priority,
    Tags,
    OpenTodos,
}

pub(super) struct Focuses {
    pub(super) status: FocusHandle,
    pub(super) tags: FocusHandle,
    open: FocusHandle,
    rows: HashMap<String, [FocusHandle; 2]>,
}

impl Focuses {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            status: cx.focus_handle(),
            tags: cx.focus_handle(),
            open: cx.focus_handle(),
            rows: HashMap::new(),
        }
    }

    pub(super) fn retain_rows(&mut self, displayed: &[(usize, TodoEntry)]) {
        self.rows
            .retain(|id, _| displayed.iter().any(|(_, row)| &row.id == id));
    }
}

#[derive(Clone)]
struct Scope {
    origin: Origin,
    config: TodoWidgetConfig,
    card_focus: FocusHandle,
    owner: Option<Arc<CheckedTodoOwner>>,
    snapshot: Option<Arc<CheckedTodoSnapshot>>,
}

#[derive(Clone)]
enum Control {
    Header(Header),
    Row {
        id: String,
        index: usize,
        open: bool,
        done: bool,
        identity: String,
    },
}

impl Control {
    fn row(entry: &TodoEntry, index: usize, open: bool, generation: u64) -> Self {
        Self::Row {
            id: entry.id.clone(),
            index,
            open,
            done: entry.done,
            identity: TodoWidget::todo_entry_identity(entry, index, generation),
        }
    }

    fn metadata(&self) -> (String, &'static str, TargetKind, u64) {
        match self {
            Self::Header(Header::Status) => (
                "todo:filter-status".into(),
                "Todo status filter",
                TargetKind::ComboBox,
                0,
            ),
            Self::Header(Header::Priority) => (
                "todo:filter-min-priority".into(),
                "Todo minimum priority",
                TargetKind::Slider,
                1,
            ),
            Self::Header(Header::Tags) => (
                "todo:filter-tags".into(),
                "Todo tag filter",
                TargetKind::ComboBox,
                2,
            ),
            Self::Header(Header::OpenTodos) => {
                ("todos:open".into(), "Open todos", TargetKind::Button, 0)
            }
            Self::Row {
                index,
                open,
                done,
                identity,
                ..
            } => {
                if *open {
                    (
                        format!("{identity}/open"),
                        "Open",
                        TargetKind::Button,
                        *index as u64,
                    )
                } else {
                    (
                        format!("{identity}/done"),
                        if *done {
                            "Mark todo open"
                        } else {
                            "Mark todo done"
                        },
                        TargetKind::Checkbox,
                        *index as u64,
                    )
                }
            }
        }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend::dashboard) struct JumpTarget {
    scope: Rc<Scope>,
    control: Control,
}

impl JumpTarget {
    pub(in crate::gpui_frontend::dashboard) fn current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
    ) -> bool {
        let scope = &self.scope;
        let origin = &scope.origin;
        if !root.todo_card_current(origin, window, cx)
            || !root
                .dashboard_ui
                .todo
                .slots
                .get(&origin.slot)
                .is_some_and(|card| {
                    card.focus == scope.card_focus
                        && card.config == scope.config
                        && !card.priority.input.read(cx).has_active_composition()
                })
        {
            return false;
        }
        let current = root
            .todo_owner
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .and_then(Result::ok);
        match (&scope.owner, &scope.snapshot, current) {
            (None, None, None) => matches!(self.control, Control::Header(_)),
            (Some(owner), Some(snapshot), Some(live))
                if Arc::ptr_eq(owner, &live) && Arc::ptr_eq(snapshot, &owner.snapshot()) =>
            {
                match &self.control {
                    Control::Header(_) => true,
                    Control::Row {
                        id, index, open, ..
                    } => {
                        root.dashboard_ui.todo.pending.is_none()
                            && snapshot.actionable
                            && current_row(&scope.config, &snapshot.entries, *index, id)
                            && (*open
                                || owner
                                    .receipt(
                                        snapshot,
                                        &todo_action(*index, &snapshot.entries[*index]),
                                    )
                                    .is_some())
                    }
                }
            }
            _ => false,
        }
    }

    pub(in crate::gpui_frontend::dashboard) fn card_focused(&self, focus: &FocusHandle) -> bool {
        &self.scope.card_focus == focus
    }
}

fn current_row(config: &TodoWidgetConfig, entries: &[TodoEntry], index: usize, id: &str) -> bool {
    entries.get(index).is_some_and(|row| row.id == id) && visible_todo_id(config, entries, id)
}

pub(super) struct Bindings<'a> {
    state: &'a mut pinned_commands::UiState,
    draft: Option<DashboardJumpDraft>,
    scope: Rc<Scope>,
    focuses: &'a mut Focuses,
    priority: FocusHandle,
}

impl<'a> Bindings<'a> {
    pub(super) fn new(
        state: &'a mut pinned_commands::UiState,
        draft: Option<DashboardJumpDraft>,
        origin: &Origin,
        card: &'a mut CardState,
        owner: Option<Arc<CheckedTodoOwner>>,
        snapshot: Option<Arc<CheckedTodoSnapshot>>,
        priority: FocusHandle,
    ) -> Self {
        Self {
            state,
            draft,
            focuses: &mut card.focuses,
            priority,
            scope: Rc::new(Scope {
                origin: origin.clone(),
                config: card.config.clone(),
                card_focus: card.focus.clone(),
                owner,
                snapshot,
            }),
        }
    }

    pub(super) fn focus(&self, header: Header) -> &FocusHandle {
        match header {
            Header::Status => &self.focuses.status,
            Header::Tags => &self.focuses.tags,
            Header::OpenTodos => &self.focuses.open,
            Header::Priority => &self.priority,
        }
    }

    pub(super) fn header(
        &mut self,
        header: Header,
        element: impl IntoElement,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        self.wrap(Control::Header(header), element, focus, cx)
    }

    pub(super) fn row(
        &mut self,
        entry: &TodoEntry,
        index: usize,
        open: bool,
        enabled: bool,
        build: impl FnOnce(Option<&FocusHandle>) -> AnyElement,
        cx: &App,
    ) -> AnyElement {
        let Some(snapshot) = self
            .scope
            .snapshot
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return build(None);
        };
        let focus = self
            .focuses
            .rows
            .entry(entry.id.clone())
            .or_insert_with(|| [cx.focus_handle(), cx.focus_handle()])[usize::from(open)]
        .clone();
        let control = Control::row(entry, index, open, snapshot.generation);
        self.wrap(control, build(Some(&focus)), focus, cx)
    }

    fn wrap(
        &mut self,
        control: Control,
        element: impl IntoElement,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else {
            return element.into_any_element();
        };
        let (local, label, kind, order) = control.metadata();
        let target = JumpTarget {
            scope: self.scope.clone(),
            control,
        };
        self.state.wrap_todo(
            element,
            &self.scope.origin.slot,
            target,
            focus,
            &local,
            label,
            kind,
            order,
            draft,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Control, Header, SlotIdentity, TodoEntry, TodoWidgetConfig, current_row, pinned_commands,
    };
    use crate::gpui_frontend::scoped_jump;
    use multi_launcher::launcher::jump_mode::{HintMap, TargetKind, TargetMetadata};

    fn entry(id: &str, priority: u8) -> TodoEntry {
        TodoEntry {
            id: id.into(),
            priority,
            text: "Same tile task".into(),
            done: false,
            tags: vec![id.into()],
            entity_refs: Vec::new(),
        }
    }

    #[test]
    fn dashboard_todo_hint_order_matches_stock_interleaved_body_and_source_indices() {
        let slot = SlotIdentity::Id {
            id: "todo-jump".into(),
            widget: "todo".into(),
            occurrence: 0,
        };
        let work = entry("work", 6);
        let home = entry("home", 3);
        let controls = [
            Control::Header(Header::Status),
            Control::Header(Header::Priority),
            Control::Header(Header::Tags),
            Control::Header(Header::OpenTodos),
            Control::row(&home, 1, false, 3),
            Control::row(&home, 1, true, 3),
            Control::row(&work, 0, false, 3),
            Control::row(&work, 0, true, 3),
        ];
        let mut metadata: Vec<_> = controls
            .iter()
            .map(|control| {
                let (local, label, kind, order) = control.metadata();
                let name = pinned_commands::stock_target_name(&slot, "body", &local);
                TargetMetadata::new(
                    scoped_jump::target_id("dashboard-pinned", 1, name),
                    label,
                    kind,
                    order,
                )
            })
            .collect();
        metadata.push(TargetMetadata::new(
            scoped_jump::target_id("dashboard-pinned", 1, "search"),
            "Search",
            TargetKind::TextEntry,
            u64::MAX,
        ));
        let map = HintMap::assign_with_alphabet(metadata.clone(), &Default::default()).unwrap();
        let actual = map
            .assignments()
            .iter()
            .map(|assignment| assignment.target().id())
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [3, 6, 7, 0, 4, 5, 1, 2, 8].map(|i| metadata[i].id())
        );
        assert_ne!(
            Control::row(&home, 1, false, 3).metadata().0,
            Control::row(&home, 1, false, 4).metadata().0
        );
    }

    #[test]
    fn dashboard_todo_jump_rejects_reorder_hidden_duplicate_and_replaced_rows() {
        let work = entry("work", 6);
        let home = entry("home", 3);
        let mut entries = vec![work.clone(), home.clone()];
        let mut config = TodoWidgetConfig::default();
        assert!(current_row(&config, &entries, 1, "home"));
        entries.swap(0, 1);
        assert!(!current_row(&config, &entries, 1, "home"));
        entries.swap(0, 1);
        config.min_priority = 4;
        assert!(!current_row(&config, &entries, 1, "home"));
        assert!(current_row(&config, &entries, 0, "work"));
        config.min_priority = 0;
        entries[0] = home;
        assert!(!current_row(&config, &entries, 1, "home"));
        entries[1] = work;
        assert!(!current_row(&config, &entries, 1, "home"));
        assert!(!current_row(&config, &entries, 2, "work"));
    }
}
