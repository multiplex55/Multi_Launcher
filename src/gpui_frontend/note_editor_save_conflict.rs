//! The window owns this decision. Closing the dialog drops its pending action.
use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Overwrite,
    SaveAsNew,
    Cancel,
}

struct Review {
    issued: SaveAttemptReceipt,
    epoch: u64,
    revision: u64,
    after: Cell<Option<AfterSave>>,
}

fn emphasized(button: Button, color: Hsla) -> gpui::Div {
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

impl Review {
    fn take(
        &self,
        choice: Choice,
        attempt: Option<&SaveAttemptReceipt>,
        epoch: u64,
        revision: u64,
    ) -> Option<AfterSave> {
        let after = self.after.take()?;
        (choice != Choice::Cancel
            && attempt == Some(&self.issued)
            && self.epoch == epoch
            && self.revision == revision)
            .then_some(after)
    }
}

impl NoteEditor {
    pub(super) fn show_save_conflict(
        &mut self,
        issued: SaveAttemptReceipt,
        conflict: Arc<note::NoteSaveConflict>,
        after: AfterSave,
        alias_reset: Option<aliases::AliasInputReset>,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The previous close footer must not survive Cancel, Escape or title close.
        let review = Rc::new(Review {
            issued,
            epoch: self.set_decision(None),
            revision: self.link_revision.load(Ordering::Acquire),
            after: Cell::new(Some(after)),
        });
        self.message = None;
        let reset = Rc::new(RefCell::new(alias_reset));
        let mount = self.mount.clone();
        let body = self.body.clone();
        let source = body.read(cx).value();
        let editor = cx.weak_entity();
        let controls = [
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        ];
        let initial = Cell::new(true);
        let prompt = prompt::Prompt::new(window, cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial.replace(false) {
                controls[2].focus(window, cx);
            }
            let decide = {
                let prompt = prompt.clone();
                let controls = controls.clone();
                let editor = editor.clone();
                let body = body.clone();
                let source = source.clone();
                let review = review.clone();
                let mount = mount.clone();
                let conflict = conflict.clone();
                let reset = reset.clone();
                move |choice: Choice, window: &mut Window, app: &mut App| {
                    if (choice != Choice::Cancel
                        && !controls.iter().any(|focus| focus.is_focused(window)))
                        || !prompt.dismiss(window, app)
                    {
                        return;
                    }
                    let _ = editor.update(app, |view, cx| {
                        let Some(after) = review.take(
                            choice,
                            view.save_attempt_receipt(cx.entity_id()).as_ref(),
                            view.decision_epoch.load(Ordering::Acquire),
                            view.link_revision.load(Ordering::Acquire),
                        ) else {
                            return;
                        };
                        if view.pending
                            || !mount.is_current()
                            || !mount.matches(&view.mount)
                            || view.body != body
                            || body.read(cx).value() != source
                            || !view.current(window, cx)
                            || !view.root.upgrade().is_some_and(|root| {
                                let root = root.read(cx);
                                root.note_editors.save_attempt_owner_current(&review.issued)
                                    && root.note_save_host_owner(review.issued.host).is_some_and(
                                        |owner| save_host_owner_matches(review.issued.host, owner),
                                    )
                            })
                        {
                            return;
                        }
                        let retry = match choice {
                            Choice::Overwrite => {
                                note::EditorSaveChoice::Overwrite(conflict.clone())
                            }
                            Choice::SaveAsNew => {
                                note::EditorSaveChoice::SaveAsNew(conflict.clone())
                            }
                            Choice::Cancel => return,
                        };
                        view.save_with_choice(
                            after,
                            None,
                            None,
                            Some((retry, reset.take())),
                            window,
                            cx,
                        );
                    });
                }
            };
            let key_controls = controls.clone();
            let escape = decide.clone();
            let action = decide.clone();
            let overwrite = decide.clone();
            let save_as_new = decide.clone();
            let dismiss = decide.clone();
            let body = div()
                .id("note-conflict-prompt")
                .flex()
                .flex_col()
                .gap_1()
                .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if key == "tab" {
                        window.prevent_default();
                        cx.stop_propagation();
                        if let Some(index) = key_controls.iter().position(|f| f.is_focused(window))
                        {
                            let step = if event.keystroke.modifiers.shift {
                                2
                            } else {
                                1
                            };
                            key_controls[(index + step) % 3].focus(window, cx);
                        }
                    } else if event.is_held && matches!(key, "enter" | "space" | "escape") {
                        window.prevent_default();
                        cx.stop_propagation();
                    } else if key == "escape" && event.keystroke.modifiers == Modifiers::default() {
                        window.prevent_default();
                        cx.stop_propagation();
                        escape(Choice::Cancel, window, cx);
                    }
                })
                .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                    cx.stop_propagation();
                    action(Choice::Cancel, window, cx);
                })
                .child(
                    Label::new("A note with this name already exists.")
                        .id("note-conflict-heading")
                        .text_size(px(17.))
                        .line_height(px(20.))
                        .whitespace_normal(),
                )
                .children(error.clone().map(|message| {
                    Label::new(message)
                        .id("note-conflict-error")
                        .text_color(cx.theme().danger)
                        .whitespace_normal()
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(emphasized(
                            Button::new("note-conflict-overwrite")
                                .small()
                                .compact()
                                .h(px(28.))
                                .label("Overwrite")
                                .track_focus(&controls[0])
                                .on_click(move |_, window, cx| {
                                    overwrite(Choice::Overwrite, window, cx)
                                }),
                            cx.theme().danger,
                        ))
                        .child(emphasized(
                            Button::new("note-conflict-new")
                                .small()
                                .compact()
                                .h(px(28.))
                                .label("Save as New")
                                .track_focus(&controls[1])
                                .on_click(move |_, window, cx| {
                                    save_as_new(Choice::SaveAsNew, window, cx)
                                }),
                            cx.theme().primary,
                        ))
                        .child(
                            Button::new("note-conflict-cancel")
                                .small()
                                .compact()
                                .h(px(28.))
                                .label("Cancel")
                                .track_focus(&controls[2])
                                .on_click(move |_, window, cx| decide(Choice::Cancel, window, cx)),
                        ),
                );
            prompt.render(
                dialog.keyboard(false),
                "Note exists",
                body,
                move |window, cx| dismiss(Choice::Cancel, window, cx),
                cx,
            )
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AfterSave, Choice, ForegroundIdentity, Identity, NativeWindow, Review, SaveAttemptReceipt,
        SaveHostReceipt, WindowId, floating_workspace, note_editor_host,
    };
    use std::cell::Cell;

    #[test]
    fn conflict_keeps_close_only_for_a_single_exact_save_decision() {
        let issued = SaveAttemptReceipt {
            editor: gpui_kit::EntityId::from(12),
            identity: Identity::NewDraft("draft".into()),
            host: SaveHostReceipt {
                key: floating_workspace::NoteEditorWindowId(4),
                mount: floating_workspace::MountIdentity {
                    generation: 1,
                    session_epoch: 2,
                },
                presentation: note_editor_host::Presentation::Docked,
                window: WindowId::from(20),
                native: NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: 30,
                        process_id: 50,
                        thread_id: 60,
                    },
                },
                native_host: None,
            },
            attempt: 2,
        };
        let review = || Review {
            issued: issued.clone(),
            epoch: 7,
            revision: 5,
            after: Cell::new(Some(AfterSave::Close)),
        };
        let cancel = review();
        assert!(cancel.take(Choice::Cancel, Some(&issued), 7, 5).is_none());
        assert!(
            cancel
                .take(Choice::Overwrite, Some(&issued), 7, 5)
                .is_none()
        );
        let mut moved = issued.clone();
        moved.host.window = WindowId::from(21);
        for choice in [Choice::Overwrite, Choice::SaveAsNew] {
            assert!(review().take(choice, Some(&moved), 7, 5).is_none());
            assert!(review().take(choice, Some(&issued), 8, 5).is_none());
            assert!(review().take(choice, Some(&issued), 7, 6).is_none());
            let valid = review();
            assert!(matches!(
                valid.take(choice, Some(&issued), 7, 5),
                Some(AfterSave::Close)
            ));
            assert!(valid.take(choice, Some(&issued), 7, 5).is_none());
        }
    }
}
