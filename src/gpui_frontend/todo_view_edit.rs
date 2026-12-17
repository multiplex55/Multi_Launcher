use super::*;
use gpui_kit::base::input::MaskPattern;
use gpui_kit::base::input::ValidatedInputTransfer;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::input::NumberInput;
use multi_launcher::plugins::todo::{CheckedTodoEdit, CheckedTodoEditBasis};

const TEXT: usize = 0;
const PRIORITY: usize = 1;
const TAGS: usize = 2;
const FIELDS: usize = 3;

pub(super) const FINISH_EDIT: &str =
    "Finish or cancel the current edit before opening another todo.";

pub(super) struct TodoDraft {
    basis: CheckedTodoEditBasis,
    inputs: [Entity<InputState>; FIELDS],
    link_focus: FocusHandle,
    pub(super) revision: u64,
}

pub(super) struct PreparedTodoDraft {
    draft: TodoDraft,
    receipts: Option<[InputTransferReceipt; FIELDS]>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum EntryRequest {
    Reuse,
    Open,
    RefuseDirty,
}

pub(super) fn entry_request(current: Option<(&str, bool)>, requested: &str) -> EntryRequest {
    match current {
        Some((id, _)) if id == requested => EntryRequest::Reuse,
        Some((_, true)) => EntryRequest::RefuseDirty,
        _ => EntryRequest::Open,
    }
}

fn parse_priority(value: &str) -> Result<u8, &'static str> {
    value
        .trim()
        .parse()
        .map_err(|_| "Priority must be a whole number from 0 through 255.")
}

impl TodoDraft {
    pub(super) fn new(
        basis: CheckedTodoEditBasis,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<TodoView>,
    ) -> Self {
        let entry = basis.entry();
        let values = [
            SharedString::from(entry.text.clone()),
            SharedString::from(entry.priority.to_string()),
            SharedString::from(entry.tags.join(", ")),
        ];
        let inputs = Self::make_inputs(values, window, cx);
        Self {
            basis,
            inputs,
            link_focus: cx.focus_handle(),
            revision,
        }
    }

    fn make_inputs(
        [text, priority, tags]: [SharedString; FIELDS],
        window: &mut Window,
        cx: &mut Context<TodoView>,
    ) -> [Entity<InputState>; FIELDS] {
        // NumberInput supplies arrow stepping, while the draft validates the u8
        // value. Explicit no-mask keeps the field eligible for checked transfer.
        [
            cx.new(|cx| InputState::new(window, cx).default_value(text)),
            cx.new(|cx| {
                let mut input = InputState::new(window, cx)
                    .default_value(priority)
                    .mask_pattern(MaskPattern::None);
                input.set_step(None, window, cx);
                input
            }),
            cx.new(|cx| InputState::new(window, cx).default_value(tags)),
        ]
    }

    pub(super) fn id(&self) -> &str {
        &self.basis.entry().id
    }

    pub(super) fn basis(&self) -> &CheckedTodoEditBasis {
        &self.basis
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        let entry = self.basis.entry();
        self.inputs[TEXT].read(cx).value().as_ref() != entry.text
            || parse_priority(&self.inputs[PRIORITY].read(cx).value()) != Ok(entry.priority)
            || self.inputs[TAGS].read(cx).value().as_ref() != entry.tags.join(", ")
    }

    pub(super) fn desired(&self, cx: &App) -> Result<CheckedTodoEdit, &'static str> {
        let priority = parse_priority(&self.inputs[PRIORITY].read(cx).value())?;
        Ok(CheckedTodoEdit {
            text: self.inputs[TEXT].read(cx).value().to_string(),
            priority,
            tags: self.inputs[TAGS].read(cx).value().to_string(),
        })
    }

    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<TodoView>) -> bool {
        self.inputs.iter().any(|input| {
            input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        })
    }

    pub(super) fn focused_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn focus(
        &self,
        field: Option<usize>,
        window: &mut Window,
        cx: &mut Context<TodoView>,
    ) {
        self.inputs
            .get(field.unwrap_or(TEXT))
            .unwrap_or(&self.inputs[TEXT])
            .focus_handle(cx)
            .focus(window, cx);
    }

    pub(super) fn priority_input(&self) -> &Entity<InputState> {
        &self.inputs[PRIORITY]
    }

    pub(super) fn text_input(&self) -> &Entity<InputState> {
        &self.inputs[TEXT]
    }

    pub(super) fn link_focus(&self) -> &FocusHandle {
        &self.link_focus
    }

    pub(super) fn priority_value(&self, cx: &App) -> u8 {
        parse_priority(&self.priority_input().read(cx).value())
            .unwrap_or(self.basis.entry().priority)
    }

    pub(super) fn set_priority_value(
        &self,
        value: u8,
        window: &mut Window,
        cx: &mut Context<TodoView>,
    ) {
        self.priority_input().update(cx, |input, cx| {
            let text = input.value();
            let value = value.to_string();
            if text.as_ref() != value && input.marked_text_range(window, cx).is_none() {
                input.set_selected_range(0..text.len(), cx);
                input.replace(value, window, cx);
            }
        });
    }

    pub(super) fn step_priority(&self, step: i8, window: &mut Window, cx: &mut Context<TodoView>) {
        self.set_priority_value(
            self.priority_value(cx).saturating_add_signed(step),
            window,
            cx,
        );
    }

    pub(super) fn priority_field(&self, blocked: bool) -> NumberInput {
        NumberInput::new(self.priority_input())
            .small()
            .w(px(40.))
            .stepper(false)
            .disabled(blocked)
            .accessibility_label("Priority")
    }

    fn transfer_error(index: usize, error: TextareaTransferError) -> String {
        let field = ["Text", "Priority", "Tags"][index];
        match error {
            TextareaTransferError::CompositionActive => {
                format!("Finish the active Todo {field} composition before changing windows.")
            }
            TextareaTransferError::NonPlainTextContent => {
                format!("Todo {field} cannot transfer its editor state.")
            }
            TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
                format!("Todo {field} changed before the host transfer finished.")
            }
        }
    }

    pub(super) fn prepare_transfer(
        &self,
        window: &mut Window,
        cx: &mut Context<TodoView>,
    ) -> Result<PreparedTodoDraft, String> {
        let values = self.inputs.each_ref().map(|input| input.read(cx).value());
        let inputs = Self::make_inputs(values, window, cx);
        let prepare = |index: usize| {
            self.inputs[index]
                .read(cx)
                .preflight_transfer_to(&inputs[index].read(cx))
                .map_err(|error| Self::transfer_error(index, error))
        };
        let receipts = [prepare(TEXT)?, prepare(PRIORITY)?, prepare(TAGS)?];
        Ok(PreparedTodoDraft {
            draft: Self {
                basis: self.basis.clone(),
                inputs,
                link_focus: cx.focus_handle(),
                revision: self.revision,
            },
            receipts: Some(receipts),
        })
    }

    pub(super) fn validate_transfer(
        &self,
        prepared: &mut PreparedTodoDraft,
        cx: &App,
    ) -> Result<[ValidatedInputTransfer; FIELDS], String> {
        if self.revision != prepared.draft.revision || self.id() != prepared.draft.id() {
            return Err("The Todo draft changed while preparing the destination window.".into());
        }
        let [text, priority, tags] = prepared
            .receipts
            .take()
            .ok_or_else(|| "The Todo draft transfer was already consumed.".to_owned())?;
        let validate = |index: usize, receipt| {
            self.inputs[index]
                .read(cx)
                .validate_transfer_to(&prepared.draft.inputs[index].read(cx), receipt)
                .map_err(|error| Self::transfer_error(index, error))
        };
        Ok([
            validate(TEXT, text)?,
            validate(PRIORITY, priority)?,
            validate(TAGS, tags)?,
        ])
    }

    pub(super) fn install_transfer(
        &mut self,
        prepared: PreparedTodoDraft,
        validated: [ValidatedInputTransfer; FIELDS],
        cx: &mut Context<TodoView>,
    ) -> Result<(), String> {
        for (index, ((from, to), receipt)) in self
            .inputs
            .iter()
            .zip(&prepared.draft.inputs)
            .zip(validated)
            .enumerate()
        {
            from.update(cx, |from, cx| {
                to.update(cx, |to, cx| {
                    to.apply_prevalidated_transfer_from(from, receipt, cx)
                })
            })
            .map_err(|error| Self::transfer_error(index, error))?;
        }
        *self = prepared.draft;
        Ok(())
    }

    pub(super) fn render_fields(
        &self,
        disabled: bool,
        priority: AnyElement,
        link: AnyElement,
        save: Button,
        cancel: Button,
    ) -> AnyElement {
        div()
            .id("todo-entry-edit")
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .w_full()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(Label::new("Text:"))
                    .child(
                        Input::new(&self.inputs[TEXT])
                            .small()
                            .max_w(px(260.))
                            .flex_1()
                            .readonly(disabled)
                            .aria_label("Text"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(Label::new("Priority:"))
                    .child(priority),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(Label::new("Tags:"))
                    .child(
                        Input::new(&self.inputs[TAGS])
                            .small()
                            .max_w(px(260.))
                            .flex_1()
                            .readonly(disabled)
                            .aria_label("Tags"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(Label::new("Link note:"))
                    .child(link),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(save)
                    .child(cancel),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{EntryRequest, entry_request, parse_priority};

    #[test]
    fn todo_entry_request_reuses_same_id_and_refuses_to_displace_dirty_other_entry() {
        assert_eq!(
            entry_request(Some(("same", true)), "same"),
            EntryRequest::Reuse
        );
        assert_eq!(
            entry_request(Some(("first", true)), "second"),
            EntryRequest::RefuseDirty
        );
        assert_eq!(
            entry_request(Some(("first", false)), "second"),
            EntryRequest::Open
        );
        assert_eq!(entry_request(None, "second"), EntryRequest::Open);
    }

    #[test]
    fn todo_entry_priority_accepts_stock_bounds_and_rejects_malformed_draft() {
        assert_eq!(parse_priority("0"), Ok(0));
        assert_eq!(parse_priority(" 255 "), Ok(255));
        for invalid in ["", "-1", "256", "42.5", "High"] {
            assert!(parse_priority(invalid).is_err());
        }
    }
}
