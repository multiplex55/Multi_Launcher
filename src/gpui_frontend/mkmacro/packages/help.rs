use super::*;

const TOPICS: &[(&str, &[&str])] = &[
    (
        "Recording",
        &[
            "Stop opens Review. The captured steps stay separate from your draft until you choose Apply. Pause and resume during capture, use Marker to bookmark a moment, or use Annotate to explain it.",
            "Review cleanup suggestions for key presses, mouse clicks, movement and delays. Play All and Play Selected Range run the proposed actions without inserting them. These runs can still affect other applications.",
            "Use Hotkey for shortcuts such as Ctrl+Shift+S. To hold a modifier across several steps, pair Key Down with Key Up. Use Text for Unicode characters. Clipboard and control observations are discarded when Review closes.",
        ],
    ),
    (
        "Editing",
        &[
            "Select rows in the step table. Ctrl+C copies complete steps, Ctrl+X cuts them and Ctrl+V pastes them. Ctrl+D duplicates the selection with fresh step IDs. Drag the primary selected row to move the group.",
            "Ctrl+F finds fields, Ctrl+H opens Replace and Ctrl+G jumps to a step. Use F3 and Shift+F3 to move between matches. Fold blocks or use Show Outline to navigate nested steps, labels and bookmarks.",
        ],
    ),
    (
        "Direct opens",
        &[
            "Choose Open Folder to open an existing path in Explorer or Open URL to hand an explicit HTTP or HTTPS address to Windows. These actions do not create folder or bookmark records.",
            "Use ${name} for a runtime value and $${name} for the literal text ${name}. String, Number, Boolean and Point values are accepted. Null is rejected. Folder access is checked when the step runs.",
            "A successful handoff does not confirm that a page loaded. Canceling the macro leaves the external window open. Direct opens are unavailable in unattended Hot Folder runs.",
        ],
    ),
    (
        "Reusable macros",
        &[
            "Declare typed parameters and named outputs in the Signature Editor. String parameters can use text, a file or folder picker, or an ordered choice list. Browse and choices fill the form. Review the values before choosing Run. You can still type a path after canceling a picker.",
            "Use Call Macro to bind arguments and map outputs. Return publishes the declared outputs. Stable IDs preserve bindings when names or order change. Recursive calls are prohibited.",
            "Each call has its own local variables. The Runtime Inspector shows nested calls, and breakpoints in called macros pause the same debug run.",
        ],
    ),
    (
        "Clipboard actions",
        &[
            "Read Clipboard Text stores the current text in a String variable when the step runs. Write Clipboard Text publishes a literal or String variable. Neither step pastes text or restores the previous clipboard.",
            "Use Run or Debug on the whole macro with Stop on error for clipboard steps. You can combine them with local variables, delays and control flow based on variables. Other external actions, calls, selected steps and unattended Hot Folder runs are unavailable in this mode.",
            "If the macro or an enabled call can reach a clipboard action, the run hides variable values and removes sensitive details from related errors.",
        ],
    ),
    (
        "Packages, libraries, and templates",
        &[
            "Choose Reuse to export a selected macro or a library of selected roots. Packages include referenced images and Call Macro dependencies.",
            "Check additions, renames, images and hotkey conflicts before Apply Import. Imports preserve authored hotkeys. New from Template creates an independent copy and clears all copied hotkeys.",
            "Copies get new IDs and stay independent of the original. Apply Import and Create Independent Copy save your current draft together with the additions. Cancel leaves the draft and files unchanged.",
        ],
    ),
];

fn scroll_target(key: &str, current: Pixels, height: Pixels, limit: Pixels) -> Option<Pixels> {
    let page = (height - px(24.)).max(px(24.));
    let target = match key {
        "home" => px(0.),
        "end" => -limit,
        "pageup" => current + page,
        "pagedown" => current - page,
        "up" => current + px(24.),
        "down" => current - px(24.),
        _ => return None,
    };
    Some(target.clamp(-limit, px(0.)))
}

impl Manager {
    pub(super) fn package_help(
        &self,
        token: Arc<()>,
        scroll: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut content = div()
            .id("mkmacro-help-topics")
            .flex()
            .flex_col()
            .gap_3()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(scroll);
        for (index, &(title, paragraphs)) in TOPICS.iter().enumerate() {
            let mut topic = div()
                .id(("mkmacro-help-topic", index))
                .role(Role::Group)
                .aria_label(title)
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .w_full()
                .child(
                    Label::new(title)
                        .id(("mkmacro-help-heading", index))
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_normal(),
                );
            for (line, &paragraph) in paragraphs.iter().enumerate() {
                topic = topic.child(
                    Label::new(paragraph)
                        .id(format!("mkmacro-help-text-{index}-{line}"))
                        .w_full()
                        .min_w(px(0.))
                        .whitespace_normal(),
                );
            }
            content = content.child(topic);
        }
        let key_token = token.clone();
        div()
            .id("mkmacro-package-panel")
            .role(Role::Group)
            .aria_label("MkMacro Help")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .p_3()
            .gap_2()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers != Modifiers::default()
                    || !view.package_current(&key_token, window)
                {
                    return;
                }
                let Some(Panel {
                    page: Page::Help(scroll),
                    ..
                }) = view.package_panel.as_ref()
                else {
                    return;
                };
                let offset = scroll.offset();
                if let Some(y) = scroll_target(
                    &event.keystroke.key,
                    offset.y,
                    scroll.bounds().size.height,
                    scroll.max_offset().y,
                ) {
                    scroll.set_offset(point(offset.x, y));
                } else if event.keystroke.key == "escape" && !event.is_held {
                    view.package_panel = None;
                    view.focus.focus(window, cx);
                } else {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                Label::new("MkMacro Help")
                    .id("mkmacro-help-title")
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(content)
            .child(self.button(
                "mkmacro-package-close",
                "Close",
                false,
                cx,
                move |view, window, cx| {
                    if view.package_current(&token, window) {
                        view.package_panel = None;
                        view.focus.focus(window, cx);
                        cx.notify();
                    }
                },
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn package_help_preserves_stock_topics_and_literal_template_examples() {
        assert_eq!(
            TOPICS.iter().map(|topic| topic.0).collect::<Vec<_>>(),
            [
                "Recording",
                "Editing",
                "Direct opens",
                "Reusable macros",
                "Clipboard actions",
                "Packages, libraries, and templates",
            ]
        );
        assert!(TOPICS.iter().all(|(_, lines)| !lines.is_empty()));
        assert!(TOPICS[2].1.iter().any(|line| line.contains("$${name}")));
        assert!(TOPICS[1].1.iter().any(|line| line.contains("Ctrl+G")));
        assert!(
            TOPICS[5]
                .1
                .iter()
                .any(|line| line.contains("clears all copied hotkeys"))
        );
    }

    #[::core::prelude::v1::test]
    fn package_help_keyboard_scroll_clamps_and_leaves_other_commands_alone() {
        let target = |key| scroll_target(key, px(-48.), px(120.), px(160.));
        assert_eq!(target("home"), Some(px(0.)));
        assert_eq!(target("end"), Some(px(-160.)));
        assert_eq!(target("pageup"), Some(px(0.)));
        assert_eq!(target("pagedown"), Some(px(-144.)));
        assert_eq!(target("up"), Some(px(-24.)));
        assert_eq!(target("down"), Some(px(-72.)));
        assert_eq!(target("enter"), None);
        assert_eq!(target("tab"), None);
        assert_eq!(
            scroll_target("pagedown", px(0.), px(12.), px(0.)),
            Some(px(0.))
        );
    }
}
