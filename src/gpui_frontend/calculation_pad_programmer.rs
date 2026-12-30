//! Retained comparison controls for the active Calculation Pad.
use super::*;
use calculation_pad::{ComparisonRequest, ComparisonResult, ComparisonResultRef, ComparisonSlot};

fn comparison_label_ids(index: usize) -> [ElementId; 2] {
    [("pad-comparison-side", index).into(), ("pad-comparison-reference", index).into()]
}

fn result_current(
    result: &ComparisonResult,
    context: &calculation_pad::ComparisonContext,
    request: Option<&ComparisonRequest>,
) -> bool {
    &result.context == context && request == Some(&result.request)
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    inputs: Option<[Entity<InputState>; 2]>,
    selected: [Option<ComparisonResultRef>; 2],
    candidate: Option<ComparisonResultRef>,
    candidate_basis: Option<EvaluationBasis>,
    result: Option<ComparisonResult>,
    subscriptions: Vec<Subscription>,
    epoch: u64,
}

pub(super) struct Prepared {
    inputs: Option<[Entity<InputState>; 2]>,
    receipts: Option<[InputTransferReceipt; 2]>,
    subscriptions: Vec<Subscription>,
}

impl Panel {
    fn candidate_current(
        &self,
        session: Option<&CalculationPadSession>,
    ) -> Option<ComparisonResultRef> {
        let candidate = self.candidate?;
        let context = session?.comparison_context()?;
        (self.candidate_basis == Some(context.basis)
            && candidate.incarnation == context.incarnation
            && candidate.document_id == context.document_id
            && context.rows.iter().any(|row| row.id == candidate.line_id))
        .then_some(candidate)
    }
    fn request(&self, cx: &App) -> Option<ComparisonRequest> {
        let inputs = self.inputs.as_ref()?;
        let slot = |index: usize| match self.selected[index] {
            Some(reference) => ComparisonSlot::Result(reference),
            None => ComparisonSlot::Expression(inputs[index].read(cx).value().to_string()),
        };
        Some(ComparisonRequest {
            left: slot(0),
            right: slot(1),
        })
    }

    fn current_result<'a>(
        &'a self,
        session: Option<&CalculationPadSession>,
        cx: &App,
    ) -> Option<&'a ComparisonResult> {
        let result = self.result.as_ref()?;
        let context = session?.comparison_context()?;
        (self.open && result_current(result, &context, self.request(cx).as_ref())).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn comparison_side_and_reference_labels_have_distinct_accessibility_ids() {
        let ids = (0..2).flat_map(comparison_label_ids).collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 4);
    }

    #[::core::prelude::v1::test]
    fn comparison_requires_same_context_and_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            directory.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("a = 1\nb = 2").unwrap();
        session.evaluation();
        let context = session.comparison_context().unwrap();
        let request = ComparisonRequest {
            left: ComparisonSlot::Result(ComparisonResultRef {
                incarnation: context.incarnation,
                document_id: context.document_id,
                line_id: context.rows[0].id,
            }),
            right: ComparisonSlot::Expression("2".into()),
        };
        let result = context.compare(request.clone());
        assert!(result_current(&result, &context, Some(&request)));
        let ComparisonSlot::Result(reference) = &request.left else {
            unreachable!()
        };
        let reference = *reference;
        let panel = Panel {
            candidate: Some(reference),
            candidate_basis: Some(context.basis),
            ..Panel::default()
        };
        assert_eq!(panel.candidate_current(Some(&session)), Some(reference));
        let changed = ComparisonRequest {
            left: ComparisonSlot::Expression("a".into()),
            right: request.right.clone(),
        };
        assert!(!result_current(&result, &context, Some(&changed)));
        session.replace_source("a = 3\nb = 2").unwrap();
        session.evaluation();
        assert_eq!(panel.candidate_current(Some(&session)), None);
        assert!(!result_current(
            &result,
            &session.comparison_context().unwrap(),
            Some(&request)
        ));
    }
}

impl CalculationPadView {
    fn subscribe_comparison_input(
        input: &Entity<InputState>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(
            input,
            move |view: &mut Self, source, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && view
                        .comparison
                        .inputs
                        .as_ref()
                        .is_some_and(|inputs| inputs[index].entity_id() == source.entity_id())
                {
                    view.comparison.selected[index] = None;
                    view.comparison.result = None;
                    view.revoke_copy();
                    cx.notify();
                }
            },
        )
    }

    pub(super) fn prepare_comparison(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        transfer: bool,
    ) -> Result<Prepared, String> {
        let Some(source) = &self.comparison.inputs else {
            return Ok(Prepared {
                inputs: None,
                receipts: None,
                subscriptions: Vec::new(),
            });
        };
        let inputs = std::array::from_fn(|index| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(source[index].read(cx).value().to_string())
            })
        });
        let receipts = if transfer {
            Some([
                source[0]
                    .read(cx)
                    .preflight_transfer_to(&inputs[0].read(cx))
                    .map_err(transfer_error_feedback)?,
                source[1]
                    .read(cx)
                    .preflight_transfer_to(&inputs[1].read(cx))
                    .map_err(transfer_error_feedback)?,
            ])
        } else {
            None
        };
        let subscriptions = (0..2)
            .map(|index| Self::subscribe_comparison_input(&inputs[index], index, cx))
            .collect();
        Ok(Prepared {
            inputs: Some(inputs),
            receipts,
            subscriptions,
        })
    }

    pub(super) fn transfer_comparison(
        &self,
        prepared: &mut Prepared,
        transfer: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match (
            &self.comparison.inputs,
            &prepared.inputs,
            prepared.receipts.take(),
            transfer,
        ) {
            (None, None, None, _) => Ok(()),
            (Some(source), Some(destination), Some(receipts), true) => {
                let [left, right] = receipts;
                let left = source[0]
                    .read(cx)
                    .validate_transfer_to(&destination[0].read(cx), left)
                    .map_err(transfer_error_feedback)?;
                let right = source[1]
                    .read(cx)
                    .validate_transfer_to(&destination[1].read(cx), right)
                    .map_err(transfer_error_feedback)?;
                for (index, receipt) in [(0, left), (1, right)] {
                    source[index]
                        .update(cx, |source, cx| {
                            destination[index].update(cx, |destination, cx| {
                                destination.apply_prevalidated_transfer_from(source, receipt, cx)
                            })
                        })
                        .map_err(transfer_error_feedback)?;
                }
                Ok(())
            }
            (Some(_), Some(_), None, false) => Ok(()),
            _ => Err("Comparison inputs changed before the host switch.".into()),
        }
    }

    pub(super) fn install_comparison(&mut self, prepared: Prepared) {
        self.comparison.inputs = prepared.inputs;
        self.comparison.subscriptions = prepared.subscriptions;
        self.comparison.epoch = self.comparison.epoch.wrapping_add(1);
        let context = self
            .session
            .as_ref()
            .and_then(|session| session.comparison_context());
        self.comparison.candidate = self.comparison.candidate.filter(|candidate| {
            context.as_ref().is_some_and(|context| {
                self.comparison.candidate_basis == Some(context.basis)
                    && candidate.incarnation == context.incarnation
                    && candidate.document_id == context.document_id
                    && context.rows.iter().any(|row| row.id == candidate.line_id)
            })
        });
        if self.comparison.candidate.is_none() {
            self.comparison.candidate_basis = None;
        }
    }

    pub(super) fn comparison_focus_index(&self, window: &Window, cx: &App) -> Option<usize> {
        if !self.comparison.open {
            return None;
        }
        self.comparison
            .inputs
            .as_ref()?
            .iter()
            .enumerate()
            .find_map(|(index, input)| {
                (self.comparison.selected[index].is_none()
                    && input.focus_handle(cx).is_focused(window))
                .then_some(index)
            })
    }

    pub(super) fn comparison_focus_handle(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        if !self.comparison.open || self.comparison.selected.get(index)?.is_some() {
            return None;
        }
        Some(
            self.comparison
                .inputs
                .as_ref()?
                .get(index)?
                .focus_handle(cx),
        )
    }

    pub(super) fn open_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.parent_actions_available(window, cx) {
            return;
        }
        if self.comparison.inputs.is_none() {
            let inputs = [
                cx.new(|cx| InputState::new(window, cx)),
                cx.new(|cx| InputState::new(window, cx)),
            ];
            for (index, input) in inputs.iter().enumerate() {
                self.comparison
                    .subscriptions
                    .push(Self::subscribe_comparison_input(input, index, cx));
            }
            self.comparison.inputs = Some(inputs);
        }
        self.comparison.open = true;
        self.comparison.epoch = self.comparison.epoch.wrapping_add(1);
        self.request_body_reveal(BodySection::Compare, window, cx);
        cx.notify();
    }

    pub(super) fn select_comparison_result(
        &mut self,
        line: LineId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(context) = self
            .session
            .as_ref()
            .and_then(|session| session.comparison_context())
        else {
            return;
        };
        if !context
            .rows
            .iter()
            .any(|row| row.id == line && matches!(row.outcome, LineOutcome::Value(_)))
        {
            return;
        }
        self.open_comparison(window, cx);
        if !self.comparison.open {
            return;
        }
        // Preserve both existing slots until the user chooses where to put this result.
        self.comparison.candidate = Some(ComparisonResultRef {
            incarnation: context.incarnation,
            document_id: context.document_id,
            line_id: line,
        });
        self.comparison.candidate_basis = Some(context.basis);
        cx.notify();
    }

    pub(super) fn comparison_text(
        &self,
        basis: EvaluationBasis,
        right: bool,
        cx: &App,
    ) -> Option<String> {
        let result = self.comparison.current_result(self.session.as_ref(), cx)?;
        if result.context.basis != basis {
            return None;
        }
        let side = if right { &result.right } else { &result.left };
        side.value.as_ref().ok()?.formatted_result()
    }

    pub(super) fn render_comparison(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = &self.comparison;
        let epoch = panel.epoch;
        let mut body = div()
            .id("pad-comparison")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Compare results"));
        let Some(inputs) = &panel.inputs else {
            return body;
        };
        for (index, input) in inputs.iter().enumerate() {
            let selected = panel.selected[index];
            let [side_id, reference_id] = comparison_label_ids(index);
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(if index == 0 { "Left" } else { "Right" }).id(side_id));
            if let Some(reference) = selected {
                let label = self
                    .session
                    .as_ref()
                    .and_then(|session| session.comparison_context())
                    .filter(|context| {
                        context.incarnation == reference.incarnation
                            && context.document_id == reference.document_id
                    })
                    .and_then(|context| {
                        context
                            .rows
                            .iter()
                            .position(|row| row.id == reference.line_id)
                    })
                    .map(|index| format!("r{}", index + 1))
                    .unwrap_or_else(|| "Selected result unavailable".into());
                row = row.child(Label::new(label).id(reference_id)).child(
                    Button::new(("comparison-clear", index))
                        .label("Use expression")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.comparison.epoch != epoch
                                || !view.parent_actions_available(window, cx)
                            {
                                return;
                            }
                            view.comparison.selected[index] = None;
                            view.comparison.result = None;
                            view.revoke_copy();
                            cx.notify();
                        })),
                );
            } else {
                row = row.child(Input::new(input).small());
            }
            if let Some(candidate) = panel.candidate_current(self.session.as_ref()) {
                row = row.child(
                    Button::new(("comparison-use", index))
                        .label("Use selected result")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.comparison.epoch != epoch
                                || view.comparison.candidate_current(view.session.as_ref())
                                    != Some(candidate)
                                || !view.parent_actions_available(window, cx)
                            {
                                return;
                            }
                            view.comparison.selected[index] = Some(candidate);
                            view.comparison.candidate = None;
                            view.comparison.candidate_basis = None;
                            view.comparison.result = None;
                            view.revoke_copy();
                            cx.notify();
                        })),
                );
            }
            body = body.child(row);
        }
        body = body.child(
            Button::new("comparison-run")
                .label("Compare / Refresh")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.comparison.epoch != epoch || !view.parent_actions_available(window, cx)
                    {
                        return;
                    }
                    let Some(context) = view
                        .session
                        .as_ref()
                        .and_then(|session| session.comparison_context())
                    else {
                        return;
                    };
                    let Some(request) = view.comparison.request(cx) else {
                        return;
                    };
                    view.revoke_copy();
                    view.comparison.result = Some(context.compare(request));
                    cx.notify();
                })),
        );
        if let Some(result) = panel.current_result(self.session.as_ref(), cx) {
            body = body
                .child(Label::new(format!(
                    "Left ({}) {}",
                    result.left.type_label(),
                    result.left.formatted()
                )))
                .child(Label::new(format!(
                    "Right ({}) {}",
                    result.right.type_label(),
                    result.right.formatted()
                )))
                .child(Label::new(result.relation.description()));
            for right in [false, true] {
                let basis = result.context.basis;
                body = body.child(
                    Button::new(("comparison-copy", usize::from(right)))
                        .label(if right { "Copy right" } else { "Copy left" })
                        .disabled(self.comparison_text(basis, right, cx).is_none())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.comparison.epoch == epoch
                                && view.parent_actions_available(window, cx)
                                && view.comparison_text(basis, right, cx).is_some()
                            {
                                view.copy(CopyTarget::Comparison { right }, basis, window, cx);
                            }
                        })),
                );
            }
        } else if panel.result.is_some() {
            body = body.child(Label::new("Comparison changed. Refresh to see results."));
        }
        body.child(
            Button::new("comparison-close")
                .label("Close")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.comparison.epoch != epoch || !view.parent_actions_available(window, cx)
                    {
                        return;
                    }
                    view.comparison.open = false;
                    view.comparison.candidate = None;
                    view.comparison.candidate_basis = None;
                    view.comparison.epoch = epoch.wrapping_add(1);
                    view.revoke_copy();
                    view.request_body_reveal(BodySection::Source, window, cx);
                    cx.notify();
                })),
        )
    }
}
