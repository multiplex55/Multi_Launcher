//! Standalone Todos. The Dashboard card and View Todos retain independent input owners.
use super::*;
use todo_quick_add_list::jump::{self, Jump, Owner as _};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugins::todo::CheckedTodoOwner;
use todo_quick_add_list::{Authority, ListOrigin, ListReceipt, TodoQuickAddList};
use note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use todo_quick_add::Draft;

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::TodoList;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = todo_quick_add::DEFAULT_SIZE;
pub(super) const MIN_SIZE: PreferredWindowSize = todo_quick_add::MIN_SIZE;
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};

type OwnerSlot = Arc<Mutex<Option<Result<Arc<CheckedTodoOwner>, String>>>>;

fn owner_from(slot: &OwnerSlot) -> Result<Arc<CheckedTodoOwner>, String> {
    slot.lock()
        .map_err(|_| "Todo storage unavailable".to_owned())?
        .clone()
        .unwrap_or_else(|| Err("Loading Todos…".into()))
}

pub(super) fn write_owner_current(
    slot: &OwnerSlot,
    owner: &Arc<CheckedTodoOwner>,
    receipt: &utility_mount::MountReceipt,
    lease: &AtomicBool,
) -> bool {
    // append holds the operation gate. Shutdown can take the slot before waiting
    // on that gate, so fail closed instead of waiting for the slot here.
    lease.load(Ordering::Acquire)
        && receipt.is_current()
        && slot.try_lock().is_ok_and(
            |slot| matches!(slot.as_ref(), Some(Ok(current)) if Arc::ptr_eq(current, owner)),
        )
}

fn filter_submit_allowed(todo_view_open: bool, jump_active: bool, draft: &Draft, current: &Draft) -> bool {
    !todo_view_open && !jump_active && draft == current
}

fn priority_value(value: &str, previous: u8) -> u8 {
    value
        .trim()
        .parse::<i64>()
        .map(|n| n.clamp(0, 255) as u8)
        .unwrap_or(previous)
}

fn accepted_reset(submitted: &Draft, current: &Draft, success: bool) -> Option<Draft> {
    (success && submitted == current && !submitted.text.trim().is_empty()).then(|| Draft {
        revision: current.revision.wrapping_add(1),
        text: String::new(),
        tags: if current.persist_tags {
            current.tags.clone()
        } else {
            String::new()
        },
        priority: 0,
        persist_tags: current.persist_tags,
    })
}

pub(super) struct PendingWrite {
    pub(super) lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

impl Drop for PendingWrite {
    fn drop(&mut self) {
        self.lease.store(false, Ordering::Release);
    }
}

pub(super) struct TodoListView {
    jump: Jump,
    list_subscription: Option<Subscription>,
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    lifetime: utility_mount::MountOwner,
    receipt: utility_mount::MountReceipt,
    focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    owner: OwnerSlot,
    text: Entity<InputState>,
    tags: Entity<InputState>,
    priority: Entity<InputState>,
    list: Option<Entity<TodoQuickAddList>>,
    previous_priority: u8,
    drag: Option<NumberDrag>,
    persist_tags: bool,
    revision: u64,
    pending: Option<PendingWrite>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl TodoListView {
    pub(super) fn blocks_membership_change(&self) -> bool { self.open || self.pending.is_some() || self.drag.is_some() }

    fn new(
        root: WeakEntity<RootWindow>,
        owner: OwnerSlot,
        controller: JumpModeController,
        persist_tags: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lifetime = utility_mount::MountOwner::default();
        let receipt = lifetime.attach();
        let mount = MountIdentity {
            generation: receipt.generation(),
            session_epoch: receipt.owner_identity(),
        };
        let text = cx.new(|cx| InputState::new(window, cx));
        let tags = cx.new(|cx| InputState::new(window, cx));
        let priority = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let subscriptions = [&text, &tags, &priority]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(
                    input,
                    window,
                    |view, source, event: &InputEvent, window, cx| {
                        if !view.open || view.pending.is_some() || !view.receipt.is_current() {
                            return;
                        }
                        match event {
                            InputEvent::Change => {
                                view.revision = view.revision.wrapping_add(1);
                                view.error = None;
                                cx.notify();
                            }
                            InputEvent::Blur
                                if *source == view.priority
                                    && !source.read(cx).has_active_composition() =>
                            {
                                view.normalize_priority(window, cx);
                            }
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            } if source.focus_handle(cx).is_focused(window) => {
                                view.submit(window, cx)
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        let focus = cx.focus_handle();
        Self {
            jump: Jump::new("todo-list", controller, &focus, window, cx),
            list_subscription: None,
            open: true,
            mount,
            resize_focus: cx.focus_handle(),
            lifetime,
            receipt,
            focus,
            root,
            owner,
            text,
            tags,
            priority,
            list: None,
            previous_priority: 0,
            drag: None,
            persist_tags,
            revision: 1,
            pending: None,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.text.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn restart_blocker(&self, cx: &App) -> Option<&'static str> {
        if self.pending.is_some() || self.list.as_ref().is_some_and(|list| list.read(cx).is_busy()) {
            Some(todo_view::WAIT)
        } else if self.open
            && (!self.text.read(cx).value().is_empty()
                || !self.tags.read(cx).value().is_empty()
                || self.priority.read(cx).value().as_str() != "0"
                || self.list.as_ref().is_some_and(|list| list.read(cx).blocks_close(cx)))
        {
            Some("Close Todos or finish the Todo draft before restarting.")
        } else {
            None
        }
    }

    fn normalize_priority(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entered = self.priority.read(cx).value();
        self.previous_priority = priority_value(&entered, self.previous_priority);
        let displayed = self.previous_priority.to_string();
        if entered.as_str() != displayed {
            self.priority
                .update(cx, |input, cx| input.set_value(displayed, window, cx));
        }
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            revision: self.revision,
            text: self.text.read(cx).value().to_string(),
            tags: self.tags.read(cx).value().to_string(),
            priority: priority_value(&self.priority.read(cx).value(), self.previous_priority),
            persist_tags: self.persist_tags,
        }
    }

    fn editable(&self, window: &mut Window, cx: &mut App) -> bool {
        self.open
            && self.receipt.is_current()
            && self.pending.is_none()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && [&self.text, &self.tags, &self.priority]
                .iter()
                .all(|field| !field.read(cx).has_active_composition())
            && owner_from(&self.owner).is_ok_and(|owner| owner.snapshot().actionable)
    }

    fn write_lease(&self, window: &mut Window, cx: &mut Context<Self>) -> PendingWrite {
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let activation = lease.clone();
        PendingWrite {
            lease,
            _blur: cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
                blur.store(false, Ordering::Release);
            }),
            _activation: cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    activation.store(false, Ordering::Release);
                }
            }),
        }
    }

    pub(super) fn queue_filter_submit(
        form: &Entity<Self>,
        list: Entity<TodoQuickAddList>,
        authority: Authority,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        // submit reads RootWindow again. Release the dispatch borrow first.
        let draft = form.read(cx).draft(cx);
        let form = form.downgrade();
        window.defer(cx, move |window, app| {
            let _ = form.update(app, |form, cx| {
                let Some(root) = form.root.upgrade() else { return };
                let root = root.read(cx);
                let todo_view_open = root.todo_view.as_ref().is_some_and(|view| view.read(cx).open);
                if filter_submit_allowed(todo_view_open, root.search_jump_mode.enabled(), &draft, &form.draft(cx))
                    && form.list.as_ref() == Some(&list)
                    && form.receipt.matches(&authority.form.mount)
                    && list.read(cx).filter_submission_current(&authority, revision, window, cx)
                    && list.read(cx).filter_is_focused(window, cx)
                {
                    form.submit(window, cx);
                }
            });
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable(window, cx)
            || self.list.as_ref().is_some_and(|list| list.read(cx).is_busy())
            || !self.focus.contains_focused(window, cx)
            || self.text.read(cx).value().trim().is_empty()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if !root.todo_membership_enabled() || root
            .root_window
            .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !root.floating_workspace.is_mounted(KEY, self.mount)
            || root.floating_workspace.focused_window() != Some(KEY)
            || root
                .todo_list_view
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
            || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !root.floating_workspace_host_is_current()
        {
            return;
        }
        let Some(native) = root
            .native_window
            .filter(|native| checked_active_dialog_owner(window).ok().flatten() == Some(*native))
        else {
            return;
        };
        let Ok(owner) = owner_from(&root.todo_owner) else {
            return;
        };
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let slot = root.todo_owner.clone();
        self.normalize_priority(window, cx);
        let draft = self.draft(cx);
        let worker = draft.clone();
        let receipt = self.receipt.clone();
        let destination = window.window_handle();
        // The fields become disabled during the write. Keep focus inside this
        // pane so that disabling the submitting field cannot revoke its own Add.
        let from_filter = self.list.as_ref().is_some_and(|list| list.read(cx).filter_is_focused(window, cx));
        self.focus.focus(window, cx);
        let pending = self.write_lease(window, cx);
        let lease = pending.lease.clone();
        self.pending = Some(pending);
        if let Some(list) = &self.list {
            list.update(cx, |list, cx| list.set_adding(true, cx));
        }
        self.drag = None;
        self.error = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let result = owner.append(worker.text, &worker.tags, worker.priority, || {
                !admission.is_fenced()
                    && write_owner_current(&slot, &owner, &receipt, &lease)
                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
            });
            (permit, result.map_err(|error| error.to_string()))
        });
        cx.spawn(async move |view, cx| {
            let (_permit, result) = task.await;
            let _ = destination.update(cx, |_, window, app| {
                let _ = view.update(app, |view, cx| {
                    if !view.receipt.is_current() {
                        return;
                    }
                    let Some(pending) = view.pending.take() else {
                        return;
                    };
                    if let Some(list) = &view.list {
                        list.update(cx, |list, cx| list.set_adding(false, cx));
                    }
                    // A focus change after the atomic write cannot undo it.
                    // Settle the submitted draft, but leave the new focus alone.
                    if let Some(reset) = accepted_reset(&draft, &view.draft(cx), result.is_ok()) {
                        view.revision = reset.revision;
                        view.previous_priority = reset.priority;
                        view.text
                            .update(cx, |input, cx| input.set_value(reset.text, window, cx));
                        if !reset.persist_tags {
                            view.tags
                                .update(cx, |input, cx| input.set_value(reset.tags, window, cx));
                        }
                        view.priority
                            .update(cx, |input, cx| input.set_value("0", window, cx));
                        if pending.lease.load(Ordering::Acquire)
                            && view.focus.is_focused(window)
                            && window.is_window_active()
                            && !window.has_active_prompt()
                            && !window.has_active_dialog(cx)
                        {
                            if from_filter && let Some(list) = &view.list {
                                list.update(cx, |list, cx| list.focus_filter(window, cx));
                            } else {
                                view.text.focus_handle(cx).focus(window, cx);
                            }
                        }
                    }
                    view.error = result.err();
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

impl jump::Owner for TodoListView {
    fn jump(&mut self) -> &mut Jump { &mut self.jump }

    fn scope(&self, window: &Window, cx: &App) -> Option<jump::Scope> {
        let list = self.list.as_ref()?.read(cx);
        if !self.open || self.pending.is_some() || self.drag.is_some()
            || !self.receipt.matches(&list.receipt().form.mount)
            || !list.bound_to(&owner_from(&self.owner).ok()?)
            || [&self.text, &self.tags, &self.priority].iter().any(|input| input.read(cx).has_active_composition())
        { return None; }
        list.jump_scope(self.revision, &self.jump, window, cx)
    }
}

impl TodoListView {
    pub(super) fn jump_mount(&self) -> MountIdentity { self.mount }
}

impl Render for TodoListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = owner_from(&self.owner);
        if let Ok(owner) = &owner
            && self.list.as_ref().is_none_or(|list| !list.read(cx).bound_to(owner))
        {
            let receipt = ListReceipt {
                origin: ListOrigin::Standalone,
                mount: self.receipt.clone(),
                host: window.window_handle().window_id(),
            };
            let handler = todo_quick_add_list::management_handler(self.root.clone());
            let list = cx.new(|cx| {
                TodoQuickAddList::new(receipt, owner.clone(), window, cx, handler)
            });
            self.list_subscription = Some(cx.observe(&list, |_, _, cx| cx.notify()));
            self.list = Some(list);
        }
        let snapshot = owner.map(|owner| owner.snapshot());
        let status = match &snapshot {
            Ok(snapshot) if !snapshot.actionable => Some(format!(
                "Todos are read-only because loading failed: {}",
                snapshot
                    .status
                    .as_deref()
                    .unwrap_or("Todo storage unavailable")
            )),
            Ok(_) => self.error.clone(),
            Err(error) => Some(error.clone()),
        };
        let modal = window.has_active_prompt() || window.has_active_dialog(cx);
        if modal && let Some(pending) = &self.pending {
            pending.lease.store(false, Ordering::Release);
        }
        let disabled = self.pending.is_some()
            || modal
            || !self.open
            || !snapshot.as_ref().is_ok_and(|snapshot| snapshot.actionable);
        let scope = (!disabled).then(|| self.scope(window, cx)).flatten();
        let handles = self.jump.handles.clone();
        let scroll = self.jump.scroll.clone();
        let paint = self.jump.begin(scope, cx);
        let theme = cx.theme();
        let danger = theme.danger;
        let ring = theme.ring;
        let form = cx.weak_entity();
        let checkbox = Checkbox::new("todo-list-persist-tags")
            .track_focus(&handles[0]).tab_stop(true)
            .accessibility_label("Persist Tags")
            .checked(self.persist_tags)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .disabled(disabled)
            .on_change(move |state, _, window, app| {
                let _ = form.update(app, |form, cx| {
                    if !form.editable(window, cx) {
                        return;
                    }
                    form.persist_tags = state == CheckboxState::Checked;
                    form.revision = form.revision.wrapping_add(1);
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
                    .child(
                        Label::new("Persist Tags")
                            .id("todo-list-persist-label")
                            .text_size(px(13.0)),
                    ),
            );

        let press = cx.weak_entity();
        let motion = press.clone();
        let release = press.clone();
        let priority_control = div()
            .relative()
            .w(px(48.))
            .h(px(26.))
            .flex_shrink_0()
            .child(
                Input::new(&self.priority)
                    .aria_label("Priority")
                    .small()
                    .disabled(disabled),
            )
            .child(number_drag_area(
                move |event, window, app| {
                    let _ = press.update(app, |view, cx| {
                        if view.editable(window, cx)
                            && !view.priority.focus_handle(cx).is_focused(window)
                        {
                            view.drag = Some(NumberDrag::new(
                                event.position,
                                f64::from(view.draft(cx).priority),
                                1.,
                                Precision::Whole,
                                0.0..=255.0,
                            ));
                            window.prevent_default();
                        }
                    });
                },
                move |event, inside, window, app| {
                    if !motion
                        .upgrade()
                        .is_some_and(|view| view.read(app).drag.is_some())
                    {
                        return;
                    }
                    let _ = motion.update(app, |view, cx| {
                        if event.pressed_button != Some(MouseButton::Left)
                            || !view.editable(window, cx)
                        {
                            view.drag = None;
                            return;
                        }
                        if let Some(next) = view.drag.as_mut().and_then(|drag| {
                            drag.update(
                                event.position,
                                inside,
                                event.modifiers.shift,
                                window.scale_factor(),
                            )
                        }) {
                            view.previous_priority = next as u8;
                            view.priority.update(cx, |input, cx| {
                                input.set_value(format!("{next:.0}"), window, cx)
                            });
                            view.revision = view.revision.wrapping_add(1);
                            cx.notify();
                        }
                    });
                },
                move |event, inside, window, app| {
                    let _ = release.update(app, |view, cx| {
                        let Some(drag) = view.drag.take() else { return };
                        if view.editable(window, cx) && drag.is_click(event.position, inside) {
                            view.priority.focus_handle(cx).focus(window, cx);
                            view.priority
                                .update(cx, |input, cx| input.select_all(window, cx));
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    });
                },
            ));
        let row = |id: &'static str, label: &'static str| {
            div()
                .flex()
                .flex_shrink_0()
                .gap(px(4.))
                .items_center()
                .child(
                    Label::new(label)
                        .id(id)
                        .text_size(px(13.))
                        .w(px(64.))
                        .flex_shrink_0(),
                )
        };
        let field = |input: &Entity<InputState>, name: &'static str, disabled: bool| {
            Input::new(input)
                .aria_label(name)
                .small()
                .flex_1()
                .min_w(px(72.))
                .max_w(px(240.))
                .disabled(disabled)
        };
        div()
            .id("todo-list-form")
            .key_context("TodoListPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .px(px(8.))
            .py(px(6.))
            .gap(px(3.))
            .when_some(status, |form, status| {
                form.child(Label::new(status).id("todo-list-error").text_color(danger))
            })
            .child(paint.control(checkbox, 0, "Persist Tags", !disabled, cx))
            .child(
                row("todo-list-text-label", "New Todo").child(paint.input(field(&self.text, "New Todo", disabled), "New Todo", &self.text, cx)),
            )
            .child(row("todo-list-tags-label", "Tags").child(paint.input(field(&self.tags, "Tags", disabled), "Tags", &self.tags, cx)))
            .child(
                row("todo-list-priority-label", "Priority").child(paint.input(priority_control, "Priority", &self.priority, cx)).child(
                    paint.control(Button::new("todo-list-add")
                        .track_focus(&handles[1])
                        .label("Add")
                        .small()
                        .disabled(disabled || self.text.read(cx).value().trim().is_empty())
                        .on_click(cx.listener(|view, _, window, cx| view.submit(window, cx))),
                        1, "Add", !disabled && !self.text.read(cx).value().trim().is_empty(), cx),
                ),
            )
            .when_some(self.list.clone().filter(|_| snapshot.as_ref().is_ok_and(|s| s.actionable)),
                |form, list| form.child(list.update(cx, |list, cx| list.render_management(&paint, window, cx))))
            .children(paint.publisher)
    }
}

impl RootWindow {
    pub(super) fn standalone_todo_write_lease(
        &self,
        list: &Entity<TodoQuickAddList>,
        receipt: &ListReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PendingWrite> {
        let form = self.todo_list_view.as_ref()?;
        let current = form.read(cx);
        if receipt.origin != ListOrigin::Standalone
            || !current.open || current.pending.is_some()
            || current.list.as_ref() != Some(list)
            || !current.receipt.matches(&receipt.mount) || !receipt.mount.is_current()
            || receipt.host != window.window_handle().window_id()
            || self.root_window != Some(window.window_handle())
            || self.floating_workspace.focused_window() != Some(KEY)
            || !self.floating_workspace.is_mounted(KEY, current.mount)
            || !self.todo_membership_enabled()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || window.has_active_prompt()
            || self.native_window.is_none_or(|native| checked_active_dialog_owner(window).ok().flatten() != Some(native))
        {
            return None;
        }
        Some(form.update(cx, |view, cx| view.write_lease(window, cx)))
    }

    pub(super) fn open_todo_list_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.open_todo_list_view_inner(window, cx);
    }

    pub(super) fn open_todo_list_view_checked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !super::todo_view::navigation_admitted(
            self.root_window == Some(window.window_handle()) && self.floating_workspace_host_is_current(),
            self.native_window.is_some_and(|native| checked_native_window(window) == Ok(Some(native))
                && current_foreground_identity() == Some(native.identity)),
            self.external_owner_is_current(window.focused(cx).as_ref(), window, cx),
            window.is_window_active(), !window.has_active_prompt() && !window.has_active_dialog(cx),
            !self.restart_admission.is_fenced(),
        )
        { return false; }
        self.open_todo_list_view_inner(window, cx)
    }

    fn open_todo_list_view_inner(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.todo_membership_enabled() || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return false;
        }
        let existing = self.todo_list_view.as_ref().map(|view| view.read(cx));
        let mount = if let Some(view) = existing.filter(|view| view.open) {
            view.mount
        } else {
            let persist_tags = existing.is_some_and(|view| view.persist_tags);
            let root = cx.weak_entity();
            let owner = self.todo_owner.clone();
            let view = cx.new(|cx| TodoListView::new(root, owner, self.search_jump_mode.fresh(), persist_tags, window, cx));
            let mount = view.read(cx).mount;
            self.todo_list_view = Some(view);
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
            mount
        };
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
        true
    }

    fn close_todo_list_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(view) = &self.todo_list_view else {
            return;
        };
        if view.read(cx).pending.is_some() {
            return;
        }
        if view.read(cx).list.as_ref().is_some_and(|list| list.read(cx).blocks_close(cx)) {
            view.update(cx, |view, cx| {
                view.error = Some("Finish or correct the Todo row edit before closing.".into());
                cx.notify();
            });
            return;
        }
        view.update(cx, |view, cx| {
            view.lifetime.retire();
            view.open = false;
            view.drag = None;
            cx.notify();
        });
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_todo_list_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.todo_list_view.as_ref().map(|owner| owner.read(cx)) else {
            return false;
        };
        if window.has_active_prompt()
            || !view.owns_focus(window, cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let mount = view.mount;
        let list = view.list.clone();
        if window.has_active_dialog(cx) || !self.floating_workspace_mount_is_current(KEY, mount, cx)
        {
            return false;
        }
        window.prevent_default();
        if !held && !self.pane_escape_latched {
            self.pane_escape_latched = true;
            if !list.is_some_and(|list| list.update(cx, |list, cx| list.cancel_review(cx))) {
                self.close_todo_list_view(mount, window, cx);
            }
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.todo_list_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    let mount = view.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.todo_list_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("todo-list-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(
            Label::new("Todos")
                .id("todo-list-title-label")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("todo-list-close")
                .label("×")
                .accessibility_label("Close Todos")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_todo_list_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("todo-list-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Todos")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("TodoListPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").id("todo-list-resize-label"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "todo-list-floating-frame".into(),
            "Todos",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Arc, CheckedTodoOwner, Draft, Mutex, accepted_reset, priority_value, todo_view,
        utility_mount::MountOwner, write_owner_current,
    };
    use multi_launcher::platform::app_data::AppDataRoot;
    use multi_launcher::plugins::todo::{todo_dialog_action, todo_view_action};

    #[test]
    fn todo_list_append_requires_live_mount_and_available_owner() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot = Arc::new(Mutex::new(Some(Ok(owner.clone()))));
        let mounts = MountOwner::default();
        let receipt = mounts.attach();
        let lease = AtomicBool::new(true);
        assert!(write_owner_current(&slot, &owner, &receipt, &lease));
        lease.store(false, Ordering::Release);
        assert!(!write_owner_current(&slot, &owner, &receipt, &lease));
        let lease = AtomicBool::new(true);
        {
            let _retiring = slot.lock().unwrap();
            assert!(!write_owner_current(&slot, &owner, &receipt, &lease));
        }
        mounts.retire();
        assert!(!write_owner_current(&slot, &owner, &receipt, &lease));
        let fresh = mounts.attach();
        slot.lock().unwrap().take();
        assert!(!write_owner_current(&slot, &owner, &fresh, &lease));
        owner.shutdown();
    }

    #[test]
    fn bare_todo_routes_only_the_enabled_exact_standalone_action() {
        let action = todo_dialog_action();
        assert_eq!(action.action, "todo:dialog");
        assert!(todo_view::current_provider("ToDo", &action, None, None));
        assert!(todo_view::current_provider(
            "todo id:todo:dialog",
            &action,
            None,
            None
        ));
        assert!(!todo_view::current_provider(
            "todo !id:todo:dialog",
            &action,
            None,
            None
        ));
        let caps = std::collections::HashMap::from([("todo".to_owned(), Vec::new())]);
        assert!(!todo_view::current_provider(
            "todo",
            &action,
            None,
            Some(&caps)
        ));
        for query in ["todo view", "todo edit", "todo list", "todo add draft"] {
            assert!(!todo_view::current_provider(query, &action, None, None));
        }
        assert!(!todo_view::current_provider(
            "todo",
            &todo_view_action(),
            None,
            None
        ));
        assert!(!todo_view::current_provider(
            "todo",
            &action,
            Some(&Default::default()),
            None
        ));
        let mut forged = action;
        forged.label.push('!');
        assert!(!todo_view::current_provider("todo", &forged, None, None));
    }

    #[test]
    fn todo_list_filter_enter_rechecks_view_todos_jump_and_draft_after_dispatch() {
        let draft = Draft {
            revision: 1,
            text: "Standalone".into(),
            tags: String::new(),
            priority: 0,
            persist_tags: false,
        };
        assert!(super::filter_submit_allowed(false, false, &draft, &draft));
        assert!(!super::filter_submit_allowed(true, false, &draft, &draft));
        assert!(!super::filter_submit_allowed(false, true, &draft, &draft));
        let mut newer = draft.clone();
        newer.revision += 1;
        assert!(!super::filter_submit_allowed(false, false, &draft, &newer));
    }

    #[test]
    fn todo_list_priority_clamps_and_reset_requires_exact_success() {
        assert_eq!(priority_value(" -1 ", 4), 0);
        assert_eq!(priority_value("255", 4), 255);
        assert_eq!(priority_value("256", 4), 255);
        assert_eq!(priority_value("", 4), 4);
        let mut draft = Draft {
            revision: 7,
            text: "Task".into(),
            tags: " work, today, ".into(),
            priority: priority_value("4", 0),
            persist_tags: true,
        };
        assert_eq!(draft.priority, 4);
        assert!(accepted_reset(&draft, &draft, false).is_none());
        let mut changed = draft.clone();
        changed.revision += 1;
        assert!(accepted_reset(&draft, &changed, true).is_none());
        changed = draft.clone();
        changed.text.push('!');
        assert!(accepted_reset(&draft, &changed, true).is_none());
        let reset = accepted_reset(&draft, &draft, true).unwrap();
        assert_eq!(reset.tags, draft.tags);
        assert!(reset.persist_tags && reset.text.is_empty());
        assert_eq!(reset.priority, 0);
        draft.persist_tags = false;
        assert!(
            accepted_reset(&draft, &draft, true)
                .unwrap()
                .tags
                .is_empty()
        );
        draft.text = "   ".into();
        assert!(accepted_reset(&draft, &draft, true).is_none());
    }
}
