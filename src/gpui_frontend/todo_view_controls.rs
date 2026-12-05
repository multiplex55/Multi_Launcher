use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::plugins::note::{self, NoteLinkMenuTarget};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NOTE_LIMIT: usize = 12;

pub(super) struct TodoNotePicker {
    menu: Entity<PopupMenu>,
    bounds: Bounds<Pixels>,
    _dismiss: Subscription,
}

pub(super) struct TodoPriorityDrag {
    revision: u64,
    mount: utility_mount::MountReceipt,
    input: gpui::EntityId,
    motion: NumberDrag,
}

fn note_choices(targets: &[NoteLinkMenuTarget]) -> impl Iterator<Item = &NoteLinkMenuTarget> {
    targets.iter().take(NOTE_LIMIT)
}

fn note_token_suffix(text: &str, slug: &str) -> Option<String> {
    let token = format!("@note:{slug}");
    if slug.trim().is_empty() || text.contains(&token) {
        return None;
    }
    let separator = if text.is_empty() {
        ""
    } else {
        " "
    };
    Some(format!("{separator}{token}"))
}

impl TodoView {
    fn open_note_picker(
        &mut self,
        revision: u64,
        mount: utility_mount::MountReceipt,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.note_picker.is_some() || !self.draft_action_current(revision, &mount, window, cx) {
            return;
        }
        let Some(draft) = self
            .draft
            .as_ref()
            .filter(|draft| !draft.composing(window, cx))
        else {
            return;
        };
        let (version, targets) = match note::note_link_menu_targets_snapshot_with_version() {
            Ok((version, targets)) if !targets.is_empty() => (version, targets),
            Ok(_) => {
                self.feedback = Some("No saved notes to link.".into());
                cx.notify();
                return;
            }
            Err(error) => {
                self.feedback = Some(format!("Could not load notes: {error}"));
                cx.notify();
                return;
            }
        };
        let anchor = draft.link_focus().clone();
        anchor.focus(window, cx);
        let picked = Rc::new(RefCell::new(None::<String>));
        let selected = picked.clone();
        let action_scope = anchor.clone();
        let max_height = (window.viewport_size().height - px(16.)).max(px(24.));
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            note_choices(&targets).fold(
                menu.action_context(action_scope).max_h(max_height),
                |menu, target| {
                    let unique = !target.slug.is_empty()
                        && targets
                            .iter()
                            .filter(|row| row.slug == target.slug)
                            .take(2)
                            .count()
                            == 1;
                    let slug = target.slug.clone();
                    let picked = picked.clone();
                    menu.item(
                        PopupMenuItem::new(format!("{} ({})", target.title, target.slug))
                            .disabled(!unique)
                            .on_click(move |_, _, _| {
                                *picked.borrow_mut() = Some(slug.clone());
                            }),
                    )
                },
            )
        });
        let owner = cx.weak_entity();
        let popup_focus = menu.focus_handle(cx);
        let dismiss = window.subscribe(
            &menu,
            cx,
            move |dismissed, _: &DismissEvent, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view
                        .note_picker
                        .as_ref()
                        .is_some_and(|picker| picker.menu == dismissed)
                    {
                        return;
                    }
                    view.note_picker = None;
                    cx.notify();
                    let selected = selected.borrow_mut().take();
                    let owner = cx.weak_entity();
                    let anchor = anchor.clone();
                    let popup_focus = popup_focus.clone();
                    let mount = mount.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            if !mount.is_current()
                                || !mount.matches(&view.mount)
                                || !view.mounted(window.window_handle().window_id(), view.popout)
                                || view.note_picker.is_some()
                                || !view
                                    .draft
                                    .as_ref()
                                    .is_some_and(|draft| draft.revision == revision)
                                || !window.is_window_active()
                                || window.focused(cx).is_some_and(|focus| {
                                    focus != anchor && !popup_focus.contains(&focus, window)
                                })
                            {
                                return;
                            }
                            anchor.focus(window, cx);
                            if let Some(slug) = selected {
                                view.apply_note_choice(
                                    revision, &mount, version, &slug, window, cx,
                                );
                            }
                        });
                    });
                });
            },
        );
        self.priority_drag = None;
        self.note_picker = Some(TodoNotePicker {
            menu: menu.clone(),
            bounds,
            _dismiss: dismiss,
        });
        menu.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn apply_note_choice(
        &mut self,
        revision: u64,
        mount: &utility_mount::MountReceipt,
        notes_version: u64,
        slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.draft_action_current(revision, mount, window, cx) {
            return;
        }
        if note::note_version() != notes_version {
            self.feedback = Some("The selected note changed; open the note picker again.".into());
            cx.notify();
            return;
        }
        let Some(draft) = self
            .draft
            .as_ref()
            .filter(|draft| !draft.composing(window, cx))
        else {
            return;
        };
        draft.text_input().update(cx, |input, cx| {
            let text = input.value();
            if let Some(suffix) = note_token_suffix(&text, slug) {
                input.set_selected_range(text.len()..text.len(), cx);
                input.insert(suffix, window, cx);
            }
        });
        self.feedback = None;
        cx.notify();
    }

    pub(super) fn note_picker_trigger(
        &self,
        draft: &TodoDraft,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let anchor = bounds.clone();
        let mount = self.mount.clone();
        let revision = draft.revision;
        div()
            .relative()
            .child(
                canvas(
                    move |bounds, _, _| anchor.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                Button::new("todo-link-note")
                    .label("Select existing note")
                    .small()
                    .track_focus(draft.link_focus())
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(bounds) = bounds.get() {
                            view.open_note_picker(revision, mount.clone(), bounds, window, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_note_picker(&self) -> Option<AnyElement> {
        let picker = self.note_picker.as_ref()?;
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(picker.bounds, Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(picker.menu.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    #[inline(never)]
    pub(super) fn priority_control(
        &self,
        draft: &TodoDraft,
        blocked: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let input = draft.priority_input();
        if blocked {
            return draft.priority_field(true).into_any_element();
        }
        let revision = draft.revision;
        let input_id = input.entity_id();
        let mount = self.mount.clone();
        let press = cx.weak_entity();
        let motion = press.clone();
        let release = press.clone();
        div()
            .id("todo-priority-drag")
            .relative()
            .cursor_col_resize()
            .child(draft.priority_field(false))
            .child(number_drag_area(
                move |event, window, cx| {
                    if press
                        .update(cx, |view, cx| {
                            view.start_priority_drag(
                                revision,
                                &mount,
                                input_id,
                                event.position,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or(false)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                },
                move |event, inside, window, cx| {
                    if let Some(view) = motion.upgrade()
                        && view.read(cx).priority_drag.is_some()
                    {
                        view.update(cx, |view, cx| {
                            view.move_priority_drag(revision, input_id, event, inside, window, cx)
                        });
                    }
                },
                move |event, inside, window, cx| {
                    let _ = release.update(cx, |view, cx| {
                        view.end_priority_drag(revision, input_id, event, inside, window, cx)
                    });
                },
            ))
            .into_any_element()
    }

    fn start_priority_drag(
        &mut self,
        revision: u64,
        mount: &utility_mount::MountReceipt,
        input: gpui::EntityId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.priority_drag.is_some()
            || self.note_picker.is_some()
            || !self.draft_action_current(revision, mount, window, cx)
        {
            return false;
        }
        let Some(draft) = self.draft.as_ref() else {
            return false;
        };
        if draft.priority_input().entity_id() != input
            || draft.priority_input().focus_handle(cx).is_focused(window)
            || draft.composing(window, cx)
        {
            return false;
        }
        self.priority_drag = Some(TodoPriorityDrag {
            revision,
            mount: mount.clone(),
            input,
            motion: NumberDrag::new(
                position,
                f64::from(draft.priority_value(cx)),
                1.,
                Precision::Whole,
                0.0..=255.0,
            ),
        });
        true
    }

    fn move_priority_drag(
        &mut self,
        revision: u64,
        input: gpui::EntityId,
        event: &MouseMoveEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &self.priority_drag else {
            return;
        };
        if drag.revision != revision || drag.input != input {
            return;
        }
        if !self.draft_action_current(revision, &drag.mount, window, cx) {
            self.priority_drag = None;
            return;
        }
        let Some(drag) = self.priority_drag.as_mut() else {
            return;
        };
        let value = drag.motion.update(
            event.position,
            inside,
            event.modifiers.shift,
            window.scale_factor(),
        );
        if let Some(value) = value
            && let Some(draft) = &self.draft
            && draft.priority_input().entity_id() == input
        {
            draft.set_priority_value(value as u8, window, cx);
        }
    }

    fn end_priority_drag(
        &mut self,
        revision: u64,
        input: gpui::EntityId,
        event: &MouseUpEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .priority_drag
            .as_ref()
            .is_some_and(|drag| drag.revision == revision && drag.input == input)
        {
            return;
        }
        if let Some(drag) = self.priority_drag.take()
            && drag.motion.is_click(event.position, inside)
            && self.draft_action_current(revision, &drag.mount, window, cx)
            && let Some(draft) = &self.draft
            && draft.priority_input().entity_id() == input
        {
            let input = draft.priority_input();
            input.focus_handle(cx).focus(window, cx);
            input.update(cx, |input, cx| {
                input.set_selected_range(0..input.value().len(), cx)
            });
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NoteLinkMenuTarget, NumberDrag, Precision, note_choices, note_token_suffix, point, px,
    };

    #[test]
    fn todo_link_note_limits_in_canonical_order_and_appends_without_duplicate() {
        let rows = (0..14)
            .map(|index| NoteLinkMenuTarget {
                slug: format!("slug-{index}"),
                title: format!("Title {index}"),
                alias: None,
                aliases: Vec::new(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            note_choices(&rows)
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>(),
            rows[..12]
                .iter()
                .map(|note| note.slug.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(note_token_suffix("", "peer").as_deref(), Some("@note:peer"));
        assert_eq!(
            note_token_suffix("todo", "peer").as_deref(),
            Some(" @note:peer")
        );
        assert_eq!(
            note_token_suffix("todo ", "peer").as_deref(),
            Some(" @note:peer")
        );
        assert_eq!(note_token_suffix("todo @note:peers", "peer"), None);
    }

    #[test]
    fn todo_priority_motion_keeps_click_separate_and_clamps_whole_values() {
        let start = point(px(0.), px(0.));
        let click = NumberDrag::new(start, 1., 1., Precision::Whole, 0.0..=255.0);
        assert!(click.is_click(start, true));
        let mut movement = NumberDrag::new(start, 250., 1., Precision::Whole, 0.0..=255.0);
        let right = point(px(20.), px(0.));
        assert_eq!(movement.update(right, true, false, 1.), Some(255.));
        assert!(!movement.is_click(right, true));
        assert_eq!(
            movement.update(point(px(-300.), px(0.)), true, false, 1.),
            Some(0.)
        );
    }
}
