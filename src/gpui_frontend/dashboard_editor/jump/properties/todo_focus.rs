//! Status options are inline buttons. Only unselected options can receive Jump.
use super::*;
use multi_launcher::dashboard::widgets::{TodoFocusStatusFilter, TodoFocusWidget};
use todo_properties::{PRIORITY, QUERY, TAGS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum TodoFocusControl {
    All,
    Open,
    Done,
    Priority,
    Tags,
    Query,
}
impl TodoFocusControl {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Open,
        Self::Done,
        Self::Priority,
        Self::Tags,
        Self::Query,
    ];
    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Button, Slider, TextEntry};
        match self {
            Self::All => ("todo-focus/status/all", "All", Button),
            Self::Open => ("todo-focus/status/open", "Open", Button),
            Self::Done => ("todo-focus/status/done", "Done", Button),
            Self::Priority => ("todo-focus/min-priority", "Minimum priority", Slider),
            Self::Tags => ("todo-focus/filter-tags", "Todo filter tags", TextEntry),
            Self::Query => (
                "todo-focus/query-override",
                "Todo query override",
                TextEntry,
            ),
        }
    }

    fn input(self) -> Option<usize> {
        match self {
            Self::Priority => Some(PRIORITY),
            Self::Tags => Some(TAGS),
            Self::Query => Some(QUERY),
            _ => None,
        }
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn selected(
        self,
        status: TodoFocusStatusFilter,
    ) -> bool {
        matches!(
            (self, status),
            (Self::All, TodoFocusStatusFilter::All)
                | (Self::Open, TodoFocusStatusFilter::Open)
                | (Self::Done, TodoFocusStatusFilter::Done)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    token: SlotToken,
    status: TodoFocusStatusFilter,
    inputs: [EntityId; 4],
}

impl Identity {
    fn current(editor: &Editor) -> Option<Self> {
        let fields = editor.current_todo_query_field()?;
        let status =
            TodoFocusWidget::normalized_config(editor.todo_focus_config(fields.token)?.ok()?)
                .status;
        let inputs: &[Entity<InputState>; 4] = fields.inputs.as_slice().try_into().ok()?;
        Some(Self {
            token: fields.token,
            status,
            inputs: inputs.each_ref().map(|input| input.entity_id()),
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<TodoFocusControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "todo_focus" {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_todo_query_field()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, "todo_focus")?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.todo_focus.as_ref())
            .filter(|previous| previous.identity == identity);
        let rows = TodoFocusControl::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, role)| !role.selected(identity.status))
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                let focus = match role.input() {
                    Some(index) => fields.inputs[index].focus_handle(cx),
                    None => previous
                        .and_then(|p| p.controls.rows.get(&role))
                        .map(|target| target.focus.clone())
                        .unwrap_or_else(|| cx.focus_handle()),
                };
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/todo_focus/{path}", fields.token),
                        label,
                        kind,
                        order: orders.at(position),
                        focus,
                    },
                )
            })
            .collect();
        Some(Self {
            identity,
            controls: RowTargets {
                rows,
                reset_order: orders.reset,
            },
        })
    }
}

impl Editor {
    pub(super) fn todo_focus_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "todo_focus"
            || properties
                .todo_focus
                .as_ref()
                .map(|targets| targets.identity)
                == Identity::current(self)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn todo_focus_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> RowBindings<'_, TodoFocusControl> {
        let bindings = self
            .property_target(token, "todo_focus", Property::Reset, disabled)
            .filter(|_| self.todo_focus_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.todo_focus.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, TodoFocusControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn todo_focus_input(
        &self,
        role: TodoFocusControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|t| t.rows.get(&role)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }
}
#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, TodoFocusControl as Control, TodoFocusStatusFilter as Status};
    use crate::gpui_frontend::{JumpGeometryDraft, clipped_jump_geometry};
    use gpui_kit::{Bounds, EntityId, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[test]
    fn todo_focus_omits_selected_status_and_clipped_query() {
        let mut core = mounted();
        let (scope, slots, _) = collapsed_pair(&core, 0);
        let orders = Orders::new(scope, &slots, "todo_focus").unwrap();
        let measure = |status, height| {
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(height)));
            for (i, role) in Control::ALL.into_iter().enumerate() {
                if role.selected(status) {
                    continue;
                }
                let (name, label, kind) = role.spec();
                let meta = TargetMetadata::new(core.id(name), label, kind, orders.at(i));
                let bounds =
                    Bounds::new(point(px(0.), px(32. * i as f32)), size(px(100.), px(28.)));
                if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            )
        };
        let open = measure(Status::Open, 200.);
        let done = measure(Status::Done, 200.);
        let clipped = measure(Status::Open, 160.);
        for role in Control::ALL {
            let id = core.id(role.spec().0);
            assert_eq!(open.has_target(&id), role != Control::Open);
            assert_eq!(done.has_target(&id), role != Control::Done);
            assert_eq!(
                clipped.has_target(&id),
                !matches!(role, Control::Open | Control::Query)
            );
        }
        assert!(core.controller.start(&open));
        assert!(core.controller.reconcile_frame(Some(&done)));
        assert!(core.controller.start(&open));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
    }

    #[test]
    fn todo_focus_rejects_replaced_fields_selection_or_status() {
        let core = mounted();
        let identity = Identity {
            token: collapsed_pair(&core, 0).0.selected.unwrap(),
            status: Status::Open,
            inputs: [1u64, 2, 3, 4].map(EntityId::from),
        };
        assert_eq!(
            Control::ALL.map(Control::input),
            [None, None, None, Some(2), Some(3), Some(0)]
        );
        for i in 0..4 {
            let mut replaced = identity;
            replaced.inputs[i] = EntityId::from(11u64);
            assert_ne!(identity, replaced);
        }
        assert_ne!(
            identity,
            Identity {
                status: Status::All,
                ..identity
            }
        );
        assert_ne!(
            identity,
            Identity {
                token: collapsed_pair(&core, 1).0.selected.unwrap(),
                ..identity
            }
        );
    }
}
