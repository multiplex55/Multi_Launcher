use super::*;
use multi_launcher::gui::{RuntimeInspectorViewModel, VariableEntry, VariableGroupKind};
use multi_launcher::mkmacro::{RuntimeRunMode, RuntimeState};

const TITLE: &str = "Runtime Inspector — No Debug Data";
const EMPTY_HELP: &str = "Run Debug to capture read-only runtime variables.";
const HEADER_HEIGHT: f32 = 42.;
const BODY_HEIGHT: f32 = 180.;
const BODY_GAP: f32 = 4.;

fn variable_rows(entries: &[VariableEntry], prefix: &'static str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .children(entries.iter().enumerate().map(|(index, entry)| {
            div()
                .id((prefix, index as u64))
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(entry.name.clone()).w(px(145.)).truncate())
                .child(Label::new(entry.value.type_name).w(px(65.)))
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
                        .child(Label::new(entry.value.table_text.clone()).truncate()),
                )
        }))
        .into_any_element()
}

impl Manager {
    fn debug_view(&self, cx: &App) -> Option<RuntimeInspectorViewModel> {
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
        Some(RuntimeInspectorViewModel::from_snapshot_with_retention(
            &snapshot,
            &self.draft,
            current,
        ))
    }

    pub(super) fn runtime_inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.runtime_inspector_open;
        let mount = self.mount.clone();
        let field_host = self.field_host;
        let border = cx.theme().border;
        let debug = self.debug_view(cx);
        let title = debug
            .as_ref()
            .map_or_else(|| TITLE.to_owned(), |view| view.title.clone());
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
            let body = if let Some(view) = debug {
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
                if let Some(step) = view.current_step {
                    body = body.child(Label::new(format!("Current Step: {}", step.label())));
                }
                if let Some(step) = view.last_step {
                    body = body.child(Label::new(format!(
                        "Last Step: {} · {}",
                        view.last_step_macro_name.as_deref().unwrap_or("Unknown macro"),
                        step.label()
                    )));
                }
                body = body.child(Label::new(view.snapshot_reason).text_sm());
                if let Some(notice) = view.value_redaction_notice {
                    body = body.child(Label::new(notice).text_sm());
                } else {
                    body = body.child(Label::new(view.variable_label).text_size(px(12.)));
                    body = body.child(variable_rows(
                        view.variables.group(VariableGroupKind::User),
                        "mkmacro-runtime-user-variable",
                    ));
                    let built_ins = view.variables.group(VariableGroupKind::BuiltIns);
                    if !built_ins.is_empty() {
                        let expanded = self.runtime_inspector_builtins_open;
                        let builtins_mount = self.mount.clone();
                        body = body.child(
                            Button::new("mkmacro-runtime-inspector-builtins")
                                .ghost()
                                .small()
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
