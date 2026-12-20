//! Basic slot controls share the editor frame. A row's logical order comes
//! from the draft, while its target identity follows the token across swaps.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotControl {
    Id,
    Remove,
    Select,
    SwapSelected,
    Swap,
    Section,
    Widget,
    Row,
    Column,
    RowSpan,
    ColumnSpan,
    Overflow,
}

impl SlotControl {
    const ALL: [Self; 12] = [
        Self::Id,
        Self::Remove,
        Self::Select,
        Self::SwapSelected,
        Self::Swap,
        Self::Section,
        Self::Widget,
        Self::Row,
        Self::Column,
        Self::RowSpan,
        Self::ColumnSpan,
        Self::Overflow,
    ];
    pub const PLACEMENT: [Self; 4] = [Self::Row, Self::Column, Self::RowSpan, Self::ColumnSpan];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Button, ComboBox, Selectable, Slider, TextEntry};
        match self {
            Self::Id => ("id", "Slot identifier", TextEntry),
            Self::Remove => ("remove", "Remove slot", Button),
            Self::Select => ("select", "Select slot", Button),
            Self::SwapSelected => ("swap-with-selected", "Swap with selected", Button),
            Self::Swap => ("swap", "Swap slot", Selectable),
            Self::Section => ("section", "Slot section", Selectable),
            Self::Widget => ("widget-type", "Widget type", ComboBox),
            Self::Row => ("row", "Slot row", Slider),
            Self::Column => ("column", "Slot column", Slider),
            Self::RowSpan => ("row-span", "Slot row span", Slider),
            Self::ColumnSpan => ("column-span", "Slot column span", Slider),
            Self::Overflow => ("overflow", "Overflow policy", ComboBox),
        }
    }

    fn name(self, token: SlotToken) -> String {
        format!("slot/{token:?}/{}", self.spec().0)
    }

    fn order(self, index: usize) -> u64 {
        // Reserve Section after the header actions even though it paints first.
        (Control::FIRST_SLOT + index * Self::ALL.len() + self as usize) as u64
            * Control::ORDER_STRIDE
    }

    fn allowed(self, scope: Scope, token: SlotToken, row: &SlotRow) -> bool {
        if scope.blocked || !scope.loaded || scope.unverified {
            return false;
        }
        match self {
            Self::Id => row.label.is_some(),
            Self::Remove => scope.show_remove,
            Self::Select | Self::Section => true,
            Self::SwapSelected => scope.show_swap && scope.selected.is_some_and(|s| s != token),
            Self::Swap => scope.show_swap,
            Self::Widget | Self::Overflow => row.expanded && row.label.is_some(),
            _ => row.expanded && row.placement.is_some(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct SlotRow {
    ordinal: usize,
    index: usize,
    expanded: bool,
    label: Option<EntityId>,
    placement: Option<[EntityId; 4]>,
}

#[derive(Default)]
pub(super) struct SlotRows(HashMap<SlotToken, SlotRow>);

impl SlotRows {
    fn current(editor: &Editor) -> impl ExactSizeIterator<Item = (SlotToken, SlotRow)> + '_ {
        editor
            .painted
            .as_ref()
            .map_or(&[][..], |draft| draft.slots.as_slice())
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                let token = slot.token;
                let label = editor
                    .slot_labels
                    .get(&token)
                    .filter(|field| editor.mount_is_current(&field.mount))
                    .map(|field| field.input.entity_id());
                let placement = editor
                    .placement_fields
                    .get(&token)
                    .filter(|fields| editor.mount_is_current(&fields.mount))
                    .map(|fields| fields.inputs.each_ref().map(|input| input.entity_id()));
                (
                    token,
                    SlotRow {
                        ordinal: editor
                            .preview_ordinals
                            .get(&token)
                            .copied()
                            .unwrap_or(index + 1),
                        index,
                        expanded: !editor.collapsed_slots.contains(&token),
                        label,
                        placement,
                    },
                )
            })
    }

    // Editor and widget settings registrations advance independent stock
    // counters, including controls that are outside the current viewport.
    pub(super) fn append_property_order(
        &self,
        scope: Scope,
        order: &mut Vec<(u64, String)>,
    ) -> Option<usize> {
        let mut rows = self.0.iter().collect::<Vec<_>>();
        rows.sort_unstable_by_key(|(_, row)| row.index);
        let mut selected = None;
        for (&token, row) in rows {
            let ordinal = row.ordinal;
            if Some(token) == scope.selected {
                selected = Some(ordinal);
            }
            for control in SlotControl::ALL {
                if control.allowed(scope, token, row) {
                    order.push((
                        control.order(row.index),
                        format!("slot/{ordinal}/{}", control.spec().0),
                    ));
                }
            }
        }
        selected
    }

    pub(super) fn new(editor: &Editor) -> Self {
        Self(Self::current(editor).collect())
    }

    pub(super) fn matches(&self, editor: &Editor) -> bool {
        self.matches_rows(Self::current(editor))
    }

    fn matches_rows(&self, rows: impl ExactSizeIterator<Item = (SlotToken, SlotRow)>) -> bool {
        self.0.len() == rows.len()
            && rows
                .into_iter()
                .all(|(token, row)| self.0.get(&token) == Some(&row))
    }

    pub(super) fn selected(
        &self,
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<(SlotToken, SlotControl)> {
        if core.generation != frame.generation {
            return None;
        }
        let order = frame.target_geometry(id)?.metadata.visual_order();
        if order % Control::ORDER_STRIDE != 0 {
            return None;
        }
        let order = (order / Control::ORDER_STRIDE) as usize;
        let relative = order.checked_sub(Control::FIRST_SLOT)?;
        let control = SlotControl::ALL[relative % SlotControl::ALL.len()];
        let index = relative / SlotControl::ALL.len();
        let (&token, row) = self.0.iter().find(|(_, row)| row.index == index)?;
        (control.allowed(scope, token, row) && core.id(control.name(token)) == *id)
            .then_some((token, control))
    }
}

impl ToolbarJump {
    pub(in crate::gpui_frontend::dashboard_editor) fn slot(
        &self,
        element: impl IntoElement,
        token: SlotToken,
        control: SlotControl,
        cx: &App,
    ) -> AnyElement {
        let Some((row, draft)) =
            self.slots
                .0
                .get(&token)
                .zip(self.draft.as_ref())
                .filter(|(row, _)| {
                    self.scope
                        .is_some_and(|scope| control.allowed(scope, token, row))
                })
        else {
            return element.into_any_element();
        };
        let (_, label, kind) = control.spec();
        self.core.wrap(
            element,
            control.name(token),
            label,
            kind,
            control.order(row.index),
            Some(draft.clone()),
            cx,
        )
    }
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn slot_jump_button(
        &self,
        button: Button,
        token: SlotToken,
        control: SlotControl,
        cx: &App,
    ) -> AnyElement {
        let Some(focus) = self.slot_jump_focus(token, control, cx) else {
            return button.into_any_element();
        };
        self.jump.slot(
            button.track_focus(&focus).tab_stop(true),
            token,
            control,
            cx,
        )
    }

    pub(super) fn slot_jump_focus(
        &self,
        token: SlotToken,
        control: SlotControl,
        cx: &App,
    ) -> Option<FocusHandle> {
        if let Some(i) = SlotControl::PLACEMENT.iter().position(|c| *c == control) {
            let fields = self.placement_fields.get(&token)?;
            return self
                .mount_is_current(&fields.mount)
                .then(|| fields.inputs[i].focus_handle(cx));
        }
        let field = self
            .slot_labels
            .get(&token)
            .filter(|field| self.mount_is_current(&field.mount))?;
        if control == SlotControl::Id {
            return Some(field.input.focus_handle(cx));
        }
        field.action_handle(control).cloned()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        Scope,
        tests::{measured, mounted, ready},
    };
    use super::{SlotControl as C, SlotRow, SlotRows};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, clipped_jump_geometry, scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, point, px, size};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn fixture() -> DashboardDraft {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":2,"cols":2},"slots":[
            {"id":"same","widget":"timers","row":0,"col":0},
            {"id":"same","widget":"pinned_commands","row":1,"col":0}
        ]}"#,
        )
        .unwrap();
        DashboardDraft::load(&path).unwrap()
    }

    fn rows(draft: &DashboardDraft) -> SlotRows {
        SlotRows(
            draft
                .slots()
                .iter()
                .enumerate()
                .map(|(index, slot)| {
                    (
                        slot.token,
                        SlotRow {
                            ordinal: index + 1,
                            index,
                            expanded: true,
                            label: Some(EntityId::from(10 + index as u64)),
                            placement: Some(std::array::from_fn(|i| {
                                EntityId::from(20 + index as u64 * 4 + i as u64)
                            })),
                        },
                    )
                })
                .collect(),
        )
    }

    fn painted(core: &ScopedJump, scope: Scope, rows: &SlotRows, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = measured(core, scope, 512.).targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(height)));
        for (&token, row) in &rows.0 {
            for role in C::ALL
                .into_iter()
                .rev()
                .filter(|role| role.allowed(scope, token, row))
            {
                let order = role.order(row.index);
                let (_, label, kind) = role.spec();
                let meta = TargetMetadata::new(core.id(role.name(token)), label, kind, order);
                let bounds = Bounds::new(
                    point(
                        px(0.),
                        px((order / super::Control::ORDER_STRIDE) as f32 * 32.),
                    ),
                    size(px(40.), px(28.)),
                );
                if let Some(geometry) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(geometry);
                }
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    pub(in super::super) fn collapsed_pair(
        core: &ScopedJump,
        selected: usize,
    ) -> (Scope, SlotRows, JumpGeometryFrame) {
        let draft = fixture();
        let scope = Scope {
            selected: Some(draft.slots()[selected].token),
            ..ready()
        };
        let mut rows = rows(&draft);
        for row in rows.0.values_mut() {
            row.expanded = false;
        }
        let frame = painted(core, scope, &rows, 1376.);
        (scope, rows, frame)
    }

    pub(in super::super) fn collapsed_counts(
        core: &ScopedJump,
        selected: usize,
    ) -> (Scope, JumpGeometryFrame) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":3,"cols":3},"slots":[
                {"widget":"recent_commands","row":0,"col":0,"settings":{"count":6}},
                {"widget":"frequent_commands","row":0,"col":1,"settings":{"count":7}},
                {"widget":"clipboard_snippets","row":0,"col":2,"settings":{"clipboard_count":3,"snippet_count":4,"show_system":false}}
            ]}"#,
        ).unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let scope = Scope {
            selected: Some(draft.slots()[selected].token),
            ..ready()
        };
        let mut rows = rows(&draft);
        for row in rows.0.values_mut() {
            row.expanded = false;
        }
        (scope, painted(core, scope, &rows, 2048.))
    }

    pub(in super::super) fn selected_pair(
        core: &ScopedJump,
    ) -> (Scope, super::SlotToken, JumpGeometryFrame) {
        let draft = fixture();
        let scope = Scope {
            selected: Some(draft.slots()[0].token),
            ..ready()
        };
        (
            scope,
            draft.slots()[1].token,
            painted(core, scope, &rows(&draft), 1376.),
        )
    }

    #[test]
    fn dashboard_slot_hints_follow_stock_order_for_two_duplicate_ids() {
        let draft = fixture();
        let rows = rows(&draft);
        let mut core = mounted();
        let scope = ready();
        let frame = painted(&core, scope, &rows, 1376.);
        assert!(core.controller.start(&frame));
        let roles = [
            C::Id,
            C::Remove,
            C::Select,
            C::Swap,
            C::Section,
            C::Widget,
            C::Row,
            C::Column,
            C::RowSpan,
            C::ColumnSpan,
            C::Overflow,
        ];
        for (slot, hints) in draft.slots().iter().zip([
            ["Q", "R", "S", "T", "U", "V", "W", "X", "Y", "ZA", "ZB"],
            [
                "ZC", "ZD", "ZE", "ZF", "ZG", "ZH", "ZI", "ZJ", "ZK", "ZL", "ZM",
            ],
        ]) {
            for (control, hint) in roles.into_iter().zip(hints) {
                let id = core.id(control.name(slot.token));
                assert_eq!(core.controller.hint_for(&id).unwrap().as_str(), hint);
                assert_eq!(
                    rows.selected(&core, scope, &frame, &id),
                    Some((slot.token, control))
                );
            }
        }
    }

    #[test]
    fn dashboard_slot_hints_follow_selection_disclosure_visibility_and_clipping() {
        let draft = fixture();
        let mut rows = rows(&draft);
        let core = mounted();
        let first = draft.slots()[0].token;
        let second = draft.slots()[1].token;
        let scope = Scope {
            selected: Some(first),
            swap: Some(second),
            ..ready()
        };
        rows.0.get_mut(&first).unwrap().expanded = false;
        let frame = painted(&core, scope, &rows, 1376.);
        assert!(!frame.has_target(&core.id(C::SwapSelected.name(first))));
        assert!(frame.has_target(&core.id(C::SwapSelected.name(second))));
        for role in [
            C::Widget,
            C::Row,
            C::Column,
            C::RowSpan,
            C::ColumnSpan,
            C::Overflow,
        ] {
            assert!(!frame.has_target(&core.id(role.name(first))));
            assert!(frame.has_target(&core.id(role.name(second))));
        }
        assert!(frame.has_target(&core.id(C::Section.name(first))));
        let hidden = Scope {
            show_remove: false,
            show_swap: false,
            ..scope
        };
        let clipped = painted(
            &core,
            hidden,
            &rows,
            (C::Widget.order(1) / super::Control::ORDER_STRIDE) as f32 * 32. + 1.,
        );
        for role in [C::Swap, C::SwapSelected, C::Remove, C::Widget, C::Overflow] {
            assert!(!clipped.has_target(&core.id(role.name(second))));
        }
        assert!(clipped.has_target(&core.id(C::Select.name(second))));
        assert!(!hidden.accepts(Some(scope)));
        assert!(
            !Scope {
                swap: None,
                ..scope
            }
            .accepts(Some(scope))
        );
    }

    #[test]
    fn dashboard_slot_hints_reject_removal_reorder_replaced_input_and_host() {
        let mut draft = fixture();
        let core = mounted();
        let scope = ready();
        let original = rows(&draft);
        let frame = painted(&core, scope, &original, 1376.);
        let first = draft.slots()[0].token;
        let second = draft.slots()[1].token;
        let id = core.id(C::Remove.name(first));
        assert!(original.selected(&mounted(), scope, &frame, &id).is_none());
        let mut replaced = rows(&draft);
        replaced.0.get_mut(&first).unwrap().label = Some(EntityId::from(99));
        assert!(!original.matches_rows(replaced.0.into_iter()));
        draft.swap(first, second).unwrap();
        let reordered = rows(&draft);
        assert!(reordered.selected(&core, scope, &frame, &id).is_none());
        assert!(!original.matches_rows(reordered.0.into_iter()));
        draft.remove(first).unwrap();
        let remaining = rows(&draft);
        assert!(remaining.selected(&core, scope, &frame, &id).is_none());
        assert!(!original.matches_rows(remaining.0.into_iter()));
    }
}
