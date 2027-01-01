use super::*;
use multi_launcher::gui::{LastOutcomePresentation, RuntimeInspectorViewModel, VariableEntry, VariableGroupKind};
use multi_launcher::mkmacro::{RuntimeRunMode, RuntimeState};

const TITLE: &str = "Runtime Inspector — No Debug Data";
const EMPTY_HELP: &str = "Run Debug to capture read-only runtime variables.";
const HEADER_HEIGHT: f32 = 42.;
const BODY_HEIGHT: f32 = 180.;
const BODY_GAP: f32 = 4.;
const NAME_COLUMN_MIN_WIDTH: f32 = 48.;
const NAME_COLUMN_MAX_WIDTH: f32 = 160.;
const TYPE_COLUMN_MIN_WIDTH: f32 = 72.;
const TYPE_COLUMN_MAX_WIDTH: f32 = 88.;

#[derive(Debug, PartialEq, Eq)]
struct StackRow {
    frame_id: u64,
    indent: usize,
    label: String,
    detail: Option<String>,
}

fn stack_rows(view: &RuntimeInspectorViewModel) -> Vec<StackRow> {
    if view.call_stack.len() <= 1 {
        return Vec::new();
    }
    view.call_stack.iter().map(|frame| {
        let mut detail = Vec::new();
        if let Some(step) = &frame.caller_step {
            detail.push(format!("Called from {step}"));
        }
        if let Some(step) = &frame.current_step {
            detail.push(format!("Current step: {step}"));
        }
        StackRow {
            frame_id: frame.frame_id,
            // Keep deeply nested calls readable in a narrow inspector.
            indent: frame.depth.saturating_sub(1).min(4),
            label: if frame.active { format!("▶ {}", frame.macro_name) } else { frame.macro_name.clone() },
            detail: (!detail.is_empty()).then(|| detail.join("\n")),
        }
    }).collect()
}

fn call_stack_element(view: &RuntimeInspectorViewModel) -> Option<AnyElement> {
    let rows = stack_rows(view);
    if rows.is_empty() { return None; }
    Some(div()
        .id("mkmacro-runtime-call-stack")
        .flex()
        .flex_col()
        .child(Label::new("Call Stack").id("mkmacro-runtime-call-stack-heading")
            .font_weight(FontWeight::SEMIBOLD))
        .children(rows.into_iter().map(|row| {
            let label = Label::new(row.label)
                .id(("mkmacro-runtime-call-stack-label", row.frame_id))
                .text_sm();
            div()
                .id(("mkmacro-runtime-call-stack-frame", row.frame_id))
                .ml(px(row.indent as f32 * 12.))
                .when_some(row.detail, |element, detail| {
                    element.tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(detail.clone())).into()
                    })
                })
                .child(label)
        }))
        .into_any_element())
}

fn outcome_lines(outcome: &LastOutcomePresentation, cancelled: bool) -> (bool, Vec<String>) {
    match outcome {
        LastOutcomePresentation::Success { detail } => {
            (false, vec![detail.clone().unwrap_or_else(|| "Success".into())])
        }
        LastOutcomePresentation::Failure { message, context } => {
            let heading = if cancelled { "Stopped" } else { "Failed" };
            let mut lines = vec![heading.into(), message.clone()];
            lines.extend(context.iter().map(|(key, value)| format!("{key}: {value}")));
            (!cancelled, lines)
        }
    }
}

fn outcome_element(outcome: &LastOutcomePresentation, cancelled: bool, id: &'static str, cx: &App) -> AnyElement {
    let (failed, lines) = outcome_lines(outcome, cancelled);
    let danger = cx.theme().danger;
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap_1()
        .children(lines.into_iter().enumerate().map(|(index, line)| {
            let label = Label::new(line)
                .id((id, index as u64))
                .text_sm()
                .whitespace_normal();
            if index == 0 && failed { label.text_color(danger) } else { label }
        }))
        .into_any_element()
}

fn estimated_text_width(text: &str) -> f32 {
    text.chars()
        .map(|character| {
            if !character.is_ascii() {
                12.
            } else {
                match character {
                    'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | ' ' => 4.5,
                    'm' | 'w' | 'M' | 'W' | '@' | '%' => 10.,
                    _ => 7.5,
                }
            }
        })
        .sum::<f32>()
        + 8.
}

fn variable_rows(entries: &[VariableEntry], prefix: &'static str) -> AnyElement {
    if entries.is_empty() {
        return div().into_any_element();
    }

    let name_width = entries
        .iter()
        .map(|entry| estimated_text_width(&entry.name))
        .fold(NAME_COLUMN_MIN_WIDTH, f32::max)
        .min(NAME_COLUMN_MAX_WIDTH);
    let type_width = entries
        .iter()
        .map(|entry| estimated_text_width(entry.value.type_name))
        .fold(TYPE_COLUMN_MIN_WIDTH, f32::max)
        .min(TYPE_COLUMN_MAX_WIDTH);
    div()
        .id(format!("{prefix}-rows"))
        .flex()
        .flex_col()
        .child(
            div()
                .id(format!("{prefix}-header"))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Label::new("Name")
                        .id(format!("{prefix}-heading-name"))
                        .w(px(name_width))
                        .min_w(px(name_width))
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    Label::new("Type")
                        .id(format!("{prefix}-heading-type"))
                        .w(px(type_width))
                        .min_w(px(type_width))
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    Label::new("Value")
                        .id(format!("{prefix}-heading-value"))
                        .flex_1()
                        .min_w(px(0.))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .children(entries.iter().enumerate().map(|(index, entry)| {
            let full_name = entry.name.clone();
            let name_needs_tooltip = estimated_text_width(&entry.name) + 12. >= name_width;
            let full_type = entry.value.type_name.to_owned();
            let name = div()
                .id(format!("{prefix}-name-{index}"))
                .w(px(name_width))
                .min_w(px(name_width))
                .flex_shrink_0()
                .overflow_hidden()
                .when(name_needs_tooltip, |cell| {
                    cell.tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(full_name.clone()))
                            .into()
                    })
                })
                .child(
                    Label::new(entry.name.clone())
                        .id(format!("{prefix}-name-label-{index}"))
                        .truncate(),
                );
            let value_type = div()
                .id(format!("{prefix}-type-{index}"))
                .w(px(type_width))
                .min_w(px(type_width))
                .flex_shrink_0()
                .overflow_hidden()
                .tooltip(move |_, cx| {
                    cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(full_type.clone()))
                        .into()
                })
                .child(
                    Label::new(entry.value.type_name)
                        .id(format!("{prefix}-type-label-{index}"))
                        .truncate(),
                );
            div()
                .id((prefix, index as u64))
                .flex()
                .items_center()
                .gap_2()
                .min_h(px(22.))
                .child(name)
                .child(value_type)
                .child(
                    div()
                        .id(format!("{prefix}-value-{index}"))
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .tooltip({
                            let hover = entry.value.hover_text.clone();
                            move |_, cx| {
                                cx.new(|_| {
                                    gpui_kit::component::tooltip::Tooltip::new(hover.clone())
                                })
                                .into()
                            }
                        })
                        .child(
                            Label::new(entry.value.table_text.clone())
                                .id(format!("{prefix}-value-label-{index}"))
                                .truncate(),
                        ),
                )
        }))
        .into_any_element()
}

impl Manager {
    fn debug_view(&self, cx: &App) -> Option<(RuntimeInspectorViewModel, bool)> {
        use multi_launcher::mkmacro::{DiagnosticKind, runtime::CompletedStepOutcome};
        let snapshot = self
            .root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.snapshot())
            .filter(|snapshot| {
                snapshot.run_mode == RuntimeRunMode::Debug && snapshot.debug_snapshot.is_some()
            })?;
        let current = matches!(
            snapshot.state,
            RuntimeState::Running | RuntimeState::Paused | RuntimeState::Stopping
        );
        let cancelled = snapshot.state == RuntimeState::Stopped
            && matches!(snapshot.last_completed.as_ref().map(|step| &step.outcome),
                Some(CompletedStepOutcome::Failure(error)) if error.kind == DiagnosticKind::Cancelled);
        Some((RuntimeInspectorViewModel::from_snapshot_with_retention(
            &snapshot,
            &self.draft,
            current,
        ), cancelled))
    }

    pub(super) fn runtime_inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.runtime_inspector_open;
        let mount = self.mount.clone();
        let field_host = self.field_host;
        let border = cx.theme().border;
        let debug = self.debug_view(cx);
        let title = debug
            .as_ref()
            .map_or_else(|| TITLE.to_owned(), |(view, _)| view.title.clone());
        let heading = Button::new("mkmacro-runtime-inspector-toggle")
            .ghost()
            .small()
            .self_start()
            .flex_shrink_0()
            .h(px(28.))
            .px(px(4.))
            .accessibility_label(title.clone())
            .tab_stop(true)
            .disabled(!self.authoring_unblocked(cx))
            .child(
                div()
                    .id("mkmacro-runtime-inspector-heading")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Label::new(if open { "▼" } else { "▶" })
                            .id("mkmacro-runtime-inspector-arrow")
                            .text_size(px(10.)),
                    )
                    .child(
                        Label::new(title)
                            .id("mkmacro-runtime-inspector-caption")
                            .text_size(px(13.)),
                    ),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.live(&mount, window)
                    && view.field_host == field_host
                    && window.window_handle().window_id() == field_host
                    && !window.has_active_dialog(cx)
                    && !window.has_active_prompt()
                    && view.runtime_inspector_open == open
                {
                    view.runtime_inspector_open = !open;
                    cx.notify();
                }
            }));

        let mut section = div()
            .id("mkmacro-runtime-inspector")
            .flex()
            .flex_col()
            .w_full()
            .min_h(px(HEADER_HEIGHT))
            .h(px(HEADER_HEIGHT + if open { BODY_HEIGHT + BODY_GAP } else { 0. }))
            .border_t_1()
            .border_b_1()
            .border_color(border)
            .pt(px(5.))
            .pb(px(7.))
            .child(heading);

        if open {
            let body = if let Some((view, cancelled)) = debug {
                let mut body = div()
                    .id("mkmacro-runtime-inspector-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.runtime_inspector_scroll)
                    .vertical_scrollbar(&self.runtime_inspector_scroll)
                    .gap_1()
                    .ml(px(9.))
                    .pl(px(7.))
                    .mt(px(BODY_GAP))
                    .border_l_1()
                    .border_color(border)
                    .child(
                        Label::new(format!("Macro: {} · Status: {}", view.macro_name, view.status))
                            .text_size(px(12.)),
                    );
                if let Some(stack) = call_stack_element(&view) {
                    body = body.child(stack);
                }
                if let Some(step) = view.current_step {
                    let label = Label::new(format!("Current Step: {}", step.label()));
                    body = body.child(if view.breakpoint_pause {
                        label.text_color(cx.theme().warning).into_any_element()
                    } else {
                        label.into_any_element()
                    });
                }
                if view.breakpoint_pause {
                    let warning = cx.theme().warning;
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(warning),
                            )
                            .child(
                                Label::new("The step has not executed yet.")
                                    .text_color(warning),
                            ),
                    );
                }
                if let Some(step) = view.last_step {
                    body = body.child(Label::new(format!(
                        "Last Step: {} · {}",
                        view.last_step_macro_name.as_deref().unwrap_or("Unknown macro"),
                        step.label()
                    )));
                }
                if let Some(outcome) = &view.outcome {
                    body = body.child(outcome_element(outcome, cancelled, "mkmacro-runtime-last-outcome", cx));
                }
                if let Some(failure) = &view.run_failure {
                    body = body
                        .child(Label::new("Run failure").text_color(cx.theme().danger).text_sm())
                        .child(outcome_element(failure, false, "mkmacro-runtime-run-failure", cx));
                }
                body = body.child(Label::new(view.snapshot_reason).text_sm());
                if view.value_redaction_notice.is_some() {
                    // Prompt and clipboard runs share the same privacy flag.
                    body = body.child(Label::new(
                        "Variable values are hidden for this run. Status and call stack remain available.",
                    ).text_sm());
                }
                body = body.child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .mt(px(2.))
                        .bg(border),
                );
                body = body.child(Label::new(view.variable_label).text_size(px(12.)));
                if view.value_redaction_notice.is_none() {
                    let user_variables = view.variables.group(VariableGroupKind::User);
                    if !user_variables.is_empty() {
                        body = body.child(variable_rows(
                            user_variables,
                            "mkmacro-runtime-user-variable",
                        ));
                    }
                    let built_ins = view.variables.group(VariableGroupKind::BuiltIns);
                    if !built_ins.is_empty() {
                        let expanded = self.runtime_inspector_builtins_open;
                        let builtins_mount = self.mount.clone();
                        body = body.child(
                            Button::new("mkmacro-runtime-inspector-builtins")
                                .ghost()
                                .small()
                                .self_start()
                                .label(format!(
                                    "{} Built-ins ({})",
                                    if expanded { "▼" } else { "▶" },
                                    built_ins.len()
                                ))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.live(&builtins_mount, window)
                                        && view.field_host == field_host
                                        && view.runtime_inspector_builtins_open == expanded
                                    {
                                        view.runtime_inspector_builtins_open = !expanded;
                                        cx.notify();
                                    }
                                })),
                        );
                        if expanded {
                            body = body.child(variable_rows(
                                built_ins,
                                "mkmacro-runtime-builtin-variable",
                            ));
                        }
                    }
                    if self.runtime_inspector_show_internal {
                        body = body.child(variable_rows(
                            view.variables.group(VariableGroupKind::Internal),
                            "mkmacro-runtime-internal-variable",
                        ));
                    }
                    if !view.variables.internal.is_empty() {
                        let show_internal = self.runtime_inspector_show_internal;
                        let internal_mount = self.mount.clone();
                        body = body.child(
                            Button::new("mkmacro-runtime-inspector-internal")
                                .ghost()
                                .small()
                                .label(if show_internal {
                                    "Hide internal variables"
                                } else {
                                    "Show internal variables"
                                })
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.live(&internal_mount, window)
                                        && view.field_host == field_host
                                        && view.runtime_inspector_show_internal == show_internal
                                    {
                                        view.runtime_inspector_show_internal = !show_internal;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    if view.variables.user.is_empty()
                        && view.variables.built_ins.is_empty()
                        && (!self.runtime_inspector_show_internal
                            || view.variables.internal.is_empty())
                    {
                        body = body.child(Label::new("No visible runtime variables.").text_sm());
                    }
                }
                body.into_any_element()
            } else {
                div()
                    .id("mkmacro-runtime-inspector-empty")
                    .flex_1()
                    .min_h(px(0.))
                    .ml(px(9.))
                    .pl(px(7.))
                    .mt(px(BODY_GAP))
                    .border_l_1()
                    .border_color(border)
                    .overflow_hidden()
                    .child(
                        Label::new(EMPTY_HELP)
                            .id("mkmacro-runtime-inspector-empty-help")
                            .text_size(px(13.)),
                    )
                    .into_any_element()
            };
            section = section.child(body);
        }

        section.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn call_stack_shows_nested_frames_in_order_with_distinct_ids_and_safe_details() {
        use multi_launcher::mkmacro::{ExecutionFrameContext, ExecutionFrameSnapshot, RuntimeSnapshot};
        let frame = |frame_id, macro_id, depth, caller_step_id| ExecutionFrameSnapshot {
            context: ExecutionFrameContext { frame_id, macro_id, depth, caller_step_id },
            macro_name: "Repeated".into(),
            active_step_id: Some(7),
        };
        let mut snapshot = RuntimeSnapshot::default();
        let document = multi_launcher::mkmacro::MkMacroDocument::default();
        snapshot.call_stack = std::sync::Arc::new(vec![frame(1, 1, 1, None)]);
        let view = RuntimeInspectorViewModel::from_snapshot_with_retention(&snapshot, &document, true);
        assert!(stack_rows(&view).is_empty());
        snapshot.call_stack = std::sync::Arc::new(vec![
            frame(1, 1, 1, None), frame(2, 2, 2, Some(7)), frame(3, 2, 99, Some(7)),
        ]);
        snapshot.debug_values_redacted = true;
        let view = RuntimeInspectorViewModel::from_snapshot_with_retention(&snapshot, &document, true);
        assert!(view.value_redaction_notice.is_some());
        let rows = stack_rows(&view);
        assert_eq!(rows.iter().map(|row| row.frame_id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(rows.iter().map(|row| row.indent).collect::<Vec<_>>(), [0, 1, 4]);
        assert_eq!(rows[0].label, "Repeated");
        assert_eq!(rows[1].label, "Repeated");
        assert_eq!(rows[2].label, "▶ Repeated");
        assert!(rows[0].detail.as_deref().unwrap().contains("Current step:"));
        assert!(rows[1].detail.as_deref().unwrap().contains("Called from"));
        assert!(rows[2].detail.as_deref().unwrap().contains("Current step:"));
    }

    #[::core::prelude::v1::test]
    fn outcome_presentation_keeps_cancelled_and_failed_diagnostics() {
        for message in ["visual search cancelled", "capture failed"] {
            let outcome = LastOutcomePresentation::Failure {
                message: message.into(),
                context: vec![("step_id".into(), "2".into())],
            };
            let (failed, lines) = outcome_lines(&outcome, false);
            assert!(failed);
            assert_eq!(lines, ["Failed", message, "step_id: 2"]);
            let (failed, lines) = outcome_lines(&outcome, true);
            assert!(!failed);
            assert_eq!(lines, ["Stopped", message, "step_id: 2"]);
        }
    }

    #[::core::prelude::v1::test]
    fn outcome_presentation_uses_only_the_shared_success_detail() {
        let (failed, lines) = outcome_lines(&LastOutcomePresentation::Success { detail: None }, false);
        assert!(!failed);
        assert_eq!(lines, ["Success"]);
        let (failed, lines) = outcome_lines(&LastOutcomePresentation::Success {
            detail: Some("Image found".into()),
        }, false);
        assert!(!failed);
        assert_eq!(lines, ["Image found"]);
    }
}
