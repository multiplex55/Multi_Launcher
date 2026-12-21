//! Integer inspection retains local edits until an explicit refresh or insertion.
use super::*;
use multi_launcher::calculation_pad::{IntegerMode, IntegerWidth, ProgrammerInspector};
use multi_launcher::common::numeric_base::NumericBase;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    model: ProgrammerInspector,
    line: Option<LineId>,
    epoch: u64,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Operation {
    Toggle(u32),
    Mode(IntegerMode),
    Not,
    Left,
    Right,
    RotateLeft,
    RotateRight,
    Refresh,
    Prefix,
    Pad,
}

impl Panel {
    fn observe(&mut self, session: Option<&CalculationPadSession>) {
        let candidate = self.line.and_then(|line| session?.inspector_source(line));
        self.model.observe(candidate);
    }

    fn source_current(&self, session: Option<&CalculationPadSession>) -> bool {
        self.model.adopted().is_some_and(|source| {
            self.line == Some(source.line_id)
                && session
                    .and_then(|session| session.inspector_source(source.line_id))
                    .as_ref()
                    == Some(source)
        })
    }

    fn operate(&mut self, operation: Operation) {
        let result = match operation {
            Operation::Toggle(bit) => self.model.toggle_bit(bit),
            Operation::Mode(mode) => {
                self.model.reinterpret_bits(mode);
                Ok(())
            }
            Operation::Not => {
                self.model.bit_not();
                Ok(())
            }
            Operation::Left => self.model.shift_left(1),
            Operation::Right => self.model.shift_right(1),
            Operation::RotateLeft => self.model.rotate_left(1),
            Operation::RotateRight => self.model.rotate_right(1),
            Operation::Refresh => self.model.refresh(),
            Operation::Prefix | Operation::Pad => {
                let mut options = self.model.format_options();
                if matches!(operation, Operation::Prefix) {
                    options.prefix = !options.prefix;
                } else {
                    options.pad_to_width = !options.pad_to_width;
                }
                self.model.set_format_options(options)
            }
        };
        self.error = result.err().map(|error| format!("{error:?}"));
    }
}

impl CalculationPadView {
    pub(super) fn open_inspector(
        &mut self,
        line: Option<LineId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.parent_actions_available(window, cx) {
            return;
        }
        if let Some(line) = line
            && self
                .session
                .as_ref()
                .and_then(|session| session.inspector_source(line))
                .is_none()
        {
            return;
        }
        self.inspector.line = line;
        self.inspector.observe(self.session.as_ref());
        self.inspector.open = true;
        self.inspector.epoch = self.inspector.epoch.wrapping_add(1);
        self.inspector.error = None;
        self.revoke_copy();
        cx.notify();
    }

    pub(super) fn inspector_text(&self, basis: EvaluationBasis) -> Option<String> {
        if !self.inspector.open || self.session.as_ref()?.evaluation_basis() != Some(basis) {
            return None;
        }
        if self.inspector.model.adopted().is_some()
            && !self.inspector.source_current(self.session.as_ref())
        {
            return None;
        }
        Some(self.inspector.model.canonical_expression())
    }

    fn inspector_insert(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if epoch != self.inspector.epoch
            || !self.parent_actions_available(window, cx)
            || !self.inspector.source_current(self.session.as_ref())
        {
            return;
        }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        if self.host.window_id() != window.window_handle().window_id()
            || checked_native_window(window).ok().flatten() != self.native
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(caret) = self.confirmed_source_caret(cx) else {
            self.inspector.error = Some("Select an insertion point in the source editor.".into());
            cx.notify();
            return;
        };
        let Ok(request) = self.inspector.model.insert_request(caret.selection.clone()) else {
            return;
        };
        let insertion_end = request.target().start + request.expression().len();
        match self
            .session
            .as_mut()
            .unwrap()
            .apply_inspector_insert(request)
        {
            Ok(true) => {
                self.revoke_copy();
                self.completion_suppressed_revision = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document_incarnation().zip(session.revision()));
                self.completion_receipt = None;
                self.last_source_result_reveal = None;
                self.result_menu = None;
                self.result_context = None;
                self.source_caret = SourceCaretState::default();
                self.set_editor_from_session(window, cx);
                self.set_source_selection(insertion_end..insertion_end, cx);
                self.editor.focus_handle(cx).focus(window, cx);
                self.editor.update(cx, |editor, cx| {
                    editor.reveal_range_centered(insertion_end..insertion_end, cx)
                });
                self.inspector.error = None;
            }
            Ok(false) => {}
            Err(error) => self.inspector.error = Some(format!("{error:?}")),
        }
        cx.notify();
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = &self.inspector;
        let epoch = panel.epoch;
        let value = panel.model.value();
        let mut body = div()
            .id("pad-inspector")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Programmer Inspector"))
            .child(Label::new(format!(
                "{} · {} bits · {} set",
                value.mode().type_name(),
                value.mode().width().bits(),
                panel.model.popcount()
            )));
        for base in [
            NumericBase::Binary,
            NumericBase::Octal,
            NumericBase::Decimal,
            NumericBase::Hexadecimal,
        ] {
            body = body.child(Label::new(panel.model.format(base)));
        }
        let mut operations = vec![
            ("NOT".to_owned(), Operation::Not),
            ("Shift left".into(), Operation::Left),
            ("Shift right".into(), Operation::Right),
            ("Rotate left".into(), Operation::RotateLeft),
            ("Rotate right".into(), Operation::RotateRight),
            ("Prefix".into(), Operation::Prefix),
            ("Pad".into(), Operation::Pad),
        ];
        if panel.model.candidate().is_some() {
            operations.push(("Refresh source".into(), Operation::Refresh));
        }
        for width in [
            IntegerWidth::Bits8,
            IntegerWidth::Bits16,
            IntegerWidth::Bits32,
            IntegerWidth::Bits64,
            IntegerWidth::Bits128,
        ] {
            for mode in [IntegerMode::unsigned(width), IntegerMode::signed(width)] {
                operations.push((mode.type_name().into(), Operation::Mode(mode)));
            }
        }
        for bit in 0..value.mode().width().bits() {
            operations.push((
                format!(
                    "{bit}:{}",
                    if panel.model.bit(bit) == Ok(true) {
                        1
                    } else {
                        0
                    }
                ),
                Operation::Toggle(bit),
            ));
        }
        let mut controls = div().flex().flex_wrap().gap_1();
        for (index, (label, operation)) in operations.into_iter().enumerate() {
            controls = controls.child(
                Button::new(("inspector-operation", index))
                    .label(label)
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch
                            || !view.parent_actions_available(window, cx)
                        {
                            return;
                        }
                        view.inspector.observe(view.session.as_ref());
                        view.inspector.operate(operation);
                        view.revoke_copy();
                        cx.notify();
                    })),
            );
        }
        body = body.child(controls);
        if let Some(error) = &panel.error {
            body = body.child(Label::new(error.clone()));
        }
        if let Some(basis) = self
            .session
            .as_ref()
            .and_then(|session| session.evaluation_basis())
        {
            body = body.child(
                Button::new("inspector-copy")
                    .label("Copy expression")
                    .disabled(self.inspector_text(basis).is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch == epoch
                            && view.parent_actions_available(window, cx)
                        {
                            view.copy(CopyTarget::Inspector, basis, window, cx);
                        }
                    })),
            );
        }
        body.child(
            Button::new("inspector-insert")
                .label("Insert at source selection")
                .disabled(!panel.source_current(self.session.as_ref()))
                .on_click(
                    cx.listener(move |view, _, window, cx| {
                        view.inspector_insert(epoch, window, cx)
                    }),
                ),
        )
        .child(
            Button::new("inspector-close")
                .label("Close")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                        view.inspector.open = false;
                        view.inspector.epoch = epoch.wrapping_add(1);
                        view.revoke_copy();
                        cx.notify();
                    }
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn inspector_keeps_local_bits_until_explicit_refresh() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            directory.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u8(3)\nu8(7)").unwrap();
        session.evaluation();
        let lines = session.line_ids().unwrap().to_vec();
        let mut panel = Panel::default();
        panel.line = Some(lines[0]);
        panel.observe(Some(&session));
        assert!(panel.source_current(Some(&session)));
        panel.operate(Operation::Toggle(0));
        let edited = panel.model.value();
        panel.line = Some(lines[1]);
        panel.observe(Some(&session));
        assert_eq!(panel.model.value(), edited);
        assert!(!panel.source_current(Some(&session)));
        panel.operate(Operation::Refresh);
        assert_eq!(panel.model.value().bit_pattern(), 7);
        assert!(panel.source_current(Some(&session)));
        session.replace_source("u8(9)").unwrap();
        assert!(!panel.source_current(Some(&session)));
    }

    #[::core::prelude::v1::test]
    fn inspector_insertion_targets_selection_and_undoes_as_one_edit() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            directory.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("i8(-1)\nα").unwrap();
        session.evaluation();
        let mut panel = Panel::default();
        panel.line = session.line_id(0);
        panel.observe(Some(&session));
        panel.operate(Operation::Toggle(0));
        assert!(panel.source_current(Some(&session)));
        let request = panel.model.insert_request(0..6).unwrap();
        let end = request.target().start + request.expression().len();
        assert_eq!(end, 6);
        assert!(session.apply_inspector_insert(request).unwrap());
        assert_eq!(session.source(), Some("i8(-2)\nα"));
        assert!(!panel.source_current(Some(&session)));
        assert!(session.undo());
        assert_eq!(session.source(), Some("i8(-1)\nα"));
    }
}
