use super::*;
use todo_quick_add_list::jump::{self, Jump, Owner as _};
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::base::input::Escape;
use gpui_kit::component::ActiveTheme as _;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::TodoQuickAdd;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 200.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.,
    height: 150.,
};
const TITLE_HEIGHT: f32 = 42.;
const COLLAPSED_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 132.,
    height: TITLE_HEIGHT,
};

fn identity(mount: &utility_mount::MountReceipt) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: mount.generation(),
        session_epoch: mount.owner_identity(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Text,
    Tags,
    Priority,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Submission {
    Queued(u64),
    Writing(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Origin {
    pub(super) slot: dashboard::SlotIdentity,
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) revision: u64,
}

#[derive(Clone)]
pub(super) struct Receipt {
    pub(super) origin: Origin,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) revision: u64,
    pub(super) text: String,
    pub(super) tags: String,
    pub(super) priority: u8,
    pub(super) persist_tags: bool,
}

#[derive(Clone)]
pub(super) enum Event {
    Add {
        receipt: Receipt,
        draft: Draft,
    },
    Close {
        receipt: Receipt,
        draft_revision: u64,
    },
}

pub(super) type Handler = Rc<dyn Fn(Event, &mut Window, &mut Context<TodoQuickAdd>)>;

pub(super) struct TodoQuickAdd {
    receipt: Receipt,
    revision: u64,
    jump: Jump,
    list: Entity<todo_quick_add_list::TodoQuickAddList>,
    text: Entity<InputState>,
    tags: Entity<InputState>,
    priority: Entity<InputState>,
    accepted_priority: u8,
    persist_tags: bool,
    collapsed: bool,
    submission: Option<Submission>,
    preserve_filter_focus_on_success: bool,
    feedback: Option<String>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    handler: Handler,
    _subscriptions: Vec<Subscription>,
    priority_drag: Rc<RefCell<Option<NumberDrag>>>,
}

impl TodoQuickAdd {
    pub(super) fn new(
        origin: Origin,
        mount: utility_mount::MountReceipt,
        list: Entity<todo_quick_add_list::TodoQuickAddList>,
        controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
        handler: Handler,
    ) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx));
        let tags = cx.new(|cx| InputState::new(window, cx).placeholder(""));
        let priority = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let receipt = Receipt {
            origin,
            mount,
            host: window.window_handle().window_id(),
        };

        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.observe(&list, |_, _, cx| cx.notify()),
            Self::subscribe_input(Field::Text, &text, window, cx),
            Self::subscribe_input(Field::Tags, &tags, window, cx),
            Self::subscribe_input(Field::Priority, &priority, window, cx),
        ];

        Self {
            receipt,
            revision: 1,
            list,
            text,
            tags,
            priority,
            accepted_priority: 0,
            persist_tags: false,
            collapsed: false,
            submission: None,
            preserve_filter_focus_on_success: false,
            feedback: None,
            jump: Jump::new("todo-quick-add", controller, &focus, window, cx),
            focus,
            resize_focus: cx.focus_handle(),
            handler,
            _subscriptions: subscriptions,
            priority_drag: Rc::new(RefCell::new(None)),
        }
    }

    fn subscribe_input(
        field: Field,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            input,
            window,
            move |form, source, event: &InputEvent, window, cx| {
                if !form.input_current(field, &source, window, cx) {
                    return;
                }

                match (field, event) {
                    (Field::Text, InputEvent::Change) | (Field::Tags, InputEvent::Change) => {
                        form.bump_revision();
                        form.feedback = None;
                        cx.notify();
                    }
                    (
                        Field::Text,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        },
                    ) => {
                        form.submit(window, cx);
                    }
                    (Field::Priority, InputEvent::Change) => {
                        let value = source.read(cx).value();
                        if let Ok(value) = value.trim().parse::<u16>()
                            && value <= u16::from(u8::MAX)
                        {
                            form.accepted_priority = value as u8;
                        }
                        form.bump_revision();
                        form.feedback = None;
                        cx.notify();
                    }
                    (Field::Priority, InputEvent::Blur) => {
                        form.normalize_priority(&source, window, cx);
                    }
                    (
                        Field::Priority,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        },
                    ) => {
                        form.normalize_priority(&source, window, cx);
                    }
                    _ => {}
                }
            },
        )
    }

    fn input(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::Text => &self.text,
            Field::Tags => &self.tags,
            Field::Priority => &self.priority,
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    fn input_current(
        &self,
        field: Field,
        source: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        !self.pending()
            && !self.list.read(cx).is_busy()
            && self.receipt.mount.is_current()
            && self.receipt.host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && self.input(field) == source
            && !source.read(cx).has_active_composition()
    }

    pub(super) fn pending(&self) -> bool {
        self.submission.is_some()
    }

    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.pending() || self.list.read(cx).is_busy()
    }

    fn normalize_priority(
        &mut self,
        source: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entered = source.read(cx).value();
        let parsed = entered.trim().parse::<u16>().ok();
        let normalized = parsed
            .map(|value| value.min(u16::from(u8::MAX)) as u8)
            .unwrap_or(self.accepted_priority);
        self.accepted_priority = normalized;
        let displayed = normalized.to_string();
        if entered.as_str() != displayed {
            source.update(cx, |input, cx| input.set_value(displayed, window, cx));
            self.bump_revision();
            cx.notify();
        }
    }

    fn parsed_priority(&self, cx: &App) -> Option<u8> {
        let value = self.priority.read(cx).value();
        let parsed = value.trim().parse::<u16>().ok()?;
        u8::try_from(parsed).ok()
    }

    fn can_submit(&self, window: &mut Window, cx: &mut App) -> bool {
        !self.pending()
            && !self.list.read(cx).is_busy()
            && self.receipt.mount.is_current()
            && self.receipt.host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
            && !self.text.read(cx).has_active_composition()
            && !self.tags.read(cx).has_active_composition()
            && !self.priority.read(cx).has_active_composition()
            && !self.text.read(cx).value().trim().is_empty()
            && self.parsed_priority(cx).is_some()
    }

    fn draft(&self, cx: &App) -> Option<Draft> {
        Some(Draft {
            revision: self.revision,
            text: self.text.read(cx).value().to_string(),
            tags: self.tags.read(cx).value().to_string(),
            priority: self.parsed_priority(cx)?,
            persist_tags: self.persist_tags,
        })
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit(window, cx) {
            return;
        }
        let Some(draft) = self.draft(cx) else {
            return;
        };
        self.submission = Some(Submission::Queued(draft.revision));
        self.preserve_filter_focus_on_success = false;
        self.feedback = None;
        let event = Event::Add {
            receipt: self.receipt.clone(),
            draft,
        };
        (self.handler)(event, window, cx);
        cx.notify();
    }

    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pending()
            || self.list.read(cx).is_busy()
            || !self.receipt.mount.is_current()
            || self.receipt.host != window.window_handle().window_id()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        (self.handler)(
            Event::Close {
                receipt: self.receipt.clone(),
                draft_revision: self.revision,
            },
            window,
            cx,
        );
        true
    }

    fn focus_new_todo(&self, receipt: &Receipt, window: &mut Window, cx: &mut App) -> bool {
        if self.collapsed || !self.receipt_current(receipt, window) || window.has_active_dialog(cx)
        {
            return false;
        }
        self.text.focus_handle(cx).focus(window, cx);
        true
    }

    fn reset_for_card_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.tags
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.priority
            .update(cx, |input, cx| input.set_value("0", window, cx));
        self.accepted_priority = 0;
        self.priority_drag.borrow_mut().take();
        let receipt = self.receipt.clone();
        let _ = self.list.update(cx, |list, cx| {
            list.replace_form_receipt(receipt.into(), window, cx);
        });
        self.feedback = None;
        self.bump_revision();
        cx.notify();
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.receipt.mount.is_current()
            && (self.focus.contains_focused(window, cx) || self.resize_focused(window))
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        !self.collapsed && self.resize_focus.is_focused(window)
    }

    pub(super) fn focus_pointer(
        &self,
        kind: floating_workspace::PointerKind,
        window: &mut Window,
        cx: &mut App,
    ) {
        if kind == floating_workspace::PointerKind::Resize && !self.collapsed {
            self.resize_focus.focus(window, cx);
        } else if !self.owns_focus(window, cx) {
            self.focus_new_todo(&self.receipt, window, cx);
        }
    }

    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.receipt.mount.is_current() && identity(&self.receipt.mount) == mount
    }

    /// Completes only the submission whose exact draft is still pending.
    /// On errors, the user's values remain available for correction and retry.
    pub(super) fn finish_add(
        &mut self,
        receipt: &Receipt,
        draft: &Draft,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.receipt_current(receipt, window)
            || self.submission != Some(Submission::Writing(draft.revision))
            || self.revision != draft.revision
        {
            return false;
        }

        self.submission = None;
        let restore_text_focus = !self.preserve_filter_focus_on_success;
        self.preserve_filter_focus_on_success = false;
        match result {
            Ok(()) => {
                self.text
                    .update(cx, |input, cx| input.set_value(String::new(), window, cx));
                self.accepted_priority = 0;
                self.priority
                    .update(cx, |input, cx| input.set_value("0", window, cx));
                if !draft.persist_tags {
                    self.tags
                        .update(cx, |input, cx| input.set_value(String::new(), window, cx));
                }
                self.bump_revision();
                self.feedback = None;
                if restore_text_focus
                    && window.is_window_active()
                    && self.focus.contains_focused(window, cx)
                {
                    self.text.focus_handle(cx).focus(window, cx);
                }
            }
            Err(error) => self.feedback = Some(error),
        }
        cx.notify();
        true
    }

    fn receipt_current(&self, receipt: &Receipt, window: &Window) -> bool {
        self.receipt.origin == receipt.origin
            && self.receipt.mount.matches(&receipt.mount)
            && self.receipt.mount.is_current()
            && self.receipt.host == receipt.host
            && self.receipt.host == window.window_handle().window_id()
    }

    pub(super) fn receipt(&self) -> Receipt {
        self.receipt.clone()
    }

    fn submit_from_filter(
        &mut self,
        receipt: &Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.receipt_current(receipt, window)
            || self.collapsed
            || self.list.read(cx).is_busy()
            || !self.list.read(cx).filter_is_focused(window, cx)
        {
            return false;
        }
        self.submit(window, cx);
        if self.pending() {
            self.preserve_filter_focus_on_success = true;
        }
        self.pending()
    }

    fn reject_queued_add(
        &mut self,
        receipt: &Receipt,
        draft: &Draft,
        feedback: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.receipt_current(receipt, window)
            || self.submission != Some(Submission::Queued(draft.revision))
            || self.revision != draft.revision
        {
            return false;
        }
        self.submission = None;
        self.preserve_filter_focus_on_success = false;
        self.feedback = Some(feedback);
        cx.notify();
        true
    }
}

impl jump::Owner for TodoQuickAdd {
    fn jump(&mut self) -> &mut Jump { &mut self.jump }

    fn scope(&self, window: &Window, cx: &App) -> Option<jump::Scope> {
        let list = self.list.read(cx);
        let receipt = list.receipt().form.dashboard()?;
        if self.collapsed || self.pending() || self.priority_drag.borrow().is_some()
            || !self.receipt_current(&receipt, window)
            || [&self.text, &self.tags, &self.priority].iter().any(|input| input.read(cx).has_active_composition())
        { return None; }
        list.jump_scope(self.revision, &self.jump, window, cx)
    }
}

impl Render for TodoQuickAdd {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.receipt.mount.is_current()
            && self.receipt.host == window.window_handle().window_id();
        let pending = self.pending() || self.list.read(cx).is_busy();
        let read_only = self.list.read(cx).is_read_only();
        let text_value = self.text.read(cx).value();
        let dialog_open = window.has_active_dialog(cx);
        let can_add = current
            && !pending
            && !dialog_open
            && !text_value.trim().is_empty()
            && self.parsed_priority(cx).is_some()
            && !self.text.read(cx).has_active_composition()
            && !self.tags.read(cx).has_active_composition()
            && !self.priority.read(cx).has_active_composition();
        let scope = (!dialog_open).then(|| self.scope(window, cx)).flatten();
        let handles = self.jump.handles.clone();
        let scroll = self.jump.scroll.clone();
        let paint = self.jump.begin(scope, cx);
        let theme = cx.theme();
        let ring = theme.ring;
        let danger = theme.danger;
        let form = cx.weak_entity();
        let persist_receipt = self.receipt.clone();
        let checkbox = Checkbox::new("todo-quick-add-persist-tags")
            .track_focus(&handles[0]).tab_stop(true)
            .accessibility_label("Persist Tags")
            .checked(self.persist_tags)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .disabled(!current || pending || dialog_open)
            .on_change(move |state, _, window, app| {
                let _ = form.update(app, |form, cx| {
                    if !form.receipt_current(&persist_receipt, window)
                        || form.pending()
                        || window.has_active_dialog(cx)
                        || form.text.read(cx).has_active_composition()
                        || form.tags.read(cx).has_active_composition()
                        || form.priority.read(cx).has_active_composition()
                    {
                        return;
                    }
                    form.persist_tags = state == CheckboxState::Checked;
                    form.bump_revision();
                    cx.notify();
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        CheckboxIndicator::new()
                            .checked(self.persist_tags)
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(theme.input)
                            .when(self.persist_tags, |indicator| {
                                indicator
                                    .bg(theme.accent)
                                    .text_color(theme.accent_foreground)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if self.persist_tags { "✓" } else { "" }),
                    )
                    .child(Label::new("Persist Tags").text_size(px(13.0))),
            );

        let add_receipt = self.receipt.clone();
        let add = Button::new("todo-quick-add-submit")
            .track_focus(&handles[1])
            .label("Add")
            .small()
            .disabled(!can_add)
            .on_click(cx.listener(move |form, _, window, cx| {
                if form.receipt_current(&add_receipt, window) {
                    form.submit(window, cx);
                }
            }));

        let priority = self.priority.clone();
        let priority_press_input = priority.clone();
        let priority_move_input = priority.clone();
        let priority_release_input = priority.clone();
        let receipt = self.receipt.clone();
        let drag = self.priority_drag.clone();
        let press_receipt = receipt.clone();
        let press_drag = drag.clone();
        let press_owner = cx.weak_entity();
        let move_receipt = receipt.clone();
        let move_drag = drag.clone();
        let move_owner = press_owner.clone();
        let release_receipt = receipt.clone();
        let release_drag = drag.clone();
        let release_owner = press_owner.clone();
        let priority_pointer_capture = number_drag_area(
            move |event, window, app| {
                if !current
                    || pending
                    || !window.is_window_active()
                    || priority_press_input.focus_handle(app).is_focused(window)
                {
                    return;
                }
                let value = press_owner
                    .update(app, |form, cx| {
                        (form.receipt_current(&press_receipt, window)
                            && form.input_current(
                                Field::Priority,
                                &priority_press_input,
                                window,
                                cx,
                            ))
                        .then_some(form.accepted_priority)
                    })
                    .ok()
                    .flatten();
                if let Some(value) = value {
                    *press_drag.borrow_mut() = Some(NumberDrag::new(
                        event.position,
                        f64::from(value),
                        1.0,
                        Precision::Whole,
                        0.0..=255.0,
                    ));
                    window.prevent_default();
                }
            },
            move |event, inside, window, app| {
                if !window.is_window_active() || event.pressed_button != Some(MouseButton::Left) {
                    move_drag.borrow_mut().take();
                    return;
                }
                let next = move_drag.borrow_mut().as_mut().and_then(|drag| {
                    drag.update(
                        event.position,
                        inside,
                        event.modifiers.shift,
                        window.scale_factor(),
                    )
                });
                if let Some(next) = next {
                    let _ = move_owner.update(app, |form, cx| {
                        if !form.receipt_current(&move_receipt, window)
                            || !form.input_current(
                                Field::Priority,
                                &priority_move_input,
                                window,
                                cx,
                            )
                        {
                            move_drag.borrow_mut().take();
                            return;
                        }
                        form.accepted_priority = next as u8;
                        form.bump_revision();
                        form.feedback = None;
                        priority_move_input.update(cx, |input, cx| {
                            input.set_value(format!("{next:.0}"), window, cx)
                        });
                        cx.notify();
                    });
                }
            },
            move |event, inside, window, app| {
                let Some(drag) = release_drag.borrow_mut().take() else {
                    return;
                };
                let valid = release_owner
                    .update(app, |form, cx| {
                        form.receipt_current(&release_receipt, window)
                            && form.input_current(
                                Field::Priority,
                                &priority_release_input,
                                window,
                                cx,
                            )
                    })
                    .unwrap_or(false);
                if !valid {
                    return;
                }
                if drag.is_click(event.position, inside) {
                    priority_release_input.focus_handle(app).focus(window, app);
                    priority_release_input.update(app, |input, cx| input.select_all(window, cx));
                }
                window.prevent_default();
                app.stop_propagation();
            },
        );

        div()
            .id("todo-quick-add-form")
            .key_context("TodoQuickAddPane")
            .track_focus(&self.focus)
            .capture_action(cx.listener(|form, _: &Escape, window, cx| {
                if form.focus.contains_focused(window, cx) {
                    let _ = form.request_close(window, cx);
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .size_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .px(px(8.0))
            .py(px(11.0))
            .gap(px(6.0))
            .when(!read_only, |form| {
                form.child(paint.control(checkbox, 0, "Persist Tags", true, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                Label::new("New Todo")
                                    .text_size(px(13.0))
                                    .w(px(64.0))
                                    .flex_shrink_0(),
                            )
                            .child(
                                paint.input(Input::new(&self.text)
                                    .aria_label("New Todo")
                                    .small()
                                    .flex_1()
                                    .min_w(px(80.0))
                                    .max_w(px(230.0))
                                    .disabled(!current || pending || dialog_open), "New Todo", &self.text, cx),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                Label::new("Tags")
                                    .text_size(px(13.0))
                                    .w(px(64.0))
                                    .flex_shrink_0(),
                            )
                            .child(
                                paint.input(Input::new(&self.tags)
                                    .aria_label("Tags")
                                    .small()
                                    .flex_1()
                                    .min_w(px(80.0))
                                    .max_w(px(230.0))
                                    .disabled(!current || pending || dialog_open), "Tags", &self.tags, cx),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(Label::new("Priority").text_size(px(13.0)).w(px(64.0)))
                            .child(
                                paint.input(div()
                                    .relative()
                                    .w(px(40.0))
                                    .h(px(28.0))
                                    .child(
                                        Input::new(&self.priority)
                                            .aria_label("Priority")
                                            .small()
                                            .w(px(40.0))
                                            .h(px(28.0))
                                            .disabled(!current || pending || dialog_open),
                                    )
                                    .child(priority_pointer_capture), "Priority", &self.priority, cx),
                            )
                            .child(paint.control(add, 1, "Add", can_add, cx)),
                    )
                    .when_some(self.feedback.clone(), |form, feedback| {
                        form.child(
                            Label::new(feedback)
                                .text_size(px(12.0))
                                .text_color(danger),
                        )
                    })
            })
            .child(self.list.update(cx, |list, cx| list.render_management(&paint, window, cx)))
            .children(paint.publisher)
    }
}

impl RootWindow {
    pub(super) fn handle_todo_jump(
        &mut self, standalone: bool, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let key = if standalone { todo_list::KEY } else { FLOATING_KEY };
        let allowed = self.todo_membership_enabled()
            && self.floating_workspace_host_is_current()
            && self.floating_workspace.focused_window() == Some(key)
            && self.floating_workspace.active_capture().is_none()
            && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && !self.root_menu_or_dialog_open(&window.context_stack())
            && scoped_jump::host_matches(self.native_window, self.root_window == Some(window.window_handle()),
                self.root_visibility.visible.load(Ordering::Acquire), window.is_window_active(), receipt);
        if standalone {
            let Some(form) = self.todo_list_view.clone() else { return false };
            let allowed = allowed && self.floating_workspace.is_mounted(key, form.read(cx).jump_mount());
            form.update(cx, |view, cx| jump::dispatch(view, allowed, receipt, window, cx))
        } else {
            let Some(form) = self.todo_quick_add.clone() else { return false };
            let source = &form.read(cx).receipt;
            let allowed = allowed && self.floating_workspace.is_mounted(key, identity(&source.mount))
                && self.dashboard_source.todo_quick_add_slot_current(&source.origin);
            form.update(cx, |view, cx| jump::dispatch(view, allowed, receipt, window, cx))
        }
    }

    pub(super) fn open_todo_quick_add(
        &mut self,
        origin: Origin,
        query: String,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.todo_quick_add.clone();
        if !self.dashboard_source.todo_quick_add_slot_current(&origin)
            || existing.as_ref().is_some_and(|view| {
                let form = view.read(cx);
                !form.receipt_current(&form.receipt, window)
                    || !self.floating_workspace_mount_is_current(
                        FLOATING_KEY,
                        identity(&form.receipt.mount),
                        cx,
                    )
                    || form.blocks_close(cx)
            })
            || self
                .apply_query_set_outcome(CommandOutcome::query(query), permit, window, cx)
                .is_err()
        {
            return;
        }
        let owner = self
            .todo_owner
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .and_then(Result::ok);
        let Some(owner) = owner else {
            return;
        };
        let view = if let Some(view) = existing {
            let mount = self.todo_quick_add_mount.attach();
            view.update(cx, |form, cx| {
                form.receipt.origin = origin;
                form.receipt.mount = mount.clone();
                form.reset_for_card_open(window, cx);
            });
            self.floating_workspace
                .mount_preserving_focus(FLOATING_KEY, identity(&mount));
            view
        } else {
            let root = cx.weak_entity();
            let handler: Handler = Rc::new(move |event, window, cx| {
                let root = root.clone();
                window.defer(cx, move |window, app| {
                    let _ = root.update(app, |root, cx| {
                        root.handle_todo_quick_add(event, window, cx);
                    });
                });
            });
            let mount = self.todo_quick_add_mount.attach();
            let receipt = Receipt {
                origin: origin.clone(),
                mount: mount.clone(),
                host: window.window_handle().window_id(),
            };
            let root = cx.weak_entity();
            let list_handler = todo_quick_add_list::management_handler(root);
            let list = cx.new(|cx| {
                todo_quick_add_list::TodoQuickAddList::new(receipt.into(), owner, window, cx, list_handler)
            });
            let view =
                cx.new(|cx| TodoQuickAdd::new(origin, mount.clone(), list, self.search_jump_mode.fresh(), window, cx, handler));
            self.floating_workspace
                .mount(FLOATING_KEY, identity(&mount));
            self.todo_quick_add = Some(view.clone());
            view
        };
        let receipt = view.read(cx).receipt();
        if self.floating_workspace.raise(FLOATING_KEY) {
            view.update(cx, |form, cx| form.focus_new_todo(&receipt, window, cx));
        }
        cx.notify();
    }

    fn handle_todo_quick_add(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.todo_quick_add.clone() else {
            return;
        };
        match event {
            Event::Close {
                receipt,
                draft_revision,
            } => {
                let form = view.read(cx);
                if form.receipt_current(&receipt, window)
                    && form.revision == draft_revision
                    && !form.blocks_close(cx)
                    && !window.has_active_dialog(cx)
                {
                    self.todo_quick_add_mount.retire();
                    self.floating_workspace.unmount(FLOATING_KEY);
                    self.todo_quick_add = None;
                    cx.notify();
                }
            }
            Event::Add { receipt, draft } => {
                if !view.update(cx, |form, cx| {
                    if !form.receipt_current(&receipt, window)
                        || form.submission != Some(Submission::Queued(draft.revision))
                    {
                        return false;
                    }
                    if form.list.read(cx).is_busy() {
                        form.reject_queued_add(
                            &receipt,
                            &draft,
                            "The Todo list is updating. Retry Add after it settles.".into(),
                            window,
                            cx,
                        );
                        return false;
                    }
                    let submission_focus_is_current = if form.preserve_filter_focus_on_success {
                        form.list.read(cx).filter_is_focused(window, cx)
                    } else {
                        form.focus.contains_focused(window, cx)
                    };
                    if form.draft(cx).as_ref() != Some(&draft)
                        || !submission_focus_is_current
                        || !window.is_window_active()
                    {
                        form.submission = None;
                        form.preserve_filter_focus_on_success = false;
                        form.feedback =
                            Some("Todo draft or focus changed before submission.".into());
                        cx.notify();
                        return false;
                    }
                    form.submission = Some(Submission::Writing(draft.revision));
                    true
                }) {
                    return;
                }
                let destination = window.window_handle();
                let native = self.native_window.filter(|_| {
                    window.is_window_active()
                        && !window.has_active_dialog(cx)
                        && self.floating_workspace_host_is_current()
                        && self.floating_workspace_mount_is_current(
                            FLOATING_KEY,
                            identity(&receipt.mount),
                            cx,
                        )
                });
                let owner = self
                    .todo_owner
                    .lock()
                    .ok()
                    .and_then(|slot| slot.clone())
                    .and_then(Result::ok);
                let Some((native, owner, permit)) = native
                    .zip(owner)
                    .zip(self.restart_admission.admit())
                    .map(|((native, owner), permit)| (native, owner, permit))
                    .filter(|_| {
                        self.dashboard_source
                            .todo_quick_add_slot_current(&receipt.origin)
                    })
                else {
                    view.update(cx, |form, cx| {
                        form.finish_add(
                            &receipt,
                            &draft,
                            Err("Todo creation is no longer available.".into()),
                            window,
                            cx,
                        );
                    });
                    return;
                };
                let visibility = self.root_visibility.clone();
                let revision = visibility.request_revision.load(Ordering::Acquire);
                let source = self.dashboard_source.clone();
                let admission = self.restart_admission.clone();
                let worker_receipt = receipt.clone();
                let worker_draft = draft.clone();
                let task = cx.background_executor().spawn(async move {
                    let result = owner.append(
                        worker_draft.text,
                        &worker_draft.tags,
                        worker_draft.priority,
                        || {
                            worker_receipt.mount.is_current()
                                && !admission.is_fenced()
                                && source.todo_quick_add_slot_current(&worker_receipt.origin)
                                && json_utility::native_host_current(
                                    &visibility,
                                    revision,
                                    Some(native),
                                    false,
                                )
                                && current_foreground_identity() == Some(native.identity)
                        },
                    );
                    (permit, result.map_err(|error| error.to_string()))
                });
                let view = view.downgrade();
                cx.spawn(async move |_, cx| {
                    let (_permit, result) = task.await;
                    let _ = destination.update(cx, |_, window, app| {
                        let _ = view.update(app, |form, cx| {
                            form.finish_add(&receipt, &draft, result, window, cx);
                        });
                    });
                })
                .detach();
            }
        }
    }

    pub(super) fn handle_todo_quick_add_list(
        &mut self,
        list_view: Entity<todo_quick_add_list::TodoQuickAddList>,
        event: todo_quick_add_list::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            todo_quick_add_list::Event::SubmitFromFilter {
                authority,
                filter_revision,
            } => {
                let Some(receipt) = authority.form.dashboard() else {
                    if let Some(form) = &self.todo_list_view {
                        todo_list::TodoListView::queue_filter_submit(
                            form, list_view, authority, filter_revision, window, cx,
                        );
                    }
                    return;
                };
                let Some(form_view) = self.todo_quick_add.clone() else { return };
                if form_view.read(cx).list != list_view { return; }
                let todo_view_closed = self
                    .todo_view
                    .as_ref()
                    .is_none_or(|view| !view.read(cx).open);
                if !todo_view_closed
                    || self.search_jump_mode.enabled()
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || !self.floating_workspace_host_is_current()
                    || !self.floating_workspace_mount_is_current(
                        FLOATING_KEY,
                        identity(&authority.form.mount),
                        cx,
                    )
                    || !self
                        .dashboard_source
                        .todo_quick_add_slot_current(&receipt.origin)
                    || !list_view.read(cx).filter_submission_current(
                        &authority,
                        filter_revision,
                        window,
                        cx,
                    )
                    || !list_view.read(cx).filter_is_focused(window, cx)
                    || !form_view.read(cx).receipt_current(&receipt, window)
                {
                    return;
                }
                let native = self.native_window.filter(|native| {
                    json_utility::native_host_current(
                        &self.root_visibility,
                        self.root_visibility
                            .request_revision
                            .load(Ordering::Acquire),
                        Some(*native),
                        false,
                    ) && current_foreground_identity() == Some(native.identity)
                });
                if native.is_none() || self.restart_admission.is_fenced() {
                    return;
                }
                let _ = form_view.update(cx, |form, cx| {
                    form.submit_from_filter(&receipt, window, cx);
                });
            }
            todo_quick_add_list::Event::Toggle {
                request,
                id,
                desired_done,
                receipt,
            } => {
                if !list_view
                    .read(cx)
                    .toggle_event_current(&request, &id, desired_done, window)
                {
                    let _ = list_view.update(cx, |list, cx| {
                        list.finish_request(
                            &request,
                            Err(
                                "Todo changed before the completion update could be applied."
                                    .into(),
                            ),
                            window,
                            cx,
                        );
                    });
                    return;
                }
                self.run_todo_quick_add_list_write(
                    list_view,
                    request,
                    move |owner, current| owner.toggle(&receipt, current),
                    window,
                    cx,
                );
            }
            todo_quick_add_list::Event::Edit {
                request,
                id,
                basis,
                desired,
                revision,
            } => {
                if basis.entry().id != id
                    || !list_view
                        .read(cx)
                        .edit_event_current(&request, &id, &desired, revision, window, cx)
                {
                    let _ = list_view.update(cx, |list, cx| {
                        list.finish_unstarted_edit(&request, &id, &desired, revision, window, cx);
                    });
                    return;
                }
                self.run_todo_quick_add_list_write(
                    list_view,
                    request,
                    move |owner, current| owner.edit_list_field(&basis, &desired, current),
                    window,
                    cx,
                );
            }
            todo_quick_add_list::Event::LinkNote {
                request,
                id,
                basis,
                target,
                notes_version,
            } => {
                if basis.entry().id != id {
                    let _ = list_view.update(cx, |list, cx| {
                        list.finish_request(
                            &request,
                            Err("Todo changed before the note link could be applied.".into()),
                            window,
                            cx,
                        );
                    });
                    return;
                }
                self.run_todo_quick_add_list_write(
                    list_view,
                    request,
                    move |owner, current| owner.link_note(&basis, &target, notes_version, current),
                    window,
                    cx,
                );
            }
            todo_quick_add_list::Event::Remove {
                request,
                id,
                preimage,
            } => {
                if preimage.id != id {
                    return;
                }
                let snapshot = request.authority.snapshot.clone();
                self.run_todo_quick_add_list_write(
                    list_view,
                    request,
                    move |owner, current| owner.remove_checked(&snapshot, &id, &preimage, current),
                    window,
                    cx,
                );
            }
            todo_quick_add_list::Event::ClearCompleted { request, reviewed } => {
                let snapshot = request.authority.snapshot.clone();
                self.run_todo_quick_add_list_write(
                    list_view,
                    request,
                    move |owner, current| {
                        owner.clear_completed_checked(&snapshot, &reviewed, current)
                    },
                    window,
                    cx,
                );
            }
        }
    }

    fn run_todo_quick_add_list_write(
        &mut self,
        list_view: Entity<todo_quick_add_list::TodoQuickAddList>,
        request: todo_quick_add_list::Request,
        write: impl FnOnce(
            Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
            Box<dyn Fn() -> bool + Send + Sync>,
        )
            -> anyhow::Result<Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>>
        + Send
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receipt = request.authority.form.clone();
        let snapshot = request.authority.snapshot.clone();
        let request_current = list_view.read(cx).request_current(&request, window);
        let mut standalone_lease = None;
        let (key, source_current, add_in_progress) = if let Some(form_receipt) = receipt.dashboard() {
            let form = self.todo_quick_add.as_ref().map(|view| view.read(cx));
            (
                FLOATING_KEY,
                form.is_some_and(|form| {
                    form.receipt_current(&form_receipt, window)
                        && form.list == list_view
                        && self.dashboard_source.todo_quick_add_slot_current(&form_receipt.origin)
                }),
                form.is_some_and(|form| form.pending()),
            )
        } else {
            standalone_lease = self.standalone_todo_write_lease(&list_view, &receipt, window, cx);
            (todo_list::KEY, standalone_lease.is_some(), false)
        };
        let native = self.native_window.filter(|native| {
            window.is_window_active()
                && !window.has_active_dialog(cx)
                && self.floating_workspace_host_is_current()
                && self.floating_workspace_mount_is_current(
                    key,
                    identity(&receipt.mount),
                    cx,
                )
                && json_utility::native_host_current(
                    &self.root_visibility,
                    self.root_visibility
                        .request_revision
                        .load(Ordering::Acquire),
                    Some(*native),
                    false,
                )
                && current_foreground_identity() == Some(native.identity)
        });
        let owner = self
            .todo_owner
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .and_then(Result::ok)
            .filter(|owner| Arc::ptr_eq(&owner.snapshot(), &snapshot));
        let permit = self.restart_admission.admit();
        let Some((native, owner, permit)) = native
            .zip(owner)
            .zip(permit)
            .map(|((native, owner), permit)| (native, owner, permit))
            .filter(|_| request_current && source_current && !add_in_progress)
        else {
            let _ = list_view.update(cx, |list, cx| {
                list.finish_request(
                    &request,
                    Err(if add_in_progress {
                        "New Todo creation is still finishing; review the row and retry.".into()
                    } else {
                        "Todo management is no longer available.".into()
                    }),
                    window,
                    cx,
                );
            });
            return;
        };

        let destination = window.window_handle();
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let source = self.dashboard_source.clone();
        let admission = self.restart_admission.clone();
        let worker_receipt = receipt.clone();
        let worker_snapshot = snapshot.clone();
        let slot = self.todo_owner.clone();
        let lease = standalone_lease.as_ref().map(|pending| pending.lease.clone());
        let task = cx.background_executor().spawn(async move {
            let result = write(
                owner.clone(),
                Box::new(move || {
                    worker_receipt.mount.is_current()
                        && !admission.is_fenced()
                        && match &worker_receipt.origin {
                            todo_quick_add_list::ListOrigin::Dashboard(origin) =>
                                source.todo_quick_add_slot_current(origin),
                            todo_quick_add_list::ListOrigin::Standalone =>
                                lease.as_ref().is_some_and(|lease|
                                    todo_list::write_owner_current(&slot, &owner, &worker_receipt.mount, lease)),
                        }
                        && Arc::ptr_eq(&owner.snapshot(), &worker_snapshot)
                        && json_utility::native_host_current(
                            &visibility,
                            visibility_revision,
                            Some(native),
                            false,
                        )
                        && current_foreground_identity() == Some(native.identity)
                }),
            );
            (permit, result.map_err(|error| error.to_string()))
        });
        let list_view = list_view.downgrade();
        cx.spawn(async move |_, cx| {
            let (_permit, result) = task.await;
            drop(standalone_lease);
            let _ = destination.update(cx, |_, window, app| {
                let _ = list_view.update(app, |list, cx| {
                    list.finish_request(&request, result, window, cx);
                });
            });
        })
        .detach();
    }
}

#[derive(IntoElement)]
pub(super) struct AttachedFrame {
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) metrics: multi_launcher::gui::theme::ThemeMetrics,
    pub(super) palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                let view = root.todo_quick_add.clone()?;
                let form = view.read(cx);
                let receipt = form.receipt();
                let collapsed = form.collapsed;
                let pending = form.pending() || form.list.read(cx).is_busy();
                let mount = identity(&receipt.mount);
                if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
                    return None;
                }
                let fitted = root
                    .floating_workspace
                    .fit_client_window_with_compact_title(
                        FLOATING_KEY,
                        DEFAULT_SIZE,
                        collapsed.then_some(COLLAPSED_SIZE),
                    )?;
                let movement = root.floating_workspace.reserve_capture(
                    FLOATING_KEY,
                    mount,
                    floating_workspace::PointerKind::Move,
                )?;
                let resize = root.floating_workspace.reserve_capture(
                    FLOATING_KEY,
                    mount,
                    floating_workspace::PointerKind::Resize,
                )?;
                let resize_focus = view.read(cx).resize_focus.clone();
                let grip = div()
                    .id("todo-quick-add-resize")
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .size(px(16.0))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .role(Role::Button)
                    .aria_label("Resize Todos")
                    .track_focus(&resize_focus)
                    .tab_index(0)
                    .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers == Modifiers::default()
                            && root.resize_floating_workspace_by_key(
                                FLOATING_KEY,
                                mount,
                                event.keystroke.key.as_str(),
                                window,
                                cx,
                            )
                        {
                            cx.stop_propagation();
                        }
                    }))
                    .child(Label::new("↘").text_size(px(12.0)));
                let grip = floating_workspace::pointer_region(grip, resize, fitted, cx);
                let active = root.floating_workspace.focused_window() == Some(FLOATING_KEY);
                let close = view.downgrade();
                let collapse = view.downgrade();
                let title = div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(TITLE_HEIGHT))
                    .items_center()
                    .px(px(self.metrics.panel_padding))
                    .bg(appearance::to_hsla(if active {
                        self.palette.control_active_fill
                    } else {
                        self.palette.panel_surface
                    }))
                    .child(
                        Button::new("todo-quick-add-collapse")
                            .label(if collapsed { "▶" } else { "▼" })
                            .accessibility_label(if collapsed {
                                "Expand Todos"
                            } else {
                                "Collapse Todos"
                            })
                            .small()
                            .ghost()
                            .text_size(px(18.0))
                            .w(px(28.))
                            .tab_stop(false)
                            .disabled(pending)
                            .on_click(cx.listener(move |root, _, window, cx| {
                                if !root.floating_workspace_host_is_current()
                                    || !root.floating_workspace_mount_is_current(
                                        FLOATING_KEY,
                                        mount,
                                        cx,
                                    )
                                    || window.has_active_dialog(cx)
                                {
                                    return;
                                }
                                let _ = collapse.update(cx, |form, cx| {
                                    if !form.pending() && !form.list.read(cx).is_busy() {
                                        form.collapsed = !form.collapsed;
                                        cx.notify();
                                    }
                                });
                            })),
                    )
                    .child(floating_workspace::pointer_region(
                        div()
                            .id("todo-quick-add-title-drag")
                            .flex()
                            .flex_1()
                            .h_full()
                            .items_center()
                            .justify_center()
                            .child(
                                Label::new("Todos").text_size(px(self.metrics.heading_text_size)),
                            ),
                        movement,
                        fitted,
                        cx,
                    ))
                    .child(
                        Button::new("todo-quick-add-close")
                            .label("✕")
                            .accessibility_label("Close Todos")
                            .small()
                            .ghost()
                            .text_size(px(18.0))
                            .w(px(28.))
                            .tab_stop(false)
                            .on_click(cx.listener(move |root, _, window, cx| {
                                if !root.floating_workspace_host_is_current()
                                    || !root.floating_workspace_mount_is_current(
                                        FLOATING_KEY,
                                        mount,
                                        cx,
                                    )
                                {
                                    return;
                                }
                                let _ = close.update(cx, |form, cx| form.request_close(window, cx));
                            })),
                    );
                let body = div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .when(!collapsed, |body| body.child(view).child(grip));
                Some(
                    floating_workspace::floating_frame(
                        "todo-quick-add-frame".into(),
                        "Todos",
                        fitted.relative_to(root.root_scroll.bounds().origin),
                        appearance::to_hsla(self.palette.window_surface),
                        appearance::to_hsla(self.palette.control_border),
                        self.metrics.corner_radius,
                        title,
                        body,
                    )
                    .capture_any_mouse_down(
                        cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |root, _, window, cx| {
                            root.raise_floating_utility_preserving_child_focus(
                                FLOATING_KEY,
                                mount,
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_drag_move(cx.listener(
                        move |root,
                              event: &DragMoveEvent<FloatingWorkspacePointerPayload>,
                              _,
                              cx| {
                            let payload = event.drag(cx).clone();
                            root.update_floating_workspace_pointer_drag(
                                FLOATING_KEY,
                                &payload,
                                event.event.position,
                                cx,
                            );
                        },
                    ))
                    .into_any_element(),
                )
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{AppliedWindowSize, DEFAULT_SIZE, FLOATING_KEY, TITLE_HEIGHT, identity};
    use super::{PreferredWindowSize, floating_workspace, utility_mount};

    #[test]
    fn todo_quick_add_rebind_preserves_size_and_retires_old_pointer_authority() {
        let owner = utility_mount::MountOwner::default();
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        workspace.set_client_viewport(AppliedWindowSize {
            width: 900.,
            height: 650.,
        });
        let first = owner.attach();
        workspace.mount(FLOATING_KEY, identity(&first));
        let size = PreferredWindowSize {
            width: 430.,
            height: 300.,
        };
        workspace.set_preferred_size(FLOATING_KEY, size);
        let collapsed = workspace
            .fit_client_window(FLOATING_KEY, DEFAULT_SIZE, Some(TITLE_HEIGHT))
            .unwrap()
            .fitted;
        assert_eq!(collapsed.height, TITLE_HEIGHT);

        let next = owner.attach();
        workspace.mount_preserving_focus(FLOATING_KEY, identity(&next));
        assert!(!first.is_current());
        assert!(
            workspace
                .reserve_capture(
                    FLOATING_KEY,
                    identity(&first),
                    floating_workspace::PointerKind::Resize
                )
                .is_none()
        );
        let expanded = workspace
            .fit_client_window(FLOATING_KEY, DEFAULT_SIZE, None)
            .unwrap()
            .fitted;
        assert_eq!((expanded.x, expanded.y), (collapsed.x, collapsed.y));
        assert_eq!((expanded.width, expanded.height), (size.width, size.height));
    }
}
