use super::*;

const TITLE: &str = "Runtime Inspector — No Debug Data";
const EMPTY_HELP: &str = "Run Debug to capture read-only runtime variables.";
const HEADER_HEIGHT: f32 = 42.;
const BODY_HEIGHT: f32 = 180.;
const BODY_GAP: f32 = 4.;

impl Manager {
    pub(super) fn runtime_inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.runtime_inspector_open;
        let mount = self.mount.clone();
        let border = cx.theme().border;
        div()
            .id("mkmacro-runtime-inspector")
            .flex()
            .flex_col()
            .w_full()
            .min_h(px(HEADER_HEIGHT))
            .h(px(
                HEADER_HEIGHT + if open { BODY_HEIGHT + BODY_GAP } else { 0. }
            ))
            .border_t_1()
            .border_b_1()
            .border_color(border)
            .pt(px(5.))
            .pb(px(7.))
            .child(
                Button::new("mkmacro-runtime-inspector-toggle")
                    .ghost()
                    .small()
                    .self_start()
                    .flex_shrink_0()
                    .h(px(28.))
                    .px(px(4.))
                    .accessibility_label(TITLE)
                    .tab_stop(true)
                    .disabled(!self.authoring_unblocked(cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Label::new(if open { "▼" } else { "▶" })
                                    .id("mkmacro-runtime-inspector-arrow")
                                    .text_size(px(10.)),
                            )
                            .child(
                                Label::new(TITLE)
                                    .id("mkmacro-runtime-inspector-caption")
                                    .text_size(px(13.)),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.live(&mount, window)
                            && view.authoring_unblocked(cx)
                            && view.field_host == window.window_handle().window_id()
                            && !window.has_active_dialog(cx)
                            && !window.has_active_prompt()
                            && view.runtime_inspector_open == open
                        {
                            view.runtime_inspector_open = !open;
                            cx.notify();
                        }
                    })),
            )
            .when(open, |section| {
                // Allow this body to shrink to zero before squeezing the step
                // table below its existing minimum header and body-row height.
                section.child(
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
                        ),
                )
            })
            .into_any_element()
    }
}
