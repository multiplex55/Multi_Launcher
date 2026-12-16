use super::*;
mod jump;
mod priority;
use jump::{Bindings, Header};
pub(super) use jump::JumpTarget;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use multi_launcher::dashboard::widgets::{TodoStatusFilter, TodoWidget, TodoWidgetConfig};
use multi_launcher::plugins::todo::{CheckedTodoSnapshot, TodoEntry};

#[derive(Default)]
pub(super) struct UiState {
    slots: HashMap<SlotIdentity, CardState>,
    pending: Option<Pending>,
}

struct CardState {
    generation: u64,
    config: TodoWidgetConfig,
    focus: FocusHandle,
    feedback: Option<String>,
    edit_epoch: u64,
    focuses: jump::Focuses,
    priority: priority::Priority,
}

impl CardState {
    fn new(origin: &Origin, config: &TodoWidgetConfig, window: &mut Window, cx: &mut Context<RootWindow>) -> Self {
        Self {
            generation: origin.generation,
            config: config.clone(),
            focus: cx.focus_handle(),
            feedback: None,
            edit_epoch: 0,
            focuses: jump::Focuses::new(cx),
            priority: priority::Priority::new(origin, config.min_priority, window, cx),
        }
    }
}

struct Pending {
    slot: SlotIdentity,
    lease: Arc<AtomicBool>,
    _blur: Subscription,
    _activation: Subscription,
}

#[derive(Clone)]
struct Origin {
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
}

#[derive(IntoElement)]
pub(super) struct TodoCard {
    root: WeakEntity<RootWindow>,
    slot: Slot,
    origin: Origin,
    jump: Option<DashboardJumpDraft>,
}

impl TodoCard {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        slot: Slot,
        generation: u64,
        epoch: u64,
        revision: u64,
        jump: Option<DashboardJumpDraft>,
    ) -> Self {
        let origin = Origin {
            slot: slot.identity.clone(),
            generation,
            epoch,
            revision,
        };
        Self { root, slot, origin, jump }
    }
}

impl RenderOnce for TodoCard {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                let jump = self.jump.filter(|draft| root.dashboard_jump_draft_matches(draft, self.origin.generation));
                root.dashboard_body_owned(cx)
                    .then(|| root.build_dashboard_todo_tile(&self.slot, self.origin, jump, window, cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| gpui::Empty.into_any_element())
    }
}

enum Filter {
    Status(TodoStatusFilter),
    Priority(u8),
    ToggleTag(String),
    ClearTags,
}

pub(super) fn configured_card(settings: &serde_json::Value) -> TodoWidgetConfig {
    let mut config =
        TodoWidget::normalized_config(serde_json::from_value(settings.clone()).unwrap_or_default());
    // Migrate legacy show_done only before session-local filter changes.
    config.show_done = false;
    config
}

fn status_label(status: TodoStatusFilter) -> &'static str {
    match status {
        TodoStatusFilter::All => "All",
        TodoStatusFilter::Open => "Open",
        TodoStatusFilter::Done => "Done",
    }
}

fn todo_action(index: usize, entry: &TodoEntry) -> Action {
    Action {
        label: format!("{} {}", if entry.done { "[x]" } else { "[ ]" }, entry.text),
        desc: "Todo".into(),
        action: format!("todo:done:{index}"),
        args: None,
    }
}

fn visible_todo_id(config: &TodoWidgetConfig, entries: &[TodoEntry], id: &str) -> bool {
    if id.trim().is_empty() || entries.iter().filter(|entry| entry.id == id).count() != 1 {
        return false;
    }
    TodoWidget::new(config.clone())
        .displayed_entries(entries)
        .iter()
        .any(|(_, entry)| entry.id == id)
}

#[cfg(test)]
mod tests {
    use super::{TodoEntry, TodoWidgetConfig, visible_todo_id};

    #[test]
    fn dashboard_todo_open_requires_visible_unique_id_with_equal_labels() {
        let home = TodoEntry {
            id: "home".into(),
            text: "Review package".into(),
            done: false,
            priority: 1,
            tags: vec!["home".into()],
            entity_refs: Vec::new(),
        };
        let work = TodoEntry {
            id: "work".into(),
            priority: 3,
            tags: vec!["work".into()],
            ..home.clone()
        };
        let config = TodoWidgetConfig {
            filter_tags: vec!["home".into()],
            ..TodoWidgetConfig::default()
        };
        assert!(visible_todo_id(&config, &[home.clone(), work.clone()], "home"));
        assert!(!visible_todo_id(&config, &[home.clone(), work.clone()], "work"));
        let duplicate = TodoEntry { id: "home".into(), ..work };
        assert!(!visible_todo_id(&config, &[home, duplicate], "home"));
    }
}

impl UiState {
    pub(super) fn retain(&mut self, active: &HashSet<SlotIdentity>) {
        self.slots.retain(|identity, _| active.contains(identity));
    }

    pub(super) fn cancel_pending(&self) {
        if let Some(pending) = &self.pending {
            pending.lease.store(false, Ordering::Release);
        }
    }
}

fn defer_filter(
    root: WeakEntity<RootWindow>,
    origin: Origin,
    filter: Filter,
    window: &mut Window,
    app: &mut App,
) {
    let menu_focus = window.focused(app);
    window.on_next_frame(move |window, app| {
        deliver_menu_filter(root, origin, filter, menu_focus, 2, window, app);
    });
}

fn deliver_menu_filter(
    root: WeakEntity<RootWindow>,
    origin: Origin,
    filter: Filter,
    menu_focus: Option<FocusHandle>,
    retries: u8,
    window: &mut Window,
    app: &mut App,
) {
    let mut filter = Some(filter);
    let waiting = root
        .update(app, |root, cx| {
            if !root.dashboard_scope_current(
                origin.generation,
                &origin.slot,
                origin.epoch,
                origin.revision,
                window,
                cx,
            ) || window.has_active_dialog(cx)
            {
                return false;
            }
            let contexts = window.context_stack();
            if context_stack_has_primary(&contexts, "PopupMenu") {
                return menu_focus.is_some() && window.focused(cx) == menu_focus;
            }
            if window.focused(cx).is_none()
                && !root.file_menu_open
                && !root.settings_menu_open
                && !root.help_menu_open
                && root.action_sheet.is_none()
                && root.context_favorite_popup.is_none()
                && !context_stack_has_primary(&contexts, "AlertDialog")
                && !context_stack_has_primary(&contexts, "Dialog")
                && let Some(card) = root.dashboard_ui.todo.slots.get(&origin.slot)
                && card.generation == origin.generation
            {
                card.focus.focus(window, cx);
            }
            if let Some(filter) = filter.take() {
                root.filter_dashboard_todos(&origin, filter, window, cx);
            }
            false
        })
        .unwrap_or(false);
    if waiting
        && retries > 0
        && let Some(filter) = filter
    {
        window.on_next_frame(move |window, app| {
            deliver_menu_filter(root, origin, filter, menu_focus, retries - 1, window, app);
        });
    }
}

impl RootWindow {
    fn todo_card_current(&self, origin: &Origin, window: &Window, cx: &App) -> bool {
        self.dashboard_action_current(
            origin.generation,
            &origin.slot,
            origin.epoch,
            origin.revision,
            window,
            cx,
        ) && self
            .dashboard_ui
            .todo
            .slots
            .get(&origin.slot)
            .is_some_and(|card| card.generation == origin.generation)
    }

    fn dashboard_todo_edit_is_current(
        &self,
        origin: &Origin,
        owner: &Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
        snapshot: &Arc<CheckedTodoSnapshot>,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !window.has_active_dialog(cx)
            && self.todo_card_current(origin, window, cx)
            && self.dashboard_todo_entry_current(origin, owner, snapshot, id, None, true, cx)
    }

    fn dashboard_todo_entry_current(
        &self,
        origin: &Origin,
        owner: &Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
        snapshot: &Arc<CheckedTodoSnapshot>,
        id: &str,
        edit_epoch: Option<u64>,
        require_action_epoch: bool,
        cx: &App,
    ) -> bool {
        self.dashboard_body_owned(cx)
            && !self.restart_admission.is_fenced()
            && (!require_action_epoch || self.dashboard_epoch == origin.epoch)
            && self.native_window.is_some_and(|native| {
                json_utility::native_host_current(&self.root_visibility, origin.revision, Some(native), false)
            })
            && self.dashboard_source.snapshot().is_some_and(|snapshot| {
                current_slot(&snapshot, origin.generation, &origin.slot)
            })
            && self.dashboard_ui.todo.pending.is_none()
            && snapshot.actionable
            && Arc::ptr_eq(snapshot, &owner.snapshot())
            && self.todo_owner.lock().ok().and_then(|slot| slot.clone())
                .is_some_and(|current| current.is_ok_and(|current| Arc::ptr_eq(&current, owner)))
            && self.dashboard_ui.todo.slots.get(&origin.slot)
                .is_some_and(|card| {
                    card.generation == origin.generation
                        && edit_epoch.is_none_or(|epoch| card.edit_epoch == epoch)
                        && visible_todo_id(&card.config, &snapshot.entries, id)
                })
    }

    fn open_dashboard_todo(
        &mut self,
        origin: Origin,
        owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
        snapshot: Arc<CheckedTodoSnapshot>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dashboard_todo_edit_is_current(&origin, &owner, &snapshot, &id, window, cx) {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(card) = self.dashboard_ui.todo.slots.get_mut(&origin.slot) else { return; };
        card.edit_epoch = card.edit_epoch.wrapping_add(1);
        let edit_epoch = card.edit_epoch;
        let host = window.window_handle();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let worker_id = id.clone();
        let worker = cx.background_executor().spawn(async move {
            worker_owner.edit_basis(&worker_snapshot, &worker_id)
        });
        cx.spawn(async move |root, cx| {
            let basis = worker.await;
            let Some(root) = root.upgrade() else { return; };
            let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                if !root.dashboard_todo_edit_is_current(&origin, &owner, &snapshot, &id, window, cx) {
                    return;
                }
                if !root.dashboard_ui.todo.slots.get(&origin.slot)
                    .is_some_and(|card| card.edit_epoch == edit_epoch)
                {
                    return;
                }
                let Some(basis) = basis else {
                    if let Some(card) = root.dashboard_ui.todo.slots.get_mut(&origin.slot) {
                        card.feedback = Some("That Todo can no longer be edited.".into());
                    }
                    cx.notify();
                    return;
                };
                let issued_owner = owner.clone();
                let issued_snapshot = snapshot.clone();
                root.present_dashboard_todo(
                    owner, snapshot, basis, permit,
                    move |root, require_action_epoch, cx| root.dashboard_todo_entry_current(
                        &origin, &issued_owner, &issued_snapshot, &id, Some(edit_epoch), require_action_epoch, cx,
                    ),
                    window, cx,
                );
            });
        }).detach();
    }

    fn filter_dashboard_todos(
        &mut self,
        origin: &Origin,
        filter: Filter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || !self.todo_card_current(origin, window, cx) {
            return;
        }
        if let Some(pending) = &self.dashboard_ui.todo.pending
            && pending.slot == origin.slot
        {
            pending.lease.store(false, Ordering::Release);
        }
        let Some(card) = self.dashboard_ui.todo.slots.get_mut(&origin.slot) else {
            return;
        };
        card.feedback = None;
        match filter {
            Filter::Status(status) => card.config.status = status,
            Filter::Priority(priority) => card.config.min_priority = priority,
            Filter::ClearTags => card.config.filter_tags.clear(),
            Filter::ToggleTag(tag) => {
                let tags = &mut card.config.filter_tags;
                if tags
                    .iter()
                    .any(|selected| selected.eq_ignore_ascii_case(&tag))
                {
                    tags.retain(|selected| !selected.eq_ignore_ascii_case(&tag));
                } else {
                    tags.push(tag);
                    tags.sort_by_key(|tag| tag.to_lowercase());
                }
            }
        }
        cx.notify();
    }

    fn toggle_dashboard_todo(
        &mut self,
        origin: &Origin,
        snapshot: &Arc<CheckedTodoSnapshot>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx)
            || !self.todo_card_current(origin, window, cx)
            || self.dashboard_ui.todo.pending.is_some()
        {
            return;
        }
        let Some(Ok(owner)) = self.todo_owner.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        let Some(entry) = snapshot.entries.get(index) else {
            return;
        };
        let Some(receipt) = owner.receipt(snapshot, &todo_action(index, entry)) else {
            if let Some(card) = self.dashboard_ui.todo.slots.get_mut(&origin.slot) {
                card.feedback = Some("Todo selection changed.".into());
            }
            cx.notify();
            return;
        };
        let (Some(native), Some(permit), Some(card)) = (
            self.native_window,
            self.restart_admission.admit(),
            self.dashboard_ui.todo.slots.get_mut(&origin.slot),
        ) else {
            return;
        };
        if !TodoWidget::new(card.config.clone())
            .displayed_entries(&snapshot.entries)
            .iter()
            .any(|(shown, _)| *shown == index)
        {
            return;
        }
        let focus = card.focus.clone();
        focus.focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let blur = cx.on_focus_out(&focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        });
        let activation = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation.store(false, Ordering::Release);
            }
        });
        card.feedback = None;
        self.dashboard_ui.todo.pending = Some(Pending {
            slot: origin.slot.clone(),
            lease: lease.clone(),
            _blur: blur,
            _activation: activation,
        });
        let source_state = self.dashboard_source.state.clone();
        let source_active = self.dashboard_source.active.clone();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let worker_origin = origin.clone();
        let worker = cx.background_executor().spawn(async move {
            let _permit = permit;
            owner.toggle(&receipt, || {
                lease.load(Ordering::Acquire)
                    && source_active.load(Ordering::Acquire)
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility,
                        worker_origin.revision,
                        Some(native),
                        false,
                    )
                    && source_state
                        .lock()
                        .ok()
                        .and_then(|state| state.clone())
                        .is_some_and(|state| {
                            current_slot(&state, worker_origin.generation, &worker_origin.slot)
                        })
            })
        });
        let origin = origin.clone();
        cx.spawn(async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update(cx, |root, cx| {
                root.dashboard_ui.todo.pending = None;
                if let Err(error) = result
                    && let Some(card) = root.dashboard_ui.todo.slots.get_mut(&origin.slot)
                    && card.generation == origin.generation
                {
                    card.feedback = Some(error.to_string());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[inline(never)]
    fn build_dashboard_todo_tile(
        &mut self,
        slot: &Slot,
        origin: Origin,
        jump: Option<DashboardJumpDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Widget::Todo(config) = &slot.widget else {
            return gpui::Empty.into_any_element();
        };
        let generation = origin.generation;
        let card_state = self
            .dashboard_ui
            .todo
            .slots
            .entry(origin.slot.clone())
            .or_insert_with(|| CardState::new(&origin, config, window, cx));
        if card_state.generation != generation {
            *card_state = CardState::new(&origin, config, window, cx);
        } else if !card_state.priority.bound_to(&origin) {
            card_state.priority = priority::Priority::new(&origin, card_state.config.min_priority, window, cx);
        }
        let config = card_state.config.clone();
        let title = match &slot.identity {
            SlotIdentity::Id { id, .. } => id.clone(),
            _ => format!("todo ({}, {})", slot.row, slot.col),
        };
        let mut card = div()
            .id("dashboard-todo")
            .track_focus(&card_state.focus)
            .flex()
            .flex_col()
            .gap_1()
            .min_h(px(0.0))
            .child(Label::new(title));
        let state = self.todo_owner.lock().ok().and_then(|slot| slot.clone());
        let (owner, owner_status) = match state {
            Some(Ok(owner)) => (Some(owner), None),
            Some(Err(error)) => (None, Some(format!("Could not load Todos: {error}"))),
            None => (None, Some("Loading Todos…".into())),
        };
        let snapshot = owner.as_ref().map(|owner| owner.snapshot());
        let entries = snapshot
            .as_deref()
            .map_or(&[][..], |snapshot| snapshot.entries.as_ref());
        let widget = TodoWidget::new(config.clone());
        let (done, total) = widget.summary_counts(entries);
        let displayed = widget.displayed_entries(entries);
        card_state.focuses.retain_rows(&displayed);
        let feedback = card_state.feedback.clone();
        let priority = card_state.priority.render(&origin, config.min_priority, cx, cx.weak_entity());
        let priority_focus = card_state.priority.input.focus_handle(cx);
        let mut bindings = Bindings::new(
            &mut self.dashboard_ui.pinned_commands, jump, &origin, card_state,
            owner.clone(), snapshot.clone(), priority_focus,
        );
        card = card.child(todo_filters(&origin, &config, entries, priority, &mut bindings, cx));
        card = card.child(todo_summary(&origin, &config, done, total, &mut bindings, cx));
        if let Some(status) = owner_status.or(feedback) {
            card = card.child(Label::new(status));
        }
        let (Some(owner), Some(snapshot)) = (owner, snapshot) else {
            return card.into_any_element();
        };
        if let Some(status) = &snapshot.status {
            card = card.child(Label::new(status.clone()));
        }
        if displayed.is_empty() {
            return card
                .child(Label::new("No todos to show"))
                .into_any_element();
        }
        let scroll = self
            .dashboard_ui
            .slots
            .entry(slot.identity.clone())
            .or_default()
            .clone();
        card.child(todo_rows(
            &origin,
            &owner,
            snapshot,
            displayed,
            scroll,
            self.dashboard_ui.todo.pending.is_none(),
            &mut bindings,
            cx,
        ))
        .into_any_element()
    }
}

impl Source {
    pub(in crate::gpui_frontend) fn todo_quick_add_slot_current(
        &self,
        origin: &todo_quick_add::Origin,
    ) -> bool {
        self.snapshot().is_some_and(|snapshot| {
            current_slot(&snapshot, origin.generation, &origin.slot)
        })
    }
}

#[inline(never)]
fn todo_filters(
    origin: &Origin,
    config: &TodoWidgetConfig,
    entries: &[TodoEntry],
    priority: AnyElement,
    bindings: &mut Bindings<'_>,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let status_focus = bindings.focus(Header::Status).clone();
    let tags_focus = bindings.focus(Header::Tags).clone();
    let priority_focus = bindings.focus(Header::Priority).clone();
    let status = todo_status_filter(cx.weak_entity(), origin.clone(), config.status, &status_focus);
    let tags = todo_tags_filter(
        cx.weak_entity(),
        origin.clone(),
        TodoWidget::available_tags(entries),
        config.filter_tags.clone(),
        &tags_focus,
    );
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(bindings.header(Header::Status, status, status_focus, cx))
        .child(Label::new("p≥"))
        .child(bindings.header(Header::Priority, priority, priority_focus, cx))
        .child(bindings.header(Header::Tags, tags, tags_focus, cx))
        .into_any_element()
}

#[inline(never)]
fn todo_status_filter(
    status_root: WeakEntity<RootWindow>,
    status_origin: Origin,
    status: TodoStatusFilter,
    focus: &FocusHandle,
) -> AnyElement {
    Button::new("todo-status")
        .track_focus(focus)
        .h(px(26.))
        .small()
        .label(status_label(status))
        .accessibility_label("Todo status filter")
        .dropdown_menu(move |mut menu, _, _| {
            for choice in [
                TodoStatusFilter::All,
                TodoStatusFilter::Open,
                TodoStatusFilter::Done,
            ] {
                let weak = status_root.clone();
                let origin = status_origin.clone();
                menu = menu.item(
                    PopupMenuItem::new(status_label(choice))
                        .checked(choice == status)
                        .on_click(move |_, window, app| {
                            defer_filter(
                                weak.clone(),
                                origin.clone(),
                                Filter::Status(choice),
                                window,
                                app,
                            );
                        }),
                );
            }
            menu
        })
        .into_any_element()
}

#[inline(never)]
fn todo_tags_filter(
    tags_root: WeakEntity<RootWindow>,
    tags_origin: Origin,
    tags: Vec<String>,
    selected: Vec<String>,
    focus: &FocusHandle,
) -> AnyElement {
    Button::new("todo-tags")
        .track_focus(focus)
        .h(px(26.))
        .small()
        .label(if selected.is_empty() {
            "Tag: any".into()
        } else {
            format!("Tags: {}", selected.join(","))
        })
        .accessibility_label("Todo tag filter")
        .dropdown_menu(move |mut menu, _, _| {
            let weak = tags_root.clone();
            let origin = tags_origin.clone();
            menu = menu.item(
                PopupMenuItem::new("Clear tags").on_click(move |_, window, app| {
                    defer_filter(weak.clone(), origin.clone(), Filter::ClearTags, window, app);
                }),
            );
            for tag in &tags {
                let weak = tags_root.clone();
                let origin = tags_origin.clone();
                let tag = tag.clone();
                let checked = selected
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case(&tag));
                menu = menu.item(PopupMenuItem::new(tag.clone()).checked(checked).on_click(
                    move |_, window, app| {
                        defer_filter(
                            weak.clone(),
                            origin.clone(),
                            Filter::ToggleTag(tag.clone()),
                            window,
                            app,
                        );
                    },
                ));
            }
            menu
        })
        .into_any_element()
}

#[inline(never)]
fn todo_summary(
    origin: &Origin,
    config: &TodoWidgetConfig,
    done: usize,
    total: usize,
    bindings: &mut Bindings<'_>,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let percent = done.saturating_mul(100).checked_div(total).unwrap_or(0);
    let open_origin = origin.clone();
    let query = config.query.clone().unwrap_or_else(|| "todo".into());
    let focus = bindings.focus(Header::OpenTodos).clone();
    let open = Button::new("dashboard-open-todos")
                .small().track_focus(&focus).h(px(26.))
                .label("Open todos")
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !window.has_active_dialog(cx)
                        && root.todo_card_current(&open_origin, window, cx)
                        && let Some(permit) = root.restart_admission.admit()
                    {
                        root.open_todo_quick_add(
                            todo_quick_add::Origin {
                                slot: open_origin.slot.clone(),
                                generation: open_origin.generation,
                                epoch: open_origin.epoch,
                                revision: open_origin.revision,
                            },
                            query.clone(),
                            permit,
                            window,
                            cx,
                        );
                    }
                }));
    let count_row = div()
        .flex()
        .items_center()
        .gap_1()
        .child(Label::new(format!("Todos: {done}/{total} done")))
        .child(bindings.header(Header::OpenTodos, open, focus, cx))
        .into_any_element();
    let mut card = div().flex().flex_col().gap_1().child(count_row);
    if config.show_progress {
        card = card.child(Label::new(format!("Remaining: {}", total - done)));
    }
    let colors = appearance::current(cx).palette;
    if config.show_progress && total > 0 {
        card = card.child(
            div()
                .relative()
                .h(px(19.0))
                .rounded_sm()
                .overflow_hidden()
                .bg(appearance::to_hsla(colors.panel_surface))
                .child(
                    div()
                        .absolute()
                        .h_full()
                        .w(gpui::relative(percent as f32 / 100.0))
                        .bg(appearance::to_hsla(colors.accent)),
                )
                .child(
                    div()
                        .relative()
                        .px_1()
                        .child(Label::new(format!("{percent}%")).text_sm()),
                ),
        );
    }
    card.into_any_element()
}

#[inline(never)]
fn todo_rows(
    origin: &Origin,
    owner: &Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    displayed: Vec<(usize, TodoEntry)>,
    scroll: ScrollHandle,
    available: bool,
    bindings: &mut Bindings<'_>,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let colors = appearance::current(cx).palette;
    let mut rows = div()
        .id("dashboard-todo-rows")
        .track_scroll(&scroll)
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(appearance::to_hsla(colors.control_border))
        .pt_1()
        .gap_1()
        .min_h(px(0.0))
        .max_h(px(200.0))
        .overflow_y_scroll();
    for (index, entry) in displayed {
        let allowed = available
            && owner
                .receipt(&snapshot, &todo_action(index, &entry))
                .is_some();
        let snapshot = snapshot.clone();
        let origin = origin.clone();
        let weak = weak.clone();
        let edit_allowed = available && snapshot.actionable && !entry.id.trim().is_empty()
            && snapshot.entries.iter().filter(|other| other.id == entry.id).count() == 1;
        let edit_id = entry.id.clone();
        let edit_origin = origin.clone();
        let edit_snapshot = snapshot.clone();
        let edit_owner = owner.clone();
        let edit_root = weak.clone();
        let done = entry.done;
        let tags = entry
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" ");
        rows = rows.child(
            div()
                .id(format!("dashboard-todo-row-{index}"))
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_h(px(28.0))
                .px_1()
                .child(bindings.row(&entry, index, false, allowed, |focus| {
                    Checkbox::new(SharedString::from(format!("dashboard-todo-toggle-{index}")))
                        .when_some(focus, |control, focus| control.track_focus(focus).min_w(px(26.)).min_h(px(26.)))
                        .accessibility_label(format!("Complete {}", entry.text))
                        .checked(done)
                        .disabled(!allowed)
                        .on_change(move |state, _, window, app| {
                            if (state == CheckboxState::Checked) != done {
                                let _ = weak.update(app, |root, cx| {
                                    root.toggle_dashboard_todo(
                                        &origin, &snapshot, index, window, cx,
                                    )
                                });
                            }
                        })
                        .child(
                            CheckboxIndicator::new()
                                .checked(done)
                                .size(px(16.0))
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(appearance::to_hsla(colors.control_border))
                                .when(done, |indicator| {
                                    indicator
                                        .bg(appearance::to_hsla(colors.accent))
                                        .text_color(appearance::to_hsla(colors.primary_text))
                                }),
                        ).into_any_element()
                }, cx))
                .child(Label::new(format!("{} (p{})", entry.text, entry.priority))
                    .id("dashboard-todo-row-title").text_size(px(13.0)).min_w_0().truncate())
                .children((!tags.is_empty()).then(|| Label::new(tags)
                    .id("dashboard-todo-row-tags").text_size(px(11.0)).truncate()))
                .child(bindings.row(&entry, index, true, edit_allowed, |focus| {
                    Button::new("dashboard-todo-open-row")
                    .when_some(focus, |button, focus| button.track_focus(focus))
                    .small().h(px(26.0)).label("Open")
                    .accessibility_label(format!("Open {} (priority {})", entry.text, entry.priority))
                    .disabled(!edit_allowed)
                    .on_click(move |_, window, app| {
                        let _ = edit_root.update(app, |root, cx| {
                            root.open_dashboard_todo(edit_origin.clone(), edit_owner.clone(),
                                edit_snapshot.clone(), edit_id.clone(), window, cx);
                        });
                    }).into_any_element()
                }, cx)),
        );
    }
    rows.into_any_element()
}
