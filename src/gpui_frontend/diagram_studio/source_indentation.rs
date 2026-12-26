//! Tab behavior of the stock egui code editor for the Mermaid source field.
use super::*;
use gpui_kit::base::input::{EditHistoryTag, IndentInline, OutdentInline};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
struct IndentationEdit {
    text: String,
    caret: usize,
}

fn indentation_edit(text: &str, selection: Range<usize>, caret: usize, reversed: bool, shift: bool) -> Option<IndentationEdit> {
    if selection.start > selection.end || selection.end > text.len()
        || !text.is_char_boundary(selection.start) || !text.is_char_boundary(selection.end)
        || caret != if reversed { selection.start } else { selection.end }
    { return None; }

    // egui removes the selection before handling either Tab or Shift+Tab.
    let mut updated = text.to_owned();
    updated.replace_range(selection.clone(), "");
    let mut caret = selection.start;
    if !shift {
        updated.insert(caret, '\t');
        caret += 1;
    } else {
        let line_start = updated[..caret].rfind('\n').map_or(0, |newline| newline + 1);
        let line = &updated[line_start..];
        let indent = if line.starts_with('\t') {
            Some((1, 1))
        } else if line.chars().take(4).all(|character| character == ' ') {
            Some((line.len().min(4), 4))
        } else { None };
        if let Some((removed_bytes, cursor_shift)) = indent {
            let cursor_chars = updated[..caret].chars().count();
            let at_line_start = caret == line_start;
            updated.replace_range(line_start..line_start + removed_bytes, "");
            if !at_line_start {
                // egui subtracts the requested indentation in whole-document
                // character units, even when the final line has fewer spaces.
                let target = cursor_chars.saturating_sub(cursor_shift);
                caret = updated.char_indices().nth(target).map_or(updated.len(), |(offset, _)| offset);
            }
        }
    }
    Some(IndentationEdit { text: updated, caret })
}

fn changed_range<'a>(before: &str, after: &'a str) -> (Range<usize>, &'a str) {
    let prefix: usize = before.chars().zip(after.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let suffix: usize = before[prefix..].chars().rev().zip(after[prefix..].chars().rev())
        .take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    (prefix..before.len() - suffix, &after[prefix..after.len() - suffix])
}

/// Capture the actions resolved by the input key context before the textarea's
/// own indentation handler. Other focus owners retain their normal Tab route.
pub(super) fn source_scope<V: 'static>(
    scope: Div, cx: &Context<V>, handle: fn(&mut V, bool, &mut Window, &mut Context<V>) -> bool,
) -> Div {
    scope
        .capture_action(cx.listener(move |view, _: &IndentInline, window, cx| {
            if handle(view, false, window, cx) { cx.stop_propagation(); } else { cx.propagate(); }
        }))
        .capture_action(cx.listener(move |view, _: &OutdentInline, window, cx| {
            if handle(view, true, window, cx) { cx.stop_propagation(); } else { cx.propagate(); }
        }))
}

impl DiagramStudio {
    pub(super) fn source_indentation_action(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.source.read(cx).focus_handle(cx).is_focused(window) { return false; }
        // The focused source owns Tab even when editing is currently unsafe.
        // Letting it reach the textarea or root would edit or move focus.
        window.prevent_default();
        if self.mode == ViewMode::Visual || self.busy() || self.pending() || self.visual.template_interaction_blocked()
            || self.editor_camera.structural_capture_active() || window.has_active_prompt() || !self.input_owner_current(window, cx)
            || !self.mermaid_graph_rehost_ready(cx) || !self.mermaid_colors_rehost_ready(cx) || !self.recent_search_rehost_ready(cx)
        { return true; }
        let editor = self.source.read(cx);
        if !editor.is_editable() || editor.has_active_composition() { return true; }
        let text = editor.value().to_string();
        let Some(session) = self.document.as_ref().and_then(DiagramDocumentController::session) else { return true; };
        if session.draft() != text { return true; }
        let Some(edit) = indentation_edit(&text, editor.selected_range(), editor.cursor(), editor.is_selection_reversed(), shift) else { return true; };

        if edit.text == text {
            self.source.update(cx, |editor, cx| editor.set_selected_range(edit.caret..edit.caret, cx));
            return true;
        }
        let Some(document) = self.document.as_mut() else { return true; };
        match document.replace_source(&edit.text) {
            Ok(true) => {
                let (range, replacement) = changed_range(&text, &edit.text);
                let tag = EditHistoryTag::default();
                self.source.update(cx, |editor, cx| {
                    if !editor.replace_tagged_range_at_caret(range, replacement, edit.caret, &tag, window, cx) {
                        editor.set_value(edit.text.as_str(), window, cx);
                        editor.set_selected_range(edit.caret..edit.caret, cx);
                    }
                });
                self.message = None;
                self.refresh_preview(cx);
                self.publish_viewer(cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => { self.message = Some(error.to_string()); cx.notify(); }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{changed_range, indentation_edit, source_scope, IndentationEdit};
    use gpui_kit::*;
    use gpui_kit::base::input::{Textarea, TextareaState};
    use multi_launcher::diagram::DiagramDocumentController;
    use std::{cell::RefCell, rc::Rc};

    struct RouteHarness {
        source: Entity<TextareaState>,
        other: Entity<TextareaState>,
        enabled: bool,
        calls: Vec<bool>,
        accepted: usize,
    }

    impl RouteHarness {
        fn handle(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
            self.calls.push(shift);
            if !self.source.read(cx).focus_handle(cx).is_focused(window) { return false; }
            window.prevent_default();
            if self.enabled { self.accepted += 1; }
            true
        }
    }

    impl Render for RouteHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
            source_scope(div().child(Textarea::new(&self.source)).child(Textarea::new(&self.other)), cx, Self::handle)
        }
    }

    #[::core::prelude::v1::test]
    fn source_scope_consumes_blocked_source_and_propagates_for_other_input() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::base::init);
        let slot = Rc::new(RefCell::new(None));
        let saved = slot.clone();
        let (_, cx) = app.add_window_view(move |window, cx| {
            let view = cx.new(|cx| {
                let source = cx.new(|cx| TextareaState::new(window, cx));
                source.update(cx, |source, cx| source.set_value("abc", window, cx));
                let other = cx.new(|cx| TextareaState::new(window, cx));
                other.update(cx, |other, cx| other.set_value("xyz", window, cx));
                RouteHarness { source, other, enabled: true, calls: Vec::new(), accepted: 0 }
            });
            *saved.borrow_mut() = Some(view.clone());
            gpui_kit::base::Root::new(view, window, cx)
        });
        let view = slot.borrow().as_ref().unwrap().clone();
        cx.update(|window, cx| {
            window.activate_window();
            let source = view.read(cx).source.clone();
            let focus = source.read(cx).focus_handle(cx).clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("tab shift-tab");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.calls, [false, true]);
            assert_eq!(view.source.read(cx).value().as_str(), "abc");
            assert!(view.source.read(cx).focus_handle(cx).is_focused(window));
            assert_eq!(view.accepted, 2);
        });
        view.update(cx, |view, _| view.enabled = false);
        cx.simulate_keystrokes("tab shift-tab");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.calls, [false, true, false, true]);
            assert_eq!(view.accepted, 2);
            assert_eq!(view.source.read(cx).value().as_str(), "abc");
            assert!(view.source.read(cx).focus_handle(cx).is_focused(window));
        });
        view.update(cx, |view, _| view.enabled = true);
        cx.update(|window, cx| {
            let other = view.read(cx).other.clone();
            let focus = other.read(cx).focus_handle(cx).clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("tab");
        cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.calls, [false, true, false, true, false]);
            assert_eq!(view.accepted, 2);
            assert_eq!(view.source.read(cx).value().as_str(), "abc");
            assert_ne!(view.other.read(cx).value().as_str(), "xyz");
        });
    }

    #[::core::prelude::v1::test]
    fn stock_tab_and_shift_tab_preserve_utf8_crlf_and_direction() {
        let source = "  東京\r\n    café\r\n";
        let start = source.find('東').unwrap();
        let end = start + "東京".len();
        for (caret, reversed) in [(end, false), (start, true)] {
            assert_eq!(indentation_edit(source, start..end, caret, reversed, false), Some(IndentationEdit {
                text: "  \t\r\n    café\r\n".into(), caret: start + 1,
            }));
            assert_eq!(indentation_edit(source, start..end, caret, reversed, true), Some(IndentationEdit {
                text: "  \r\n    café\r\n".into(), caret: start,
            }));
        }
        let caret = source.find("café").unwrap() + "café".len();
        assert_eq!(indentation_edit(source, caret..caret, caret, false, true), Some(IndentationEdit {
            text: "  東京\r\ncafé\r\n".into(), caret: caret - 4,
        }));
        assert!(indentation_edit(source, start + 1..end, end, false, false).is_none());
        assert!(indentation_edit(source, start..end, end, true, false).is_none());
    }

    #[::core::prelude::v1::test]
    fn shift_tab_saturates_in_document_characters_inside_and_after_short_indent() {
        let source = "é\r\n    東京";
        let inside = "é\r\n  ".len();
        assert_eq!(indentation_edit(source, inside..inside, inside, false, true), Some(IndentationEdit {
            text: "é\r\n東京".into(), caret: "é".len(),
        }));
        let first_space = "é\r\n ".len();
        assert_eq!(indentation_edit(source, first_space..first_space, first_space, false, true), Some(IndentationEdit {
            text: "é\r\n東京".into(), caret: 0,
        }));
        let short = "é\r\n  ";
        assert_eq!(indentation_edit(short, short.len()..short.len(), short.len(), false, true), Some(IndentationEdit {
            text: "é\r\n".into(), caret: "é".len(),
        }));
    }

    #[::core::prelude::v1::test]
    fn indentation_is_one_document_undo_and_redo() {
        let mut document = DiagramDocumentController::new();
        let source = "flowchart TD\r\n\tA[\"東京\"]\r\n";
        document.replace_source(source).unwrap();
        let depth = document.session().unwrap().undo_depth();
        let caret = source.find('A').unwrap() + 1;
        let edit = indentation_edit(source, caret..caret, caret, false, true).unwrap();
        let (range, replacement) = changed_range(source, &edit.text);
        let mut reconstructed = source.to_owned();
        reconstructed.replace_range(range, replacement);
        assert_eq!(reconstructed, edit.text);
        assert!(document.replace_source(&edit.text).unwrap());
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), source);
        assert!(document.redo().unwrap());
        assert_eq!(document.session().unwrap().draft(), edit.text);
    }
}
