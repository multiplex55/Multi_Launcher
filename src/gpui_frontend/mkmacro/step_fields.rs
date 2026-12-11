use super::*;
use gpui_kit::component::menu::ContextMenuExt;
use multi_launcher::mkmacro::editor_mutation::{
    MutationError, delete_selection, duplicate_selection, move_selection,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Common {
    pub repeat: u32,
    pub delay: u64,
}

impl Common {
    pub(super) fn read(step: &MkStep) -> Self {
        Self {
            repeat: step.repeat,
            delay: step.delay_after_ms,
        }
    }

    pub(super) fn parse(repeat: &str, delay: &str) -> Result<Self, &'static str> {
        Ok(Self {
            repeat: Self::value(0, repeat)? as u32,
            delay: Self::value(1, delay)?,
        })
    }

    fn value(index: usize, text: &str) -> Result<u64, &'static str> {
        let value = text.trim().parse::<u64>().ok();
        if index == 0 {
            value
                .filter(|number| (1..=1_000_000).contains(number))
                .ok_or("Repeat must be from 1 to 1000000.")
        } else {
            value
                .filter(|number| *number <= MAX_DELAY_MS)
                .ok_or("Delay after must be from 0 to 86400000 milliseconds.")
        }
    }

    pub(super) fn apply(self, step: &mut MkStep) {
        step.repeat = self.repeat;
        step.delay_after_ms = self.delay;
    }
}

pub(super) struct Row {
    pub fields: [Entity<InputState>; 2],
    canonical: Common,
    invalid_edits: [bool; 2],
    _subscriptions: [Subscription; 2],
}

pub(super) type RowId = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowCommand {
    Duplicate,
    MoveUp,
    MoveDown,
    Delete,
    Edit,
}

fn row_key(key: &str, mods: Modifiers) -> Option<RowCommand> {
    let plain = mods == Modifiers::default();
    let alt = mods
        == Modifiers {
            alt: true,
            ..Default::default()
        };
    let control = mods
        == Modifiers {
            control: true,
            ..Default::default()
        };
    match key {
        "d" if control => Some(RowCommand::Duplicate),
        "up" if plain || alt => Some(RowCommand::MoveUp),
        "down" if plain || alt => Some(RowCommand::MoveDown),
        "delete" if plain => Some(RowCommand::Delete),
        "enter" if plain => Some(RowCommand::Edit),
        _ => None,
    }
}

#[derive(Clone)]
struct RowReceipt {
    key: RowId,
    epoch: Arc<()>,
    mount: utility_mount::MountReceipt,
}

impl RowReceipt {
    fn matches(
        &self,
        selection: Option<u64>,
        epoch: &Arc<()>,
        mount: &utility_mount::MountReceipt,
    ) -> bool {
        selection == Some(self.key.0)
            && Arc::ptr_eq(&self.epoch, epoch)
            && self.mount.matches(mount)
            && self.mount.is_current()
    }
}

pub(super) fn flat_step_rows(steps: &[MkStep]) -> bool {
    let mut ids = BTreeSet::new();
    steps
        .iter()
        .all(|step| step.id != 0 && ids.insert(step.id) && step.action.block_marker().is_none())
}

fn command_availability(command: RowCommand, steps: &[MkStep], index: usize) -> bool {
    match command {
        RowCommand::MoveUp => index != 0,
        RowCommand::MoveDown => index + 1 < steps.len(),
        RowCommand::Edit => action_draft::Kind::of(&steps[index].action).is_some(),
        RowCommand::Duplicate | RowCommand::Delete => true,
    }
}

fn mutate_row(
    steps: &mut Vec<MkStep>,
    index: usize,
    command: RowCommand,
) -> Result<Option<u64>, MutationError> {
    let step = steps[index].id;
    if !command_availability(command, steps, index) {
        return Ok(Some(step));
    }
    let selected = BTreeSet::from([step]);
    let target = match command {
        RowCommand::Duplicate => duplicate_selection(steps, &selected)?,
        RowCommand::MoveUp => move_selection(steps, &selected, false)?,
        RowCommand::MoveDown => move_selection(steps, &selected, true)?,
        RowCommand::Delete => delete_selection(steps, &selected)?,
        RowCommand::Edit => return Ok(Some(step)),
    };
    Ok(target.into_iter().next())
}

fn invalid_edit(index: usize, text: &str, canonical: Common) -> bool {
    let stored = [u64::from(canonical.repeat), canonical.delay][index];
    Common::value(index, text).is_err() && text != stored.to_string()
}

fn exact_step(
    document: &mut MkMacroDocument,
    selected: Option<u64>,
    key: RowId,
) -> Option<&mut MkStep> {
    if selected != Some(key.0) {
        return None;
    }
    document
        .macros
        .iter_mut()
        .find(|item| item.id == key.0)?
        .steps
        .iter_mut()
        .find(|step| step.id == key.1)
}

impl Manager {
    fn step_row_receipt(&self, key: RowId) -> RowReceipt {
        RowReceipt {
            key,
            epoch: self.step_table_epoch.clone(),
            mount: self.mount.clone(),
        }
    }

    fn admitted_row(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if !receipt.matches(self.selected, &self.step_table_epoch, &self.mount)
            || !self.live(&receipt.mount, window)
            || !self.authoring_unblocked()
            || window.has_active_dialog(cx)
        {
            return None;
        }
        let item = self.selected()?;
        flat_step_rows(&item.steps).then_some(())?;
        item.steps.iter().position(|step| step.id == receipt.key.1)
    }

    fn select_step_row(
        &mut self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.admitted_row(receipt, window, cx).is_some() {
            self.step_selection = Some(receipt.key);
            self.step_table_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn run_row_command(
        &mut self,
        receipt: &RowReceipt,
        command: RowCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.step_selection != Some(receipt.key) || self.preserves_numeric_text(cx) {
            return false;
        }
        let Some(index) = self.admitted_row(receipt, window, cx) else {
            return false;
        };
        let Some(item) = self.selected() else {
            return false;
        };
        if !command_availability(command, &item.steps, index) {
            return matches!(command, RowCommand::MoveUp | RowCommand::MoveDown);
        }
        if command == RowCommand::Edit {
            let Some(kind) = action_draft::Kind::of(&item.steps[index].action) else {
                return false;
            };
            self.step_selection = Some(receipt.key);
            self.prior_focus = Some(ManagerFocus::StepTable);
            self.begin_action(Some(receipt.key.1), kind, window, cx);
            return true;
        }

        let Some(item) = self.selected_mut() else {
            return false;
        };
        match mutate_row(&mut item.steps, index, command) {
            Ok(step) => {
                self.step_selection = step.map(|step| (receipt.key.0, step));
                self.step_table_epoch = Arc::new(());
                self.status = None;
                self.step_table_focus.focus(window, cx);
                self.sync_step_rows(window, cx);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
        true
    }

    pub(super) fn handle_step_table_key(
        &mut self,
        mount: &utility_mount::MountReceipt,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.is_held
            || !self.live(mount, window)
            || !self.step_table_focus.is_focused(window)
            || super::super::context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let Some(command) = row_key(&event.keystroke.key, event.keystroke.modifiers) else {
            return false;
        };
        let Some(key) = self.step_selection else {
            return false;
        };
        let receipt = self.step_row_receipt(key);
        self.run_row_command(&receipt, command, window, cx)
    }

    #[inline(never)]
    fn step_row_context_menu(
        row: Stateful<Div>,
        receipt: RowReceipt,
        index: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        row.context_menu(move |mut menu, window, app| {
            let opened = owner
                .update(app, |view, cx| {
                    if view.admitted_row(&receipt, window, cx).is_none()
                        || view.preserves_numeric_text(cx)
                    {
                        return false;
                    }
                    view.step_selection = Some(receipt.key);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !opened {
                return menu;
            }
            for (label, command, enabled) in [
                ("Duplicate", RowCommand::Duplicate, true),
                ("Move Up", RowCommand::MoveUp, index != 0),
                ("Move Down", RowCommand::MoveDown, index + 1 < count),
                ("Delete", RowCommand::Delete, true),
            ] {
                let owner = owner.clone();
                let receipt = receipt.clone();
                menu = menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(
                    move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            view.run_row_command(&receipt, command, window, cx)
                        });
                    },
                ));
            }
            menu
        })
        .into_any_element()
    }

    #[inline(never)]
    fn step_cell(
        id: &'static str,
        width: f32,
        value: String,
        receipt: &RowReceipt,
        commands: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let single_line = matches!(id, "step-action" | "step-detail");
        let tooltip = (single_line && !value.is_empty()).then(|| SharedString::from(value.clone()));
        let cell = div()
            .id(id)
            .w(px(width))
            .overflow_hidden()
            .when_some(tooltip, |cell, text| {
                cell.tooltip(move |_, cx| {
                    cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(text.clone()))
                        .into()
                })
            })
            .child(
                Label::new(value).id("value").when(single_line, |label| {
                    label.w_full().min_w_0().truncate()
                }),
            );
        if !commands {
            return cell.into_any_element();
        }
        let left = receipt.clone();
        let right = receipt.clone();
        cell.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                view.select_step_row(&left, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, _, window, cx| {
                view.select_step_row(&right, window, cx);
            }),
        )
        .into_any_element()
    }

    #[inline(never)]
    pub(super) fn step_row(
        &self,
        owner: u64,
        step: &MkStep,
        index: usize,
        action: &str,
        detail: String,
        status: &str,
        locked: bool,
        flat: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (owner, step.id);
        let receipt = self.step_row_receipt(key);
        let commands = !locked && flat && !self.preserves_numeric_text(cx);
        let number = Self::step_cell(
            "step-index",
            28.,
            (index + 1).to_string(),
            &receipt,
            commands,
            cx,
        );
        let action = Self::step_cell("step-action", 94., action.into(), &receipt, commands, cx);
        let detail = Self::step_cell("step-detail", 157., detail, &receipt, commands, cx);
        let status = Self::step_cell("step-status", 74., status.into(), &receipt, commands, cx);
        let theme = cx.theme();
        let mut row = div()
            .id(("mkmacro-step-row", step.id))
            .when(self.step_selection == Some(key), |row| {
                row.bg(theme.table_active)
            })
            .flex()
            .items_center()
            .gap_1()
            .child(number)
            .child(
                div()
                    .w(px(59.))
                    .child(self.step_enabled(key, step.enabled, locked, cx)),
            )
            .child(action)
            .child(detail);
        if let Some(fields) = self.step_rows.get(&key) {
            for (index, (title, width)) in [("Step repeat", 50.), ("Step delay after (ms)", 57.)]
                .into_iter()
                .enumerate()
            {
                let field = fields.fields[index].clone();
                let current = field.entity_id();
                let mount = self.mount.clone();
                row = row.child(
                    div()
                        .id(("mkmacro-row-number", index as u64))
                        .w(px(width))
                        .min_w(px(width))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .capture_any_mouse_down(cx.listener(
                            move |view, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left
                                    && view.live(&mount, window)
                                    && view.authoring_unblocked()
                                    && view.selected == Some(key.0)
                                    && let Some(row) = view.step_rows.get(&key)
                                    && row.fields[index].entity_id() == current
                                {
                                    row.fields[index].focus_handle(cx).focus(window, cx);
                                }
                            },
                        ))
                        .child(Input::new(&field).aria_label(title).disabled(locked)),
                );
            }
        }
        let row = row.child(status);
        if commands {
            let count = self.selected().map_or(0, |item| item.steps.len());
            Self::step_row_context_menu(row, receipt, index, count, cx)
        } else {
            row.into_any_element()
        }
    }

    pub(super) fn sync_step_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected().map(|item| {
            (
                item.id,
                item.steps
                    .iter()
                    .map(|step| (step.id, Common::read(step)))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            )
        });
        let Some((macro_id, steps)) = selected else {
            self.step_selection = None;
            self.step_rows.clear();
            return;
        };
        self.step_selection = self
            .step_selection
            .filter(|&(owner, step)| owner == macro_id && steps.contains_key(&step));
        self.step_rows
            .retain(|&(owner, step), _| owner == macro_id && steps.contains_key(&step));
        for (step_id, common) in steps {
            let key = (macro_id, step_id);
            if let Some(row) = self.step_rows.get_mut(&key) {
                if row.canonical != common {
                    row.canonical = common;
                    row.invalid_edits = [false; 2];
                    for (field, value) in row
                        .fields
                        .iter()
                        .zip([u64::from(common.repeat), common.delay])
                    {
                        field.update(cx, |field, cx| {
                            field.set_value(value.to_string(), window, cx)
                        });
                    }
                }
            } else {
                let fields = [u64::from(common.repeat), common.delay].map(|value| {
                    cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()))
                });
                self.step_rows
                    .insert(key, Self::attach_step_row(key, fields, common, cx));
            }
        }
    }

    pub(super) fn attach_step_row(
        key: RowId,
        fields: [Entity<InputState>; 2],
        canonical: Common,
        cx: &mut Context<Self>,
    ) -> Row {
        let subscriptions = std::array::from_fn(|index| {
            cx.observe(&fields[index], move |view, field, cx| {
                if !view.authoring_unblocked()
                    || view.selected != Some(key.0)
                    || !view.mount.is_current()
                    || !view
                        .step_rows
                        .get(&key)
                        .is_some_and(|row| row.fields[index].entity_id() == field.entity_id())
                {
                    return;
                }
                let input = field.read(cx).value();
                let value = match Common::value(index, input.as_str()) {
                    Ok(value) => value,
                    Err(error) => {
                        if let Some(row) = view.step_rows.get_mut(&key) {
                            row.invalid_edits[index] =
                                invalid_edit(index, input.as_str(), row.canonical);
                        }
                        view.status = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                let Some(step) = exact_step(&mut view.draft, view.selected, key) else {
                    return;
                };
                if index == 0 {
                    step.repeat = value as u32;
                } else {
                    step.delay_after_ms = value;
                }
                let updated = Common::read(step);
                if let Some(row) = view.step_rows.get_mut(&key) {
                    row.canonical = updated;
                    row.invalid_edits[index] = false;
                }
                if view.rows_valid(cx)
                    && matches!(
                        view.status.as_deref(),
                        Some(
                            "Repeat must be from 1 to 1000000."
                                | "Delay after must be from 0 to 86400000 milliseconds."
                        )
                    )
                {
                    view.status = None;
                }
                cx.notify();
            })
        });
        let invalid_edits = std::array::from_fn(|index| {
            invalid_edit(index, fields[index].read(cx).value().as_str(), canonical)
        });
        Row {
            fields,
            canonical,
            invalid_edits,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn has_pending_numeric_text(&self) -> bool {
        self.step_rows.iter().any(|(&(owner, _), row)| {
            Some(owner) == self.selected && row.invalid_edits.iter().any(|edited| *edited)
        })
    }

    pub(super) fn preserves_numeric_text(&self, cx: &App) -> bool {
        self.has_pending_numeric_text()
            || self.step_rows.iter().any(|(&(owner, _), row)| {
                Some(owner) == self.selected
                    && row.fields.iter().enumerate().any(|(index, field)| {
                        invalid_edit(index, field.read(cx).value().as_str(), row.canonical)
                    })
            })
    }

    pub(super) fn rows_valid(&self, cx: &App) -> bool {
        self.step_rows
            .iter()
            .filter(|((owner, _), _)| Some(*owner) == self.selected)
            .all(|(_, row)| {
                Common::parse(
                    row.fields[0].read(cx).value().as_str(),
                    row.fields[1].read(cx).value().as_str(),
                )
                .is_ok()
            })
    }

    pub(super) fn manager_inputs(&self) -> Vec<Entity<InputState>> {
        self.fields
            .iter()
            .chain(self.step_rows.values().flat_map(|row| row.fields.iter()))
            .cloned()
            .collect()
    }

    pub(super) fn adopt_row_inputs(
        &mut self,
        mut fields: impl Iterator<Item = Entity<InputState>>,
        cx: &mut Context<Self>,
    ) {
        for field in &mut self.fields {
            if let Some(next) = fields.next() {
                *field = next;
            }
        }
        for (&key, row) in &mut self.step_rows {
            if let (Some(repeat), Some(delay)) = (fields.next(), fields.next()) {
                *row = Self::attach_step_row(key, [repeat, delay], row.canonical, cx);
            }
        }
    }

    #[inline(never)]
    pub(super) fn step_enabled(
        &self,
        key: RowId,
        enabled: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(enabled)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.border)
            .when(enabled, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .items_center()
            .justify_center()
            .child(if enabled { "✓" } else { "" });
        Checkbox::new("mkmacro-step-enabled")
            .checked(enabled)
            .disabled(locked)
            .accessibility_label("Step enabled")
            .child(indicator)
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.live(&mount, window)
                        && view.authoring_unblocked()
                        && view.selected == Some(key.0)
                        && let Some(step) = exact_step(&mut view.draft, view.selected, key)
                    {
                        step.enabled = state == CheckboxState::Checked;
                        cx.notify();
                    }
                });
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Common, MkAction, MkDelayPayload, MkMacroDocument, MkStep, add_macro, exact_step};

    fn row(id: u64) -> MkStep {
        MkStep {
            id,
            enabled: false,
            breakpoint: true,
            repeat: 3,
            delay_after_ms: 40,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload::default()),
        }
    }

    #[test]
    fn mkmacro_single_step_commands_duplicate_move_delete_and_preserve_edge() {
        use super::{RowCommand as Command, mutate_row};
        let middle = row(53);
        let mut steps = vec![row(51), middle.clone(), row(54)];
        assert_eq!(
            mutate_row(&mut steps, 0, Command::MoveUp).unwrap(),
            Some(51)
        );
        assert_eq!(steps, [row(51), middle.clone(), row(54)]);
        let copy_id = mutate_row(&mut steps, 1, Command::Duplicate)
            .unwrap()
            .unwrap();
        let mut copy = middle.clone();
        copy.id = copy_id;
        assert_ne!(copy_id, middle.id);
        assert_eq!(steps[2], copy);
        assert_eq!(
            mutate_row(&mut steps, 2, Command::MoveUp).unwrap(),
            Some(copy_id)
        );
        assert_eq!(
            mutate_row(&mut steps, 0, Command::Delete).unwrap(),
            Some(copy_id)
        );
        assert_eq!(steps, [copy, middle, row(54)]);
        assert_eq!(
            mutate_row(&mut steps, 2, Command::Delete).unwrap(),
            Some(53)
        );
    }

    #[test]
    fn mkmacro_single_step_scope_rejects_structure_duplicate_ids_and_stale_receipts() {
        use super::{Arc, RowReceipt, flat_step_rows, utility_mount::MountOwner};
        assert!(flat_step_rows(&[row(1), row(2)]));
        assert!(!flat_step_rows(&[row(1), row(1)]));
        assert!(!flat_step_rows(&[row(0)]));
        assert!(!flat_step_rows(&[MkStep {
            action: MkAction::EndIf,
            ..row(2)
        }]));
        let owner = MountOwner::default();
        let mount = owner.attach();
        let epoch = Arc::new(());
        let receipt = RowReceipt {
            key: (4, 9),
            epoch: epoch.clone(),
            mount: mount.clone(),
        };
        assert!(receipt.matches(Some(4), &epoch, &mount));
        assert!(!receipt.matches(Some(5), &epoch, &mount));
        assert!(!receipt.matches(Some(4), &Arc::new(()), &mount));
        let rehost = owner.attach();
        assert!(!receipt.matches(Some(4), &epoch, &rehost));
    }

    #[test]
    fn mkmacro_step_table_keys_match_stock_plain_alt_and_control_commands() {
        use super::{Modifiers, RowCommand as Command, row_key};
        let plain = Modifiers::default();
        let alt = Modifiers { alt: true, ..plain };
        let control = Modifiers {
            control: true,
            ..plain
        };
        assert_eq!(row_key("up", plain), Some(Command::MoveUp));
        assert_eq!(row_key("down", alt), Some(Command::MoveDown));
        assert_eq!(row_key("delete", plain), Some(Command::Delete));
        assert_eq!(row_key("enter", plain), Some(Command::Edit));
        assert_eq!(row_key("d", control), Some(Command::Duplicate));
        assert_eq!(row_key("up", control), None);
        assert_eq!(row_key("delete", alt), None);
        assert_eq!(row_key("d", plain), None);
    }

    #[test]
    fn mkmacro_common_step_values_check_exact_bounds() {
        assert!(Common::parse("1", "0").is_ok());
        assert!(Common::parse("1000000", "86400000").is_ok());
        for (repeat, delay) in [
            ("0", "0"),
            ("1000001", "0"),
            ("1", "-1"),
            ("1", "86400001"),
            ("", "0"),
        ] {
            assert!(Common::parse(repeat, delay).is_err());
        }
    }

    #[test]
    fn mkmacro_invalid_numeric_edit_is_unsaved_text() {
        let canonical = Common {
            repeat: 1,
            delay: 0,
        };
        assert!(super::invalid_edit(0, "", canonical));
        assert!(super::invalid_edit(1, "86400001", canonical));
        assert!(!super::invalid_edit(0, "2", canonical));
        assert!(!super::invalid_edit(
            0,
            "0",
            Common {
                repeat: 0,
                delay: 0
            }
        ));
    }

    #[test]
    fn mkmacro_common_step_edit_only_changes_the_exact_selected_row() {
        let mut document = MkMacroDocument::default();
        let first = add_macro(&mut document).unwrap();
        let second = add_macro(&mut document).unwrap();
        let original = MkStep {
            id: 9,
            enabled: false,
            breakpoint: true,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload::default()),
        };
        document.macros[0].steps.push(original.clone());
        document.macros[1].steps.push(original.clone());
        assert!(exact_step(&mut document, Some(second), (first, 9)).is_none());
        assert!(exact_step(&mut document, Some(first), (first, 7)).is_none());
        let common = Common::parse("3", "40").unwrap();
        common.apply(exact_step(&mut document, Some(first), (first, 9)).unwrap());
        assert_eq!(document.macros[1].steps[0], original);
        let mut expected = original;
        expected.repeat = 3;
        expected.delay_after_ms = 40;
        assert_eq!(document.macros[0].steps[0], expected);
    }
}
