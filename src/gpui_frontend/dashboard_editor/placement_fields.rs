//! Retained numeric controls for one Dashboard slot's placement.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::placement::{
    GRID_DIMENSION_MAX, PlacementField as Field, propose_numeric_placement,
};

const FIELDS: [Field; 4] = [Field::Row, Field::Col, Field::RowSpan, Field::ColSpan];

trait FieldDisplay {
    fn caption(self) -> &'static str;
    fn value(self, placement: Placement) -> i32;
}

impl FieldDisplay for Field {
    fn caption(self) -> &'static str {
        match self {
            Self::Row => "Row",
            Self::Col => "Col",
            Self::RowSpan => "Row span",
            Self::ColSpan => "Col span",
        }
    }

    fn value(self, placement: Placement) -> i32 {
        match self {
            Self::Row => placement.row,
            Self::Col => placement.col,
            Self::RowSpan => i32::from(placement.row_span),
            Self::ColSpan => i32::from(placement.col_span),
        }
    }
}

pub(super) struct Fields {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 4],
    accepted: [String; 4],
    edit_bases: [Option<EditBasis>; 4],
    drags: [Rc<RefCell<Option<Drag>>>; 4],
    _events: Vec<Subscription>,
}

struct Drag {
    engine: NumberDrag,
    revision: u64,
    expected: Placement,
}

#[derive(PartialEq, Eq)]
struct EditBasis {
    revision: u64,
    grid: GridConfig,
    placement: Placement,
    snap: bool,
}

type FieldValue = (Entity<InputState>, SharedString);
pub(super) type Receipt = (Option<[FieldValue; 2]>, HashMap<SlotToken, [FieldValue; 4]>);

pub(super) struct GridFields {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 2],
    accepted: GridConfig,
    edits: [Option<(u64, GridConfig)>; 2],
    drags: [Rc<RefCell<Option<GridDrag>>>; 2],
    _events: Vec<Subscription>,
}

struct GridDrag {
    engine: NumberDrag,
    revision: u64,
    expected: GridConfig,
}

const GRID_AXES: [usize; 2] = [0, 1];
const INTEGRAL_DRAG_SPEED: f64 = 0.25;

fn dimension(grid: &GridConfig, axis: usize) -> u8 {
    if axis == 0 { grid.rows } else { grid.cols }
}

fn field_value(input: &Entity<InputState>, cx: &App) -> FieldValue {
    (input.clone(), input.read(cx).value())
}

pub(super) fn parse_dimension(text: &str) -> Option<i64> {
    let normalized: String = text.chars().filter(|ch| !ch.is_whitespace())
        .map(|ch| if ch == '−' { '-' } else { ch }).collect();
    let value = normalized.parse::<f64>().ok()?;
    // Stock DragValue converts the parsed float to the integer field type.
    // The checked field proposal applies the much smaller Dashboard bounds.
    value.is_finite().then_some(value as i64)
}

impl Editor {
    pub(super) fn current_grid_fields(&self) -> Option<&GridFields> {
        self.grid_fields
            .as_ref()
            .filter(|fields| self.mount_is_current(&fields.mount))
    }

    pub(super) fn placement_drag_active(&self) -> bool {
        self.current_grid_fields().is_some_and(|fields| {
            fields.drags.iter().any(|drag| drag.borrow().is_some())
        }) || self.placement_fields.values().any(|fields| {
            self.mount_is_current(&fields.mount)
                && fields.drags.iter().any(|drag| drag.borrow().is_some())
        })
    }

    pub(super) fn live_grid(&self) -> Option<GridConfig> {
        self.draft
            .as_ref()?
            .try_lock()
            .ok()
            .map(|draft| draft.grid().clone())
    }

    pub(super) fn focused_grid_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_grid_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn install_grid_fields(
        &mut self,
        grid: GridConfig,
        inputs: [Entity<InputState>; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events = inputs
            .iter()
            .enumerate()
            .map(|(axis, input)| {
                let issued = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, origin, event: &InputEvent, window, cx| {
                        if !view.mount_is_current(&issued)
                            || !view
                                .current_grid_fields()
                                .is_some_and(|fields| &fields.inputs[axis] == origin)
                        {
                            return;
                        }
                        match event {
                            InputEvent::Focus if origin.focus_handle(cx).is_focused(window) => {
                                let live = view.live_grid().map(|grid| (view.revision, grid));
                                if let Some(fields) = &mut view.grid_fields {
                                    fields.edits[axis] = live;
                                }
                            }
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                if view.settle_grid_field(axis, window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && origin.focus_handle(cx).is_focused(window)
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.grid_fields = Some(GridFields {
            mount,
            inputs,
            accepted: grid,
            edits: [None, None],
            drags: std::array::from_fn(|_| Default::default()),
            _events: events,
        });
    }

    pub(super) fn sync_grid_fields(
        &mut self,
        grid: &GridConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rehosting {
            return;
        }
        if self.current_grid_fields().is_none() {
            let inputs = GRID_AXES.map(|axis| {
                cx.new(|cx| {
                    InputState::new(window, cx).default_value(dimension(grid, axis).to_string())
                })
            });
            self.install_grid_fields(grid.clone(), inputs, window, cx);
        } else if let Some(fields) = &mut self.grid_fields {
            Self::update_grid_fields(fields, grid, None, window, cx);
        }
    }

    fn update_grid_fields(
        fields: &mut GridFields,
        grid: &GridConfig,
        normalize: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for axis in GRID_AXES {
            let input = &fields.inputs[axis];
            let visible = input.read(cx).value();
            let next = dimension(grid, axis).to_string();
            if visible.as_str() != next
                && (normalize == Some(axis)
                    || visible.as_str() == dimension(&fields.accepted, axis).to_string())
            {
                input.update(cx, |input, cx| input.set_value(next, window, cx));
            }
        }
        fields.accepted = grid.clone();
    }

    fn settle_grid_field(
        &mut self,
        axis: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_grid_fields() else {
            return true;
        };
        let input = &fields.inputs[axis];
        if input.read(cx).has_active_composition() {
            return false;
        }
        let text = input.read(cx).value();
        if text.as_str() == dimension(&fields.accepted, axis).to_string() {
            return true;
        }
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(expected) = self.live_grid() else {
            return false;
        };
        let current = fields.edits[axis]
            .as_ref()
            .is_some_and(|(revision, grid)| *revision == self.revision && *grid == expected);
        if !current {
            self.status = Some(
                "Dashboard grid changed before this edit. Review the value before continuing."
                    .into(),
            );
            cx.notify();
            return false;
        }
        if let Some(value) = parse_dimension(text.as_str()) {
            self.apply_grid_dimension(axis, &expected, value, window, cx);
        } else if let Some(fields) = &mut self.grid_fields {
            Self::update_grid_fields(fields, &expected, Some(axis), window, cx);
            cx.notify();
        }
        true
    }

    fn apply_grid_dimension(
        &mut self,
        axis: usize,
        expected: &GridConfig,
        value: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GridConfig {
        let value = value.clamp(1, i64::from(GRID_DIMENSION_MAX)) as u8;
        let mut proposed = expected.clone();
        if axis == 0 {
            proposed.rows = value;
        } else {
            proposed.cols = value;
        }
        let previous_revision = self.revision;
        self.edit_checked(window, cx, |draft| draft.resize_grid(expected, proposed));
        self.rebase_unchanged_numeric_edits(previous_revision);
        let live = self.live_grid().unwrap_or_else(|| expected.clone());
        if let Some(fields) = &mut self.grid_fields {
            Self::update_grid_fields(fields, &live, Some(axis), window, cx);
        }
        live
    }

    pub(super) fn grid_controls(
        &self,
        grid: &GridConfig,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .children(
                self.current_grid_fields()
                    .map(|fields| {
                        GRID_AXES.map(|axis| grid_numeric(self, fields, axis, grid, disabled, cx))
                    })
                    .into_iter()
                    .flatten(),
            )
    }

    pub(super) fn placement_fields_receipt(&self, cx: &App) -> Receipt {
        let grid = self
            .current_grid_fields()
            .map(|fields| std::array::from_fn(|axis| field_value(&fields.inputs[axis], cx)));
        let slots = self
            .placement_fields
            .iter()
            .filter(|(_, fields)| self.mount_is_current(&fields.mount))
            .map(|(token, fields)| {
                (
                    *token,
                    std::array::from_fn(|index| field_value(&fields.inputs[index], cx)),
                )
            })
            .collect();
        (grid, slots)
    }

    pub(super) fn placement_fields_pending(&self, cx: &App) -> bool {
        self.current_grid_fields().is_some_and(|fields| {
            GRID_AXES.into_iter().any(|axis| {
                fields.inputs[axis].read(cx).value().as_str()
                    != dimension(&fields.accepted, axis).to_string()
            })
        }) || self.placement_fields.values().any(|fields| {
            self.mount_is_current(&fields.mount)
                && fields
                    .inputs
                    .iter()
                    .zip(&fields.accepted)
                    .any(|(input, accepted)| input.read(cx).value().as_str() != accepted)
        })
    }

    pub(super) fn placement_fields_composing(&self, cx: &App) -> bool {
        self.current_grid_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        }) || self.placement_fields.values().any(|fields| {
            self.mount_is_current(&fields.mount)
                && fields
                    .inputs
                    .iter()
                    .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_placement_field(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(SlotToken, usize)> {
        self.placement_fields.iter().find_map(|(token, fields)| {
            if !self.mount_is_current(&fields.mount) {
                return None;
            }
            fields
                .inputs
                .iter()
                .position(|input| input.focus_handle(cx).is_focused(window))
                .map(|index| (*token, index))
        })
    }

    pub(super) fn geometry(&self, token: SlotToken) -> Option<(GridConfig, Placement)> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = draft.slots().iter().find(|slot| slot.token == token)?;
        Some((draft.grid().clone(), Placement::from(&slot.slot)))
    }

    pub(super) fn install_placement_fields(
        &mut self,
        token: SlotToken,
        placement: Placement,
        inputs: [Entity<InputState>; 4],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let issued = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, origin, event: &InputEvent, window, cx| {
                        if !view.placement_field_current(token, index, &issued, origin) {
                            return;
                        }
                        match event {
                            InputEvent::Focus if origin.focus_handle(cx).is_focused(window) => {
                                let basis = view.edit_basis(token);
                                if let Some(fields) = view.placement_fields.get_mut(&token) {
                                    fields.edit_bases[index] = basis;
                                }
                            }
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                if view.settle_placement_field(token, index, window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && origin.focus_handle(cx).is_focused(window)
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.placement_fields.insert(
            token,
            Fields {
                mount,
                inputs,
                accepted: FIELDS.map(|field| field.value(placement).to_string()),
                edit_bases: std::array::from_fn(|_| None),
                drags: std::array::from_fn(|_| Default::default()),
                _events: events,
            },
        );
    }

    pub(super) fn sync_placement_fields(
        &mut self,
        slots: &[PaintedSlot],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rehosting {
            return;
        }
        let mount = self.mount.clone();
        self.placement_fields.retain(|token, fields| {
            mount.matches(&fields.mount) && slots.iter().any(|slot| slot.token == *token)
        });
        for slot in slots {
            if let Some(fields) = self.placement_fields.get_mut(&slot.token) {
                Self::update_placement_fields(fields, slot.placement(), None, window, cx);
            } else if !self.collapsed_slots.contains(&slot.token) {
                let placement = slot.placement();
                let inputs = FIELDS.map(|field| {
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .default_value(field.value(placement).to_string())
                    })
                });
                self.install_placement_fields(slot.token, placement, inputs, window, cx);
            }
        }
    }

    fn update_placement_fields(
        fields: &mut Fields,
        placement: Placement,
        normalize: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (index, field) in FIELDS.iter().enumerate() {
            let next = field.value(placement).to_string();
            let input = &fields.inputs[index];
            let visible = input.read(cx).value();
            if visible.as_str() != next
                && (normalize == Some(index) || visible.as_str() == fields.accepted[index])
            {
                input.update(cx, |input, cx| input.set_value(next.clone(), window, cx));
            }
            fields.accepted[index] = next;
        }
    }

    fn placement_field_current(
        &self,
        token: SlotToken,
        index: usize,
        mount: &utility_mount::MountReceipt,
        input: &Entity<InputState>,
    ) -> bool {
        self.mount_is_current(mount)
            && self
                .placement_fields
                .get(&token)
                .is_some_and(|fields| fields.mount.matches(mount) && &fields.inputs[index] == input)
    }

    fn edit_basis(&self, token: SlotToken) -> Option<EditBasis> {
        let (grid, placement) = self.geometry(token)?;
        Some(EditBasis {
            revision: self.revision,
            grid,
            placement,
            snap: self.snap_on_edit,
        })
    }

    /// An admitted edit may advance the Editor revision without invalidating
    /// another field's exact geometry. Never rebase an older or changed basis.
    pub(super) fn rebase_unchanged_numeric_edits(&mut self, previous_revision: u64) {
        if previous_revision == self.revision {
            return;
        }
        let Some(draft) = self.draft.as_ref().and_then(|draft| draft.try_lock().ok()) else {
            return;
        };
        let grid = draft.grid();
        let mount = &self.mount;
        if let Some(fields) = &mut self.grid_fields
            && fields.mount.matches(mount)
        {
            for (revision, expected) in fields.edits.iter_mut().flatten() {
                if *revision == previous_revision && expected == grid {
                    *revision = self.revision;
                }
            }
        }
        for slot in draft.slots() {
            if let Some(fields) = self.placement_fields.get_mut(&slot.token)
                && fields.mount.matches(mount)
            {
                let placement = Placement::from(&slot.slot);
                for basis in fields.edit_bases.iter_mut().flatten() {
                    if basis.revision == previous_revision
                        && &basis.grid == grid
                        && basis.placement == placement
                        && basis.snap == self.snap_on_edit
                    {
                        basis.revision = self.revision;
                    }
                }
            }
        }
    }

    pub(super) fn settle_placement_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.placement_fields_composing(cx) {
            self.status = Some("Finish composing the slot placement before continuing.".into());
            cx.notify();
            return false;
        }
        if !self.placement_fields_pending(cx) {
            return true;
        }
        let Some(pending) = self.draft.as_ref().and_then(|draft| {
            draft.try_lock().ok().map(|draft| {
                let mut pending = Vec::new();
                for slot in draft.slots() {
                    if let Some(fields) = self.placement_fields.get(&slot.token)
                        && self.mount_is_current(&fields.mount)
                    {
                        pending.extend(
                            fields
                                .inputs
                                .iter()
                                .zip(&fields.accepted)
                                .enumerate()
                                .filter(|(_, (input, accepted))| {
                                    input.read(cx).value().as_str() != *accepted
                                })
                                .map(|(index, _)| (slot.token, index)),
                        );
                    }
                }
                pending
            })
        }) else {
            return false;
        };
        pending
            .into_iter()
            .all(|(token, index)| self.settle_placement_field(token, index, window, cx))
            && GRID_AXES
                .into_iter()
                .all(|axis| self.settle_grid_field(axis, window, cx))
    }

    fn settle_placement_field(
        &mut self,
        token: SlotToken,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self
            .placement_fields
            .get(&token)
            .filter(|fields| self.mount_is_current(&fields.mount))
        else {
            return false;
        };
        let input = &fields.inputs[index];
        if input.read(cx).has_active_composition() {
            return false;
        }
        let text = input.read(cx).value();
        if text.as_str() == fields.accepted[index] {
            return true;
        }
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(live) = self.edit_basis(token) else {
            return false;
        };
        let origin_current = fields.edit_bases[index].as_ref() == Some(&live);
        if !origin_current {
            self.status = Some(
                "Slot placement changed before this edit. Review the value before continuing."
                    .into(),
            );
            cx.notify();
            return false;
        }
        if let Some(value) = parse_dimension(text.as_str()) {
            self.apply_numeric_placement(
                token,
                index,
                &live.grid,
                live.placement,
                value,
                window,
                cx,
            );
        } else if let Some(fields) = self.placement_fields.get_mut(&token) {
            Self::update_placement_fields(fields, live.placement, Some(index), window, cx);
            cx.notify();
        }
        true
    }

    fn apply_numeric_placement(
        &mut self,
        token: SlotToken,
        index: usize,
        grid: &GridConfig,
        expected: Placement,
        value: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Placement {
        let proposed = propose_numeric_placement(grid, expected, FIELDS[index], value);
        let previous_revision = self.revision;
        if let Some((slot, label)) = self.slot_metadata(token)
            && Placement::from(&slot) == expected
        {
            let snap = self.snap_on_edit;
            let mut snapped = false;
            self.edit_checked(window, cx, |draft| {
                let outcome = draft.place_inline_numeric(token, &slot, &label, proposed, snap, &WidgetRegistry::with_defaults())?;
                snapped = matches!(outcome, PlacementOutcome::Snapped { .. });
                Ok(outcome.changed())
            });
            if snapped {
                self.status = Some("Slot snapped to the nearest free space after a conflict.".into());
                cx.notify();
            }
        }
        self.rebase_unchanged_numeric_edits(previous_revision);
        let current = self
            .geometry(token)
            .map_or(expected, |(_, placement)| placement);
        if let Some(fields) = self.placement_fields.get_mut(&token) {
            Self::update_placement_fields(fields, current, Some(index), window, cx);
        }
        current
    }

    pub(super) fn slot_placement_controls(
        &self,
        slot: &PaintedSlot,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self
            .placement_fields
            .get(&slot.token)
            .filter(|fields| self.mount_is_current(&fields.mount))?;
        let (grid, placement) = self.geometry(slot.token)?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children([0, 2].map(|first| {
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(numeric(
                            self, slot.token, fields, first, &grid, placement, disabled, cx,
                        ))
                        .child(numeric(
                            self,
                            slot.token,
                            fields,
                            first + 1,
                            &grid,
                            placement,
                            disabled,
                            cx,
                        ))
                }))
                .into_any_element(),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn numeric(
    editor: &Editor,
    token: SlotToken,
    fields: &Fields,
    index: usize,
    grid: &GridConfig,
    expected: Placement,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let field = FIELDS[index];
    let control = (
        cx.weak_entity(),
        fields.mount.clone(),
        fields.inputs[index].clone(),
        fields.drags[index].clone(),
    );
    let pressed = control.clone();
    let moved = control.clone();
    let released = control.clone();
    let revision = editor.revision;
    let pressed_grid = grid.clone();
    let moved_grid = grid.clone();
    let snap = editor.snap_on_edit;
    let capture = number_drag_area(
        move |event, window, app| {
            let (editor, mount, input, drag) = &pressed;
            if disabled || input.focus_handle(app).is_focused(window) {
                return;
            }
            let accepted = editor
                .update(app, |view, cx| {
                    view.placement_field_current(token, index, mount, input)
                        && view.slot_control_current(token, mount, revision, window, cx)
                        && !view.collapsed_slots.contains(&token)
                        && view.snap_on_edit == snap
                        && view.geometry(token) == Some((pressed_grid.clone(), expected))
                })
                .unwrap_or(false);
            if accepted {
                let (min, max) = field.bounds(&pressed_grid, expected);
                *drag.borrow_mut() = Some(Drag {
                    engine: NumberDrag::new(
                        event.position,
                        f64::from(field.value(expected)),
                        INTEGRAL_DRAG_SPEED,
                        Precision::Whole,
                        min as f64..=max as f64,
                    ),
                    revision,
                    expected,
                });
                window.prevent_default();
                app.stop_propagation();
            }
        },
        move |event, inside, window, app| {
            let (editor, mount, input, drag) = &moved;
            if disabled
                || !window.is_window_active()
                || event.pressed_button != Some(MouseButton::Left)
            {
                drag.borrow_mut().take();
                return;
            }
            let Some(mut active) = drag.borrow_mut().take() else {
                return;
            };
            let next = active.engine.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            );
            let accepted = editor
                .update(app, |view, cx| {
                    if !view.placement_field_current(token, index, mount, input)
                        || !view.slot_control_current(token, mount, active.revision, window, cx)
                        || view.collapsed_slots.contains(&token)
                        || view.snap_on_edit != snap
                        || view.geometry(token) != Some((moved_grid.clone(), active.expected))
                    {
                        return false;
                    }
                    if let Some(next) = next {
                        active.expected = view.apply_numeric_placement(
                            token,
                            index,
                            &moved_grid,
                            active.expected,
                            next as i64,
                            window,
                            cx,
                        );
                        active.revision = view.revision;
                    }
                    true
                })
                .unwrap_or(false);
            if accepted {
                *drag.borrow_mut() = Some(active);
            }
        },
        move |event, inside, window, app| {
            let (editor, mount, input, drag) = &released;
            let Some(active) = drag.borrow_mut().take() else {
                return;
            };
            if !disabled
                && active.engine.is_click(event.position, inside)
                && editor
                    .update(app, |view, cx| {
                        view.placement_field_current(token, index, mount, input)
                            && view.slot_control_current(token, mount, active.revision, window, cx)
                            && !view.collapsed_slots.contains(&token)
                            && view
                                .geometry(token)
                                .is_some_and(|(_, live)| live == active.expected)
                    })
                    .unwrap_or(false)
            {
                input.focus_handle(app).focus(window, app);
                input.update(app, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            app.stop_propagation();
        },
    );
    numeric_row(field.caption(), editor.jump.slot(
        numeric_input(field.caption(), &control.2, disabled, capture),
        token, SlotControl::PLACEMENT[index], cx,
    ))
}

fn grid_numeric(
    editor: &Editor,
    fields: &GridFields,
    axis: usize,
    grid: &GridConfig,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let (caption, name) = if axis == 0 {
        ("Rows", "Grid rows")
    } else {
        ("Cols", "Grid columns")
    };
    let input = fields.inputs[axis].clone();
    let current_input = input.clone();
    let mount = fields.mount.clone();
    let current = move |view: &Editor,
                        revision: u64,
                        expected: &GridConfig,
                        window: &mut Window,
                        cx: &mut Context<Editor>| {
        view.revision == revision
            && view.mount_is_current(&mount)
            && !view.busy
            && !view.unverified
            && view.current(window, cx)
            && !window.has_active_dialog(cx)
            && view
                .current_grid_fields()
                .is_some_and(|fields| fields.inputs[axis] == current_input)
            && view.live_grid().as_ref() == Some(expected)
    };
    let weak = cx.weak_entity();
    let drag = fields.drags[axis].clone();
    let press = (weak.clone(), current.clone(), drag.clone(), input.clone());
    let motion = (weak.clone(), current.clone(), drag.clone());
    let release = (weak, current, drag, input.clone());
    let revision = editor.revision;
    let grid = grid.clone();
    let capture = number_drag_area(
        move |event, window, app| {
            let (weak, current, drag, input) = &press;
            if disabled || input.focus_handle(app).is_focused(window) {
                return;
            }
            if weak
                .update(app, |view, cx| current(view, revision, &grid, window, cx))
                .unwrap_or(false)
            {
                *drag.borrow_mut() = Some(GridDrag {
                    engine: NumberDrag::new(
                        event.position,
                        f64::from(dimension(&grid, axis)),
                        INTEGRAL_DRAG_SPEED,
                        Precision::Whole,
                        1. ..=f64::from(GRID_DIMENSION_MAX),
                    ),
                    revision,
                    expected: grid.clone(),
                });
                window.prevent_default();
                app.stop_propagation();
            }
        },
        move |event, inside, window, app| {
            let (weak, current, drag) = &motion;
            let Some(mut active) = drag.borrow_mut().take() else {
                return;
            };
            if disabled
                || !window.is_window_active()
                || event.pressed_button != Some(MouseButton::Left)
            {
                return;
            }
            let next = active.engine.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            );
            let accepted = weak
                .update(app, |view, cx| {
                    if !current(view, active.revision, &active.expected, window, cx) {
                        return false;
                    }
                    if let Some(value) = next {
                        active.expected = view.apply_grid_dimension(
                            axis,
                            &active.expected,
                            value as i64,
                            window,
                            cx,
                        );
                        active.revision = view.revision;
                    }
                    true
                })
                .unwrap_or(false);
            if accepted {
                *drag.borrow_mut() = Some(active);
            }
        },
        move |event, inside, window, app| {
            let (weak, current, drag, input) = &release;
            let Some(active) = drag.borrow_mut().take() else {
                return;
            };
            if !disabled
                && active.engine.is_click(event.position, inside)
                && weak
                    .update(app, |view, cx| {
                        current(view, active.revision, &active.expected, window, cx)
                    })
                    .unwrap_or(false)
            {
                input.focus_handle(app).focus(window, app);
                input.update(app, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            app.stop_propagation();
        },
    );
    let control = if axis == 0 { Control::Rows } else { Control::Columns };
    numeric_row(caption, editor.jump.wrap(numeric_input(name, &input, disabled, capture), control, cx))
}

pub(super) fn numeric_element(
    caption: &'static str,
    name: &'static str,
    input: &Entity<InputState>,
    disabled: bool,
    capture: impl IntoElement,
) -> AnyElement {
    numeric_row(caption, numeric_input(name, input, disabled, capture))
}

fn numeric_row(caption: &'static str, input: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(Label::new(caption).id(caption).text_sm())
        .child(input)
        .into_any_element()
}

fn numeric_input(
    name: &'static str,
    input: &Entity<InputState>,
    disabled: bool,
    capture: impl IntoElement,
) -> Div {
    div()
        .relative()
        .w(px(40.))
        .flex_shrink_0()
        .child(Styled::h(
            Input::new(input)
                .small()
                .px(px(4.))
                .text_align(gpui::TextAlign::Center)
                .aria_label(name)
                .readonly(disabled),
            px(28.),
        ))
        .child(capture)
}

#[cfg(test)]
mod tests {
    use super::parse_dimension;

    #[test]
    fn dashboard_numeric_text_matches_finite_stock_syntax() {
        assert_eq!(parse_dimension(" − 1\u{2009}2 . 5 "), Some(-12));
        assert_eq!(parse_dimension("2.9"), Some(2));
        assert_eq!(parse_dimension("1.2e1"), Some(12));
        assert_eq!(parse_dimension("1e300"), Some(i64::MAX));
        assert_eq!(parse_dimension("NaN"), None);
        assert_eq!(parse_dimension("inf"), None);
        assert_eq!(parse_dimension(""), None);
    }
}
