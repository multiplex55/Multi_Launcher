//! Todo stores Query first for editor transfer. Keep its mounted entity order
//! separate from the independent stock settings counter.
use super::*;
use todo_properties::{COUNT, PRIORITY, QUERY};

pub(in crate::gpui_frontend::dashboard_editor) type TodoBindings<'a> = RowBindings<'a, TodoControl>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum TodoControl {
    Count,
    Progress,
    Status,
    Priority,
    Sort,
    Query,
    Suggestions,
}

impl TodoControl {
    const ALL: [Self; 7] = [
        Self::Count,
        Self::Progress,
        Self::Status,
        Self::Priority,
        Self::Sort,
        Self::Query,
        Self::Suggestions,
    ];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Checkbox, ComboBox, Slider, TextEntry};
        match self {
            Self::Count => ("todo/count", "Todo item limit", Slider),
            Self::Progress => ("todo/show-progress", "Show progress bar", Checkbox),
            Self::Status => ("todo/status", "Todo status", ComboBox),
            Self::Priority => ("todo/min-priority", "Minimum priority", Slider),
            Self::Sort => ("todo/sort", "Todo sort order", ComboBox),
            Self::Query => ("todo/query-override", "Todo query override", TextEntry),
            Self::Suggestions => ("todo/query-suggestions", "Todo query suggestions", ComboBox),
        }
    }

    fn input(self) -> Option<usize> {
        match self {
            Self::Count => Some(COUNT),
            Self::Priority => Some(PRIORITY),
            Self::Query => Some(QUERY),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    token: SlotToken,
    inputs: [EntityId; 3],
}

impl Identity {
    fn current(editor: &Editor) -> Option<Self> {
        let fields = editor.current_todo_query_field()?;
        editor.todo_config(fields.token)?.ok()?;
        let inputs: &[Entity<InputState>; 3] = fields.inputs.as_slice().try_into().ok()?;
        Some(Self {
            token: fields.token,
            inputs: inputs.each_ref().map(|input| input.entity_id()),
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<TodoControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "todo" {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_todo_query_field()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, "todo")?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.todo.as_ref())
            .filter(|previous| previous.identity == identity);
        let rows = TodoControl::ALL
            .into_iter()
            .enumerate()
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
                        name: format!("slot/{:?}/widget/todo/{path}", fields.token),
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
    pub(super) fn todo_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "todo"
            || properties.todo.as_ref().map(|targets| targets.identity) == Identity::current(self)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn todo_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> TodoBindings<'_> {
        let bindings = self
            .property_target(token, "todo", Property::Reset, disabled)
            .filter(|_| self.todo_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings.and_then(|p| p.todo.as_ref()).map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, TodoControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn todo_focus(
        &self,
        role: TodoControl,
    ) -> Option<&FocusHandle> {
        self.targets?.rows.get(&role).map(|target| &target.focus)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn todo_control(
        &self,
        role: TodoControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        let measured = self.wrap(target, element, cx);
        // Inputs already sit in horizontal label rows. Give standalone
        // controls the same intrinsic width inside the settings column.
        if role.input().is_none() {
            div().flex().child(measured).into_any_element()
        } else {
            measured
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, Owner, Property, TodoControl as Todo};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(core: &ScopedJump, suggestions: bool, height: f32) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "todo").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "todo".into(),
            count: None,
            quick: None,
        };
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(height)));
        let (reset, label, kind, _) = owner.spec(Property::Reset);
        let meta = TargetMetadata::new(core.id(reset), label, kind, orders.reset);
        draft
            .targets
            .push(clipped_jump_geometry(meta, viewport, viewport).unwrap());
        for (position, role) in Todo::ALL.into_iter().enumerate() {
            if role == Todo::Suggestions && !suggestions {
                continue;
            }
            let (name, label, kind) = role.spec();
            let row = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, orders.at(position));
            if let Some(target) = clipped_jump_geometry(meta, row, viewport) {
                draft.targets.push(target);
            }
        }
        draft.targets.reverse();
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn todo_controls_interleave_with_both_collapsed_slots_and_focus_before_activation() {
        let mut core = mounted();
        let frame = measured(&core, true, 280.);
        assert!(core.controller.start(&frame));
        for (path, hint) in [
            ("host/presentation", "A"),
            ("todo/count", "B"),
            ("todo/show-progress", "C"),
            ("grid/rows", "D"),
            ("grid/columns", "E"),
            ("todo/status", "F"),
            ("todo/min-priority", "H"),
            ("todo/sort", "J"),
            ("todo/query-override", "K"),
            ("todo/query-suggestions", "N"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                hint,
                "{path}"
            );
        }
        let (scope, _, _) = collapsed_pair(&core, 0);
        let reset = format!("slot/{:?}/reset-settings", scope.selected.unwrap());
        assert_eq!(
            core.controller.hint_for(&core.id(reset)).unwrap().as_str(),
            "ZJ"
        );
        let event = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'F'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let focus = core
            .controller
            .process_key_down(event, Some(&frame), core.generation);
        assert_eq!(focus.selected_target, Some(core.id("todo/status")));
        let held = core.controller.process_key_down(
            PhysicalKeydown {
                held: true,
                ..event
            },
            Some(&frame),
            core.generation,
        );
        assert!(held.consumed && held.selected_target.is_none());
        let fresh = core.controller.process_key_down(
            PhysicalKeydown {
                virtual_key: 0x20,
                ..event
            },
            Some(&frame),
            core.generation,
        );
        assert!(!fresh.consumed && fresh.selected_target.is_none());
    }

    #[test]
    fn todo_bindings_require_live_query_count_and_priority_and_measured_suggestions() {
        let core = mounted();
        let (scope, _, _) = collapsed_pair(&core, 0);
        let identity = Identity {
            token: scope.selected.unwrap(),
            inputs: [1u64, 2, 3].map(EntityId::from),
        };
        assert_eq!(
            Todo::ALL.map(Todo::input),
            [Some(1), None, None, Some(2), None, Some(0), None]
        );
        for index in 0..3 {
            let mut replaced = identity;
            replaced.inputs[index] = EntityId::from(23u64);
            assert_ne!(identity, replaced);
        }
        let other = collapsed_pair(&core, 1).0.selected.unwrap();
        assert_ne!(
            identity,
            Identity {
                token: other,
                ..identity
            }
        );
        for frame in [measured(&core, false, 280.), measured(&core, true, 192.)] {
            assert!(!frame.has_target(&core.id("todo/query-suggestions")));
            assert!(frame.has_target(&core.id("todo/query-override")));
        }
    }
}
