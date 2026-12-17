//! Output Watches presentation and local pin-entry state for the Calculation Pad.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};
use multi_launcher::calculation_pad::{
    CalculationValue, OutputWatchEditError, OutputWatchId, OutputWatchMove, OutputWatchSnapshot,
};

#[derive(Clone)]
pub(super) struct Receipt {
    host: HostAuthorityReceipt,
    pad_focus: FocusHandle,
    presentation_epoch: u64,
    document_revision: u64,
}

impl Receipt {
    pub(super) fn new(
        host: HostAuthorityReceipt,
        pad_focus: FocusHandle,
        presentation_epoch: u64,
        document_revision: u64,
    ) -> Self {
        Self {
            host,
            pad_focus,
            presentation_epoch,
            document_revision,
        }
    }
}

pub(super) struct OutputWatches {
    visible: bool,
    visibility_revision: Rc<Cell<u64>>,
    document_incarnation: Option<calculation_pad::DocumentIncarnation>,
    name: Entity<InputState>,
    status: Rc<RefCell<Option<String>>>,
    copy_feedback: Rc<RefCell<Option<CopyFeedback>>>,
}

#[derive(Clone)]
struct CopyFeedback {
    message: String,
    is_error: bool,
}

#[derive(Clone)]
struct InteractionReceipt {
    pad: Receipt,
    visible_when_painted: bool,
    visibility_revision: Rc<Cell<u64>>,
    expected_visibility_revision: u64,
}

impl InteractionReceipt {
    fn capture(watches: &OutputWatches, pad: Receipt) -> Self {
        Self {
            pad,
            visible_when_painted: watches.visible,
            visibility_revision: Rc::clone(&watches.visibility_revision),
            expected_visibility_revision: watches.visibility_revision.get(),
        }
    }
}

#[derive(Clone)]
enum Edit {
    Pin(String),
    Remove(OutputWatchId),
    Move(OutputWatchId, OutputWatchMove),
}

pub(super) struct PreparedNameInput {
    input: Entity<InputState>,
    receipt: Option<InputTransferReceipt>,
}

impl OutputWatches {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CalculationPadView>) -> Self {
        Self {
            visible: false,
            visibility_revision: Rc::new(Cell::new(0)),
            document_incarnation: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Name")),
            status: Rc::new(RefCell::new(None)),
            copy_feedback: Rc::new(RefCell::new(None)),
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.visible
    }

    pub(super) fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            self.visibility_revision
                .set(self.visibility_revision.get().wrapping_add(1));
        }
    }

    /// Reset transient disclosure and entry state only when the active document
    /// incarnation changes. Rehosting retains this identity and the Name draft.
    pub(super) fn reset_for_document(
        &mut self,
        incarnation: Option<calculation_pad::DocumentIncarnation>,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) {
        if self.document_incarnation == incarnation {
            return;
        }
        self.document_incarnation = incarnation;
        self.set_visible(false);
        self.name
            .update(cx, |name, cx| name.set_value("", window, cx));
        *self.status.borrow_mut() = None;
        *self.copy_feedback.borrow_mut() = None;
    }

    pub(super) fn clear_copy_feedback(&self) {
        *self.copy_feedback.borrow_mut() = None;
    }

    pub(super) fn set_copy_feedback(&self, message: impl Into<String>, is_error: bool) {
        *self.copy_feedback.borrow_mut() = Some(CopyFeedback {
            message: message.into(),
            is_error,
        });
    }

    /// Rebuild the window-bound Name input for a Pad host transition.
    pub(super) fn prepare_name_input(
        &self,
        target_window: &mut Window,
        transfer_state: bool,
        cx: &mut Context<CalculationPadView>,
    ) -> Result<PreparedNameInput, String> {
        let input = cx.new(|cx| {
            InputState::new(target_window, cx)
                .default_value(self.name.read(cx).value().to_string())
                .placeholder("Name")
        });
        let receipt = if transfer_state {
            Some(
                self.name
                    .read(cx)
                    .preflight_transfer_to(&input.read(cx))
                    .map_err(super::transfer_error_feedback)?,
            )
        } else {
            None
        };
        Ok(PreparedNameInput { input, receipt })
    }

    /// Validate the Name input pair before any Pad editors transfer native history.
    pub(super) fn validate_name_input_transfer(
        &self,
        prepared: &mut PreparedNameInput,
        transfer_state: bool,
        cx: &App,
    ) -> Result<Option<ValidatedInputTransfer>, String> {
        match (transfer_state, prepared.receipt.take()) {
            (true, Some(receipt)) => self
                .name
                .read(cx)
                .validate_transfer_to(&prepared.input.read(cx), receipt)
                .map(Some)
                .map_err(super::transfer_error_feedback),
            (false, None) => Ok(None),
            _ => Err("Calculation Pad destination contains mismatched Output Watch input transfer state.".into()),
        }
    }

    /// Apply a previously validated Name input transfer as part of the host switch.
    pub(super) fn apply_name_input_transfer(
        &self,
        prepared: &PreparedNameInput,
        transfer: ValidatedInputTransfer,
        cx: &mut App,
    ) -> Result<(), String> {
        let source = self.name.clone();
        let destination = prepared.input.clone();
        source
            .update(cx, |source, cx| {
                destination.update(cx, |destination, cx| {
                    destination.apply_prevalidated_transfer_from(source, transfer, cx)
                })
            })
            .map_err(super::transfer_error_feedback)
    }

    pub(super) fn install_name_input(&mut self, prepared: PreparedNameInput) {
        self.name = prepared.input;
    }

    pub(super) fn render(
        &mut self,
        snapshot: OutputWatchSnapshot<'_>,
        display: multi_launcher::settings::CalculationPadDisplayPreferences,
        format_revision: u64,
        enabled: bool,
        formatted_copy_enabled: bool,
        receipt: Receipt,
        _window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) -> AnyElement {
        let receipt = InteractionReceipt::capture(self, receipt);
        let stale = snapshot
            .displayed_basis
            .is_some_and(|displayed| Some(displayed) != snapshot.current_basis);
        let mut panel = div()
            .id("calculation-pad-output-watches")
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .min_w(px(152.0))
            .max_w_full()
            .self_start()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(4.0))
            .child(Label::new("Output watches"));

        if stale {
            panel = panel.child(
                Label::new("Outdated results")
                    .text_size(px(12.0))
                    .text_color(cx.theme().warning),
            );
        }

        let pin_entry = self.name.clone();
        let pin_status = self.status.clone();
        let pin_receipt = receipt.clone();
        let pin_enabled = enabled;
        let pin = Button::new("calculation-pad-output-watch-pin")
            .small()
            .label("Pin")
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !pin_enabled {
                    return;
                }
                let value = pin_entry.read(cx).value().to_string();
                if !focus_pad_and_is_current(view, &pin_receipt, window, cx) {
                    return;
                }
                let result = apply_edit(view, Edit::Pin(value));
                if finish_edit(&pin_status, result) {
                    pin_entry.update(cx, |entry, cx| entry.set_value("", window, cx));
                }
                cx.notify();
            }));
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Input::new(&self.name)
                        .small()
                        .w(px(100.0))
                        .aria_label("Output watch name")
                        .disabled(!enabled),
                )
                .child(pin),
        );

        if let Some(status) = self.status.borrow().as_ref() {
            panel = panel.child(
                Label::new(status.clone())
                    .text_size(px(12.0))
                    .text_color(cx.theme().warning),
            );
        }

        if !snapshot.rows.is_empty() {
            let mut rows = div()
                .flex()
                .flex_col()
                .gap_2()
                .mt(px(4.0))
                .max_h(px(100.0))
                .overflow_y_scrollbar()
                .id("calculation-pad-output-watch-rows");
            for (index, row) in snapshot.rows.iter().enumerate() {
                let watch_id = row.id;
                let name = row.name.to_owned();
                let base_id = watch_element_id(watch_id, "row");
                let mut item = div()
                    .id(base_id.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(watch_label(watch_id, "name", name.clone()));

                match row.outcome {
                    Some(LineOutcome::Value(value)) => {
                        let formatted = calculation_pad::result_format::display(value, display)
                            .unwrap_or_else(|| "Unavailable".into());
                        let kind = watch_value_type(value);
                        item = item.child(watch_label(watch_id, "value", formatted)).child(
                            watch_label(watch_id, "type", kind)
                                .text_color(cx.theme().muted_foreground),
                        );

                        if let Some(expected_basis) = snapshot.displayed_basis {
                            let can_copy = enabled && snapshot.copy_basis.is_some();
                            let copy_receipt = receipt.clone();
                            let copy_id = watch_id;
                            let canonical = Button::new(watch_element_id(watch_id, "copy"))
                                .small()
                                .label("Copy")
                                .accessibility_label(format!("Copy {name}"))
                                .disabled(!can_copy)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if can_copy
                                        && focus_pad_and_is_current(view, &copy_receipt, window, cx)
                                    {
                                        view.copy_output_watch(
                                            copy_id,
                                            expected_basis,
                                            false,
                                            format_revision,
                                            window,
                                            cx,
                                        );
                                    }
                                }));

                            let formatted_receipt = receipt.clone();
                            let formatted_id = watch_id;
                            let can_copy_formatted = can_copy && formatted_copy_enabled;
                            let formatted_copy =
                                Button::new(watch_element_id(watch_id, "copy-formatted"))
                                    .small()
                                    .label("Copy formatted")
                                    .accessibility_label(format!("Copy formatted {name}"))
                                    .disabled(!can_copy_formatted)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if can_copy_formatted
                                            && focus_pad_and_is_current(
                                                view,
                                                &formatted_receipt,
                                                window,
                                                cx,
                                            )
                                        {
                                            view.copy_output_watch(
                                                formatted_id,
                                                expected_basis,
                                                true,
                                                format_revision,
                                                window,
                                                cx,
                                            );
                                        }
                                    }));
                            item = item.child(canonical).child(formatted_copy);
                        }
                    }
                    Some(LineOutcome::Error(error)) => {
                        item = item.child(
                            watch_label(watch_id, "error", error.to_string())
                                .text_color(cx.theme().danger),
                        );
                    }
                    Some(
                        LineOutcome::Blank
                        | LineOutcome::Comment
                        | LineOutcome::Definition
                        | LineOutcome::Control
                        | LineOutcome::Continuation { .. },
                    ) => {
                        item = item.child(
                            watch_label(watch_id, "unexecuted", "Not executed")
                                .text_color(cx.theme().muted_foreground),
                        );
                    }
                    None => {
                        let status = if snapshot.diagnostic.is_some() {
                            "Evaluation failed"
                        } else if snapshot.displayed_basis.is_some() {
                            "Missing"
                        } else {
                            missing_status(&snapshot.status)
                        };
                        item = item.child(
                            watch_label(watch_id, "missing", status)
                                .text_color(cx.theme().muted_foreground),
                        );
                    }
                }

                if index > 0 {
                    let up_receipt = receipt.clone();
                    let up_status = self.status.clone();
                    let up = Button::new(watch_element_id(watch_id, "up"))
                        .small()
                        .label("↑")
                        .accessibility_label(format!("Move {name} up"))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if enabled && focus_pad_and_is_current(view, &up_receipt, window, cx) {
                                finish_edit(
                                    &up_status,
                                    apply_edit(view, Edit::Move(watch_id, OutputWatchMove::Up)),
                                );
                                cx.notify();
                            }
                        }));
                    item = item.child(up);
                }
                if index + 1 < snapshot.rows.len() {
                    let down_receipt = receipt.clone();
                    let down_status = self.status.clone();
                    let down = Button::new(watch_element_id(watch_id, "down"))
                        .small()
                        .label("↓")
                        .accessibility_label(format!("Move {name} down"))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if enabled && focus_pad_and_is_current(view, &down_receipt, window, cx)
                            {
                                finish_edit(
                                    &down_status,
                                    apply_edit(view, Edit::Move(watch_id, OutputWatchMove::Down)),
                                );
                                cx.notify();
                            }
                        }));
                    item = item.child(down);
                }

                let remove_receipt = receipt.clone();
                let remove_status = self.status.clone();
                let remove = Button::new(watch_element_id(watch_id, "remove"))
                    .small()
                    .label("×")
                    .accessibility_label(format!("Remove watch {name}"))
                    .disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if enabled && focus_pad_and_is_current(view, &remove_receipt, window, cx) {
                            finish_edit(&remove_status, apply_edit(view, Edit::Remove(watch_id)));
                            cx.notify();
                        }
                    }));
                rows = rows.child(item.child(remove));
            }
            panel = panel.child(rows);
        }

        let mut presentation = div().flex().flex_col().gap_2().items_start().child(panel);
        if let Some(feedback) = self.copy_feedback.borrow().clone() {
            let label = Label::new(feedback.message).text_size(px(13.0));
            let label = if feedback.is_error {
                label.text_color(cx.theme().danger)
            } else {
                label
            };
            presentation = presentation.child(label);
        }
        presentation.into_any_element()
    }
}

fn receipt_is_current(
    view: &mut CalculationPadView,
    receipt: &InteractionReceipt,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) -> bool {
    interaction_receipt_matches_view(view, receipt, window, cx)
        && view.host_authority_is_current(&receipt.pad.host, window, cx)
        && view.current(window, cx)
}

fn interaction_receipt_matches_view(
    view: &CalculationPadView,
    receipt: &InteractionReceipt,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) -> bool {
    receipt.visible_when_painted
        && receipt.visibility_revision.get() == receipt.expected_visibility_revision
        && view.open
        && !view.transition_pending
        && view.document_panel == DocumentPanel::Closed
        && view.config_menu.is_none()
        && view.result_menu.is_none()
        && !view.pending_copy
        && !view.admission.is_fenced()
        && view.mount.is_current()
        && receipt.pad.host.matches_view(view)
        && view.host.window_id() == window.window_handle().window_id()
        && window.is_window_active()
        && !window.has_active_dialog(cx)
        && receipt.pad.presentation_epoch == view.presentation_epoch
        && view.document_revision == receipt.pad.document_revision
        && view
            .session
            .as_ref()
            .is_some_and(|session| session.pending_transition().is_none())
}

fn focus_pad_and_is_current(
    view: &mut CalculationPadView,
    receipt: &InteractionReceipt,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) -> bool {
    if !interaction_receipt_matches_view(view, receipt, window, cx) {
        return false;
    }
    if !receipt.pad.pad_focus.is_focused(window) {
        receipt.pad.pad_focus.focus(window, cx);
    }
    receipt_is_current(view, receipt, window, cx)
}

fn apply_edit(view: &mut CalculationPadView, edit: Edit) -> Result<bool, OutputWatchEditError> {
    let session = view.session.as_mut().ok_or_else(|| {
        OutputWatchEditError::Session(calculation_pad::SessionError::NoActiveDocument)
    })?;
    match edit {
        Edit::Pin(name) => session.pin_output_watch(&name).map(|_| true),
        Edit::Remove(id) => session.remove_output_watch(id).map(|_| true),
        Edit::Move(id, direction) => session.move_output_watch(id, direction),
    }
}

fn finish_edit(
    status: &RefCell<Option<String>>,
    result: Result<bool, OutputWatchEditError>,
) -> bool {
    match result {
        Ok(changed) => {
            if changed {
                *status.borrow_mut() = None;
            }
            changed
        }
        Err(
            OutputWatchEditError::InvalidName
            | OutputWatchEditError::DuplicateName
            | OutputWatchEditError::LimitReached,
        ) => {
            *status.borrow_mut() = None;
            false
        }
        Err(error) => {
            *status.borrow_mut() = Some(error.to_string());
            false
        }
    }
}

fn missing_status(status: &calculation_pad::EvaluationStatus) -> &'static str {
    match status {
        calculation_pad::EvaluationStatus::Failed(_) => "Evaluation failed",
        calculation_pad::EvaluationStatus::Inactive => "Unavailable",
        calculation_pad::EvaluationStatus::NotCalculated => "Not calculated",
        calculation_pad::EvaluationStatus::Outdated => "Outdated",
        calculation_pad::EvaluationStatus::Canceled => "Canceled",
        calculation_pad::EvaluationStatus::Pending => "Pending",
        calculation_pad::EvaluationStatus::Ready => "Missing",
    }
}

fn watch_element_id(id: OutputWatchId, part: &str) -> String {
    format!("calculation-pad-output-watch-{id:?}-{part}")
}

fn watch_label(id: OutputWatchId, part: &str, text: impl Into<SharedString>) -> Label {
    Label::new(text)
        .id(watch_element_id(id, part))
        .text_size(px(12.5))
}

fn watch_value_type(value: &CalculationValue) -> &'static str {
    match value {
        CalculationValue::Scalar(_) => "scalar",
        CalculationValue::Boolean(_) => "boolean",
        CalculationValue::Sequence(_) => "sequence",
        CalculationValue::Vector(_) => "vector",
        CalculationValue::Integer(_) | CalculationValue::ExactBase { .. } => "integer",
        CalculationValue::Exact(_) => "exact",
        CalculationValue::Calendar(value) => value.type_label(),
        CalculationValue::ApproximateScalar(_) => "approximate scalar",
        CalculationValue::DimensionalQuantity(_) | CalculationValue::PhysicalQuantity { .. } => {
            "quantity"
        }
    }
}
