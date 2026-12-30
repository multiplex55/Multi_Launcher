//! Selectable, read-only views of the bounded Clipboard Modify projection.
use super::*;
use gpui_kit::base::input::{Copy, Cut, Paste, SelectAll};
use gpui_kit::component::menu::ContextMenuExt;
use std::ops::Range;

pub(super) struct Editor {
    receipt: EffectReceipt,
    mount: utility_mount::MountReceipt,
    state: Entity<TextareaState>,
    wrap: bool,
}

#[derive(Clone)]
pub(super) struct Selection {
    pub(super) editor: gpui::EntityId,
    receipt: EffectReceipt,
    range: Range<usize>,
    reversed: bool,
}

impl Selection {
    fn capture(id: gpui::EntityId, receipt: EffectReceipt, input: &TextareaState) -> Self {
        Self {
            editor: id,
            receipt,
            range: input.selected_range(),
            reversed: input.is_selection_reversed(),
        }
    }

    fn matches(&self, range: Range<usize>, reversed: bool) -> bool {
        self.range == range && self.reversed == reversed
    }
}

// `selected_range` uses UTF-8 byte offsets. Never interpret a selection against
// the full output, which can differ from the displayed, truncated projection.
fn projection_selection(text: &str, range: Range<usize>) -> Option<&str> {
    (!range.is_empty()).then(|| text.get(range)).flatten()
}

fn readonly_state(
    text: &str,
    wrap: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        let mut input = TextareaState::new(window, cx)
            .default_value(text.to_owned())
            .soft_wrap(wrap)
            .line_numbers(false)
            .context_menu(false)
            .preserve_selection_on_context_menu(true);
        input.set_readonly(true, cx);
        input
    })
}

fn set_wrap(state: &Entity<TextareaState>, wrap: bool, window: &mut Window, cx: &mut App) {
    state.update(cx, |input, cx| {
        let selection = input.selected_range();
        let reversed = input.is_selection_reversed();
        input.set_soft_wrap(wrap, window, cx);
        input.set_selected_range_with_direction(selection, reversed, cx);
    });
}

pub(super) fn sync(
    view: &mut ClipboardModifyView,
    window: &mut Window,
    cx: &mut Context<ClipboardModifyView>,
) {
    if !view.mount.is_current() || view.host.window_id() != window.window_handle().window_id() {
        return;
    }
    if !view.open
        || !(sections::selection_visible(view, cx) || view.section == Section::ManagePipelines)
    {
        view.preview_editor = None;
        return;
    }
    let (Some(receipt), PreviewState::Completed { display, .. }) =
        (view.effect_receipt(), view.preview.state())
    else {
        view.preview_editor = None;
        return;
    };
    if let Some(editor) = &mut view.preview_editor
        && editor.receipt == receipt
        && editor.mount.matches(&view.mount)
    {
        if editor.wrap != view.wrap {
            set_wrap(&editor.state, view.wrap, window, cx);
            editor.wrap = view.wrap;
        }
        return;
    }
    // Rehosting creates a new window-bound editor. Retain selection only when
    // it belongs to the same immutable preview.
    let selection = view
        .preview_editor
        .as_ref()
        .filter(|editor| editor.receipt == receipt)
        .map(|editor| {
            let input = editor.state.read(cx);
            (input.selected_range(), input.is_selection_reversed())
        });
    let state = readonly_state(&display.text, view.wrap, window, cx);
    if let Some((range, reversed)) = selection {
        state.update(cx, |input, cx| {
            input.set_selected_range_with_direction(range, reversed, cx)
        });
    }
    view.preview_editor = Some(Editor {
        receipt,
        mount: view.mount.clone(),
        state,
        wrap: view.wrap,
    });
}

pub(super) fn selected_text(
    view: &ClipboardModifyView,
    selection: &Selection,
    cx: &App,
) -> Option<String> {
    let editor = view.preview_editor.as_ref()?;
    if !editor.mount.is_current()
        || !editor.mount.matches(&view.mount)
        || editor.receipt != selection.receipt
        || view.effect_receipt() != Some(selection.receipt)
        || editor.state.entity_id() != selection.editor
        || !selection.matches(
            editor.state.read(cx).selected_range(),
            editor.state.read(cx).is_selection_reversed(),
        )
    {
        return None;
    }
    match view.preview.state() {
        PreviewState::Completed { id, display } if *id == selection.receipt.preview => {
            projection_selection(&display.text, selection.range.clone()).map(str::to_owned)
        }
        _ => None,
    }
}

fn copy_selection(
    view: &mut ClipboardModifyView,
    id: gpui::EntityId,
    receipt: EffectReceipt,
    window: &mut Window,
    cx: &mut Context<ClipboardModifyView>,
) {
    let Some(editor) = view
        .preview_editor
        .as_ref()
        .filter(|editor| editor.state.entity_id() == id && editor.receipt == receipt)
    else {
        return;
    };
    let selection = Selection::capture(id, receipt, editor.state.read(cx));
    if selection.range.is_empty() {
        return;
    }
    view.effect_with_selection(EffectKind::Copy, receipt, None, Some(selection), window, cx);
}

impl Editor {
    pub(super) fn render(&self, cx: &mut Context<ClipboardModifyView>) -> AnyElement {
        let id = self.state.entity_id();
        let receipt = self.receipt;
        let menu_owner = cx.entity().downgrade();
        let menu_state = self.state.clone();
        div()
            .id("cm-selectable-preview")
            .w_full()
            .min_w(px(0.))
            .h(px(200.))
            .flex_shrink_0()
            // Kit's default clipboard actions bypass the protected service.
            .capture_action(cx.listener(move |view, _: &Copy, window, cx| {
                cx.stop_propagation();
                copy_selection(view, id, receipt, window, cx);
            }))
            .capture_action(|_: &Cut, _, cx| cx.stop_propagation())
            .capture_action(|_: &Paste, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(move |view, _: &SelectAll, window, cx| {
                cx.stop_propagation();
                if let Some(editor) = view
                    .preview_editor
                    .as_ref()
                    .filter(|editor| editor.state.entity_id() == id && editor.receipt == receipt)
                {
                    editor
                        .state
                        .update(cx, |input, cx| input.select_all(window, cx));
                }
            }))
            .context_menu(move |menu, _, app| {
                let copy_owner = menu_owner.clone();
                let select_owner = menu_owner.clone();
                let selection = Selection::capture(id, receipt, menu_state.read(app));
                let copy_enabled = !selection.range.is_empty();
                menu.item(PopupMenuItem::new("Copy").disabled(!copy_enabled).on_click(
                    move |_, window, app| {
                        let _ = copy_owner.update(app, |view, cx| {
                            view.effect_with_selection(
                                EffectKind::Copy,
                                receipt,
                                None,
                                Some(selection.clone()),
                                window,
                                cx,
                            );
                        });
                    },
                ))
                .item(
                    PopupMenuItem::new("Select All").on_click(move |_, window, app| {
                        let _ = select_owner.update(app, |view, cx| {
                            if let Some(editor) = view.preview_editor.as_ref().filter(|editor| {
                                editor.state.entity_id() == id
                                    && editor.receipt == receipt
                                    && editor.mount.is_current()
                                    && editor.mount.matches(&view.mount)
                            }) {
                                editor
                                    .state
                                    .update(cx, |input, cx| input.select_all(window, cx));
                                editor.state.focus_handle(cx).focus(window, cx);
                            }
                        });
                    }),
                )
            })
            .child(
                Textarea::new(&self.state)
                    .readonly(true)
                    .bordered(true)
                    .aria_label("Clipboard Modify preview")
                    .w_full()
                    .min_w(px(0.))
                    .h_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{gpui, projection_selection, readonly_state};

    struct Fixture;
    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    #[test]
    fn selection_is_bounded_by_visible_utf8_projection() {
        let display = "é🦀\n…\n尾";
        assert_eq!(projection_selection(display, 2..6), Some("🦀"));
        assert_eq!(projection_selection(display, 0..2), Some("é"));
        assert_eq!(projection_selection(display, 2..3), None);
        assert_eq!(projection_selection(display, 0..0), None);
        assert_eq!(projection_selection(display, 0..display.len() + 1), None);
        assert_eq!(projection_selection(display, 7..10), Some("…"));
    }

    #[test]
    fn wrapping_preserves_readonly_preview_selection() {
        use super::*;
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(size(px(320.), px(180.)), |_, _| Fixture);
        handle
            .update(&mut app, |_, window, cx| {
                let text = "é🦀\r\nline two";
                let state = readonly_state(text, true, window, cx);
                assert!(!state.read(cx).is_editable());
                state.update(cx, |input, cx| {
                    input.set_selected_range_with_direction(2..6, true, cx);
                });
                set_wrap(&state, false, window, cx);
                assert_eq!(state.read(cx).selected_range(), 2..6);
                assert!(state.read(cx).is_selection_reversed());
                assert_eq!(state.read(cx).value().as_ref(), text);
                assert!(!state.read(cx).is_editable());
            })
            .unwrap();
    }

    #[test]
    fn menu_selection_rejects_changed_range_or_direction() {
        use super::{EffectReceipt, Selection};
        use gpui::px;
        use multi_launcher::clipboard_modify::coordinator::OperationId;

        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(gpui::size(px(320.), px(180.)), |_, _| Fixture);
        handle
            .update(&mut app, |_, window, cx| {
                let state = readonly_state("é🦀 text", true, window, cx);
                state.update(cx, |input, cx| {
                    input.set_selected_range_with_direction(2..6, true, cx);
                });
                let receipt = EffectReceipt {
                    source: 1,
                    stages: 2,
                    preview: OperationId(3),
                    section_revision: 4,
                };
                let selection = Selection::capture(state.entity_id(), receipt, state.read(cx));
                assert!(selection.matches(2..6, true));
                assert!(!selection.matches(2..6, false));
                state.update(cx, |input, cx| {
                    input.set_selected_range_with_direction(0..2, false, cx);
                });
                let live = state.read(cx);
                assert!(!selection.matches(live.selected_range(), live.is_selection_reversed()));
            })
            .unwrap();
    }
}
