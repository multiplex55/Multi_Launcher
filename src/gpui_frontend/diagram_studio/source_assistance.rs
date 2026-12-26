use super::*;
use multi_launcher::diagram::{
    MermaidAssistanceContext, MermaidAssistanceSuggestion, apply_mermaid_assistance, mermaid_assistance_at,
};
use std::ops::Range;

#[derive(PartialEq, Eq)]
struct SourcePosition {
    revision: u64,
    text: String,
    caret: usize,
    selection: Range<usize>,
    reversed: bool,
}

impl SourcePosition {
    fn apply(&self, current: &Self, suggestion: &MermaidAssistanceSuggestion) -> Option<(String, usize)> {
        if self != current { return None; }
        apply_mermaid_assistance(&self.text, suggestion)
    }
}

struct SuggestionReceipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: NativeWindow,
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    position: SourcePosition,
}

struct PickedSuggestion {
    receipt: Rc<SuggestionReceipt>,
    suggestion: MermaidAssistanceSuggestion,
    generation: u64,
}

#[derive(Default)]
pub(super) struct SuggestionDispatch {
    generation: u64,
    picked: Option<PickedSuggestion>,
}

fn suggestion_focus_current(
    expected_generation: u64, generation: u64, expected_focus: &FocusHandle, focus: Option<FocusHandle>,
) -> bool {
    expected_generation == generation && focus.as_ref() == Some(expected_focus)
}

impl DiagramStudio {
    fn suggestion_position(&self, cx: &App) -> Option<SourcePosition> {
        if !self.open || self.busy() || self.pending() || self.mode == ViewMode::Visual { return None; }
        let session = self.document.as_ref()?.session()?;
        let editor = self.source.read(cx);
        if editor.has_active_composition() { return None; }
        let text = editor.value().to_string();
        if text != session.draft() { return None; }
        Some(SourcePosition {
            revision: session.revision(), text, caret: editor.cursor(),
            selection: editor.selected_range(), reversed: editor.is_selection_reversed(),
        })
    }

    pub(super) fn source_suggestions(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        let dismiss_owner = owner.clone();
        let dispatch = self.suggestion_dispatch.clone();
        let dismiss_dispatch = dispatch.clone();
        Button::new("diagram-mermaid-suggestions").label("Suggestions")
            .disabled(locked || self.source.read(cx).has_active_composition())
            .dropdown_menu(move |mut menu, window, app| {
                let Some(studio) = owner.upgrade() else { return menu; };
                let studio = studio.read(app);
                let (Some(native), Some(position)) = (studio.native, studio.suggestion_position(app)) else {
                    return menu.item(PopupMenuItem::label("No supported suggestion at this position."));
                };
                let Some(assistance) = mermaid_assistance_at(&position.text, position.caret) else {
                    return menu.item(PopupMenuItem::label("No supported suggestion at this position."));
                };
                let menu_focus = menu.focus_handle(app);
                let generation = dispatch.borrow().generation;
                let receipt = Rc::new(SuggestionReceipt {
                    mount: studio.mount.clone(), host: window.window_handle().window_id(), native,
                    identity: studio.identity.clone(), editor: studio.source.clone(), position,
                });
                let context = match assistance.context {
                    MermaidAssistanceContext::Header => "Supported flowchart headers",
                    MermaidAssistanceContext::Direction => "Flowchart direction",
                    MermaidAssistanceContext::Statement => "Supported statements",
                    MermaidAssistanceContext::EdgeTarget => "Existing node IDs",
                };
                menu = menu.item(PopupMenuItem::label(context));
                for suggestion in assistance.suggestions {
                    let receipt = receipt.clone();
                    let dispatch = dispatch.clone();
                    let menu_focus = menu_focus.clone();
                    menu = menu.item(PopupMenuItem::new(suggestion.label.clone()).on_click(move |_, window, app| {
                        let mut dispatch = dispatch.borrow_mut();
                        // The item handler runs before the popup dismisses and restores prior focus.
                        if dispatch.generation == generation && menu_focus.contains_focused(window, app) {
                            dispatch.picked = Some(PickedSuggestion { receipt: receipt.clone(), suggestion: suggestion.clone(), generation });
                        }
                    }));
                }
                menu
            })
            .on_open_change(move |opening, window, app| {
                let picked = {
                    let mut dispatch = dismiss_dispatch.borrow_mut();
                    if *opening {
                        dispatch.generation = dispatch.generation.wrapping_add(1);
                        dispatch.picked = None;
                        return;
                    }
                    dispatch.picked.take()
                };
                let (Some(picked), Some(restored)) = (picked, window.focused(app)) else { return; };
                // The restored handle may be any focus owned by Diagram Studio, including toolbar focus.
                if !dismiss_owner.upgrade().is_some_and(|studio| studio.read(app).owns_focus(window, app)) { return; }
                let owner = dismiss_owner.clone();
                let dispatch = dismiss_dispatch.clone();
                window.defer(app, move |window, app| {
                    if !suggestion_focus_current(picked.generation, dispatch.borrow().generation, &restored, window.focused(app)) { return; }
                    let _ = owner.update(app, |studio, cx| {
                        if studio.owns_focus(window, cx) {
                            studio.apply_source_suggestion(&picked.receipt, &picked.suggestion, window, cx);
                        }
                    });
                });
            })
    }

    fn apply_source_suggestion(
        &mut self, receipt: &SuggestionReceipt, suggestion: &MermaidAssistanceSuggestion,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !receipt.mount.is_current() || !self.mount.matches(&receipt.mount) || self.native != Some(receipt.native)
            || self.identity != receipt.identity || self.source != receipt.editor
            || window.window_handle().window_id() != receipt.host || window.has_active_prompt()
            || !self.input_owner_current(window, cx)
        {
            return;
        }
        let Some(position) = self.suggestion_position(cx) else { return; };
        let Some((updated, caret)) = receipt.position.apply(&position, suggestion) else { return; };
        let Some(document) = self.document.as_mut() else { return; };
        match document.replace_source(&updated) {
            Ok(true) => {
                self.source.update(cx, |editor, cx| {
                    editor.set_value(updated, window, cx);
                    editor.set_selected_range(caret..caret, cx);
                    editor.focus_handle(cx).focus(window, cx);
                });
                self.message = None;
                self.refresh_preview(cx);
                self.publish_viewer(cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SourcePosition, mermaid_assistance_at, suggestion_focus_current};
    use multi_launcher::diagram::DiagramDocumentController;

    #[test]
    fn diagram_source_suggestion_requires_same_restored_focus_and_opening() {
        let app = gpui_test::TestAppContext::single();
        let (restored, child) = app.update(|cx| (cx.focus_handle(), cx.focus_handle()));
        assert!(suggestion_focus_current(1, 1, &restored, Some(restored.clone())));
        assert!(!suggestion_focus_current(1, 1, &restored, Some(child)));
        assert!(!suggestion_focus_current(1, 1, &restored, None));
        assert!(!suggestion_focus_current(1, 2, &restored, Some(restored.clone())));
    }

    #[test]
    fn diagram_source_suggestion_utf8_receipt_is_one_undoable_edit() {
        let mut document = DiagramDocumentController::new();
        let original = "flowchart TD\r\nA[\"東京\"]\r\n";
        document.replace_source(original).unwrap();
        let session = document.session().unwrap();
        let revision = session.revision();
        let depth = session.undo_depth();
        let mut current = SourcePosition {
            revision, text: original.into(), caret: original.len(),
            selection: original.len()..original.len(), reversed: false,
        };
        let receipt = SourcePosition {
            revision, text: original.into(), caret: original.len(),
            selection: original.len()..original.len(), reversed: false,
        };
        let suggestion = mermaid_assistance_at(original, receipt.caret).unwrap().suggestions.remove(0);
        current.caret -= 1;
        assert!(receipt.apply(&current, &suggestion).is_none());
        current.caret += 1;
        current.revision += 1;
        assert!(receipt.apply(&current, &suggestion).is_none());
        current.revision -= 1;
        current.selection.start -= 2;
        assert!(receipt.apply(&current, &suggestion).is_none());
        current.selection.start += 2;
        let (updated, caret) = receipt.apply(&current, &suggestion).unwrap();
        assert_eq!(updated, "flowchart TD\r\nA[\"東京\"]\r\nNode[\"New node\"]");
        assert_eq!(caret, updated.len());
        assert!(document.replace_source(&updated).unwrap());
        assert_eq!(document.session().unwrap().undo_depth(), depth + 1);
        assert!(document.undo().unwrap());
        assert_eq!(document.session().unwrap().draft(), original);
        assert!(document.redo().unwrap());
        assert_eq!(document.session().unwrap().draft(), updated);
    }
}
