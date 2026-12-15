//! Quick Tools shares the editor's measured frame. Persistent row IDs follow
//! moves, while display order comes from the current field sequence.
use super::*;
use quick_tools_properties::JumpIdentity;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum QuickControl {
    Columns,
    VisibleRows,
    Query(u64),
    Auto(u64),
    Up(u64),
    Down(u64),
    Remove(u64),
    Add,
}

impl QuickControl {
    fn spec(self) -> (String, &'static str, TargetKind) {
        use TargetKind::{Button, Checkbox, Slider, TextEntry};
        match self {
            Self::Columns => (
                "layout/preferred-columns".into(),
                "Preferred columns",
                Slider,
            ),
            Self::VisibleRows => ("layout/visible-rows".into(), "Visible rows", Slider),
            Self::Query(id) => (format!("row/{id}/query"), "Tool query", TextEntry),
            Self::Auto(id) => (format!("row/{id}/auto-submit"), "Auto submit", Checkbox),
            Self::Up(id) => (format!("row/{id}/move-up"), "Move tool up", Button),
            Self::Down(id) => (format!("row/{id}/move-down"), "Move tool down", Button),
            Self::Remove(id) => (format!("row/{id}/remove"), "Remove tool", Button),
            Self::Add => ("tools/add".into(), "Add tool", Button),
        }
    }

    fn controls(identity: &JumpIdentity) -> impl Iterator<Item = (usize, Self)> + '_ {
        use QuickControl::*;
        let rows = identity
            .rows
            .iter()
            .enumerate()
            .flat_map(move |(index, &(id, _))| {
                [
                    Some(Query(id)),
                    Some(Auto(id)),
                    (index > 0).then_some(Up(id)),
                    (index + 1 < identity.rows.len()).then_some(Down(id)),
                    Some(Remove(id)),
                ]
            });
        // Stock advances the property counter even for disabled arrows.
        [Some(Columns), Some(VisibleRows)]
            .into_iter()
            .chain(rows)
            .chain([Some(Add)])
            .enumerate()
            .filter_map(|(position, control)| Some((position, control?)))
    }
}

/// Stock merges two independent counters and breaks ties by the length-prefixed
/// semantic path. Leave the editor's target identities and slot decoding intact.
struct Orders {
    properties: Vec<u64>,
    reset: u64,
}

impl Orders {
    fn new(scope: Scope, slots: &slots::SlotRows) -> Option<Self> {
        let mut parents = Control::ALL
            .into_iter()
            .filter(|&role| role != Control::FreeSlot || role.allowed(scope))
            .map(|role| (role.order(), role.spec().0.to_owned()))
            .collect::<Vec<_>>();
        let selected = slots.append_property_order(scope, &mut parents)?;
        let reset = parents.last()?.0 + Control::ORDER_STRIDE;
        parents.push((reset, format!("slot/{selected}/reset-settings")));
        let prefix = format!("slot/{selected}/widget/quick_tools");
        let namespace = format!("{}:{prefix}", prefix.len());
        let properties = parents
            .into_iter()
            .map(|(order, name)| {
                if format!("{}:{name}", name.len()) < namespace {
                    order + 1
                } else {
                    order.saturating_sub(1)
                }
            })
            .collect();
        Some(Self { properties, reset })
    }

    fn at(&self, index: usize) -> u64 {
        self.properties
            .get(index)
            .copied()
            .unwrap_or_else(|| self.reset + 2 + index as u64)
    }
}

struct Target {
    name: String,
    label: &'static str,
    kind: TargetKind,
    order: u64,
    focus: FocusHandle,
}

pub(super) struct Targets {
    rows: HashMap<QuickControl, Target>,
    pub(super) reset_order: u64,
}

impl Targets {
    pub(super) fn new(
        editor: &Editor,
        identity: &JumpIdentity,
        cx: &mut Context<Editor>,
    ) -> Option<Self> {
        let fields = editor.current_quick_tools_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .filter(|p| {
                p.owner.token == fields.token
                    && p.owner
                        .quick
                        .as_ref()
                        .is_some_and(|old| old.generation == identity.generation)
            })
            .and_then(|p| p.quick.as_ref());
        let mut inputs = fields.inputs().into_iter();
        let mut rows = HashMap::new();
        for (position, role) in QuickControl::controls(identity) {
            let (path, label, kind) = role.spec();
            let focus = match role {
                QuickControl::Columns | QuickControl::VisibleRows | QuickControl::Query(_) => {
                    inputs.next()?.focus_handle(cx)
                }
                _ => previous
                    .and_then(|p| p.rows.get(&role))
                    .map(|target| target.focus.clone())
                    .unwrap_or_else(|| cx.focus_handle()),
            };
            let name = format!(
                "slot/{:?}/widget/quick_tools/{}/{path}",
                fields.token, identity.generation
            );
            rows.insert(
                role,
                Target {
                    name,
                    label,
                    kind,
                    order: orders.at(position),
                    focus,
                },
            );
        }
        Some(Self {
            rows,
            reset_order: orders.reset,
        })
    }

    pub(super) fn action_focused(&self, window: &Window) -> bool {
        self.rows.values().any(|target| {
            matches!(target.kind, TargetKind::Button | TargetKind::Checkbox)
                && target.focus.is_focused(window)
        })
    }

    pub(super) fn resolve(
        &self,
        core: &scoped_jump::ScopedJump,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<FocusHandle> {
        if frame.generation != core.generation {
            return None;
        }
        let order = frame.target_geometry(id)?.metadata.visual_order();
        self.rows
            .values()
            .find(|target| target.order == order && core.id(target.name.clone()) == *id)
            .map(|target| target.focus.clone())
    }
}

pub(in crate::gpui_frontend::dashboard_editor) struct QuickBindings<'a> {
    core: &'a scoped_jump::ScopedJump,
    targets: Option<&'a Targets>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn quick_action_focused(
        &self,
        role: QuickControl,
        window: &Window,
    ) -> bool {
        self.jump
            .properties
            .as_ref()
            .and_then(|properties| properties.quick.as_ref())
            .and_then(|targets| targets.rows.get(&role))
            .is_some_and(|target| target.focus.is_focused(window))
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn quick_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> QuickBindings<'_> {
        let bindings = self.property_target(token, "quick_tools", Property::Reset, disabled);
        QuickBindings {
            core: &self.jump.core,
            targets: bindings.and_then(|p| p.quick.as_ref()),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl QuickBindings<'_> {
    fn wrap(&self, target: &Target, element: impl IntoElement, cx: &App) -> AnyElement {
        self.core.wrap(
            element,
            target.name.clone(),
            target.label,
            target.kind,
            target.order,
            self.draft.clone(),
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn input(
        &self,
        role: QuickControl,
        input: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|t| t.rows.get(&role)) else {
            return input.into_any_element();
        };
        self.wrap(target, input, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn button(
        &self,
        role: QuickControl,
        button: Button,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|t| t.rows.get(&role)) else {
            return button.into_any_element();
        };
        let button = button
            .track_focus(&target.focus)
            .tab_stop(true)
            .min_w(px(34.))
            .min_h(px(28.));
        self.wrap(target, button, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn auto_submit(
        &self,
        id: u64,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self
            .targets
            .and_then(|t| t.rows.get(&QuickControl::Auto(id)))
        else {
            return checkbox.into_any_element();
        };
        self.wrap(
            target,
            checkbox
                .track_focus(&target.focus)
                .tab_stop(true)
                .min_h(px(26.)),
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::super::{Owner, Property};
    use super::{JumpIdentity, Orders, QuickControl as Tool};
    use crate::gpui_frontend::{JumpGeometryDraft, clipped_jump_geometry};
    use gpui_kit::{Bounds, EntityId, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn fields() -> JumpIdentity {
        JumpIdentity {
            generation: 4,
            epoch: 6,
            counts: [EntityId::from(1), EntityId::from(2)],
            rows: vec![
                (9, EntityId::from(3)),
                (4, EntityId::from(4)),
                (8, EntityId::from(5)),
            ],
        }
    }

    #[test]
    fn quick_tools_matches_stock_interleaving_and_skips_disabled_arrows() {
        let mut core = mounted();
        let (scope, slots, frame) = collapsed_pair(&core);
        let orders = Orders::new(scope, &slots).unwrap();
        let identity = fields();
        let token = scope.selected.unwrap();
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(640.)));
        for (position, role) in Tool::controls(&identity) {
            let (name, label, kind) = role.spec();
            let row = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, orders.at(position));
            draft
                .targets
                .push(clipped_jump_geometry(meta, row, viewport).unwrap());
        }
        let owner = Owner {
            token,
            widget: "quick_tools".into(),
            count: None,
            quick: Some(identity),
        };
        let (reset, label, kind, _) = owner.spec(Property::Reset);
        let meta = TargetMetadata::new(core.id(reset.clone()), label, kind, orders.reset);
        draft
            .targets
            .push(clipped_jump_geometry(meta, viewport, viewport).unwrap());
        draft.targets.reverse();
        let frame = draft.finish(
            None,
            &[],
            &core.controller.alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(core.controller.start(&frame));
        for (name, hint) in [
            ("host/presentation", "A"),
            ("layout/preferred-columns", "B"),
            ("layout/visible-rows", "C"),
            ("grid/rows", "D"),
            ("grid/columns", "E"),
            ("row/9/query", "F"),
            ("show-preview", "G"),
            ("row/9/auto-submit", "H"),
            ("snap-on-edit", "I"),
            ("row/9/move-down", "J"),
            ("show-swap", "K"),
            ("show-remove", "L"),
            ("row/9/remove", "M"),
            ("auto-place-nearest", "N"),
            ("row/4/query", "O"),
            ("compact-layout", "P"),
            ("row/4/auto-submit", "Q"),
            ("row/4/move-up", "R"),
            ("slot/add", "S"),
            ("row/4/move-down", "T"),
            ("reload", "U"),
            ("row/4/remove", "V"),
            ("save", "W"),
            ("row/8/query", "Y"),
            ("row/8/auto-submit", "ZB"),
            ("row/8/move-up", "ZD"),
            ("row/8/remove", "ZF"),
            ("tools/add", "ZI"),
            (reset.as_str(), "ZS"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint,
                "{name}"
            );
        }
        for name in ["row/9/move-up", "row/8/move-down"] {
            assert!(!frame.has_target(&core.id(name)));
        }
    }

    #[test]
    fn quick_tools_row_identity_survives_moves_but_retires_stale_owners_and_edges() {
        let core = mounted();
        let (scope, _, _) = collapsed_pair(&core);
        let fields = fields();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "quick_tools".into(),
            count: None,
            quick: Some(fields.clone()),
        };
        // Query text is deliberately absent from identity. Equal strings still own distinct inputs.
        let mut changed = fields.clone();
        changed.rows.swap(0, 1);
        let controls = |fields: &JumpIdentity| {
            Tool::controls(fields)
                .map(|(_, role)| role)
                .collect::<Vec<_>>()
        };
        assert_ne!(
            owner,
            Owner {
                quick: Some(changed.clone()),
                ..owner.clone()
            }
        );
        assert_eq!(controls(&changed)[2], Tool::Query(4));
        assert!(!controls(&changed).contains(&Tool::Up(4)));
        assert!(controls(&changed).contains(&Tool::Up(9)));
        changed.rows.remove(1);
        assert!(!controls(&changed).contains(&Tool::Query(9)));
        changed.rows.clear();
        assert_eq!(
            controls(&changed),
            vec![Tool::Columns, Tool::VisibleRows, Tool::Add]
        );
        for replacement in [
            JumpIdentity {
                generation: 5,
                ..fields.clone()
            },
            JumpIdentity {
                epoch: 7,
                ..fields.clone()
            },
            JumpIdentity {
                counts: [EntityId::from(6), EntityId::from(2)],
                ..fields.clone()
            },
            {
                let mut other = fields.clone();
                other.rows[1].1 = EntityId::from(7);
                other
            },
        ] {
            assert_ne!(
                owner,
                Owner {
                    quick: Some(replacement),
                    ..owner.clone()
                }
            );
        }
    }
}
