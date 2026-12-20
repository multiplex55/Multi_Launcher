//! Shared presentation only. Each command retains its own review and effect authority.
use super::*;
use gpui_kit::component::dialog::{Dialog, DialogEntrance};
use multi_launcher::gui::DestructiveAction;

pub(super) struct Review {
    pub kind: DestructiveAction,
    pub source: ActivationSource,
    pub stale: Option<&'static str>,
    pub confirm: Button,
    pub cancel: Button,
    pub close: Button,
}

impl Review {
    pub(super) fn render(self, dialog: Dialog, panel: Stateful<Div>, cx: &App) -> Dialog {
        self.render_with_target(dialog, panel, None, cx)
    }

    pub(super) fn render_with_target(self, dialog: Dialog, panel: Stateful<Div>, target: Option<&str>, cx: &App) -> Dialog {
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let palette = theme.palette;
        let text = appearance::to_hsla(palette.primary_text);
        let warning = appearance::to_hsla(palette.warning);
        let title = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px(metrics.row_min_height + 2.0 * (metrics.panel_padding + metrics.stroke_width)))
            .pr(px(metrics.row_min_height))
            .bg(appearance::to_hsla(palette.control_active_fill))
            .child(Label::new("Confirm destructive action").text_size(px(metrics.heading_text_size)))
            .child(
                self.close.small().ghost().tab_stop(true)
                    .absolute().right(px(metrics.panel_padding)).size(px(28.0)).px_0()
                    .accessibility_label("Close confirmation")
                    .child(Label::new("×").id("destructive-review-close-glyph").text_size(px(20.0))),
            );
        let confirm = self.confirm.small().h(px(metrics.row_min_height)).tab_stop(true)
            .label("Confirm").disabled(self.stale.is_some());
        let body = div()
            .flex().flex_col()
            .p(px(metrics.window_padding))
            .gap(px(metrics.item_spacing_y))
            .child(
                Label::new(self.stale.unwrap_or_else(|| self.kind.label()))
                    .text_size(px(metrics.body_text_size))
                    .line_height(px(metrics.line_height)),
            )
            .children(target.map(|target| Label::new(target.to_owned()).text_size(px(metrics.body_text_size))))
            .child(
                Label::new(format!("Triggered by {}", self.source.label()))
                    .text_size(px(metrics.small_text_size))
                    .line_height(px(metrics.small_text_size + metrics.item_spacing_y))
                    .text_color(text.opacity(0.65)),
            )
            .child(
                div().flex().items_center().gap(px(metrics.item_spacing_x))
                    .child(div().size(px(7.0)).rounded_full().bg(warning))
                    .child(Label::new(self.kind.warning()).text_color(warning)
                        .text_size(px(metrics.body_text_size)).line_height(px(metrics.line_height))),
            )
            .child(
                div().mt(px(metrics.section_spacing))
                    .mb(px((metrics.item_spacing_y - metrics.stroke_width).max(0.0)))
                    .h(px(metrics.stroke_width)).bg(appearance::to_hsla(palette.control_border)),
            )
            .child(
                div().flex().flex_wrap().gap(px(metrics.item_spacing_x))
                    .child(div().relative().child(confirm).when(self.stale.is_none(), |button| {
                        button.child(div().absolute().left(px(2.0)).top(px(5.0)).bottom(px(5.0))
                            .w(px(2.0)).rounded_full().bg(appearance::to_hsla(palette.error)))
                    }))
                    .child(self.cancel.small().h(px(metrics.row_min_height)).tab_stop(true).label("Cancel")),
            );
        dialog.centered().width(px(340.0)).overlay(false).overlay_closable(false)
            .keyboard(false).close_button(false).p_0().min_h(px(0.0))
            .entrance(DialogEntrance::Fade).rounded(px(metrics.corner_radius))
            .overflow_hidden().shadow_lg()
            .child(panel.flex().flex_col().bg(appearance::to_hsla(palette.window_surface))
                .child(title).child(body))
    }
}
