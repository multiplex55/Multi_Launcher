use super::*;
use std::ops::Range;

struct LinkForm {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    revision: u64,
    source: SharedString,
    range: Range<usize>,
    text: Entity<InputState>,
    url: Entity<InputState>,
    error: Option<String>,
}

impl NoteEditor {
    pub(super) fn open_insert_link(
        &mut self,
        source: SharedString,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.markdown_menu_available() || !self.current(window, cx) {
            return;
        }
        let input = self.body.read(cx);
        if input.value() != source || input.selected_range() != range {
            return;
        }
        let Some(selected) = source.get(range.clone()) else {
            return;
        };
        let text = cx.new(|cx| InputState::new(window, cx).default_value(selected));
        let url = cx.new(|cx| InputState::new(window, cx));
        let editor = cx.weak_entity();
        let form = cx.new(|_| LinkForm {
            editor,
            mount: self.mount.clone(),
            revision: self.link_revision.load(Ordering::Acquire),
            source,
            range,
            text,
            url,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Insert Link")
                .overlay_closable(false)
                .child(form.clone())
        });
    }
}

impl LinkForm {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || !window.has_active_dialog(cx) {
            return;
        }
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let view = editor.read(cx);
        let body = view.body.clone();
        let input = body.read(cx);
        if !view.markdown_menu_available()
            || !self.mount.matches(&view.mount)
            || !self.mount.is_current()
            || view.host.window_id() != window.window_handle().window_id()
            || view.link_revision.load(Ordering::Acquire) != self.revision
            || input.value() != self.source
            || input.selected_range() != self.range
        {
            self.error =
                Some("The note, editor, or selection changed. Close and reopen this form.".into());
            cx.notify();
            return;
        }
        let label = self.text.read(cx).value();
        let url = self.url.read(cx).value();
        let replacement_label = if label.is_empty() {
            self.source.get(self.range.clone()).unwrap_or_default()
        } else {
            label.as_str()
        };
        let edit = match PreparedMarkdownEdit::prepare(
            &self.source,
            self.range.clone(),
            format!("[{replacement_label}]({url})"),
        ) {
            Ok(edit) => edit,
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        window.close_dialog(cx);
        editor.update(cx, |view, cx| {
            if !view.current(window, cx) {
                return;
            }
            body.update(cx, |input, cx| {
                if input.value().as_str() == edit.expected_source()
                    && input.marked_text_range(window, cx).is_none()
                {
                    input.set_selected_range_with_direction(edit.range(), false, cx);
                    input.replace(edit.replacement().to_owned(), window, cx);
                }
            });
        });
    }
}

impl Render for LinkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Text:"))
            .child(Input::new(&self.text).aria_label("Link text"))
            .child(Label::new("URL:"))
            .child(Input::new(&self.url).aria_label("Link URL"))
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("note-insert-link-submit")
                            .label("Insert")
                            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx))),
                    )
                    .child(
                        Button::new("note-insert-link-cancel")
                            .label("Cancel")
                            .on_click(|_, window, app| window.close_dialog(app)),
                    ),
            )
    }
}
