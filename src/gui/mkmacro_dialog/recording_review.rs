//! Egui presentation and hosting for the shared recording review session.

use super::MkMacroDialog;
use crate::gui::theme::widgets::{StatusTone, semantic_status};
use crate::gui::utility_dialog_size::UtilityDialogSizeWindowExt as _;
pub use crate::mkmacro::recording_review::{
    RecordingReviewError, RecordingReviewMode, RecordingReviewSession, RecordingReviewStatistics,
    RecordingReviewView,
};
use crate::mkmacro::{PlannedStep, ReviewStepId};

#[cfg(test)]
#[derive(Clone, Default)]
pub(in crate::gui) struct RecordingReviewUiTestState {
    test_chrome: Option<ReviewChromeObservation>,
    pub(in crate::gui) test_edit: Option<(eframe::egui::Rect, eframe::egui::Rect, bool)>,
    pub(in crate::gui) test_host_button: Option<(eframe::egui::Rect, eframe::egui::Rect, bool)>,
    pub(in crate::gui) test_cancel: Option<(eframe::egui::Rect, eframe::egui::Rect, bool)>,
}
#[cfg(test)]
#[derive(Clone)]
struct ReviewChromeObservation {
    body_id: eframe::egui::Id,
    body_rect: eframe::egui::Rect,
    content_size: eframe::egui::Vec2,
    scroll_offset: eframe::egui::Vec2,
    last_action: Option<(String, eframe::egui::Id, eframe::egui::Rect)>,
    footer_clip: eframe::egui::Rect,
    footer_buttons: Vec<(String, eframe::egui::Id, eframe::egui::Rect)>,
}

#[cfg(test)]
thread_local! {
    static REVIEW_UI_TEST_STATE: std::cell::RefCell<RecordingReviewUiTestState> =
        std::cell::RefCell::new(RecordingReviewUiTestState::default());
}

#[cfg(test)]
fn reset_review_ui_test_state() {
    REVIEW_UI_TEST_STATE.with(|state| *state.borrow_mut() = RecordingReviewUiTestState::default());
}

#[cfg(test)]
fn update_review_ui_test_state(update: impl FnOnce(&mut RecordingReviewUiTestState)) {
    REVIEW_UI_TEST_STATE.with(|state| {
        let mut state = state.borrow_mut();
        update(&mut state);
    });
}

#[cfg(test)]
pub(in crate::gui) fn recording_review_test_state() -> RecordingReviewUiTestState {
    REVIEW_UI_TEST_STATE.with(|state| state.borrow().clone())
}

fn provenance_label(step: &PlannedStep) -> String {
    format!(
        "{:?} · source {}–{}",
        step.provenance,
        step.source.first + 1,
        step.source.last + 1
    )
}
fn recording_review_footer_reserved_height(ui: &mut eframe::egui::Ui, labels: &[&str]) -> f32 {
    let spacing = ui.spacing().clone();
    let style = ui.style().clone();
    let native_button_style = style.button_style(
        &eframe::egui::widget_style::Classes::default(),
        eframe::egui::widget_style::WidgetState::Inactive,
    );
    let button_font = style
        .override_font_id
        .clone()
        .or_else(|| {
            style
                .override_text_style
                .as_ref()
                .map(|text_style| text_style.resolve(&style))
        })
        .unwrap_or_else(|| native_button_style.text_style.font_id.clone());
    let frame_margin = if ui.visuals().button_frame {
        native_button_style.frame.total_margin().sum()
    } else {
        eframe::egui::Vec2::ZERO
    };
    let available_width = ui.available_width().max(1.0);
    let text_width = (available_width - frame_margin.x).max(1.0);
    let wrap_mode = ui.wrap_mode();
    let pixels_per_point = ui.ctx().pixels_per_point().max(f32::EPSILON);
    let mut row_width = 0.0;
    let mut row_height = 0.0_f32;
    let mut actions_height = 0.0;

    for label in labels {
        let text_size = eframe::egui::WidgetText::from(*label)
            .into_galley(ui, Some(wrap_mode), text_width, button_font.clone())
            .size();
        let button_width = (text_size.x + frame_margin.x)
            .max(spacing.interact_size.x)
            .min(available_width);
        let button_height = (text_size.y + spacing.extra_text_line_spacing + frame_margin.y)
            .max(spacing.interact_size.y);
        if row_width > 0.0 && row_width + spacing.item_spacing.x + button_width > available_width {
            actions_height += row_height + spacing.item_spacing.y;
            row_width = button_width;
            row_height = button_height;
        } else {
            if row_width > 0.0 {
                row_width += spacing.item_spacing.x;
            }
            row_width += button_width;
            row_height = row_height.max(button_height);
        }
    }
    actions_height += row_height.max(spacing.interact_size.y);
    let separator_spacing = style
        .separator_style(
            &eframe::egui::widget_style::Classes::default(),
            eframe::egui::widget_style::WidgetState::Noninteractive,
        )
        .spacing;
    let footer_height = actions_height + 2.0 * spacing.item_spacing.y + separator_spacing;
    (footer_height * pixels_per_point).ceil() / pixels_per_point
}

#[derive(Clone)]
pub(in crate::gui) struct ReviewCheckpoint {
    state: crate::mkmacro::recording_review::RecordingReviewCheckpoint,
}
#[derive(Default)]
pub(in crate::gui) struct ReviewRuntime {
    pub review_editor_open: bool,
    pub apply_blocker: Option<String>,
    pub preview_active: bool,
    pub playback_active: bool,
    pub macros: Vec<(u64, u64, String)>,
}
#[derive(Default)]
pub(in crate::gui) struct ReviewActions {
    presentation: Option<crate::gui::utility_host::UtilityPresentation>,
    commands: Vec<ReviewIntent>,
}
pub(in crate::gui) enum ReviewIntent {
    Edit(ReviewStepId),
    AppendRecovery,
    Retarget(u64, u64),
    StopPreview,
    Preview(bool),
    Apply,
    Cancel,
    Retired,
}
fn render_review_body(
    ui: &mut eframe::egui::Ui,
    review: &mut RecordingReviewSession,
    runtime: &ReviewRuntime,
) -> Vec<ReviewIntent> {
    let mut cancel = false;
    let mut apply = false;
    let mut edit = None;
    let mut append_recovery = false;
    let mut retarget = None;
    let mut preview_all = false;
    let mut preview_selected = false;
    let mut stop_preview = false;
    let review_editor_open = runtime.review_editor_open;
    let apply_blocker = &runtime.apply_blocker;
    let preview_active = runtime.preview_active;
    let playback_active = runtime.playback_active;
    let footer_labels: &[&str] = if preview_active {
        &["Stop Preview", "Apply", "Cancel"]
    } else {
        &["Play All", "Play Selected Range", "Apply", "Cancel"]
    };
    let footer_height = recording_review_footer_reserved_height(ui, footer_labels);
    let body_max_height = (ui
        .available_rect_before_wrap()
        .intersect(ui.clip_rect())
        .height()
        - footer_height)
        .max(0.0);
    #[cfg(test)]
    let mut last_action = None;
    let body_output = eframe::egui::ScrollArea::vertical()
        .id_salt("mkmacro_recording_review_body")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .max_height(body_max_height)
        .show(ui, |ui| {
            let review = &mut *review;
            let stats = &review.statistics;
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!(
                    "{} raw · {} literal → {} cleaned → {} proposed",
                    stats.raw_event_count,
                    stats.literal_action_count,
                    stats.cleaned_action_count,
                    stats.generated_action_count
                ));
                ui.label(format!(
                    "{:.1}% reduction · {:.2}s",
                    stats.reduction_percent,
                    stats.duration.as_secs_f32()
                ));
            });
            if review.dropped_event_count > 0 {
                semantic_status(
                    ui,
                    StatusTone::Warning,
                    &format!("{} input events were dropped", review.dropped_event_count),
                    None,
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut review.view, RecordingReviewView::Literal, "Literal");
                ui.selectable_value(&mut review.view, RecordingReviewView::Cleaned, "Cleaned");
                ui.selectable_value(&mut review.view, RecordingReviewView::Actions, "Actions");
            });
            ui.label(match review.mode {
                RecordingReviewMode::Generated => "Generated mode",
                RecordingReviewMode::Editable => "Editable mode",
            });
            ui.separator();

            if !review.suggestions.is_empty() {
                ui.collapsing("Smart transformations", |ui| {
                    let suggestions: Vec<_> = review
                        .suggestions
                        .iter()
                        .map(|suggestion| {
                            (
                                suggestion.id,
                                suggestion.description.clone(),
                                suggestion.rationale.clone(),
                                suggestion.confidence,
                                review.enabled_suggestions.contains(&suggestion.id),
                            )
                        })
                        .collect();
                    for (id, description, rationale, confidence, mut enabled) in suggestions {
                        let response = ui.add_enabled(
                            review.mode == RecordingReviewMode::Generated
                                && !review_editor_open,
                            eframe::egui::Checkbox::new(
                                &mut enabled,
                                format!("{description} ({confidence:?})"),
                            ),
                        );
                        response.on_hover_text(rationale.clone());
                        ui.small(rationale);
                        if enabled != review.enabled_suggestions.contains(&id)
                            && let Err(error) = review.toggle_suggestion(id, enabled)
                        {
                            review.message = Some(error.to_string());
                        }
                    }
                });
            }

            if let Some(id) = review.primary
                && let Some(step) = review
                    .proposed_steps()
                    .iter()
                    .find(|step| step.review_id == id)
            {
                ui.collapsing("Selected action details", |ui| {
                    ui.label(provenance_label(step));
                    ui.label(format!(
                        "Delay after: {} ms · Repeat: {}",
                        step.delay_after_ms, step.repeat
                    ));
                    if step.metadata.bookmarked {
                        ui.label("Marker: bookmarked");
                    }
                    if !step.metadata.comment.is_empty() {
                        ui.label(format!("Annotation: {}", step.metadata.comment));
                    }
                    if let Some((first, last)) = review
                        .literal_steps
                        .get(step.source.first)
                        .zip(review.literal_steps.get(step.source.last))
                    {
                        ui.label(format!(
                            "Captured at {:.3}–{:.3}s",
                            first.timestamp_us as f64 / 1_000_000.0,
                            last.timestamp_us as f64 / 1_000_000.0
                        ));
                        if let Some(context) = review
                            .literal_steps
                            .get(step.association_source)
                            .or_else(|| review.literal_steps.get(step.source.first))
                            .and_then(|literal| literal.context.as_ref())
                        {
                            let target = context
                                .window_under_point
                                .as_ref()
                                .unwrap_or(&context.foreground);
                            ui.label(format!(
                                "Window: {} · {} · {}",
                                target.executable, target.title, target.class
                            ));
                        }
                        let click_timestamp =
                            matches!(step.action, crate::mkmacro::MkAction::MouseClick(_))
                                .then(|| {
                                    review.literal_steps[step.source.first..=step.source.last]
                                        .iter()
                                        .find(|literal| {
                                            matches!(
                                                literal.action,
                                                crate::mkmacro::RecordedAction::Click { .. }
                                            )
                                        })
                                        .map(|literal| literal.timestamp_us)
                                })
                                .flatten();
                        if let Some((inspection, click_timestamp)) =
                            click_timestamp.and_then(|timestamp| {
                                review
                                    .click_inspections
                                    .iter()
                                    .min_by_key(|inspection| {
                                        inspection.timestamp_us.abs_diff(timestamp)
                                    })
                                    .filter(|inspection| {
                                        inspection.timestamp_us.abs_diff(timestamp) <= 1_000_000
                                    })
                                    .map(|inspection| (inspection, timestamp))
                            })
                        {
                            let selector = &inspection.info.selector;
                            ui.separator();
                            ui.strong("Detected UI control");
                            ui.label(format!("Type: {:?}", selector.control_type));
                            ui.label(format!("Name: {}", inspection.info.user_facing_name));
                            ui.label(format!(
                                "AutomationId: {}",
                                selector.automation_id.as_deref().unwrap_or("—")
                            ));
                            ui.label(format!(
                                "Class: {}",
                                selector.class_name.as_deref().unwrap_or("—")
                            ));
                            ui.label(format!(
                                "Framework: {}",
                                selector.framework_id.as_deref().unwrap_or("—")
                            ));
                            ui.label(format!(
                                "Supported: {:?}",
                                inspection.info.supported_patterns
                            ));
                            ui.small(format!(
                                "Matched click at {:.3}s",
                                click_timestamp as f64 / 1_000_000.0
                            ));
                        }
                    }
                });
            }
            if !review.notes.is_empty() {
                ui.collapsing("Markers and annotations", |ui| {
                    for note in &review.notes {
                        match note {
                            crate::mkmacro::RecordingNote::Marker { timestamp_us } => {
                                ui.label(format!(
                                    "Marker at {:.3}s",
                                    *timestamp_us as f64 / 1_000_000.0
                                ));
                            }
                            crate::mkmacro::RecordingNote::Annotation {
                                timestamp_us,
                                text,
                            } => {
                                ui.label(format!(
                                    "Annotation at {:.3}s: {text}",
                                    *timestamp_us as f64 / 1_000_000.0
                                ));
                            }
                        }
                    }
                });
            }

            match review.view {
                RecordingReviewView::Literal => {
                    for (index, step) in review.literal_steps.iter().enumerate() {
                        ui.label(format!(
                            "{}. {:?} · +{} ms",
                            index + 1,
                            step.action,
                            step.delay_after_ms
                        ));
                    }
                }
                RecordingReviewView::Cleaned => {
                    for (index, step) in review.cleaned_plan.steps.iter().enumerate() {
                        ui.label(format!(
                            "{}. {} — {}",
                            index + 1,
                            super::action_catalog::action_name(&step.action),
                            provenance_label(step)
                        ));
                    }
                }
                RecordingReviewView::Actions => {
                    let mut selection_request = None;
                    for (index, step) in review.proposed_steps().iter().enumerate() {
                        let selected = review.selection.contains(&step.review_id);
                        #[cfg(test)]
                        let is_last = index + 1 == review.proposed_steps().len();
                        let label = format!(
                            "{}. {} — {}",
                            index + 1,
                            super::action_catalog::action_name(&step.action),
                            super::action_catalog::action_details(&step.action)
                        );
                        #[cfg(test)]
                        let last_label = is_last.then(|| label.clone());
                        let response = ui.selectable_label(selected, label);
                        if response.clicked() {
                            let modifiers = ui.input(|input| input.modifiers);
                            selection_request = Some((
                                step.review_id,
                                modifiers.ctrl || modifiers.command,
                                modifiers.shift,
                            ));
                        }
                        #[cfg(test)]
                        if let Some(label) = last_label {
                            last_action = Some((label, response.id, response.rect));
                        }
                        response.on_hover_text(provenance_label(step));
                    }
                    if let Some((id, toggle, extend)) = selection_request {
                        review.select(id, toggle, extend);
                    }
                }
            }

            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let selected = !review.selection.is_empty();
                if ui
                    .add_enabled(
                        selected && !review_editor_open,
                        eframe::egui::Button::new("Delete selected"),
                    )
                    .clicked()
                    && let Err(error) = review.delete_selected()
                {
                    review.message = Some(error.to_string());
                }
                if ui
                    .add_enabled(
                        selected && !review_editor_open,
                        eframe::egui::Button::new("Trim before"),
                    )
                    .clicked()
                    && let Err(error) = review.trim_before_selection()
                {
                    review.message = Some(error.to_string());
                }
                if ui
                    .add_enabled(
                        selected && !review_editor_open,
                        eframe::egui::Button::new("Trim after"),
                    )
                    .clicked()
                    && let Err(error) = review.trim_after_selection()
                {
                    review.message = Some(error.to_string());
                }
                let one = (review.selection.len() == 1)
                    .then(|| *review.selection.iter().next().unwrap());
                let edit_response = ui.add_enabled(
                    one.is_some() && !review_editor_open,
                    eframe::egui::Button::new("Edit action"),
                );
                #[cfg(test)]
                {
                    update_review_ui_test_state(|state| {
                        state.test_edit = Some((
                            edit_response.rect,
                            ui.clip_rect(),
                            edit_response.enabled(),
                        ));
                    });
                }
                if edit_response.clicked() {
                    edit = one;
                }
                if ui
                    .add_enabled(
                        review.can_undo() && !review_editor_open,
                        eframe::egui::Button::new("Undo review edit"),
                    )
                    .clicked()
                {
                    review.undo();
                }
                if ui
                    .add_enabled(
                        review.can_redo() && !review_editor_open,
                        eframe::egui::Button::new("Redo review edit"),
                    )
                    .clicked()
                {
                    review.redo();
                }
                if ui
                    .add_enabled(
                        !review_editor_open,
                        eframe::egui::Button::new("Reconfigure cleanup"),
                    )
                    .clicked()
                {
                    if review.mode == RecordingReviewMode::Editable {
                        review.reconfigure_confirmation = true;
                    } else {
                        let _ = review.reconfigure(true);
                    }
                }
            });
            if review.reconfigure_confirmation {
                ui.horizontal_wrapped(|ui| {
                    semantic_status(
                        ui,
                        StatusTone::Warning,
                        "Discard manual review edits and rebuild from cleanup settings?",
                        None,
                    );
                    if ui.button("Discard edits").clicked() {
                        let _ = review.reconfigure(true);
                    }
                    if ui.button("Keep editing").clicked() {
                        review.reconfigure_confirmation = false;
                    }
                });
            }
            if let Some(message) = &review.message {
                semantic_status(ui, StatusTone::Error, message, None);
            }
            if let Some(diagnostic) = &review.preview_diagnostic {
                semantic_status(
                    ui,
                    StatusTone::Error,
                    &format!("Preview failed: {}", diagnostic.message),
                    None,
                );
                for (key, value) in &diagnostic.context {
                    ui.small(format!("{key}: {value}"));
                }
            }
            if let Some(state) = review.preview_state {
                let label = match state {
                    crate::mkmacro::RuntimeState::Running => "Previewing",
                    crate::mkmacro::RuntimeState::Paused => "Preview Paused",
                    crate::mkmacro::RuntimeState::Stopping => "Preview Stopping",
                    crate::mkmacro::RuntimeState::Completed => "Preview Completed",
                    crate::mkmacro::RuntimeState::Stopped => "Preview Stopped",
                    crate::mkmacro::RuntimeState::Failed => "Preview Failed",
                    crate::mkmacro::RuntimeState::Idle => "Preview Idle",
                };
                ui.label(label);
            }
            if let Some(blocker) = &apply_blocker {
                if review.message.as_deref() != Some(blocker) {
                    semantic_status(ui, StatusTone::Warning, blocker, None);
                }
                if blocker.contains("original insertion step")
                    && ui
                        .add_enabled(
                            !review_editor_open,
                            eframe::egui::Button::new("Append to end"),
                        )
                        .clicked()
                {
                    append_recovery = true;
                }
                if blocker.contains("target macro") {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Retarget and append:");
                        for macro_item in &runtime.macros {
                            ui.push_id(macro_item.0, |ui| {
                                if ui
                                    .add_enabled(
                                        !review_editor_open,
                                        eframe::egui::Button::new(format!(
                                            "{} (#{})",
                                            macro_item.2, macro_item.0
                                        )),
                                    )
                                    .clicked()
                                {
                                    retarget = Some((macro_item.0, macro_item.1));
                                }
                            });
                        }
                    });
                }
            }
            if review_editor_open {
                ui.small("Finish or cancel the Action Editor before changing this review.");
            }
        });
    ui.separator();
    #[cfg(test)]
    let footer_clip = ui.clip_rect();
    #[cfg(test)]
    let mut footer_buttons = Vec::new();
    let review = &mut *review;
    ui.horizontal_wrapped(|ui| {
        if preview_active {
            let response = ui.button("Stop Preview");
            #[cfg(test)]
            footer_buttons.push(("Stop Preview".to_owned(), response.id, response.rect));
            if response.clicked() {
                stop_preview = true;
            }
        } else {
            let response = ui.add_enabled(
                !review_editor_open
                    && !playback_active
                    && !review.proposed_steps().is_empty(),
                eframe::egui::Button::new("Play All"),
            );
            #[cfg(test)]
            footer_buttons.push(("Play All".to_owned(), response.id, response.rect));
            if response.clicked() {
                preview_all = true;
            }
            let response = ui
                .add_enabled(
                    !review_editor_open
                        && !playback_active
                        && !review.selection.is_empty(),
                    eframe::egui::Button::new("Play Selected Range"),
                )
                .on_hover_text("Plays from the first through the last selected action, including intervening rows");
            #[cfg(test)]
            footer_buttons.push((
                "Play Selected Range".to_owned(),
                response.id,
                response.rect,
            ));
            if response.clicked() {
                preview_selected = true;
            }
        }
        let response = ui.add_enabled(
            !review_editor_open && apply_blocker.is_none(),
            eframe::egui::Button::new("Apply"),
        );
        #[cfg(test)]
        footer_buttons.push(("Apply".to_owned(), response.id, response.rect));
        if response.clicked() {
            apply = true;
        }
        let response =
            ui.add_enabled(!review_editor_open, eframe::egui::Button::new("Cancel"));
        #[cfg(test)]
        {
            update_review_ui_test_state(|state| {
                state.test_cancel = Some((response.rect, ui.clip_rect(), response.enabled()));
            });
        }
        #[cfg(test)]
        footer_buttons.push(("Cancel".to_owned(), response.id, response.rect));
        if response.clicked() {
            cancel = true;
        }
    });
    #[cfg(test)]
    {
        update_review_ui_test_state(|state| {
            state.test_chrome = Some(ReviewChromeObservation {
                body_id: body_output.id,
                body_rect: body_output.inner_rect,
                content_size: body_output.content_size,
                scroll_offset: body_output.state.offset,
                last_action,
                footer_clip,
                footer_buttons,
            });
        });
    }
    #[cfg(not(test))]
    let _ = (body_output, footer_height);

    let mut commands = Vec::new();
    if let Some(id) = edit {
        commands.push(ReviewIntent::Edit(id));
    }
    if append_recovery {
        commands.push(ReviewIntent::AppendRecovery);
    }
    if let Some((id, generation)) = retarget {
        commands.push(ReviewIntent::Retarget(id, generation));
    }
    if stop_preview {
        commands.push(ReviewIntent::StopPreview);
    }
    if preview_all {
        commands.push(ReviewIntent::Preview(false));
    }
    if preview_selected {
        commands.push(ReviewIntent::Preview(true));
    }
    if apply {
        commands.push(ReviewIntent::Apply);
    }
    if cancel {
        commands.push(ReviewIntent::Cancel);
    }
    commands
}

impl crate::gui::utility_window_host::HostedUtilityDialog for RecordingReviewSession {
    const KEY: &'static str = "mkmacro-recording-review";
    const TITLE: &'static str = "Recording Review";
    const SIZE: eframe::egui::Vec2 = eframe::egui::vec2(780.0, 620.0);
    const MINIMUM: eframe::egui::Vec2 = eframe::egui::vec2(320.0, 240.0);
    const SCROLL_NATIVE_WINDOW: bool = false;
    const REGISTER_TARGETS_ON_REPLAY: bool = true;
    type Runtime = ReviewRuntime;
    type Actions = ReviewActions;
    type Checkpoint = ReviewCheckpoint;
    type Command = ReviewIntent;
    fn layer() -> eframe::egui::LayerId {
        eframe::egui::LayerId::new(
            eframe::egui::Order::Middle,
            eframe::egui::Id::new(Self::KEY),
        )
    }
    fn navigation_owner(_: u64) -> crate::gui::jump_mode::ui::NavigationOwner {
        crate::gui::jump_mode::ui::NavigationOwner::Blocked
    }
    fn is_open(&self) -> bool {
        true
    }
    fn session(&self) -> u64 {
        self.epoch()
    }
    fn parent_targets_allowed(&self, _: &ReviewRuntime) -> bool {
        false
    }
    fn parent_input_allowed(&self) -> bool {
        true
    }
    fn native_parent_current(
        &self,
        binding: crate::gui::jump_mode::ui::NavigationViewportBinding,
        ctx: &eframe::egui::Context,
        popup: Option<eframe::egui::LayerId>,
    ) -> bool {
        ctx.viewport_id() == binding.viewport
            && ctx.input(|i| i.focused)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && crate::gui::jump_mode::ui::visible_top_middle_layer(ctx)
                .is_none_or(|layer| layer == binding.base_layer)
            && crate::gui::jump_mode::ui::focused_response_layer(ctx).is_none_or(|layer| {
                layer == binding.base_layer
                    || Some(layer) == popup
                    || layer == eframe::egui::LayerId::background()
            })
    }
    fn popup_layer(
        &self,
        _: &eframe::egui::Context,
        _: eframe::egui::LayerId,
    ) -> Option<eframe::egui::LayerId> {
        None
    }
    fn confirmation_binding(
        &self,
        _: eframe::egui::ViewportId,
        _: u64,
    ) -> Option<crate::gui::jump_mode::ui::NavigationViewportBinding> {
        None
    }
    fn capture(&self) -> ReviewCheckpoint {
        ReviewCheckpoint {
            state: self.checkpoint(),
        }
    }
    fn restore(&mut self, c: ReviewCheckpoint) {
        self.restore_checkpoint(c.state);
    }
    fn render_host(
        &mut self,
        ctx: &eframe::egui::Context,
        _: (
            Option<&crate::gui::jump_mode::ui::JumpModeScope>,
            Option<&crate::gui::jump_mode::ui::JumpModeScope>,
        ),
        _: crate::gui::jump_mode::ui::NavigationOwner,
        allowed: bool,
        _: crate::gui::jump_mode::ui::NavigationOwner,
        first: bool,
        _: u64,
        runtime: &ReviewRuntime,
        child: Option<&mut eframe::egui::Ui>,
        presentation: crate::gui::utility_host::UtilityPresentation,
    ) -> ReviewActions {
        use crate::gui::utility_dialog_size::UtilityDialogSizeWindowExt as _;
        let mut result = ReviewActions::default();
        #[cfg(test)]
        reset_review_ui_test_state();
        let mut open = true;
        let mut body = |ui: &mut eframe::egui::Ui| {
            let (button, next) =
                crate::gui::utility_host::presentation_button(ui, presentation, allowed);
            #[cfg(test)]
            {
                update_review_ui_test_state(|state| {
                    state.test_host_button = Some((button.rect, ui.clip_rect(), button.enabled()));
                });
            }
            if first && !ctx.will_discard() && button.clicked() {
                result.presentation = Some(next);
            }
            ui.add_enabled_ui(allowed, |ui| {
                result.commands = render_review_body(ui, self, runtime);
            });
        };
        if let Some(ui) = child {
            body(ui);
        } else {
            let id = eframe::egui::Id::new(Self::KEY);
            eframe::egui::Window::new(Self::TITLE).id(id).show_utility(
                ctx,
                Self::KEY,
                id,
                Some(&mut open),
                crate::gui::utility_dialog_size::UtilityWindowSizeRecipe::outer(Self::SIZE)
                    .with_minimum(Self::MINIMUM),
                body,
            );
        }
        if !open && !runtime.review_editor_open {
            result.commands.push(ReviewIntent::Cancel);
        }
        if !open && runtime.review_editor_open && first && !ctx.will_discard() {
            self.message = Some(
                "Finish or cancel the Action Editor before closing Recording Review.".into(),
            );
        }
        if !first || ctx.will_discard() {
            result.commands.clear();
            result.presentation = None;
        }
        result
    }
    fn host_request(
        actions: &ReviewActions,
    ) -> Option<crate::gui::utility_host::UtilityPresentation> {
        actions.presentation
    }
    fn closed_command() -> ReviewIntent {
        ReviewIntent::Retired
    }
    fn command_closes(_: &ReviewIntent) -> bool {
        false
    }
    fn complete_actions(
        &mut self,
        actions: ReviewActions,
        _: Option<usize>,
    ) -> Vec<ReviewIntent> {
        actions.commands
    }
    #[cfg(test)]
    fn test_button(
        _: &ReviewActions,
    ) -> Option<(eframe::egui::Rect, eframe::egui::Rect, bool)> {
        None
    }
}

#[cfg(test)]
fn show(ctx: &eframe::egui::Context, dialog: &mut MkMacroDialog) {
    use crate::gui::utility_window_host::HostedUtilityDialog as _;
    let runtime = ReviewRuntime {
        review_editor_open: dialog.action_editor.review_editing_id().is_some(),
        apply_blocker: dialog.recording_review_apply_blocker(),
        ..Default::default()
    };
    if let Some(review) = &mut dialog.recording_review {
        let _ = review.render_host(
            ctx,
            (None, None),
            crate::gui::jump_mode::ui::NavigationOwner::Blocked,
            true,
            crate::gui::jump_mode::ui::NavigationOwner::Blocked,
            true,
            0,
            &runtime,
            None,
            crate::gui::utility_host::UtilityPresentation::Docked,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{
        ClickInspection, ClipboardObservation, MkAction, MkDelayPayload, MkKey, MkRecorderSettings,
        MkUiControlType, MkUiSelector, ObservationBaseline, RecordedAction, RecordedStep,
        RecordingNote, RecordingPlan, RecordingProvenance, RecordingResult, RecordingSourceSpan,
        RecordingSuggestion, RecordingSuggestionId, RecordingSuggestionKind, RecordingTarget,
        SensitiveClipboardText, SuggestionConfidence, UiElementInfo, WindowContext,
        WindowObservation, WindowObservationKind, executor::fake::FakeBackend,
    };
    use std::{
        collections::BTreeSet,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn planned(id: u64, source: usize) -> PlannedStep {
        PlannedStep {
            review_id: ReviewStepId(id),
            source: RecordingSourceSpan {
                first: source,
                last: source,
            },
            association_source: source,
            provenance: RecordingProvenance::Literal,
            action: MkAction::Delay(MkDelayPayload::default()),
            enabled: true,
            breakpoint: false,
            delay_after_ms: 0,
            repeat: 1,
            on_error: crate::mkmacro::MkErrorPolicy::Stop,
            metadata: Default::default(),
        }
    }

    fn click_planned(id: u64, source: usize) -> PlannedStep {
        PlannedStep {
            action: MkAction::MouseClick(crate::mkmacro::MkMousePayload {
                target: crate::mkmacro::MkCoordinateTarget::Screen {
                    point: crate::mkmacro::MkPoint { x: 4, y: 5 },
                },
                button: crate::mkmacro::MkMouseButton::Left,
                clicks: 1,
            }),
            ..planned(id, source)
        }
    }

    fn execute_preview_plan(plan: &RecordingPlan, ticket: u64) -> Vec<String> {
        let target = crate::mkmacro::MkMacro {
            id: 7,
            name: "preview".into(),
            description: String::new(),
            enabled: true,
            hotkey: None,
            hotkey_scope: Default::default(),
            folder_id: None,
            playback: Default::default(),
            signature: Default::default(),
            steps: crate::mkmacro::materialize_plan(plan, 0),
        };
        let document = crate::mkmacro::MkMacroDocument {
            macros: vec![target],
            ..Default::default()
        };
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = crate::mkmacro::MkMacroStore::open(directory.path()).unwrap();
        let fake = Arc::new(FakeBackend::default());
        let runtime = crate::mkmacro::MacroRuntime::new(Arc::new(store), fake.clone().backends());
        runtime.preview(&document, 7, ticket).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = runtime.snapshot();
            if matches!(
                snapshot.state,
                crate::mkmacro::RuntimeState::Completed
                    | crate::mkmacro::RuntimeState::Failed
                    | crate::mkmacro::RuntimeState::Stopped
            ) {
                assert_eq!(snapshot.state, crate::mkmacro::RuntimeState::Completed);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "recording preview did not finish"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        fake.events()
    }

    #[test]
    fn selected_preview_spans_first_through_last_selected_row() {
        let mut recording = result();
        recording.plan.steps.extend([planned(4, 3), planned(5, 4)]);
        recording.suggestions.clear();
        let mut review = RecordingReviewSession::new(recording);
        let ids: Vec<_> = review
            .proposed_steps()
            .iter()
            .map(|step| step.review_id)
            .collect();
        let all_sources: Vec<_> = review
            .proposed_steps()
            .iter()
            .map(|step| step.source.first)
            .collect();
        review.select(ids[1], false, false);
        review.select(ids[3], true, false);
        let preview = review.preview_plan(true).unwrap();
        assert_eq!(preview.steps.len(), 3);
        assert_eq!(
            preview
                .steps
                .iter()
                .map(|step| step.source.first)
                .collect::<Vec<_>>(),
            all_sources[1..=3]
        );
        assert_eq!(review.preview_plan(false).unwrap().steps.len(), 5);
    }

    #[test]
    fn selected_preview_executes_the_contiguous_min_through_max_range() {
        let mut recording = result();
        recording.suggestions.clear();
        recording.plan.steps = ["zero", "one", "two", "three", "four"]
            .into_iter()
            .enumerate()
            .map(|(index, text)| PlannedStep {
                action: MkAction::Text(crate::mkmacro::MkTextPayload {
                    text: text.into(),
                    mode: crate::mkmacro::MkTextMode::Type,
                }),
                ..planned(index as u64 + 1, index)
            })
            .collect();
        let mut review = RecordingReviewSession::new(recording);
        let ids: Vec<_> = review
            .proposed_steps()
            .iter()
            .map(|step| step.review_id)
            .collect();
        review.select(ids[1], false, false);
        review.select(ids[3], true, false);
        let preview_plan = review.preview_plan(true).unwrap();
        assert_eq!(
            execute_preview_plan(&preview_plan, 501),
            ["text:one", "text:two", "text:three"]
        );
        assert_eq!(
            execute_preview_plan(&review.preview_plan(false).unwrap(), 502),
            [
                "text:zero",
                "text:one",
                "text:two",
                "text:three",
                "text:four"
            ]
        );
    }

    #[test]
    fn review_observes_diagnostics_only_for_its_exact_preview_ticket() {
        let mut review = RecordingReviewSession::new(result());
        review.preview_ticket = Some(701);
        let diagnostic = crate::mkmacro::ExecutionDiagnostic::new(
            crate::mkmacro::DiagnosticKind::Backend,
            "preview failed",
        );
        let snapshot = |ticket| crate::mkmacro::RuntimeSnapshot {
            state: crate::mkmacro::RuntimeState::Failed,
            origin: crate::mkmacro::RuntimeOrigin::RecordingPreview { ticket },
            latest_failure: Some(diagnostic.clone()),
            ..Default::default()
        };

        review.observe_preview(&snapshot(700));
        assert!(review.preview_state.is_none());
        assert!(review.preview_diagnostic.is_none());

        review.observe_preview(&snapshot(701));
        assert_eq!(
            review.preview_state,
            Some(crate::mkmacro::RuntimeState::Failed)
        );
        assert_eq!(review.preview_diagnostic, Some(diagnostic));
    }

    fn result() -> RecordingResult {
        let plan = RecordingPlan {
            steps: vec![click_planned(1, 0), click_planned(2, 1), planned(3, 2)],
        };
        RecordingResult {
            target: RecordingTarget {
                macro_id: 7,
                macro_generation: Some(1),
                insertion_anchor_step_id: Some(8),
                insertion_anchor_generation: None,
            },
            literal_steps: vec![],
            suggestions: vec![RecordingSuggestion {
                id: RecordingSuggestionId(1),
                kind: RecordingSuggestionKind::RepeatedClick,
                confidence: SuggestionConfidence::High,
                source_span: RecordingSourceSpan { first: 0, last: 1 },
                description: "combine".into(),
                rationale: "test".into(),
                enabled_by_default: true,
                replacement: vec![click_planned(0, 0)].into(),
            }],
            plan,
            clipboard_observations: vec![],
            click_inspections: vec![],
            window_observations: vec![],
            notes: vec![],
            dropped_event_count: 4,
            capture_duration: Duration::from_secs(2),
            raw_event_count: 12,
        }
    }

    #[test]
    fn rejected_review_frame_restores_editable_state_without_losing_transient_preview() {
        use crate::gui::utility_window_host::HostedUtilityDialog as _;
        let mut review = RecordingReviewSession::new(result());
        let generated = review.proposal_plan();
        let baseline = review.cleaned_plan.clone();
        review.preview_ticket = Some(42);
        let checkpoint = review.capture();
        let id = review.proposed_steps()[0].review_id;
        review.select(id, false, false);
        review.delete_selected().unwrap();
        crate::gui::utility_window_host::HostedUtilityDialog::restore(&mut review, checkpoint);
        assert_eq!(review.proposal_plan(), generated);
        assert_eq!(review.cleaned_plan, baseline);
        assert!(review.selection.is_empty());
        assert!(!review.can_undo());
        assert_eq!(review.preview_ticket, Some(42));
    }

    const REVIEW_FOOTER_LABELS: [&str; 4] = ["Play All", "Play Selected Range", "Apply", "Cancel"];

    #[test]
    fn mkmacro_review_chrome_keeps_long_body_above_native_footer_without_commit() {
        use eframe::egui::accesskit::{NodeId, Role};

        #[derive(Clone)]
        struct FooterButton {
            label: String,
            id: eframe::egui::Id,
            response_rect: eframe::egui::Rect,
            accesskit_rect: eframe::egui::Rect,
        }

        #[derive(Clone)]
        struct Layout {
            body_id: eframe::egui::Id,
            body_rect: eframe::egui::Rect,
            content_size: eframe::egui::Vec2,
            scroll_offset: eframe::egui::Vec2,
            last_action: (String, eframe::egui::Id, eframe::egui::Rect),
            footer_clip: eframe::egui::Rect,
            footer_buttons: Vec<FooterButton>,
        }

        fn same_rect(left: eframe::egui::Rect, right: eframe::egui::Rect) -> bool {
            (left.min.x - right.min.x).abs() < 0.5
                && (left.min.y - right.min.y).abs() < 0.5
                && (left.max.x - right.max.x).abs() < 0.5
                && (left.max.y - right.max.y).abs() < 0.5
        }

        fn response_node_bounds(
            output: &eframe::egui::FullOutput,
            response_id: eframe::egui::Id,
            label: &str,
        ) -> Option<eframe::egui::Rect> {
            let node_id = NodeId(response_id.value());
            let (_, node) = output
                .platform_output
                .accesskit_update
                .as_ref()?
                .nodes
                .iter()
                .find(|(id, _)| *id == node_id)?;
            if node.role() != Role::Button || node.label() != Some(label) {
                return None;
            }
            let bounds = node.bounds()?;
            Some(eframe::egui::Rect::from_min_max(
                eframe::egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                eframe::egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
            ))
        }

        fn same_layout(left: &Layout, right: &Layout) -> bool {
            left.body_id == right.body_id
                && same_rect(left.body_rect, right.body_rect)
                && (left.content_size - right.content_size).length() < 0.5
                && (left.scroll_offset - right.scroll_offset).length() < 0.5
                && left.last_action.0 == right.last_action.0
                && left.last_action.1 == right.last_action.1
                && same_rect(left.last_action.2, right.last_action.2)
                && same_rect(left.footer_clip, right.footer_clip)
                && left.footer_buttons.len() == right.footer_buttons.len()
                && left
                    .footer_buttons
                    .iter()
                    .zip(&right.footer_buttons)
                    .all(|(left, right)| {
                        left.label == right.label
                            && left.id == right.id
                            && same_rect(left.response_rect, right.response_rect)
                            && same_rect(left.accesskit_rect, right.accesskit_rect)
                    })
        }

        fn layout_from_observation(
            observation: &ReviewChromeObservation,
            latest_footer_nodes: &[Option<(eframe::egui::Id, eframe::egui::Rect)>],
        ) -> Option<Layout> {
            if observation.footer_buttons.len() != REVIEW_FOOTER_LABELS.len()
                || !observation
                    .footer_buttons
                    .iter()
                    .zip(REVIEW_FOOTER_LABELS)
                    .all(|((label, _, _), expected)| label == expected)
            {
                return None;
            }
            let mut footer_buttons = Vec::with_capacity(REVIEW_FOOTER_LABELS.len());
            for (index, (label, id, response_rect)) in observation.footer_buttons.iter().enumerate()
            {
                let (node_id, accesskit_rect) = latest_footer_nodes.get(index)?.as_ref()?;
                if node_id != id {
                    return None;
                }
                footer_buttons.push(FooterButton {
                    label: label.clone(),
                    id: *id,
                    response_rect: *response_rect,
                    accesskit_rect: *accesskit_rect,
                });
            }
            Some(Layout {
                body_id: observation.body_id,
                body_rect: observation.body_rect,
                content_size: observation.content_size,
                scroll_offset: observation.scroll_offset,
                last_action: observation.last_action.clone()?,
                footer_clip: observation.footer_clip,
                footer_buttons,
            })
        }

        fn frame_layout(
            output: &eframe::egui::FullOutput,
            observation: Option<&ReviewChromeObservation>,
            latest_footer_nodes: &mut [Option<(eframe::egui::Id, eframe::egui::Rect)>],
        ) -> Option<Layout> {
            let observation = observation?;
            for (index, (label, id, _)) in observation.footer_buttons.iter().enumerate() {
                let Some(slot) = latest_footer_nodes.get_mut(index) else {
                    continue;
                };
                if let Some((old_id, _)) = *slot
                    && old_id != *id
                {
                    *slot = None;
                }
                if let Some(bounds) = response_node_bounds(output, *id, label) {
                    *slot = Some((*id, bounds));
                }
            }
            layout_from_observation(observation, latest_footer_nodes)
        }

        let directory = tempfile::tempdir().unwrap();
        let (store, _) = crate::mkmacro::MkMacroStore::open(directory.path()).unwrap();
        let mut dialog = MkMacroDialog::new(Arc::new(store));
        let mut recording = result();
        recording.suggestions.clear();
        recording.plan.steps = (0..64)
            .map(|index| planned(index + 1, index as usize))
            .collect();
        dialog.recording_review = Some(RecordingReviewSession::new(recording));

        let draft_before = dialog.draft.clone();
        let baseline_before = dialog.baseline.clone();
        let persisted_before = dialog.store.snapshot();
        let revision_before = dialog.draft_revision();
        let dirty_before = dialog.dirty;
        let conflict_before = dialog.conflict;
        let selected_before = dialog.selected_macro_id;
        let review_before = dialog.recording_review.as_ref().map(|review| {
            (
                review.target,
                review.literal_steps.clone(),
                review.cleaned_plan.clone(),
                review.proposed_steps().to_vec(),
                review.mode,
                review.view,
                review.selection.clone(),
                review.primary,
                review.preview_ticket,
                review.preview_state,
                review.preview_diagnostic.clone(),
            )
        });

        let context = eframe::egui::Context::default();
        context.enable_accesskit();
        context.style_mut_of(context.theme(), |style| {
            style.override_font_id = Some(eframe::egui::FontId::new(
                22.0,
                eframe::egui::FontFamily::Proportional,
            ));
        });
        let screen_rect = eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(680.0, 430.0),
        );
        let input = || eframe::egui::RawInput {
            screen_rect: Some(screen_rect),
            ..Default::default()
        };

        let mut latest_footer_nodes = vec![None; REVIEW_FOOTER_LABELS.len()];
        let mut previous_layout: Option<Layout> = None;
        let mut settled_initial_layout: Option<Layout> = None;
        for _ in 0..8 {
            let output = context.run_ui(input(), |ctx| show(ctx, &mut dialog));
            let observation = recording_review_test_state().test_chrome;
            let current_layout =
                frame_layout(&output, observation.as_ref(), &mut latest_footer_nodes);
            if let (Some(previous), Some(current)) = (&previous_layout, &current_layout)
                && same_layout(previous, current)
            {
                settled_initial_layout = current_layout.clone();
            }
            previous_layout = current_layout;
            output.drop_without_applying_deltas();
        }

        let mut requested_scroll = false;
        if let Some(layout) = &settled_initial_layout
            && let Some(mut state) =
                eframe::egui::scroll_area::State::load(&context, layout.body_id)
        {
            state.offset.y = (layout.content_size.y - layout.body_rect.height()).max(0.0);
            state.store(&context, layout.body_id);
            requested_scroll = true;
        }

        let mut previous_scrolled_layout: Option<Layout> = None;
        let mut settled_scrolled_layout: Option<Layout> = None;
        for _ in 0..8 {
            let output = context.run_ui(input(), |ctx| show(ctx, &mut dialog));
            let observation = recording_review_test_state().test_chrome;
            let current_layout =
                frame_layout(&output, observation.as_ref(), &mut latest_footer_nodes);
            if let (Some(previous), Some(current)) = (&previous_scrolled_layout, &current_layout)
                && same_layout(previous, current)
            {
                settled_scrolled_layout = current_layout.clone();
            }
            previous_scrolled_layout = current_layout;
            output.drop_without_applying_deltas();
        }

        let scroll_state_matches = settled_scrolled_layout.as_ref().is_some_and(|layout| {
            eframe::egui::scroll_area::State::load(&context, layout.body_id).is_some_and(|state| {
                let max_scroll = (layout.content_size.y - layout.body_rect.height()).max(0.0);
                state.offset == layout.scroll_offset
                    && state.offset.y > 0.0
                    && state.offset.y <= max_scroll + 0.5
            })
        });
        let unchanged = dialog.draft == draft_before
            && dialog.baseline == baseline_before
            && dialog.store.snapshot() == persisted_before
            && dialog.draft_revision() == revision_before
            && dialog.dirty == dirty_before
            && dialog.conflict == conflict_before
            && dialog.selected_macro_id == selected_before
            && dialog.recording_review.as_ref().map(|review| {
                (
                    review.target,
                    review.literal_steps.clone(),
                    review.cleaned_plan.clone(),
                    review.proposed_steps().to_vec(),
                    review.mode,
                    review.view,
                    review.selection.clone(),
                    review.primary,
                    review.preview_ticket,
                    review.preview_state,
                    review.preview_diagnostic.clone(),
                )
            }) == review_before;

        assert!(
            unchanged,
            "review layout and scrolling do not commit or alter its plan"
        );
        assert!(
            requested_scroll,
            "the native body ScrollArea accepted its saved state"
        );
        let initial =
            settled_initial_layout.expect("the review settles with native footer controls");
        let scrolled = settled_scrolled_layout
            .expect("the long action list reaches a settled scroll position");
        assert!(initial.body_rect.is_positive());
        assert!(screen_rect.contains_rect(initial.body_rect));
        assert!(screen_rect.contains_rect(initial.footer_clip));
        assert!(initial.content_size.y > initial.body_rect.height());
        assert!(initial.scroll_offset.y.abs() <= 0.5);
        for button in &initial.footer_buttons {
            assert!(initial.footer_clip.contains_rect(button.response_rect));
            assert!(screen_rect.contains_rect(button.response_rect));
            assert!(screen_rect.contains_rect(button.accesskit_rect));
            assert!(same_rect(button.response_rect, button.accesskit_rect));
            assert!(initial.body_rect.bottom() <= button.response_rect.top());
        }
        assert!(
            scroll_state_matches,
            "the saved native body offset remains legal after settling"
        );
        let max_scroll = (scrolled.content_size.y - scrolled.body_rect.height()).max(0.0);
        assert!(scrolled.scroll_offset.y > 0.0);
        assert!(scrolled.scroll_offset.y <= max_scroll + 0.5);
        assert!(scrolled.body_rect.contains_rect(scrolled.last_action.2));
        assert!(
            scrolled
                .footer_clip
                .contains_rect(scrolled.footer_buttons[0].response_rect)
        );
        assert!(scrolled.body_rect.bottom() <= scrolled.footer_buttons[0].response_rect.top());
        assert!(scrolled.last_action.0.starts_with("64. "));
        assert!(same_rect(initial.body_rect, scrolled.body_rect));
    }

    fn suggestion(
        id: u64,
        confidence: SuggestionConfidence,
        enabled_by_default: bool,
        source: usize,
    ) -> RecordingSuggestion {
        RecordingSuggestion {
            id: RecordingSuggestionId(id),
            kind: RecordingSuggestionKind::RepeatedClick,
            confidence,
            source_span: RecordingSourceSpan {
                first: source,
                last: source,
            },
            description: format!("suggestion {id}"),
            rationale: "test".into(),
            enabled_by_default,
            replacement: vec![planned(0, source)].into(),
        }
    }

    fn freeze_recording(secret: &str) -> RecordingResult {
        let mut recording = result();
        recording.plan = RecordingPlan {
            steps: vec![PlannedStep {
                action: MkAction::Hotkey(vec![MkKey::LeftControl, MkKey::Character("V".into())]),
                ..planned(1, 0)
            }],
        };
        recording.clipboard_observations = vec![ClipboardObservation {
            timestamp_us: 10,
            text: SensitiveClipboardText::new(secret.into()),
        }];
        recording.suggestions = crate::mkmacro::discover_suggestions(
            &recording.plan,
            &MkRecorderSettings::default(),
            &ObservationBaseline::default(),
            &[],
            &recording.clipboard_observations,
            &[(0, 10)],
        );
        recording
    }

    #[test]
    fn confidence_defaults_are_applied_only_when_producer_marks_them_safe() {
        let mut recording = result();
        recording.suggestions = vec![
            suggestion(1, SuggestionConfidence::High, true, 0),
            suggestion(2, SuggestionConfidence::Low, false, 2),
        ];
        let review = RecordingReviewSession::new(recording);

        assert!(
            review
                .enabled_suggestions
                .contains(&RecordingSuggestionId(1))
        );
        assert!(
            !review
                .enabled_suggestions
                .contains(&RecordingSuggestionId(2))
        );
        assert_eq!(review.suggestions[0].confidence, SuggestionConfidence::High);
        assert_eq!(review.suggestions[1].confidence, SuggestionConfidence::Low);

        let frozen = RecordingReviewSession::new(freeze_recording("never default this"));
        assert_eq!(frozen.suggestions.len(), 1);
        assert_eq!(frozen.suggestions[0].confidence, SuggestionConfidence::High);
        assert!(!frozen.suggestions[0].enabled_by_default);
        assert!(frozen.enabled_suggestions.is_empty());
        assert!(matches!(
            frozen.proposed_steps()[0].action,
            MkAction::Hotkey(_)
        ));
    }

    #[test]
    fn generated_toggle_rebuilds_and_manual_edit_freezes_until_confirmed() {
        let mut review = RecordingReviewSession::new(result());
        assert_eq!(review.proposed_steps().len(), 2);
        review
            .toggle_suggestion(RecordingSuggestionId(1), false)
            .unwrap();
        assert_eq!(review.proposed_steps().len(), 3);
        let id = review.proposed_steps()[1].review_id;
        review.select(id, false, false);
        review.delete_selected().unwrap();
        assert_eq!(review.mode, RecordingReviewMode::Editable);
        assert_eq!(review.proposed_steps().len(), 2);
        assert!(matches!(
            review.toggle_suggestion(RecordingSuggestionId(1), true),
            Err(RecordingReviewError::ManualEditsRequireConfirmation)
        ));
        assert!(review.undo());
        assert_eq!(review.proposed_steps().len(), 3);
        assert!(matches!(
            review.reconfigure(false),
            Err(RecordingReviewError::ManualEditsRequireConfirmation)
        ));
        review.reconfigure(true).unwrap();
        assert_eq!(review.mode, RecordingReviewMode::Generated);
    }

    #[test]
    fn trim_and_edit_are_local_and_literal_baseline_is_immutable() {
        let mut review = RecordingReviewSession::new(result());
        review
            .toggle_suggestion(RecordingSuggestionId(1), false)
            .unwrap();
        let literal = review.literal_steps.clone();
        let middle = review.proposed_steps()[1].review_id;
        review.select(middle, false, false);
        review.trim_before_selection().unwrap();
        assert_eq!(review.proposed_steps().len(), 2);
        let id = review.proposed_steps()[0].review_id;
        let mut edited = review.step_for_editor(id).unwrap();
        edited.repeat = 4;
        review.replace_step(id, &edited).unwrap();
        assert_eq!(review.proposed_steps()[0].repeat, 4);
        assert_eq!(review.literal_steps, literal);
        assert_eq!(review.dropped_event_count, 4);
    }

    #[test]
    fn multiselect_delete_trim_after_and_local_history_are_reversible() {
        let mut recording = result();
        recording.suggestions.clear();
        recording.plan.steps.extend([planned(4, 3), planned(5, 4)]);
        let mut review = RecordingReviewSession::new(recording);
        let original = review.proposed_steps().to_vec();
        let ids: Vec<_> = original.iter().map(|step| step.review_id).collect();

        review.select(ids[1], false, false);
        review.select(ids[3], true, false);
        review.delete_selected().unwrap();
        assert_eq!(
            review
                .proposed_steps()
                .iter()
                .map(|step| step.source.first)
                .collect::<Vec<_>>(),
            vec![0, 2, 4]
        );
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), original);
        assert_eq!(review.selection, BTreeSet::from([ids[1], ids[3]]));
        assert_eq!(review.primary, Some(ids[3]));
        assert!(review.redo());
        assert_eq!(
            review.proposed_steps(),
            [
                original[0].clone(),
                original[2].clone(),
                original[4].clone()
            ]
        );

        assert!(review.undo());
        review.select(ids[2], false, false);
        review.trim_after_selection().unwrap();
        assert_eq!(review.proposed_steps(), &original[..=2]);
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), original);
        assert!(review.redo());
        assert_eq!(review.proposed_steps(), &original[..=2]);

        assert!(review.undo());
        review.select(ids[2], false, false);
        review.trim_before_selection().unwrap();
        assert_eq!(review.proposed_steps(), &original[2..]);
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), original);
        assert!(review.redo());
        assert_eq!(review.proposed_steps(), &original[2..]);

        assert!(review.undo());
        let mut edited = review.step_for_editor(ids[2]).unwrap();
        edited.delay_after_ms = 777;
        review.replace_step(ids[2], &edited).unwrap();
        assert_eq!(review.proposed_steps()[2].delay_after_ms, 777);
        assert!(!review.can_redo());
        assert!(review.undo());
        assert_eq!(review.proposed_steps(), original);
        assert!(review.redo());
        assert_eq!(review.proposed_steps()[2].delay_after_ms, 777);
    }

    #[test]
    fn reconfigure_restores_generated_plan_and_preserves_cached_baselines() {
        let mut recording = result();
        recording.literal_steps = (0..4)
            .map(|index| RecordedStep {
                timestamp_us: index * 10,
                delay_after_ms: 0,
                action: RecordedAction::Click {
                    button: crate::mkmacro::MouseButton::Left,
                    x: index as i32,
                    y: 0,
                    count: 1,
                },
                context: None,
            })
            .collect();
        let mut review = RecordingReviewSession::new(recording);
        let literal = review.literal_steps.clone();
        let cleaned = review.cleaned_plan.clone();
        let generated = review.proposed_steps().to_vec();
        let initial_statistics = review.statistics.clone();
        assert_eq!(initial_statistics.reduction_count, 2);
        assert_eq!(initial_statistics.reduction_percent, 50.0);

        review
            .toggle_suggestion(RecordingSuggestionId(1), false)
            .unwrap();
        assert_eq!(review.statistics.generated_action_count, 3);
        assert_eq!(review.statistics.reduction_count, 1);
        assert_eq!(review.statistics.reduction_percent, 25.0);
        review
            .toggle_suggestion(RecordingSuggestionId(1), true)
            .unwrap();
        assert_eq!(review.statistics, initial_statistics);

        let id = review.proposed_steps()[0].review_id;
        review.select(id, false, false);
        review.delete_selected().unwrap();
        assert_eq!(review.statistics.raw_event_count, 12);
        assert_eq!(review.statistics.literal_action_count, 4);
        assert_eq!(review.statistics.cleaned_action_count, 3);
        assert_eq!(review.statistics.generated_action_count, 1);
        assert_eq!(review.statistics.reduction_count, 3);
        assert_eq!(review.statistics.reduction_percent, 75.0);
        assert_eq!(review.literal_steps, literal);
        assert_eq!(review.cleaned_plan, cleaned);

        review.reconfigure(true).unwrap();
        assert_eq!(review.mode, RecordingReviewMode::Generated);
        assert_eq!(review.proposed_steps(), generated);
        assert_eq!(review.statistics, initial_statistics);
        assert!(!review.can_undo());
        assert!(!review.can_redo());
    }

    #[test]
    fn clearing_sensitive_review_observations_removes_every_transient_payload() {
        let mut recording = freeze_recording("secret");
        recording.clipboard_observations = vec![ClipboardObservation {
            timestamp_us: 1,
            text: SensitiveClipboardText::new("secret".into()),
        }];
        recording.click_inspections = vec![ClickInspection {
            timestamp_us: 2,
            info: UiElementInfo {
                selector: MkUiSelector {
                    automation_id: None,
                    name: None,
                    control_type: None,
                    class_name: None,
                    framework_id: None,
                    ancestor_path: Vec::new(),
                },
                user_facing_name: "private control".into(),
                target_executable: "app.exe".into(),
                supported_patterns: Default::default(),
                bounds: None,
            },
        }];
        recording.window_observations = vec![WindowObservation {
            timestamp_us: 3,
            source_hint: Some(0),
            kind: WindowObservationKind::Foreground,
            window: WindowContext {
                title: "private title".into(),
                ..Default::default()
            },
            visible_top_level: true,
        }];
        recording.notes = vec![RecordingNote::Annotation {
            timestamp_us: 4,
            text: "private note".into(),
        }];
        let mut review = RecordingReviewSession::new(recording);

        review.clear_sensitive();

        assert!(review.clipboard_observations.is_empty());
        assert!(review.click_inspections.is_empty());
        assert!(review.window_observations.is_empty());
        assert!(review.notes.is_empty());
        assert!(review.proposed_steps().is_empty());
    }

    #[test]
    fn successful_uia_inspection_is_review_metadata_and_never_rewrites_the_click() {
        let mut recording = result();
        recording.plan = RecordingPlan {
            steps: vec![PlannedStep {
                action: MkAction::MouseClick(crate::mkmacro::MkMousePayload {
                    target: crate::mkmacro::MkCoordinateTarget::Screen {
                        point: crate::mkmacro::MkPoint { x: 4, y: 5 },
                    },
                    button: crate::mkmacro::MkMouseButton::Left,
                    clicks: 1,
                }),
                ..planned(1, 0)
            }],
        };
        recording.suggestions.clear();
        recording.literal_steps = vec![RecordedStep {
            timestamp_us: 10,
            delay_after_ms: 0,
            action: RecordedAction::Click {
                button: crate::mkmacro::MouseButton::Left,
                x: 4,
                y: 5,
                count: 1,
            },
            context: None,
        }];
        recording.click_inspections = vec![ClickInspection {
            timestamp_us: 10,
            info: UiElementInfo {
                selector: MkUiSelector {
                    automation_id: Some("save".into()),
                    name: Some("Save".into()),
                    control_type: Some(MkUiControlType::Button),
                    class_name: None,
                    framework_id: None,
                    ancestor_path: Vec::new(),
                },
                user_facing_name: "Save".into(),
                target_executable: "app.exe".into(),
                supported_patterns: Default::default(),
                bounds: None,
            },
        }];

        let review = RecordingReviewSession::new(recording);
        assert_eq!(review.click_inspections.len(), 1);
        assert_eq!(
            review.click_inspections[0]
                .info
                .selector
                .automation_id
                .as_deref(),
            Some("save")
        );
        assert!(matches!(
            review.proposed_steps()[0].action,
            MkAction::MouseClick(_)
        ));
        assert!(!review.proposed_steps().iter().any(|step| matches!(
            step.action,
            MkAction::UiInvoke(_)
                | MkAction::UiSetValue { .. }
                | MkAction::UiReadValue { .. }
                | MkAction::UiToggle(_)
                | MkAction::UiSelect(_)
                | MkAction::UiFocus(_)
                | MkAction::UiWait(_)
        )));
    }
}
