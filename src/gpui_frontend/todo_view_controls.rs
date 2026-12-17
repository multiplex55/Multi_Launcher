use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::base::StyledExt as _;
use multi_launcher::plugins::note::{self, Note, NoteLinkMenuTarget};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

const NOTE_LIMIT: usize = 12;
const ROW_NOTE_LIMIT: usize = 10;

#[derive(Clone)]
pub(super) struct TodoRowMenuReceipt {
    pub(super) owner: Arc<CheckedTodoOwner>,
    pub(super) snapshot: Arc<CheckedTodoSnapshot>,
    pub(super) id: String,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) filter: SharedString,
    pub(super) sort: TodoSortMode,
    pub(super) focus: FocusHandle,
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct TodoNoteOpenReceipt {
    view: WeakEntity<TodoView>,
    row: TodoRowMenuReceipt,
    source: Range<usize>,
    host: AnyWindowHandle,
    native: NativeWindow,
    popout: bool,
    visibility_revision: u64,
    focus_lease: Arc<AtomicBool>,
    note: Arc<Note>,
    note_version: u64,
    anchor: Option<String>,
    check_anchor: bool,
}

impl TodoNoteOpenReceipt {
    pub(in crate::gpui_frontend) fn host(&self) -> AnyWindowHandle { self.host }
    pub(in crate::gpui_frontend) fn native(&self) -> NativeWindow { self.native }
    pub(in crate::gpui_frontend) fn popout(&self) -> bool { self.popout }
    pub(in crate::gpui_frontend) fn note(&self) -> &Note { &self.note }
    pub(in crate::gpui_frontend) fn note_version(&self) -> u64 { self.note_version }
    pub(in crate::gpui_frontend) fn anchor(&self) -> Option<&str> { self.anchor.as_deref() }
    pub(in crate::gpui_frontend) fn check_anchor(&self) -> bool { self.check_anchor }
    pub(in crate::gpui_frontend) fn focus_lease_current(&self) -> bool {
        self.focus_lease.load(Ordering::Acquire)
    }

    pub(in crate::gpui_frontend) fn background_current(&self) -> bool {
        self.row.mount.is_current()
            && Arc::ptr_eq(&self.row.snapshot, &self.row.owner.snapshot())
            && note::note_version() == self.note_version
            && native_window_is_valid(self.native)
    }

    pub(in crate::gpui_frontend) fn durable_current(&self, current: impl Fn() -> bool) -> anyhow::Result<bool> {
        self.row.owner.durable_snapshot_current(&self.row.snapshot, current)
    }

    fn row_current(&self, view: &TodoView, cx: &App) -> bool {
        view.native == Some(self.native)
            && view.mounted(self.host.window_id(), self.popout)
            && view.visibility.request_revision.load(Ordering::Acquire) == self.visibility_revision
            && view.row_menu_receipt_current(&self.row, cx)
            && self.row.snapshot.entries.iter().find(|entry| entry.id == self.row.id)
                .and_then(|entry| note_links::note_occurrence(&entry.text, self.source.clone()))
                .is_some_and(|token| token.slug == self.note.slug && token.anchor == self.anchor())
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        !root.restart_admission.is_fenced()
            && self.background_current()
            && root.todo_view.as_ref().is_some_and(|view| {
                self.view.upgrade().is_some_and(|source| source.entity_id() == view.entity_id())
                    && self.row_current(view.read(cx), cx)
            })
            && if self.popout {
                root.todo_popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == self.host.window_id() && popup.native == Some(self.native)
                })
            } else {
                root.root_window.is_some_and(|host| host.window_id() == self.host.window_id())
                    && root.native_window == Some(self.native)
            }
    }

    pub(in crate::gpui_frontend) fn foreground_current(
        &self,
        root: &RootWindow,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.current(root, cx)
            && self.focus_lease_current()
            && self.host.window_id() == window.window_handle().window_id()
            && checked_native_window(window).ok().flatten() == Some(self.native)
            && current_foreground_identity() == Some(self.native.identity)
            && window.is_window_active()
            && self.row.focus.is_focused(window)
            && !window.has_active_dialog(cx)
            && root.action_sheet.is_none()
            && (self.popout || root.external_owner_is_current(Some(&self.row.focus), window, cx))
    }

    pub(in crate::gpui_frontend) fn report(&self, message: String, cx: &mut App) {
        let _ = self.view.update(cx, |view, cx| {
            if self.row_current(view, cx) {
                view.feedback = Some(message);
                cx.notify();
            }
        });
    }
}

fn todo_note_click(
    row: &TodoRowMenuReceipt,
    source: Range<usize>,
    token: note_links::NoteToken<'_>,
    notes: Option<&NoteCatalog>,
    note: Option<&Arc<Note>>,
    check_anchor: bool,
    cx: &mut Context<TodoView>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let row = row.clone();
    let expected = notes.zip(note).map(|(catalog, note)| (catalog.version, note.clone()));
    let anchor = token.anchor.map(str::to_owned);
    cx.listener(move |view, _, window, cx| {
        let Some((note_version, note)) = &expected else { return; };
        if !view.row_menu_receipt_current(&row, cx) || !view.current(window, cx) {
            return;
        }
        if note::note_version() != *note_version {
            view.feedback = Some("That note changed or is unavailable. Try opening it again.".into());
            cx.notify();
            return;
        }
        let Some(native) = view.native else { return; };
        row.focus.focus(window, cx);
        if !row.focus.is_focused(window) || !view.current(window, cx) {
            return;
        }
        let focus_lease = Arc::new(AtomicBool::new(true));
        let lease = focus_lease.clone();
        let focus_guard = cx.on_blur(&row.focus, window, move |_, _, _| {
            lease.store(false, Ordering::Release);
        });
        let receipt = TodoNoteOpenReceipt {
            view: cx.weak_entity(),
            row: row.clone(),
            source: source.clone(),
            host: view.host,
            native,
            popout: view.popout,
            visibility_revision: view.visibility.request_revision.load(Ordering::Acquire),
            focus_lease,
            note: note.clone(),
            note_version: *note_version,
            anchor: anchor.clone(),
            check_anchor,
        };
        let root = view.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                root.open_checked_todo_note(receipt, focus_guard, window, cx);
            });
        });
    })
}

enum RowMenuIntent {
    Edit,
    LinkNote {
        target: NoteLinkMenuTarget,
        notes_version: u64,
    },
}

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
    pub(super) fn linked_notes_for(&mut self, snapshot: &Arc<CheckedTodoSnapshot>) -> Option<Arc<NoteCatalog>> {
        let version = note::note_version();
        if let Some((todo, catalog)) = &self.linked_note_catalog
            && Arc::ptr_eq(todo, snapshot) && catalog.version == version
        {
            return Some(catalog.clone());
        }
        let catalog = Arc::new(NoteCatalog::capture(&snapshot.entries, version)?);
        self.linked_note_catalog = Some((snapshot.clone(), catalog.clone()));
        Some(catalog)
    }

    pub(super) fn render_linked_row_text(
        &self,
        entry: &TodoEntry,
        row: &TodoRowMenuReceipt,
        notes: Option<&NoteCatalog>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = appearance::current(cx).palette;
        let mut body = div().flex().items_center().gap(px(6.)).flex_shrink_0();
        for word in note_links::row_words(&entry.text) {
            let offset = word.source.start;
            body = if let Some(token) = word.note {
                let note = notes.and_then(|notes| notes.get(token.slug));
                let label = token.label(note.map(|note| note.title.as_str())).into_owned();
                let fixed_label = label.clone();
                body.child(
                    Button::new(format!("todo-inline-note-{offset}"))
                        .ghost()
                        .h(px(20.)).px_0().text_sm().flex_shrink_0()
                        .text_color(appearance::to_hsla(colors.hyperlink))
                        .label(label)
                        .accessibility_label(format!("Open note {fixed_label}"))
                        .disabled(!enabled || note.is_none())
                        .on_click(todo_note_click(row, word.source, token, notes, note, false, cx)),
                )
            } else {
                body.child(Label::new(word.text.to_owned()).id(format!("todo-word-{offset}"))
                    .text_sm().flex_shrink_0().whitespace_nowrap())
            };
        }
        body.child(Label::new(format!("p{}", entry.priority)).id("todo-priority-label").text_sm().flex_shrink_0())
            .children((!entry.tags.is_empty()).then(|| {
                Label::new(format!("#{:?}", entry.tags.join(", "))).id("todo-tags-label")
                    .text_sm().flex_shrink_0().whitespace_nowrap()
            }))
            .into_any_element()
    }

    pub(super) fn render_attached_notes(
        &self,
        entry: &TodoEntry,
        row: &TodoRowMenuReceipt,
        notes: Option<&NoteCatalog>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut links = note_links::row_words(&entry.text).filter_map(|word| {
            Some((word.source, word.note?))
        }).peekable();
        links.peek()?;
        let palette = appearance::current(cx).palette;
        let viewport_width = self.rows_scroll.bounds().size.width;
        let group_width = if viewport_width > px(16.) { viewport_width } else { px(342.) };
        let mut group = div().id("todo-attached-notes").flex().flex_col()
            .w(group_width).gap_1().px(px(6.)).py_1().border_1().rounded(px(3.))
            .border_color(appearance::to_hsla(palette.control_border))
            .child(Label::new("Attached notes").id("todo-attached-notes-heading").text_sm());
        for (source, token) in links {
            let offset = source.start;
            let note = notes.and_then(|notes| notes.get(token.slug));
            let title = note.map_or(token.slug, |note| note.title.as_str());
            let excerpt = note.map_or_else(|| "note not found".to_owned(), |note| {
                note_links::attached_note_excerpt(&note.content, token.anchor)
            });
            // Keep the excerpt's words and the action in one wrapping flow.
            // A single, intrinsically wide Label would force the title and
            // action onto their own lines in the horizontal list.
            let item = div().flex().flex_wrap().items_center().gap_x(px(3.)).gap_y(px(1.))
                .child(Label::new(title.to_owned()).id(format!("todo-attachment-title-{offset}"))
                    .text_sm().font_semibold().mr(px(3.)).max_w_full())
                .children(excerpt.split_whitespace().enumerate().map(|(index, word)| {
                    Label::new(word.to_owned()).id(format!("todo-attachment-{offset}-word-{index}"))
                        .text_size(px(11.)).line_height(px(16.)).max_w_full()
                }))
                .child(Button::new(format!("todo-attachment-open-{offset}")).small().h(px(28.)).ml(px(5.))
                    .label("Open at anchor")
                    .accessibility_label(format!("Open note {title} at referenced anchor"))
                    .disabled(!enabled || note.is_none())
                    .on_click(todo_note_click(row, source, token, notes, note, true, cx)));
            group = group.child(item);
        }
        Some(group.into_any_element())
    }

    fn row_menu_receipt_current(
        &self,
        receipt: &TodoRowMenuReceipt,
        cx: &App,
    ) -> bool {
        !self.host_close_blocked()
            && self.note_picker.is_none()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && self.filter.read(cx).value() == receipt.filter
            && self.sort == receipt.sort
            && Arc::ptr_eq(&receipt.snapshot, &receipt.owner.snapshot())
            && self.owner.lock().ok().and_then(|slot| slot.clone())
                .is_some_and(|owner| owner.is_ok_and(|owner| Arc::ptr_eq(&owner, &receipt.owner)))
    }

    pub(super) fn open_row_menu(
        &mut self,
        receipt: TodoRowMenuReceipt,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.row_menu_receipt_current(&receipt, cx) || !self.current(window, cx) {
            return false;
        }
        receipt.focus.focus(window, cx);
        if !receipt.focus.is_focused(window) || !self.current(window, cx) {
            return false;
        }
        let catalog = note::note_link_menu_targets_snapshot_with_version().ok();
        let pending = Rc::new(RefCell::new(None::<RowMenuIntent>));
        let items = pending.clone();
        let focus = receipt.focus.clone();
        let max_height = (window.viewport_size().height - px(16.)).max(px(24.));
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let edit = items.clone();
            let mut menu = menu.action_context(focus).max_h(max_height)
                .item(PopupMenuItem::new("Edit Todo").on_click(move |_, _, _| {
                    *edit.borrow_mut() = Some(RowMenuIntent::Edit);
                }))
                .separator()
                .label("Link note");
            if let Some((notes_version, targets)) = catalog {
                for target in targets.iter().take(ROW_NOTE_LIMIT) {
                    let unique = !target.slug.is_empty()
                        && targets.iter().filter(|other| other.slug == target.slug).count() == 1;
                    let target = target.clone();
                    let items = items.clone();
                    menu = menu.item(PopupMenuItem::new(format!("@note:{} {}", target.slug, target.title))
                        .disabled(!unique).on_click(move |_, _, _| {
                            *items.borrow_mut() = Some(RowMenuIntent::LinkNote {
                                target: target.clone(), notes_version,
                            });
                        }));
                }
            }
            menu
        });
        let view = cx.weak_entity();
        let popup_focus = menu.focus_handle(cx);
        let dismiss = window.subscribe(&menu, cx, move |dismissed, _: &DismissEvent, window, app| {
            let _ = view.update(app, |view, cx| {
                if view.note_picker.as_ref().is_none_or(|picker| picker.menu != dismissed) {
                    return;
                }
                view.note_picker = None;
                let intent = pending.borrow_mut().take();
                let owner = cx.weak_entity();
                let receipt = receipt.clone();
                let popup_focus = popup_focus.clone();
                window.on_next_frame(move |window, app| {
                    deliver_row_menu(owner, receipt, popup_focus, intent, 2, window, app);
                });
                cx.notify();
            });
        });
        self.priority_drag = None;
        self.note_picker = Some(TodoNotePicker {
            menu: menu.clone(),
            bounds: Bounds::new(origin, size(px(0.), px(0.))),
            _dismiss: dismiss,
        });
        menu.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn link_note_from_row(
        &mut self,
        row: &TodoRowMenuReceipt,
        target: NoteLinkMenuTarget,
        notes_version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if note::note_version() != notes_version {
            self.feedback = Some("The selected note changed; open the row menu again.".into());
            cx.notify();
            return;
        }
        self.start_checked_write(
            row.owner.clone(),
            TodoWrite::LinkNote {
                snapshot: row.snapshot.clone(),
                id: row.id.clone(),
                target,
                notes_version,
            },
            window,
            cx,
        );
    }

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

fn deliver_row_menu(
    owner: WeakEntity<TodoView>,
    receipt: TodoRowMenuReceipt,
    popup_focus: FocusHandle,
    mut intent: Option<RowMenuIntent>,
    retries: u8,
    window: &mut Window,
    app: &mut App,
) {
    let waiting = owner.update(app, |view, cx| {
        if !view.mounted(window.window_handle().window_id(), view.popout)
            || !view.row_menu_receipt_current(&receipt, cx)
            || window.focused(cx).is_some_and(|focus| {
                focus != receipt.focus && !popup_focus.contains(&focus, window)
            })
        {
            return false;
        }
        let contexts = window.context_stack();
        if context_stack_has_primary(&contexts, "PopupMenu") {
            return window.focused(cx).is_some_and(|focus| popup_focus.contains(&focus, window));
        }
        if window.has_active_dialog(cx) || !window.is_window_active() {
            return false;
        }
        receipt.focus.focus(window, cx);
        if !receipt.focus.is_focused(window) || !view.current(window, cx) {
            return false;
        }
        match intent.take() {
            Some(RowMenuIntent::Edit) => {
                view.begin_edit(&receipt.id, receipt.snapshot.clone(), window, cx);
            }
            Some(RowMenuIntent::LinkNote { target, notes_version }) => {
                view.link_note_from_row(&receipt, target, notes_version, window, cx);
            }
            None => {}
        }
        false
    }).unwrap_or(false);
    if waiting && retries > 0 {
        window.on_next_frame(move |window, app| {
            deliver_row_menu(owner, receipt, popup_focus, intent, retries - 1, window, app);
        });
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
