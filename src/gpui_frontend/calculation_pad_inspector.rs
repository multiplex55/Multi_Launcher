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
    inputs: Option<[Entity<InputState>; 4]>,
    target_mode: Option<IntegerMode>,
}

#[derive(Clone, Copy)]
enum Operation {
    Toggle(u32),
    Mode(IntegerMode),
    Reinterpret,
    ShiftLeft(i128),
    ShiftRight(i128),
    RotateLeftBy(i128),
    RotateRightBy(i128),
    Mask(u32, u32),
    Extract(u32, u32),
    Not,
    Refresh,
    Prefix,
    Pad,
}

#[derive(Clone, Copy)]
enum DraftAction { Left, Right, RotateLeft, RotateRight, Mask, Extract, Annotate }

fn draft_operation(action: DraftAction, fields: &[String; 4]) -> Result<Option<Operation>, String> {
    let count = || fields[0].trim().parse::<i128>().map_err(|_| "Enter a valid shift or rotate count.".to_owned());
    let range = || -> Result<(u32, u32), String> {
        let start = fields[1].trim().parse::<u32>().map_err(|_| "Enter a valid bit range.".to_owned())?;
        let end = fields[2].trim().parse::<u32>().map_err(|_| "Enter a valid bit range.".to_owned())?;
        if start >= end || end > 128 { return Err("Enter a valid bit range.".into()); }
        Ok((start, end - start))
    };
    Ok(Some(match action {
        DraftAction::Left => Operation::ShiftLeft(count()?),
        DraftAction::Right => Operation::ShiftRight(count()?),
        DraftAction::RotateLeft => Operation::RotateLeftBy(count()?),
        DraftAction::RotateRight => Operation::RotateRightBy(count()?),
        DraftAction::Mask => { let (start, count) = range()?; Operation::Mask(start, count) }
        DraftAction::Extract => { let (start, count) = range()?; Operation::Extract(start, count) }
        DraftAction::Annotate => { range()?; return Ok(None); }
    }))
}

impl Panel {
    fn apply_draft(&mut self, action: DraftAction, fields: [String; 4]) {
        match draft_operation(action, &fields) {
            Err(error) => self.error = Some(error),
            Ok(Some(operation)) => self.operate(operation),
            Ok(None) => {
                let start = fields[1].trim().parse::<u32>().unwrap();
                let end = fields[2].trim().parse::<u32>().unwrap();
                self.error = self.model.set_annotation(start..end, fields[3].clone()).err().map(|error| format!("{error:?}"));
            }
        }
    }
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
                let result = self.model.checked_cast(mode);
                self.target_mode = result.is_err().then_some(mode);
                result
            }
            Operation::Reinterpret => {
                if let Some(mode) = self.target_mode.take() { self.model.reinterpret_bits(mode); }
                Ok(())
            }
            Operation::ShiftLeft(count) => self.model.shift_left(count),
            Operation::ShiftRight(count) => self.model.shift_right(count),
            Operation::RotateLeftBy(count) => self.model.rotate_left(count),
            Operation::RotateRightBy(count) => self.model.rotate_right(count),
            Operation::Mask(start, count) => self.model.field_mask(start, count),
            Operation::Extract(start, count) => self.model.extract_bits(start, count),
            Operation::Not => {
                self.model.bit_not();
                Ok(())
            }
            Operation::Refresh => {
                let result = self.model.refresh();
                if result.is_ok() { self.target_mode = None; }
                result
            }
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
        if self.inspector.inputs.is_none() {
            self.inspector.inputs = Some(std::array::from_fn(|index| cx.new(|cx| {
                InputState::new(window, cx).default_value(["1", "0", "1", ""][index].to_owned())
            })));
        }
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
            ("Reinterpret bits".into(), Operation::Reinterpret),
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
        if let Some(mode) = panel.target_mode {
            body = body.child(Label::new(format!("Pending target: {}. Use Reinterpret bits to apply the bit pattern.", mode.type_name())));
        }
        if let Some(inputs) = &panel.inputs {
            for (index, label) in ["Shift or rotate count", "Range start", "Range end (exclusive)", "Label"].into_iter().enumerate() {
                body = body.child(div().flex().items_center().gap_2()
                    .child(Label::new(label))
                    .child(Input::new(&inputs[index]).small().aria_label(label)));
            }
            let mut actions = div().flex().flex_wrap().gap_1();
            for (index, (label, action)) in [
                ("Shift left", DraftAction::Left), ("Shift right", DraftAction::Right),
                ("Rotate left", DraftAction::RotateLeft), ("Rotate right", DraftAction::RotateRight),
                ("Field mask", DraftAction::Mask), ("Extract bits", DraftAction::Extract),
                ("Add or update label", DraftAction::Annotate),
            ].into_iter().enumerate() {
                actions = actions.child(Button::new(("inspector-draft-action", index)).label(label).small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                        let Some(inputs) = &view.inspector.inputs else { return; };
                        let fields = std::array::from_fn(|i| inputs[i].read(cx).value().to_string());
                        view.inspector.observe(view.session.as_ref());
                        view.inspector.apply_draft(action, fields);
                        view.revoke_copy();
                        cx.notify();
                    })));
            }
            body = body.child(actions);
        }
        for annotation in panel.model.annotations() {
            let range = annotation.range.clone();
            let label = format!("[{}, {}) {}{}", range.start, range.end, annotation.label,
                if panel.model.annotation_is_valid(annotation) { "" } else { " (outside width)" });
            body = body.child(div().flex().items_center().gap_2().child(Label::new(label))
                .child(Button::new(format!("inspector-remove-label-{}-{}", range.start, range.end)).label("Remove").small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                        view.inspector.model.remove_annotation(range.clone());
                        view.revoke_copy();
                        cx.notify();
                    }))));
        }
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
    fn advanced_drafts_validate_before_changing_working_value() {
        let mut panel = Panel::default();
        let before = panel.model.value();
        let fields = |count: &str, start: &str, end: &str, label: &str|
            [count.into(), start.into(), end.into(), label.into()];
        panel.apply_draft(DraftAction::Left, fields("invalid", "0", "1", ""));
        assert_eq!(panel.model.value(), before);
        assert!(panel.error.is_some());
        panel.apply_draft(DraftAction::Mask, fields("1", "4", "2", ""));
        assert_eq!(panel.model.value(), before);
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "1", "first"));
        assert_eq!(panel.model.annotations().len(), 1);
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "1", "updated"));
        assert_eq!(panel.model.annotations().len(), 1);
        assert_eq!(panel.model.annotations()[0].label, "updated");
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "2", "overlap"));
        assert_eq!(panel.model.annotations().len(), 2);
        panel.apply_draft(DraftAction::Annotate, fields("1", "1", "129", "bad"));
        assert_eq!(panel.model.annotations().len(), 2);
        assert!(panel.error.is_some());
    }

    #[::core::prelude::v1::test]
    fn checked_cast_failure_preserves_value_until_explicit_reinterpretation() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u16(511)").unwrap();
        session.evaluation();
        let mut panel = Panel::default();
        panel.line = session.line_id(0);
        panel.observe(Some(&session));
        let before = panel.model.value();
        panel.operate(Operation::Mode(IntegerMode::unsigned(IntegerWidth::Bits8)));
        assert_eq!(panel.model.value(), before);
        assert!(panel.error.is_some());
        panel.operate(Operation::Reinterpret);
        assert_eq!(panel.model.value().bit_pattern(), 255);
        assert_eq!(panel.model.value().mode(), IntegerMode::unsigned(IntegerWidth::Bits8));
    }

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
