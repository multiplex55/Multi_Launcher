use super::*;
use multi_launcher::notes_markdown::links::{PlainLinkConversionReport, convert_plain_links};

impl NoteEditor {
    pub(super) fn review_plain_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.markdown_menu_available() || !self.current(window, cx) {
            return;
        }
        let body = self.body.clone();
        let source = body.read(cx).value();
        let worker_source = source.clone();
        let mount = self.mount.clone();
        let host = window.window_handle();
        let task = cx
            .background_executor()
            .spawn(async move { convert_plain_links(&worker_source) });
        cx.spawn(async move |owner, cx| {
            let report = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.markdown_menu_available()
                        || view.markdown_menu.is_some()
                        || !mount.matches(&view.mount)
                        || !mount.is_current()
                        || !view.current(window, cx)
                        || view.body != body
                        || !body.focus_handle(cx).is_focused(window)
                        || body.read(cx).value() != source
                    {
                        return;
                    }
                    if report.web_links + report.directories + report.files == 0 {
                        view.message = Some("No convertible plain links found.".into());
                        cx.notify();
                        return;
                    }
                    view.show_plain_links_review(source, report, window, cx);
                });
            });
        })
        .detach();
    }

    fn show_plain_links_review(
        &mut self,
        source: SharedString,
        report: PlainLinkConversionReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let body = self.body.clone();
        let owner = cx.weak_entity();
        let report = Rc::new(report);
        let prompt = prompt::Prompt::new(window, cx);
        let initial = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial.replace(false) {
                prompt.focus(window, cx);
            }
            let source = source.clone();
            let report = report.clone();
            let mount = mount.clone();
            let body = body.clone();
            let owner = owner.clone();
            let convert = prompt.clone();
            let cancel = prompt.clone();
            let dismiss = prompt.clone();
            let content = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(review_counts(&report))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            Button::new("note-convert-plain-links")
                                .small()
                                .compact()
                                .h(px(28.))
                                .label("Convert")
                                .on_click(move |_, window, app| {
                                    if !convert.dismiss(window, app) {
                                        return;
                                    }
                                    let _ = owner.update(app, |view, cx| {
                                        if !view.markdown_menu_available()
                                            || !mount.matches(&view.mount)
                                            || !mount.is_current()
                                            || view.body != body
                                            || !view.current(window, cx)
                                        {
                                            return;
                                        }
                                        if body.read(cx).value() != source {
                                            view.review_plain_links(window, cx);
                                            return;
                                        }
                                        view.message = None;
                                        body.update(cx, |input, cx| {
                                            if input.marked_text_range(window, cx).is_none() {
                                                input.set_selected_range_with_direction(
                                                    0..source.len(),
                                                    false,
                                                    cx,
                                                );
                                                input.replace(report.content.clone(), window, cx);
                                            }
                                        });
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Button::new("note-cancel-plain-links")
                                .small()
                                .compact()
                                .h(px(28.))
                                .label("Cancel")
                                .on_click(move |_, window, app| {
                                    cancel.dismiss(window, app);
                                }),
                        ),
                );
            prompt.render(
                dialog,
                "Convert plain links?",
                content,
                move |window, app| {
                    dismiss.dismiss(window, app);
                },
                cx,
            )
        });
    }
}

fn count_rows(report: &PlainLinkConversionReport) -> [(&'static str, usize); 5] {
    [
        ("Web links:", report.web_links),
        ("Directories:", report.directories),
        ("Files:", report.files),
        (
            "Already linked/protected candidates:",
            report.skipped_existing,
        ),
        ("Skipped/invalid paths:", report.skipped_invalid_paths),
    ]
}

#[inline(never)]
fn review_counts(report: &PlainLinkConversionReport) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(
            count_rows(report)
                .into_iter()
                .enumerate()
                .map(|(index, (label, count))| {
                    div()
                        .id(("note-link-count-row", index))
                        .flex()
                        .items_center()
                        .min_h(px(28.))
                        .gap(px(6.))
                        .child(
                            div().w(px(229.)).min_w_0().child(
                                Label::new(label)
                                    .id(("note-link-count-label", index))
                                    .text_size(px(14.))
                                    .line_height(px(16.))
                                    .whitespace_normal(),
                            ),
                        )
                        .child(
                            Label::new(count.to_string())
                                .id(("note-link-count-value", index))
                                .text_size(px(14.))
                                .flex_shrink_0(),
                        )
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{PlainLinkConversionReport, count_rows};

    #[test]
    fn plain_links_review_keeps_all_five_counts_in_stock_order() {
        let report = PlainLinkConversionReport {
            content: String::new(),
            web_links: 1,
            directories: 2,
            files: 3,
            skipped_existing: 4,
            skipped_invalid_paths: 5,
        };
        assert_eq!(
            count_rows(&report),
            [
                ("Web links:", 1),
                ("Directories:", 2),
                ("Files:", 3),
                ("Already linked/protected candidates:", 4),
                ("Skipped/invalid paths:", 5),
            ]
        );
    }
}
