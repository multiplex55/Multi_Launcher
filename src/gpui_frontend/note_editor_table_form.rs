use super::*;
use gpui_kit::component::input::NumberInput;
use multi_launcher::notes_markdown::{
    MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION, prepare_insert_table_with_rows,
};
use std::ops::Range;

struct TableForm {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    revision: u64,
    source: SharedString,
    range: Range<usize>,
    columns: Entity<InputState>,
    rows: Entity<InputState>,
    headers: Vec<Entity<InputState>>,
    error: Option<String>,
    _columns_subscription: Subscription,
}

fn dimension(value: &str) -> Option<usize> {
    value
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|value| (1..=MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION).contains(value))
}

impl NoteEditor {
    pub(super) fn open_custom_table(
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
        let editor = cx.weak_entity();
        let form = cx.new(|cx| {
            let mut number = |value| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(value)
                        .min(1.)
                        .max(MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION as f64)
                })
            };
            let columns = number("2");
            let rows = number("1");
            let headers = ["Column 1", "Column 2"]
                .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
                .into();
            let columns_subscription = cx.subscribe_in(
                &columns,
                window,
                |form: &mut TableForm, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    if let Some(count) = dimension(&input.read(cx).value()) {
                        form.headers
                            .resize_with(count, || cx.new(|cx| InputState::new(window, cx)));
                    }
                    cx.notify();
                },
            );
            TableForm {
                editor,
                mount: self.mount.clone(),
                revision: self.link_revision.load(Ordering::Acquire),
                source,
                range,
                columns,
                rows,
                headers,
                error: None,
                _columns_subscription: columns_subscription,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("Insert custom Markdown table")
                .overlay_closable(false)
                .child(form.clone())
        });
    }
}

impl TableForm {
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
        let columns = dimension(&self.columns.read(cx).value());
        let rows = dimension(&self.rows.read(cx).value());
        let (Some(columns), Some(rows)) = (columns, rows) else {
            self.error = Some(format!(
                "Columns and data rows must be between 1 and {MAX_MARKDOWN_CUSTOM_TABLE_DIMENSION}."
            ));
            cx.notify();
            return;
        };
        if columns != self.headers.len() {
            return;
        }
        let headers: Vec<_> = self
            .headers
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        let edit =
            match prepare_insert_table_with_rows(&self.source, self.range.start, &headers, rows) {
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
                    input.set_selected_range(edit.range(), cx);
                    input.replace(edit.replacement().to_owned(), window, cx);
                }
            });
        });
    }
}

impl Render for TableForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let max_height = (window.viewport_size().height - px(290.)).clamp(px(55.), px(320.));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("note-table-fields")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(max_height)
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Columns"))
                            .child(
                                NumberInput::new(&self.columns)
                                    .accessibility_label("Columns")
                                    .w(px(100.)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new("Data rows (excluding header)"))
                            .child(
                                NumberInput::new(&self.rows)
                                    .accessibility_label("Data rows")
                                    .w(px(100.)),
                            ),
                    )
                    .children(self.headers.iter().enumerate().map(|(index, input)| {
                        let label = format!("Column {}", index + 1);
                        div()
                            .id(("note-table-header", index))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(84.))
                                    .flex_shrink_0()
                                    .child(Label::new(label.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(Input::new(input).aria_label(format!("{label} header"))),
                            )
                    })),
            )
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("note-custom-table-submit")
                            .label("Insert")
                            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx))),
                    )
                    .child(
                        Button::new("note-custom-table-cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}
