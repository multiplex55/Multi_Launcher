//! Retained Quick Tools Properties for the checked Dashboard draft.
use super::*;
use super::jump::{QuickBindings, QuickControl};
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::QuickToolsProperty as Property;
use multi_launcher::dashboard::widgets::{QuickToolEntry, QuickToolsConfig};
use std::cell::RefCell;

const COUNT_FIELDS: [CountField; 2] = [CountField::Columns, CountField::VisibleRows];

#[derive(Clone, Copy)]
enum CountField {
    Columns = 0,
    VisibleRows = 1,
}

impl CountField {
    fn value(self, config: &QuickToolsConfig) -> usize {
        match self {
            Self::Columns => config.preferred_columns,
            Self::VisibleRows => config.visible_rows,
        }
    }

    fn bounds(self) -> (usize, usize) {
        match self {
            Self::Columns => (1, 8),
            Self::VisibleRows => (1, 12),
        }
    }

    fn property(self, value: usize) -> Property {
        match self {
            Self::Columns => Property::PreferredColumns(value),
            Self::VisibleRows => Property::VisibleRows(value),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Columns => "Preferred columns",
            Self::VisibleRows => "Visible rows",
        }
    }
}

struct RowFields {
    id: u64,
    input: Entity<InputState>,
    expected: QuickToolEntry,
    _event: Subscription,
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) materialize_pending: bool,
    generation: u64,
    control_epoch: u64,
    inputs: [Entity<InputState>; 2],
    expected_counts: [usize; 2],
    drags: [Rc<RefCell<Option<NumberDrag>>>; 2],
    rows: Vec<RowFields>,
    pub(super) next_row_id: u64,
    _count_events: [Subscription; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct JumpIdentity {
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) counts: [EntityId; 2],
    pub(super) rows: Vec<(u64, EntityId)>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.editor
            .update(app, |editor, cx| {
                editor.render_quick_tools_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

pub(super) type InputReceipt = (SlotToken, Vec<(Entity<InputState>, SharedString)>, Vec<u64>);

impl Fields {
    pub(super) fn inputs(&self) -> Vec<Entity<InputState>> {
        let mut inputs = Vec::with_capacity(2 + self.rows.len());
        inputs.extend(self.inputs.iter().cloned());
        inputs.extend(self.rows.iter().map(|row| row.input.clone()));
        inputs
    }

    pub(super) fn row_ids(&self) -> Vec<u64> {
        self.rows.iter().map(|row| row.id).collect()
    }

    fn matches_config(&self, config: &QuickToolsConfig) -> bool {
        self.expected_counts == [config.preferred_columns, config.visible_rows]
            && self.rows.len() == config.queries.len()
            && self.rows.iter().zip(&config.queries).all(|(row, entry)| row.expected == *entry)
    }
}

impl Editor {
    pub(super) fn quick_tools_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<QuickToolsConfig, serde_json::Error>> {
        let (slot, _) = self.slot_metadata(token)?;
        (slot.widget == "quick_tools").then(|| {
            if slot.settings.is_null() {
                Ok(QuickToolsConfig::default())
            } else {
                serde_json::from_value(slot.settings)
            }
        })
    }

    pub(super) fn quick_tools_jump_identity(&self) -> Option<JumpIdentity> {
        let fields = self.current_quick_tools_fields()?;
        Some(JumpIdentity {
            generation: fields.generation,
            epoch: fields.control_epoch,
            counts: fields.inputs.each_ref().map(|input| input.entity_id()),
            rows: fields.rows.iter().map(|row| (row.id, row.input.entity_id())).collect(),
        })
    }

    pub(super) fn quick_tools_drag_active(&self) -> bool {
        self.current_quick_tools_fields().is_some_and(|fields| {
            fields.drags.iter().any(|drag| drag.borrow().is_some())
        })
    }

    pub(super) fn current_quick_tools_fields(&self) -> Option<&Fields> {
        self.quick_tools_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn quick_tools_focused_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_quick_tools_fields()?
            .inputs()
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn quick_tools_pending(&self, cx: &App) -> bool {
        self.current_quick_tools_fields().is_some_and(|fields| {
            self.quick_tools_config(fields.token)
                .and_then(Result::ok)
                .is_some_and(|config| {
                    fields.rows.len() != config.queries.len()
                        || COUNT_FIELDS.into_iter().any(|field| {
                        fields.inputs[field as usize].read(cx).value().as_str()
                            != field.value(&config).to_string()
                    }) || fields.rows.iter().zip(&config.queries).any(|(row, entry)| {
                        row.input.read(cx).value().as_str() != entry.query
                    })
                })
        })
    }

    pub(super) fn quick_tools_composing(&self, cx: &App) -> bool {
        self.current_quick_tools_fields().is_some_and(|fields| {
            fields.inputs.iter().any(|input| input.read(cx).has_active_composition())
                || fields.rows.iter().any(|row| row.input.read(cx).has_active_composition())
        })
    }

    pub(super) fn quick_tools_receipt(&self, cx: &App) -> Option<InputReceipt> {
        let fields = self.current_quick_tools_fields()?;
        let values = fields.inputs().into_iter().map(|input| {
            let value = input.read(cx).value();
            (input, value)
        }).collect();
        Some((fields.token, values, fields.row_ids()))
    }

    pub(super) fn sync_quick_tools_fields(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rehosting || self.busy {
            return;
        }
        if self.current_quick_tools_fields().is_some_and(|fields| {
            fields.token == token
                && self.quick_tools_config(token).and_then(Result::ok)
                    .is_some_and(|config| fields.matches_config(&config))
        }) {
            let materialize_pending = self.current_quick_tools_fields()
                .is_some_and(|fields| fields.materialize_pending);
            if materialize_pending
                && !self.unverified
                && self.current(window, cx)
                && !window.has_active_dialog(cx)
            {
                // The retained inputs may have been installed while editing was
                // blocked. Materialize the checked draft once authorization returns,
                // without replacing those inputs or their Jump identity.
                let _ = self.apply_quick_tools_property(token, Property::Materialize, cx);
                let mount = self.mount.clone();
                if self.selected == Some(token) && self.mount_is_current(&mount) {
                    if let Some(fields) = self.quick_tools_fields.as_mut()
                        .filter(|fields| fields.token == token && fields.mount.matches(&mount))
                    {
                        fields.materialize_pending = false;
                    }
                }
            }
            return;
        }
        self.quick_tools_fields = None;
        let Some(Ok(config)) = self.quick_tools_config(token) else {
            return;
        };
        let materialize_pending = self.unverified
            || !self.current(window, cx)
            || window.has_active_dialog(cx);
        if !materialize_pending {
            // A failed checked materialization is reported through the existing
            // status path. Still mount the projected fields, with no retry state,
            // so a malformed raw object cannot trigger a repaint loop.
            let _ = self.apply_quick_tools_property(token, Property::Materialize, cx);
        }
        let mut inputs = COUNT_FIELDS.map(|field| {
            cx.new(|cx| InputState::new(window, cx).default_value(field.value(&config).to_string()))
        }).to_vec();
        inputs.extend(config.queries.iter().map(|entry| {
            cx.new(|cx| InputState::new(window, cx).default_value(entry.query.clone()))
        }));
        let row_ids: Vec<u64> = (1..=config.queries.len() as u64).collect();
        let next_row_id = config.queries.len() as u64 + 1;
        if let Err(error) = self.install_quick_tools_fields(
            token, row_ids, next_row_id, inputs, config, materialize_pending, window, cx,
        ) {
            self.status = Some(error);
        }
    }

    pub(super) fn install_quick_tools_transfer(
        &mut self,
        token: SlotToken,
        row_ids: Vec<u64>,
        next_row_id: u64,
        inputs: Vec<Entity<InputState>>,
        materialize_pending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let config = self.quick_tools_config(token)
            .and_then(Result::ok)
            .ok_or_else(|| "The selected Quick Tools slot changed.".to_owned())?;
        if row_ids.len() != config.queries.len() || inputs.len() != row_ids.len() + 2 {
            return Err("The prepared Quick Tools Properties fields changed.".to_owned());
        }
        self.install_quick_tools_fields(
            token, row_ids, next_row_id, inputs, config, materialize_pending, window, cx,
        )
    }

    fn install_quick_tools_fields(
        &mut self,
        token: SlotToken,
        row_ids: Vec<u64>,
        next_row_id: u64,
        inputs: Vec<Entity<InputState>>,
        config: QuickToolsConfig,
        materialize_pending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if row_ids.len() != config.queries.len() || inputs.len() != row_ids.len() + 2 {
            return Err("The Quick Tools Properties fields changed.".to_owned());
        }
        if next_row_id <= row_ids.iter().copied().max().unwrap_or(0) {
            return Err("The Quick Tools row identity changed.".to_owned());
        }
        let mut inputs = inputs.into_iter();
        let count_inputs: [Entity<InputState>; 2] = [
            inputs.next().ok_or_else(|| "The Quick Tools layout fields changed.".to_owned())?,
            inputs.next().ok_or_else(|| "The Quick Tools layout fields changed.".to_owned())?,
        ];
        let mount = self.mount.clone();
        self.quick_tools_generation = self.quick_tools_generation.wrapping_add(1);
        let generation = self.quick_tools_generation;
        let count_events: [Subscription; 2] = COUNT_FIELDS.map(|field| {
            let event_mount = mount.clone();
            cx.subscribe_in(
                &count_inputs[field as usize],
                window,
                move |view, origin, event: &InputEvent, window, cx| {
                    if !view.current_quick_tools_fields().is_some_and(|fields| {
                        fields.token == token && fields.generation == generation && fields.mount.matches(&event_mount)
                            && fields.inputs[field as usize] == *origin
                    }) {
                        return;
                    }
                    match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { secondary: false, shift: false }
                        | InputEvent::Blur => {
                            if view.settle_quick_tools_count(field, window, cx)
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
        });
        let mut rows = Vec::with_capacity(row_ids.len());
        for (id, entry) in row_ids.into_iter().zip(config.queries.iter().cloned()) {
            let input = inputs.next().ok_or_else(|| "The prepared Quick Tools row fields changed.".to_owned())?;
            let event = Self::subscribe_quick_tools_row(token, generation, id, &input, &mount, window, cx);
            rows.push(RowFields { id, input, expected: entry, _event: event });
        }
        self.quick_tools_fields = Some(Fields {
            token,
            mount,
            materialize_pending,
            generation,
            control_epoch: 0,
            inputs: count_inputs,
            expected_counts: [config.preferred_columns, config.visible_rows],
            drags: Default::default(),
            rows,
            next_row_id,
            _count_events: count_events,
        });
        Ok(())
    }

    fn subscribe_quick_tools_row(
        token: SlotToken,
        generation: u64,
        id: u64,
        input: &Entity<InputState>,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let issued = mount.clone();
        cx.subscribe_in(input, window, move |view, origin, event: &InputEvent, window, cx| {
            if !view.quick_tools_row_current(token, generation, &issued, id, origin) {
                return;
            }
            match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { secondary: false, shift: false }
                | InputEvent::Blur => {
                    if view.settle_quick_tools_query(id, window, cx)
                        && matches!(event, InputEvent::PressEnter { .. })
                        && origin.focus_handle(cx).is_focused(window)
                    {
                        view.focus.focus(window, cx);
                    }
                }
                _ => {}
            }
        })
    }

    fn quick_tools_row_current(
        &self,
        token: SlotToken,
        generation: u64,
        mount: &utility_mount::MountReceipt,
        id: u64,
        input: &Entity<InputState>,
    ) -> bool {
        self.current_quick_tools_fields().is_some_and(|fields| {
            fields.token == token && fields.generation == generation && fields.mount.matches(mount)
                && fields.rows.iter().any(|row| row.id == id && &row.input == input)
        })
    }

    fn quick_tools_control_current(
        &self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        generation: u64,
        control_epoch: u64,
        row: Option<(u64, &Entity<InputState>)>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.selected == Some(token)
            && self.mount_is_current(mount)
            && self.current_quick_tools_fields().is_some_and(|fields| {
                fields.token == token && fields.mount.matches(mount)
                    && fields.generation == generation
                    && fields.control_epoch == control_epoch
                    && row.is_none_or(|(id, input)| fields.rows.iter().any(|row| {
                        row.id == id && &row.input == input
                    }))
            })
            && !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn settle_quick_tools_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.quick_tools_composing(cx) {
            self.status = Some("Finish composing the Quick Tools Properties field before continuing.".into());
            cx.notify();
            return false;
        }
        if !COUNT_FIELDS.into_iter().all(|field| self.settle_quick_tools_count(field, window, cx)) {
            return false;
        }
        let ids = self.current_quick_tools_fields().map(Fields::row_ids).unwrap_or_default();
        ids.into_iter().all(|id| self.settle_quick_tools_query(id, window, cx))
    }

    fn settle_quick_tools_count(
        &mut self,
        field: CountField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_quick_tools_fields() else { return true; };
        let token = fields.token;
        let generation = fields.generation;
        let control_epoch = fields.control_epoch;
        let mount = fields.mount.clone();
        let input = fields.inputs[field as usize].clone();
        if input.read(cx).has_active_composition() {
            self.status = Some("Finish composing the Quick Tools layout value before continuing.".into());
            cx.notify();
            return false;
        }
        let Some(Ok(config)) = self.quick_tools_config(token) else { return false; };
        let accepted = field.value(&config);
        let text = input.read(cx).value();
        if text.as_str() == accepted.to_string() { return true; }
        if !self.quick_tools_control_current(token, &mount, generation, control_epoch, None, window, cx) { return false; }
        let (min, max) = field.bounds();
        let normalized = text.trim().parse::<i128>()
            .map(|value| value.clamp(min as i128, max as i128) as usize)
            .unwrap_or(accepted);
        if !self.apply_quick_tools_property(token, field.property(normalized), cx) { return false; }
        if let Some(fields) = self.current_quick_tools_fields_mut(token) {
            fields.expected_counts[field as usize] = normalized;
        }
        input.update(cx, |state, cx| state.set_value(normalized.to_string(), window, cx));
        true
    }

    fn settle_quick_tools_query(
        &mut self,
        row_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_quick_tools_fields() else { return true; };
        let token = fields.token;
        let mount = fields.mount.clone();
        let generation = fields.generation;
        let control_epoch = fields.control_epoch;
        let Some((index, input, expected)) = fields.rows.iter().enumerate()
            .find(|(_, row)| row.id == row_id)
            .map(|(index, row)| (index, row.input.clone(), row.expected.clone())) else { return false; };
        if input.read(cx).has_active_composition() {
            self.status = Some("Finish composing the Quick Tools query before continuing.".into());
            cx.notify();
            return false;
        }
        let text = input.read(cx).value().to_string();
        if text == expected.query { return true; }
        if !self.quick_tools_control_current(token, &mount, generation, control_epoch, Some((row_id, &input)), window, cx) { return false; }
        if !self.apply_quick_tools_property(token, Property::ReplaceQuery { index, expected, query: text.clone() }, cx) {
            return false;
        }
        if let Some(row) = self.quick_tools_fields.as_mut().and_then(|fields| fields.rows.iter_mut().find(|row| row.id == row_id)) {
            row.expected.query = text;
        }
        true
    }

    fn apply_quick_tools_property(
        &mut self,
        token: SlotToken,
        property: Property,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(token) { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_quick_tools_property(token, &expected, property)
                .map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn apply_quick_tools_row_action(
        &mut self,
        row_id: u64,
        generation: u64,
        control_epoch: u64,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = self.current_quick_tools_fields() else { return; };
        let token = fields.token;
        let mount = fields.mount.clone();
        let Some(input) = self.current_quick_tools_fields().and_then(|fields| fields.rows.iter()
            .find(|row| row.id == row_id).map(|row| row.input.clone())) else { return; };
        if !self.quick_tools_control_current(token, &mount, generation, control_epoch, Some((row_id, &input)), window, cx)
            || !self.settle_quick_tools_fields(window, cx)
        { return; }
        let Some((index, expected)) = self.current_quick_tools_fields()
            .and_then(|fields| fields.rows.iter().position(|row| row.id == row_id)
                .map(|index| (index, fields.rows[index].expected.clone()))) else { return; };
        let property = match action {
            RowAction::MoveUp => Property::MoveUp { index, expected },
            RowAction::MoveDown => Property::MoveDown { index, expected },
            RowAction::Remove => Property::Remove { index, expected },
        };
        if !self.apply_quick_tools_property(token, property, cx) { return; }
        if let Some(fields) = self.quick_tools_fields.as_mut() {
            let retired = match action {
                RowAction::MoveUp if index > 0 && index < fields.rows.len() => {
                    fields.rows.swap(index, index - 1);
                    (index == 1).then_some(QuickControl::Up(row_id))
                }
                RowAction::MoveDown if index + 1 < fields.rows.len() => {
                    fields.rows.swap(index, index + 1);
                    (index + 2 == fields.rows.len()).then_some(QuickControl::Down(row_id))
                }
                RowAction::Remove if index < fields.rows.len() => {
                    fields.rows.remove(index);
                    Some(QuickControl::Remove(row_id))
                }
                _ => None,
            };
            fields.control_epoch = fields.control_epoch.wrapping_add(1);
            // Keep the editor's keyboard context when this exact button is
            // removed or becomes disabled at the new edge of the list.
            if retired.is_some_and(|role| self.quick_action_focused(role, window)) {
                self.focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn add_quick_tools_row(&mut self, generation: u64, control_epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.current_quick_tools_fields() else { return; };
        let token = fields.token;
        let mount = fields.mount.clone();
        if !self.quick_tools_control_current(token, &mount, generation, control_epoch, None, window, cx)
            || !self.settle_quick_tools_fields(window, cx)
        { return; }
        let Some(next_id) = self.current_quick_tools_fields().map(|fields| fields.next_row_id) else { return; };
        if !self.apply_quick_tools_property(token, Property::Add, cx) { return; }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(String::new()));
        let event = Self::subscribe_quick_tools_row(token, generation, next_id, &input, &mount, window, cx);
        if let Some(fields) = self.quick_tools_fields.as_mut() {
            fields.rows.push(RowFields {
                id: next_id,
                input,
                expected: QuickToolEntry { query: String::new(), auto_submit: false },
                _event: event,
            });
            fields.next_row_id = next_id.wrapping_add(1);
            fields.control_epoch = fields.control_epoch.wrapping_add(1);
        }
        cx.notify();
    }

    fn toggle_quick_tools_auto_submit(
        &mut self,
        row_id: u64,
        generation: u64,
        control_epoch: u64,
        auto_submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = self.current_quick_tools_fields() else { return; };
        let token = fields.token;
        let mount = fields.mount.clone();
        let Some(input) = self.current_quick_tools_fields().and_then(|fields| fields.rows.iter()
            .find(|row| row.id == row_id).map(|row| row.input.clone())) else { return; };
        if !self.quick_tools_control_current(token, &mount, generation, control_epoch, Some((row_id, &input)), window, cx)
            || !self.settle_quick_tools_fields(window, cx)
        { return; }
        let Some((index, expected)) = self.current_quick_tools_fields()
            .and_then(|fields| fields.rows.iter().position(|row| row.id == row_id)
                .map(|index| (index, fields.rows[index].expected.clone()))) else { return; };
        let updated = QuickToolEntry { auto_submit, ..expected.clone() };
        if !self.apply_quick_tools_property(token, Property::SetAutoSubmit { index, expected, auto_submit }, cx) { return; }
        if let Some(row) = self.current_quick_tools_fields_mut(token).and_then(|fields| fields.rows.get_mut(index)) {
            row.expected = updated;
        }
        if let Some(fields) = self.current_quick_tools_fields_mut(token) {
            fields.control_epoch = fields.control_epoch.wrapping_add(1);
        }
        cx.notify();
    }

    fn current_quick_tools_fields_mut(&mut self, token: SlotToken) -> Option<&mut Fields> {
        let current = self.quick_tools_fields.as_ref().is_some_and(|fields| {
            fields.token == token && self.selected == Some(token) && self.mount_is_current(&fields.mount)
        });
        current.then(|| self.quick_tools_fields.as_mut()).flatten()
    }

    fn review_quick_tools_reset(&mut self, token: SlotToken, identity: Option<(u64, u64)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified || !self.current(window, cx)
            || window.has_active_dialog(cx) || !self.settle_quick_tools_fields(window, cx)
        { return; }
        let Some(authority) = self.host_authority(cx) else { return; };
        let revision = self.revision;
        let receipt = self.quick_tools_receipt(cx);
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        if self.current_quick_tools_fields().map(|fields| (fields.generation, fields.control_epoch)) != identity { return; }
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || view.quick_tools_composing(cx)
                    || view.current_quick_tools_fields().map(|fields| (fields.generation, fields.control_epoch)) != identity
                    || view.quick_tools_receipt(cx) != receipt
                    || !view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                    || !view.review_is_current(&authority, revision, window, cx)
                    || !view.apply_quick_tools_property(token, Property::Reset, cx)
                { return false; }
                view.quick_tools_fields = None;
                view.sync_quick_tools_fields(token, window, cx);
                true
            }).unwrap_or(false)
        });
    }

    pub(super) fn render_quick_tools_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.quick_tools_config(token)?;
        let mount = self.mount.clone();
        let controls_disabled = disabled || self.rehosting || !self.mount_is_current(&mount);
        let reset_identity = self.current_quick_tools_fields().map(|fields| (fields.generation, fields.control_epoch));
        let panel = div().id("dashboard-quick-tools-properties")
            .flex().flex_col().gap_1()
            .child(Label::new("Settings"))
            .child(div().flex().items_center().gap_2()
                .child(Label::new("Widget: quick_tools"))
                .child(settings_available(cx))
                .child(self.jump_reset(token, "quick_tools", controls_disabled,
                    Button::new("dashboard-quick-tools-reset").small().label("Reset to defaults")
                    .disabled(controls_disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.selected == Some(token) && view.mount_is_current(&mount)
                            && view.current_quick_tools_fields().map(|fields| (fields.generation, fields.control_epoch)) == reset_identity
                        {
                            view.review_quick_tools_reset(token, reset_identity, window, cx);
                        }
                    })), cx)),
            );
        let config = match config {
            Ok(config) => config,
            Err(_) => return Some(panel.child(Label::new(
                "Quick Tools settings are invalid. Reset to defaults to edit this widget.",
            )).into_any_element()),
        };
        let Some(fields) = self.current_quick_tools_fields() else { return Some(panel.into_any_element()); };
        let generation = fields.generation;
        let control_epoch = fields.control_epoch;
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        let jump = self.quick_bindings(token, controls_disabled);
        let mut rows = div().flex().flex_col().gap_1();
        for (index, row) in fields.rows.iter().enumerate() {
            let row_id = row.id;
            let input = row.input.clone();
            let move_up_input = input.clone();
            let move_down_input = input.clone();
            let remove_input = input.clone();
            let move_up_mount = fields.mount.clone();
            let move_down_mount = fields.mount.clone();
            let remove_mount = fields.mount.clone();
            let checkbox_mount = fields.mount.clone();
            let checkbox_input = input.clone();
            let checked = row.expected.auto_submit;
            let weak_toggle = cx.weak_entity();
            let row_view = div().id(format!("dashboard-quick-tools-row-{row_id}"))
                .flex().items_center().flex_wrap().gap_1()
                .child(Label::new(format!("Tool {}", index + 1)).id(format!("dashboard-quick-tools-row-label-{row_id}")))
                .child(div().w(px(280.0)).min_w(px(170.0)).max_w(px(280.0)).child(
                    jump.input(QuickControl::Query(row_id), Input::new(&input).small()
                        .aria_label(format!("Tool {} query", index + 1))
                        .readonly(controls_disabled), cx),
                ))
                .child(jump.auto_submit(row_id, Checkbox::new(format!("dashboard-quick-tools-auto-submit-{row_id}"))
                    .accessibility_label(format!("Tool {} Auto submit", index + 1))
                    .checked(checked).disabled(controls_disabled)
                    .child(div().flex().items_center().gap(px(4.0))
                        .child(CheckboxIndicator::new().checked(checked).size(px(16.0)).rounded(px(3.0)).border_1()
                            .border_color(border).text_xs().child(if checked { "✓" } else { "" }))
                        .child(Label::new("Auto submit").id(format!("dashboard-quick-tools-auto-submit-label-{row_id}")).text_sm()))
                    .on_change(move |value, _, window, app| {
                        let _ = weak_toggle.update(app, |view, cx| {
                            if view.quick_tools_control_current(token, &checkbox_mount, generation, control_epoch, Some((row_id, &checkbox_input)), window, cx) {
                                view.toggle_quick_tools_auto_submit(row_id, generation, control_epoch, value == CheckboxState::Checked, window, cx);
                            }
                        });
                    }), cx))
                .child(jump.button(QuickControl::Up(row_id), Button::new(format!("dashboard-quick-tools-up-{row_id}")).small().label("↑")
                    .accessibility_label("Move tool up").tooltip("Move up").disabled(controls_disabled || index == 0)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.quick_tools_control_current(token, &move_up_mount, generation, control_epoch, Some((row_id, &move_up_input)), window, cx) {
                            view.apply_quick_tools_row_action(row_id, generation, control_epoch, RowAction::MoveUp, window, cx);
                        }
                    })), cx))
                .child(jump.button(QuickControl::Down(row_id), Button::new(format!("dashboard-quick-tools-down-{row_id}")).small().label("↓")
                    .accessibility_label("Move tool down").tooltip("Move down").disabled(controls_disabled || index + 1 == fields.rows.len())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.quick_tools_control_current(token, &move_down_mount, generation, control_epoch, Some((row_id, &move_down_input)), window, cx) {
                            view.apply_quick_tools_row_action(row_id, generation, control_epoch, RowAction::MoveDown, window, cx);
                        }
                    })), cx))
                .child(jump.button(QuickControl::Remove(row_id), Button::new(format!("dashboard-quick-tools-remove-{row_id}")).small().label("✕")
                    .accessibility_label("Remove tool").tooltip("Remove").disabled(controls_disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.quick_tools_control_current(token, &remove_mount, generation, control_epoch, Some((row_id, &remove_input)), window, cx) {
                            view.apply_quick_tools_row_action(row_id, generation, control_epoch, RowAction::Remove, window, cx);
                        }
                    })), cx));
            rows = rows.child(row_view);
        }
        let add_mount = fields.mount.clone();
        let add = Button::new("dashboard-quick-tools-add").small().label("Add tool")
            .disabled(controls_disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.quick_tools_control_current(token, &add_mount, generation, control_epoch, None, window, cx) {
                    view.add_quick_tools_row(generation, control_epoch, window, cx);
                }
            }));
        Some(panel
            .child(Label::new("Quick Tools layout").id("dashboard-quick-tools-layout-heading"))
            .child(Label::new("These settings apply inside this dashboard slot.").id("dashboard-quick-tools-layout-description").text_sm())
            .child(count_control(&jump, fields, CountField::Columns, config.preferred_columns, generation, control_epoch, controls_disabled, cx))
            .child(count_control(&jump, fields, CountField::VisibleRows, config.visible_rows, generation, control_epoch, controls_disabled, cx))
            .child(rows)
            .child(div().flex().child(jump.button(QuickControl::Add, add.w_auto(), cx)))
            .into_any_element())
    }
}

#[derive(Clone, Copy)]
enum RowAction { MoveUp, MoveDown, Remove }

fn count_control(
    jump: &QuickBindings<'_>,
    fields: &Fields,
    field: CountField,
    value: usize,
    generation: u64,
    control_epoch: u64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let editor = cx.weak_entity();
    let token = fields.token;
    let input = fields.inputs[field as usize].clone();
    let expected_input = input.clone();
    let mount = fields.mount.clone();
    let current = move |view: &Editor, window: &mut Window, cx: &mut Context<Editor>| {
        view.current_quick_tools_fields().is_some_and(|active| {
            active.token == token && active.generation == generation && active.control_epoch == control_epoch && active.mount.matches(&mount)
                && active.inputs[field as usize] == expected_input
        }) && !view.busy && !view.unverified && !view.rehosting
            && view.current(window, cx) && !window.has_active_dialog(cx)
    };
    let press = (editor.clone(), current.clone(), fields.drags[field as usize].clone(), input.clone());
    let step = (editor.clone(), current.clone(), fields.drags[field as usize].clone(), input.clone());
    let release = (editor, current, fields.drags[field as usize].clone(), input.clone());
    let (min, max) = field.bounds();
    let capture = number_drag_area(
        move |event, window, cx| {
            let (editor, current, drag, input) = &press;
            if disabled || input.focus_handle(cx).is_focused(window)
                || !editor.update(cx, |view, cx| current(view, window, cx)).unwrap_or(false)
            { return; }
            *drag.borrow_mut() = Some(NumberDrag::new(event.position, value as f64, 0.25,
                Precision::Whole, min as f64..=max as f64));
            window.prevent_default();
            cx.stop_propagation();
        },
        move |event, inside, window, cx| {
            let (editor, current, drag, input) = &step;
            if disabled || !window.is_window_active() || event.pressed_button != Some(MouseButton::Left) {
                drag.borrow_mut().take();
                return;
            }
            let next = drag.borrow_mut().as_mut().and_then(|active| active.update(
                event.position, inside, event.modifiers.shift, window.scale_factor(),
            ));
            if let Some(next) = next {
                let _ = editor.update(cx, |view, cx| {
                    if !current(view, window, cx) {
                        drag.borrow_mut().take();
                    } else if view.apply_quick_tools_property(token, field.property(next as usize), cx) {
                        input.update(cx, |state, cx| state.set_value(format!("{next:.0}"), window, cx));
                        if let Some(fields) = view.current_quick_tools_fields_mut(token) {
                            fields.expected_counts[field as usize] = next as usize;
                        }
                    }
                });
            }
        },
        move |event, inside, window, cx| {
            let (editor, current, drag, input) = &release;
            let Some(drag) = drag.borrow_mut().take() else { return; };
            if !disabled && drag.is_click(event.position, inside)
                && editor.update(cx, |view, cx| current(view, window, cx)).unwrap_or(false)
            {
                input.focus_handle(cx).focus(window, cx);
                input.update(cx, |state, cx| state.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        },
    );
    div().flex().items_center().gap_2()
        .child(Label::new(field.label()).id(format!("dashboard-quick-tools-count-caption-{}", field as usize)).text_sm())
        .child(jump.input(
            match field {
                CountField::Columns => QuickControl::Columns,
                CountField::VisibleRows => QuickControl::VisibleRows,
            },
            div().relative().w(px(42.0))
            .child(Styled::h(Input::new(&fields.inputs[field as usize])
                .aria_label(field.label()).small().px(px(5.0)).text_align(gpui::TextAlign::Center)
                .readonly(disabled), px(28.0)))
            .child(capture), cx))
        .into_any_element()
}
