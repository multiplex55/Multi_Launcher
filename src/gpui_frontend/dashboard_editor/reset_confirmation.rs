use super::*;
use std::cell::Cell;
use std::rc::Rc;
mod hints;
pub(super) use hints::ReviewJump;

use multi_launcher::dashboard::config::SlotConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlotReview {
    Reset(SlotToken),
    Remove(SlotToken),
}

impl SlotReview {
    fn needs_dialog(self, require_confirm_destructive: bool) -> bool {
        matches!(self, Self::Remove(_)) || require_confirm_destructive
    }

    fn reset_is_current(
        self,
        selected: Option<SlotToken>,
        opened_with_dialog: bool,
        current_policy: bool,
        pending: bool,
    ) -> bool {
        matches!(self, Self::Reset(token) if selected == Some(token))
            && opened_with_dialog == current_policy
            && !pending
    }

    fn surface(self) -> &'static str {
        match self {
            Self::Reset(_) => "dashboard-widget-reset",
            Self::Remove(_) => "dashboard-slot-remove",
        }
    }

    fn context(self) -> &'static str {
        match self {
            Self::Reset(_) => "DashboardWidgetReset",
            Self::Remove(_) => "DashboardSlotRemove",
        }
    }

    fn confirm_label(self) -> &'static str {
        match self {
            Self::Reset(_) => "Confirm",
            Self::Remove(_) => "Remove",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Reset(_) => "Reset widget settings",
            Self::Remove(_) => "Remove this slot from the dashboard?",
        }
    }

    fn token(self) -> SlotToken {
        match self {
            Self::Reset(token) | Self::Remove(token) => token,
        }
    }
}

/// The displayed label is not unique. The checked draft token identifies
/// the row, and the reviewed configuration must still belong to that token.
pub(super) struct RemoveTarget {
    pub(super) token: SlotToken,
    pub(super) expected: SlotConfig,
}

impl RemoveTarget {
    pub(super) fn title(&self) -> String {
        let label = self.expected.id.as_deref().unwrap_or(&self.expected.widget);
        format!("Remove slot '{label}'?")
    }

    pub(super) fn remove(&self, draft: &mut DashboardDraft) -> anyhow::Result<()> {
        anyhow::ensure!(
            draft
                .slots()
                .iter()
                .any(|row| row.token == self.token && row.slot == self.expected),
            "Dashboard slot changed"
        );
        draft.remove(self.token)
    }
}

fn reset_input_blocker(composing: bool, pending: bool) -> Option<&'static str> {
    if composing {
        Some("Finish composing the Dashboard property before resetting.")
    } else if pending {
        Some("Correct or finish editing the Dashboard property before resetting.")
    } else {
        None
    }
}

impl Editor {
    pub(super) fn open_widget_reset_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        accept: impl Fn(&mut Window, &mut App) -> bool + 'static,
    ) {
        let Some(token) = self.selected else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        if window.has_active_dialog(cx) || !self.current(window, cx) {
            return;
        }
        if let Some(message) =
            reset_input_blocker(self.fields_composing(cx), self.pending_fields(cx))
        {
            self.status = Some(message.into());
            cx.notify();
            return;
        }
        let operation = SlotReview::Reset(token);
        let review = operation.needs_dialog(root.read(cx).require_confirm_destructive);
        let revision = self.revision;
        let editor = cx.weak_entity();
        let checked_accept = move |window: &mut Window, cx: &mut App| {
            if !review && window.has_active_dialog(cx) {
                return false;
            }
            let current = editor.upgrade().is_some_and(|editor| {
                let view = editor.read(cx);
                !view.unverified
                    && !view.rehosting
                    && view.review_is_current(&authority, revision, window, cx)
                    && (review || view.current(window, cx))
                    && view.root.upgrade().is_some_and(|root| {
                        operation.reset_is_current(
                            view.selected,
                            review,
                            root.read(cx).require_confirm_destructive,
                            view.pending_fields(cx) || view.fields_composing(cx),
                        )
                    })
            });
            current && accept(window, cx)
        };
        if !review {
            // Widget callbacks update this same editor. Release its current borrow first.
            window.defer(cx, move |window, cx| {
                checked_accept(window, cx);
            });
            return;
        }
        self.open_slot_confirmation(
            operation,
            "Confirm destructive action".into(),
            window,
            cx,
            checked_accept,
        );
    }

    pub(super) fn open_slot_confirmation(
        &mut self,
        operation: SlotReview,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        accept: impl Fn(&mut Window, &mut App) -> bool + 'static,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let dialog_focus = cx.focus_handle();
        let close_focus = cx.focus_handle();
        let confirm_focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let initial = Cell::new(true);
        let settled = Rc::new(Cell::new(false));
        let accept = Rc::new(accept);
        let root = self.root.clone();
        let editor = cx.weak_entity();
        let generation = self.begin_review_jump(
            operation,
            &dialog_focus,
            [confirm_focus.clone(), cancel_focus.clone()],
            settled.clone(),
            window,
            cx,
        );
        let finish = {
            let editor = editor.clone();
            move |cx: &mut App| {
                let _ = editor.update(cx, |view, _| view.finish_review_jump(generation));
            }
        };
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial.replace(false) {
                dialog_focus.focus(window, cx);
            }
            let theme = appearance::current(cx);
            let id = operation.surface();
            let reset = matches!(operation, SlotReview::Reset(_));
            let palette = theme.palette;
            let metrics = theme.metrics;
            let text = appearance::to_hsla(palette.primary_text);
            let warning = appearance::to_hsla(palette.warning);
            let border = appearance::to_hsla(palette.control_border);
            let buttons = [
                confirm_focus.clone(),
                cancel_focus.clone(),
                close_focus.clone(),
            ];
            let keys = dialog_focus.clone();
            let key_settled = settled.clone();
            let root = root.clone();
            let dismiss = {
                let focus = dialog_focus.clone();
                let finish = finish.clone();
                let settled = settled.clone();
                move |window: &mut Window, cx: &mut App| {
                    if window.is_window_active()
                        && focus.contains_focused(window, cx)
                        && !settled.replace(true)
                    {
                        finish(cx);
                        window.close_dialog(cx);
                    }
                }
            };
            let title_dismiss = dismiss.clone();
            let confirm_owner = dialog_focus.clone();
            let confirm_settled = settled.clone();
            let accept = accept.clone();
            let confirm_finish = finish.clone();
            let confirm = div()
                .relative()
                .child(
                    Button::new(SharedString::from(format!("{id}-confirm")))
                        .label(operation.confirm_label())
                        .small()
                        .h(px(28.0))
                        .track_focus(&confirm_focus)
                        .tab_stop(true)
                        .on_click(move |_, window, cx| {
                            if window.is_window_active()
                                && confirm_owner.contains_focused(window, cx)
                                && !confirm_settled.get()
                                && accept(window, cx)
                            {
                                confirm_settled.set(true);
                                confirm_finish(cx);
                                window.close_dialog(cx);
                            }
                        }),
                )
                .when(reset, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left(px(2.0))
                            .top(px(5.0))
                            .bottom(px(5.0))
                            .w(px(2.0))
                            .rounded_full()
                            .bg(appearance::to_hsla(palette.error)),
                    )
                });
            let cancel = Button::new(SharedString::from(format!("{id}-cancel")))
                .label("Cancel")
                .small()
                .h(px(28.0))
                .track_focus(&cancel_focus)
                .tab_stop(true)
                .on_click(move |_, window, cx| dismiss(window, cx));
            let footer = editor
                .update(cx, |view, cx| {
                    view.review_footer(
                        generation,
                        confirm.into_any_element(),
                        cancel.into_any_element(),
                        metrics.item_spacing_x,
                        cx,
                    )
                })
                .unwrap_or_else(|_| Empty.into_any_element());
            let key_finish = finish.clone();
            let closed = finish.clone();
            dialog
                .centered()
                .width(px(340.0))
                .overlay(false)
                .overlay_closable(false)
                .entrance(gpui_kit::component::dialog::DialogEntrance::Fade)
                .close_button(false)
                .keyboard(false)
                .on_close(move |_, _, cx| closed(cx))
                .min_h(px(0.0))
                .p_0()
                .rounded(px(metrics.corner_radius))
                .overflow_hidden()
                .shadow_lg()
                .child(
                    div()
                        .id(id)
                        .key_context(operation.context())
                        .track_focus(&dialog_focus)
                        .flex()
                        .flex_col()
                        .bg(appearance::to_hsla(palette.window_surface))
                        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            // GPUI can still enter capture after Jump consumed Escape.
                            if window.default_prevented()
                                || key_settled.get()
                                || !window.is_window_active()
                                || !(keys.is_focused(window) || keys.contains_focused(window, cx))
                            {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let modifiers = event.keystroke.modifiers;
                            if key == "escape" && modifiers == Modifiers::default() {
                                window.prevent_default();
                                cx.stop_propagation();
                                if !event.is_held {
                                    key_settled.set(true);
                                    key_finish(cx);
                                    let _ =
                                        root.update(cx, |root, _| root.pane_escape_latched = true);
                                    window.close_dialog(cx);
                                }
                            } else if key == "tab"
                                && !modifiers.control
                                && !modifiers.alt
                                && !modifiers.platform
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                                let current =
                                    buttons.iter().position(|button| button.is_focused(window));
                                let next = match (current, modifiers.shift) {
                                    (Some(index), true) => {
                                        (index + buttons.len() - 1) % buttons.len()
                                    }
                                    (Some(index), false) => (index + 1) % buttons.len(),
                                    (None, true) => buttons.len() - 1,
                                    (None, false) => 0,
                                };
                                buttons[next].focus(window, cx);
                            } else if (keys.is_focused(window) || event.is_held)
                                && matches!(key, "enter" | "space")
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        })
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(43.0))
                                .bg(appearance::to_hsla(palette.control_active_fill))
                                .child(
                                    Label::new(title.clone())
                                        .max_w(px(260.))
                                        .truncate()
                                        .text_size(px(metrics.heading_text_size)),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("{id}-close")))
                                        .small()
                                        .ghost()
                                        .absolute()
                                        .right(px(metrics.panel_padding))
                                        .size(px(28.0))
                                        .px_0()
                                        .track_focus(&close_focus)
                                        .tab_stop(true)
                                        .accessibility_label("Close confirmation")
                                        .child(
                                            Label::new("×")
                                                .id(SharedString::from(format!("{id}-close-glyph")))
                                                .text_size(px(20.0)),
                                        )
                                        .on_click(move |_, window, cx| title_dismiss(window, cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .p(px(metrics.window_padding))
                                .gap(px(metrics.item_spacing_y))
                                .child(
                                    Label::new(operation.description())
                                        .id(SharedString::from(format!("{id}-description")))
                                        .text_size(px(metrics.body_text_size))
                                        .line_height(px(metrics.line_height))
                                        .text_color(text),
                                )
                                .when(reset, |body| {
                                    body.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(metrics.item_spacing_x))
                                            .child(div().size(px(7.0)).rounded_full().bg(warning))
                                            .child(
                                                Label::new("This action cannot be undone.")
                                                    .id("dashboard-widget-reset-warning")
                                                    .text_size(px(metrics.body_text_size))
                                                    .line_height(px(metrics.line_height))
                                                    .text_color(warning),
                                            ),
                                    )
                                })
                                .when(reset, |body| {
                                    body.child(
                                        div()
                                            .mt(px(metrics.section_spacing))
                                            .mb(px((metrics.item_spacing_y - metrics.stroke_width)
                                                .max(0.0)))
                                            .h(px(metrics.stroke_width))
                                            .bg(border),
                                    )
                                })
                                .child(footer),
                        ),
                )
        });
    }
}
