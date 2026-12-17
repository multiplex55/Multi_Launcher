//! Chrome shared by the Note Editor's centered review prompts.
use super::*;
use gpui_kit::component::dialog::Dialog;

pub(super) fn emphasized(button: Button, color: Hsla) -> gpui::Div {
    div().relative().child(button).child(
        div()
            .absolute()
            .left(px(2.))
            .top(px(5.))
            .bottom(px(5.))
            .w(px(2.))
            .rounded_full()
            .bg(color),
    )
}

#[derive(Clone)]
pub(super) struct Prompt {
    host: WindowId,
    focus: FocusHandle,
}

impl Prompt {
    pub(super) fn new(window: &Window, cx: &Context<NoteEditor>) -> Self {
        Self {
            host: window.window_handle().window_id(),
            focus: cx.focus_handle(),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    // WindowExt closes the newest dialog. A callback from a covered or
    // retiring prompt must never dismiss another owner's dialog.
    pub(super) fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        if window.window_handle().window_id() != self.host
            || !window.is_window_active()
            || !window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx))
        {
            return false;
        }
        window.close_dialog(cx);
        true
    }

    pub(super) fn panel(
        title: &'static str,
        body: impl IntoElement,
        cancel: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Stateful<Div> {
        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(42.))
            .px(px(4.))
            .bg(cx.theme().button_active)
            .child(
                div().flex().flex_1().min_w_0().justify_center().child(
                    Label::new(title)
                        .id("note-prompt-title")
                        .text_size(px(17.))
                        .truncate(),
                ),
            )
            .child(
                Button::new("note-prompt-close")
                    .small()
                    .ghost()
                    .size(px(28.))
                    .px_0()
                    .tab_stop(false)
                    .accessibility_label(format!("Close {title}"))
                    .child(
                        Label::new("×")
                            .id("note-prompt-close-glyph")
                            .text_size(px(20.)),
                    )
                    .on_click(move |_, window, cx| cancel(window, cx)),
            );
        div()
            .id("note-prompt")
            .role(Role::Group)
            .aria_label(title)
            .flex()
            .flex_col()
            .flex_shrink_0()
            .child(header)
            .child(div().p(px(8.)).child(body))
    }

    pub(super) fn render(
        &self,
        dialog: Dialog,
        title: &'static str,
        body: impl IntoElement,
        cancel: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Dialog {
        dialog
            .centered()
            .width(px(340.))
            .close_button(false)
            .overlay_closable(false)
            .p_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(px(4.))
            .child(Self::panel(title, body, cancel, cx).track_focus(&self.focus))
    }
}
