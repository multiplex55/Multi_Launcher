//! The stock Todo quick-add window's retained list and management controls.
use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::actions::Action;
use multi_launcher::plugins::todo::{
    CheckedTodoEditBasis, CheckedTodoListEdit, CheckedTodoOwner, CheckedTodoReceipt,
    CheckedTodoSnapshot, TodoEntry, quick_add_filtered_indices,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RowKey {
    id: String,
    occurrence: usize,
}

#[derive(Clone, Copy)]
enum RowField {
    Priority,
    Tags,
}

struct RowFields {
    base: TodoEntry,
    priority: Entity<InputState>,
    tags: Entity<InputState>,
    accepted_priority: u8,
    revision: u64,
    priority_conflict: bool,
    tags_conflict: bool,
    _priority_subscription: Subscription,
    _tags_subscription: Subscription,
}

#[derive(Clone)]
pub(super) struct Authority {
    pub(super) form: todo_quick_add::Receipt,
    pub(super) snapshot: Arc<CheckedTodoSnapshot>,
}

impl Authority {
    fn same_session(&self, other: &Self) -> bool {
        self.form.origin == other.form.origin
            && self.form.mount.matches(&other.form.mount)
            && self.form.host == other.form.host
    }

    fn matches(&self, other: &Self) -> bool {
        self.same_session(other) && Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }
}

#[derive(Clone)]
pub(super) struct Request {
    pub(super) authority: Authority,
    pub(super) id: u64,
}

#[derive(Clone)]
pub(super) enum Event {
    SubmitFromFilter {
        authority: Authority,
        filter_revision: u64,
    },
    Toggle {
        request: Request,
        id: String,
        desired_done: bool,
        receipt: CheckedTodoReceipt,
    },
    Edit {
        request: Request,
        id: String,
        basis: CheckedTodoEditBasis,
        desired: CheckedTodoListEdit,
        revision: u64,
    },
    Remove {
        request: Request,
        id: String,
        preimage: TodoEntry,
    },
    ClearCompleted {
        request: Request,
        reviewed: Vec<TodoEntry>,
    },
}

pub(super) type Handler = Rc<dyn Fn(Event, &mut Window, &mut Context<TodoQuickAddList>)>;

#[derive(Clone)]
struct ClearReview {
    authority: Authority,
    revision: u64,
    reviewed: Vec<TodoEntry>,
}

#[derive(Clone)]
enum PendingKind {
    Write,
    ClearCompleted(u64),
}

struct Pending {
    id: u64,
    kind: PendingKind,
}

pub(super) struct TodoQuickAddList {
    form: todo_quick_add::Receipt,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    filter: Entity<InputState>,
    _filter_subscription: Subscription,
    filter_revision: u64,
    rows: HashMap<RowKey, RowFields>,
    scroll: ScrollHandle,
    clear_review: Option<ClearReview>,
    clear_revision: u64,
    next_request: u64,
    pending: Option<Pending>,
    feedback: Option<String>,
    handler: Handler,
}

impl TodoQuickAddList {
    pub(super) fn new(
        form: todo_quick_add::Receipt,
        owner: Arc<CheckedTodoOwner>,
        window: &mut Window,
        cx: &mut Context<Self>,
        handler: Handler,
    ) -> Self {
        let snapshot = owner.snapshot();
        let filter = cx.new(|cx| InputState::new(window, cx));
        let filter_subscription = cx.subscribe_in(
            &filter,
            window,
            move |view, source, event: &InputEvent, window, cx| {
                if view.filter == *source
                    && view.current(window, cx)
                    && !view.busy()
                    && !window.has_active_dialog(cx)
                {
                    match event {
                        InputEvent::Change => {
                            view.filter_revision = view.filter_revision.wrapping_add(1).max(1);
                            cx.notify();
                        }
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        } if !source.read(cx).has_active_composition() => {
                            let event = Event::SubmitFromFilter {
                                authority: view.receipt(),
                                filter_revision: view.filter_revision,
                            };
                            let handler = view.handler.clone();
                            handler(event, window, cx);
                        }
                        _ => {}
                    }
                }
            },
        );

        Self {
            form,
            owner,
            snapshot,
            filter,
            _filter_subscription: filter_subscription,
            filter_revision: 1,
            rows: HashMap::new(),
            scroll: ScrollHandle::new(),
            clear_review: None,
            clear_revision: 0,
            next_request: 0,
            pending: None,
            feedback: None,
            handler,
        }
    }

    pub(super) fn receipt(&self) -> Authority {
        Authority {
            form: self.form.clone(),
            snapshot: self.snapshot.clone(),
        }
    }

    pub(super) fn replace_form_receipt(
        &mut self,
        form: todo_quick_add::Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy()
            || !form.mount.is_current()
            || form.host != window.window_handle().window_id()
            || window.has_active_dialog(cx)
        {
            return false;
        }

        self.form = form;
        self.snapshot = self.owner.snapshot();
        self.filter_revision = self.filter_revision.wrapping_add(1).max(1);
        self.clear_review = None;
        self.feedback = None;
        self.sync_rows(window, cx);
        cx.notify();
        true
    }

    pub(super) fn update_snapshot(
        &mut self,
        form: &todo_quick_add::Receipt,
        snapshot: Arc<CheckedTodoSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.form.mount.matches(&form.mount)
            || self.form.origin != form.origin
            || self.form.host != form.host
            || !self.form.mount.is_current()
            || self.form.host != window.window_handle().window_id()
            || !Arc::ptr_eq(&self.owner.snapshot(), &snapshot)
        {
            return false;
        }

        let changed = !Arc::ptr_eq(&self.snapshot, &snapshot);
        self.snapshot = snapshot;
        if changed {
            self.clear_review = None;
            self.sync_rows(window, cx);
            cx.notify();
        }
        true
    }

    pub(super) fn finish_request(
        &mut self,
        request: &Request,
        result: Result<Arc<CheckedTodoSnapshot>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == request.id)
            || !self.form.mount.matches(&request.authority.form.mount)
            || self.form.origin != request.authority.form.origin
            || self.form.host != request.authority.form.host
            || !self.form.mount.is_current()
            || self.form.host != window.window_handle().window_id()
        {
            return false;
        }

        let pending_kind = self.pending.take().map(|pending| pending.kind);
        let source_is_current = Arc::ptr_eq(&self.snapshot, &request.authority.snapshot);
        match result {
            Ok(snapshot) => {
                let current = self.owner.snapshot();
                let exact_postimage_already_projected =
                    Arc::ptr_eq(&self.snapshot, &snapshot) && Arc::ptr_eq(&current, &snapshot);
                if (!source_is_current && !exact_postimage_already_projected)
                    || !Arc::ptr_eq(&snapshot, &current)
                    || !snapshot.actionable
                {
                    self.snapshot = current;
                    self.feedback =
                        Some("The Todo list changed; review the current rows and retry.".into());
                } else {
                    self.snapshot = snapshot;
                    self.feedback = None;
                    if let Some(PendingKind::ClearCompleted(revision)) = pending_kind
                        && self
                            .clear_review
                            .as_ref()
                            .is_some_and(|review| review.revision == revision)
                    {
                        self.clear_review = None;
                    }
                }
            }
            Err(error) => {
                if !source_is_current {
                    self.feedback =
                        Some("The Todo list changed; review the current rows and retry.".into());
                } else {
                    self.feedback = Some(error);
                }
            }
        }

        let current = self.owner.snapshot();
        if !Arc::ptr_eq(&self.snapshot, &current) {
            self.snapshot = current;
            self.clear_review = None;
        }
        self.sync_rows(window, cx);
        cx.notify();
        true
    }

    fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy()
    }

    fn current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.snapshot_current(window) && !window.has_active_dialog(cx)
    }

    fn snapshot_current(&self, window: &Window) -> bool {
        self.form.mount.is_current()
            && self.form.host == window.window_handle().window_id()
            && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
            && self.snapshot.actionable
            && self.snapshot.status.is_none()
    }

    fn authority_current(&self, authority: &Authority, window: &mut Window, cx: &mut App) -> bool {
        self.receipt().matches(authority) && self.current(window, cx)
    }

    pub(super) fn event_current(
        &self,
        authority: &Authority,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.authority_current(authority, window, cx) && !self.busy()
    }

    pub(super) fn request_current(&self, request: &Request, window: &Window) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.id == request.id)
            && self.receipt().matches(&request.authority)
            && self.snapshot_current(window)
    }

    pub(super) fn filter_submission_current(
        &self,
        authority: &Authority,
        filter_revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.receipt().matches(authority)
            && self.snapshot_current(window)
            && !self.busy()
            && self.filter_revision == filter_revision
            && !self.filter.read(cx).has_active_composition()
    }

    pub(super) fn filter_is_focused(&self, window: &Window, cx: &App) -> bool {
        self.filter.focus_handle(cx).is_focused(window)
    }

    pub(super) fn is_read_only(&self) -> bool {
        let current = self.owner.snapshot();
        current.status.is_some() || !current.actionable
    }

    fn reserve(&mut self, authority: Authority, kind: PendingKind) -> Option<Request> {
        if self.busy() || !authority.matches(&self.receipt()) {
            return None;
        }
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let request = Request {
            authority,
            id: self.next_request,
        };
        self.pending = Some(Pending {
            id: request.id,
            kind,
        });
        self.feedback = None;
        Some(request)
    }

    fn dispatch(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let handler = self.handler.clone();
        handler(event, window, cx);
        cx.notify();
    }

    fn row_action(index: usize, entry: &TodoEntry) -> Action {
        Action {
            label: format!("{} {}", if entry.done { "[x]" } else { "[ ]" }, entry.text),
            desc: "Todo".into(),
            action: format!("todo:done:{index}"),
            args: None,
        }
    }

    fn id_is_unique(&self, id: &str) -> bool {
        !id.trim().is_empty()
            && self
                .snapshot
                .entries
                .iter()
                .filter(|entry| entry.id == id)
                .take(2)
                .count()
                == 1
    }

    fn row_is_writable(&self, index: usize, entry: &TodoEntry) -> bool {
        self.id_is_unique(&entry.id)
            && self
                .owner
                .receipt(&self.snapshot, &Self::row_action(index, entry))
                .is_some()
    }

    fn clear_is_writable(&self) -> bool {
        self.snapshot
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.done)
            .all(|(index, entry)| self.row_is_writable(index, entry))
    }

    fn begin_clear_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.busy() || !self.clear_is_writable() {
            self.feedback = Some(
                "Completed Todos cannot be safely cleared until the list is refreshed.".into(),
            );
            cx.notify();
            return;
        }

        self.clear_revision = self.clear_revision.wrapping_add(1).max(1);
        self.clear_review = Some(ClearReview {
            authority: self.receipt(),
            revision: self.clear_revision,
            // Review the complete checked snapshot, including completed rows
            // hidden by the current Filter, as the stock dialog does.
            reviewed: self
                .snapshot
                .entries
                .iter()
                .filter(|entry| entry.done)
                .cloned()
                .collect(),
        });
        self.feedback = None;
        cx.notify();
    }

    fn confirm_clear(&mut self, review: &ClearReview, window: &mut Window, cx: &mut Context<Self>) {
        if !self.authority_current(&review.authority, window, cx)
            || self.busy()
            || self.clear_review.as_ref().is_none_or(|current| {
                current.revision != review.revision || !current.authority.matches(&review.authority)
            })
        {
            return;
        }
        let Some(request) = self.reserve(
            review.authority.clone(),
            PendingKind::ClearCompleted(review.revision),
        ) else {
            return;
        };
        let event = Event::ClearCompleted {
            request: request.clone(),
            reviewed: review.reviewed.clone(),
        };
        self.dispatch(event, window, cx);
    }

    fn cancel_clear(&mut self, review: &ClearReview, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.authority_current(&review.authority, window, cx)
            || !self.clear_review.as_ref().is_some_and(|current| {
                current.revision == review.revision && current.authority.matches(&review.authority)
            })
        {
            return;
        }
        self.clear_review = None;
        self.feedback = None;
        cx.notify();
    }

    fn begin_toggle(
        &mut self,
        authority: &Authority,
        index: usize,
        entry: &TodoEntry,
        desired_done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authority_current(authority, window, cx) || self.busy() {
            return;
        }
        if entry.done == desired_done || !self.row_is_writable(index, entry) {
            return;
        }
        let action = Self::row_action(index, entry);
        let Some(receipt) = self.owner.receipt(&self.snapshot, &action) else {
            self.feedback = Some("Todo selection changed; refresh the list.".into());
            cx.notify();
            return;
        };
        let id = entry.id.clone();
        let Some(request) = self.reserve(authority.clone(), PendingKind::Write) else {
            return;
        };
        let event = Event::Toggle {
            request: request.clone(),
            id,
            desired_done,
            receipt,
        };
        self.dispatch(event, window, cx);
    }

    fn begin_remove(
        &mut self,
        authority: &Authority,
        index: usize,
        entry: &TodoEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authority_current(authority, window, cx)
            || self.busy()
            || !self.row_is_writable(index, entry)
        {
            return;
        }
        let id = entry.id.clone();
        let Some(request) = self.reserve(authority.clone(), PendingKind::Write) else {
            return;
        };
        let event = Event::Remove {
            request: request.clone(),
            id,
            preimage: entry.clone(),
        };
        self.dispatch(event, window, cx);
    }

    fn subscribe_row_input(
        key: RowKey,
        field: RowField,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            input,
            window,
            move |view, source, event: &InputEvent, window, cx| {
                view.row_input_event(&key, field, &source, event, window, cx);
            },
        )
    }

    fn sync_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut occurrences = HashMap::<String, usize>::new();
        let mut active = HashSet::new();
        for entry in self.snapshot.entries.iter() {
            let occurrence = occurrences.entry(entry.id.clone()).or_default();
            let key = RowKey {
                id: entry.id.clone(),
                occurrence: *occurrence,
            };
            *occurrence += 1;
            active.insert(key.clone());
            if let Some(fields) = self.rows.get_mut(&key) {
                if fields.base != *entry {
                    let previous_priority = fields.base.priority.to_string();
                    let previous_tags = fields.base.tags.join(", ");
                    let priority_value = fields.priority.read(cx).value();
                    let priority_matches_new = priority_value
                        .trim()
                        .parse::<u16>()
                        .is_ok_and(|value| value.min(u16::from(u8::MAX)) as u8 == entry.priority);
                    if priority_value.as_str() == previous_priority
                        && !fields.priority.read(cx).has_active_composition()
                    {
                        let priority = entry.priority.to_string();
                        fields.priority.update(cx, |input, cx| {
                            input.set_value(priority, window, cx);
                        });
                        fields.accepted_priority = entry.priority;
                        fields.priority_conflict = false;
                    } else if priority_matches_new {
                        fields.accepted_priority = entry.priority;
                        fields.priority_conflict = false;
                    } else if fields.base.priority != entry.priority {
                        fields.priority_conflict = true;
                    }
                    let tags_value = fields.tags.read(cx).value();
                    let tags_match_new = tags_from_input(&tags_value) == entry.tags;
                    if tags_value.as_str() == previous_tags
                        && !fields.tags.read(cx).has_active_composition()
                    {
                        let tags = entry.tags.join(", ");
                        fields.tags.update(cx, |input, cx| {
                            input.set_value(tags, window, cx);
                        });
                        fields.tags_conflict = false;
                    } else if tags_match_new {
                        fields.tags_conflict = false;
                    } else if fields.base.tags != entry.tags {
                        fields.tags_conflict = true;
                    }
                    fields.base = entry.clone();
                    fields.revision = fields.revision.wrapping_add(1).max(1);
                }
            } else {
                let priority = cx.new(|cx| {
                    InputState::new(window, cx).default_value(entry.priority.to_string())
                });
                let tags =
                    cx.new(|cx| InputState::new(window, cx).default_value(entry.tags.join(", ")));
                let priority_subscription = Self::subscribe_row_input(
                    key.clone(),
                    RowField::Priority,
                    &priority,
                    window,
                    cx,
                );
                let tags_subscription =
                    Self::subscribe_row_input(key.clone(), RowField::Tags, &tags, window, cx);
                self.rows.insert(
                    key,
                    RowFields {
                        base: entry.clone(),
                        priority,
                        tags,
                        accepted_priority: entry.priority,
                        revision: 1,
                        priority_conflict: false,
                        tags_conflict: false,
                        _priority_subscription: priority_subscription,
                        _tags_subscription: tags_subscription,
                    },
                );
            }
        }
        self.rows.retain(|key, _| active.contains(key));
    }

    fn row_input_current(
        &self,
        key: &RowKey,
        field: RowField,
        source: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.current(window, cx) || self.busy() || window.has_active_dialog(cx) {
            return false;
        }
        let Some(fields) = self.rows.get(key) else {
            return false;
        };
        let input = match field {
            RowField::Priority => &fields.priority,
            RowField::Tags => &fields.tags,
        };
        input == source && !source.read(cx).has_active_composition()
    }

    fn row_input_event(
        &mut self,
        key: &RowKey,
        field: RowField,
        source: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.row_input_current(key, field, source, window, cx) {
            return;
        }
        match event {
            InputEvent::Change => {
                if let Some(fields) = self.rows.get_mut(key) {
                    fields.revision = fields.revision.wrapping_add(1).max(1);
                    match field {
                        RowField::Priority => fields.priority_conflict = false,
                        RowField::Tags => fields.tags_conflict = false,
                    }
                }
                self.feedback = None;
                cx.notify();
            }
            InputEvent::Blur
            | InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => self.commit_row_edit(key, field, source, window, cx),
            _ => {}
        }
    }

    fn commit_row_edit(
        &mut self,
        key: &RowKey,
        field: RowField,
        source: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || window.has_active_dialog(cx) || !self.current(window, cx) {
            return;
        }
        let Some(fields) = self.rows.get(key) else {
            return;
        };
        let field_conflicted = match field {
            RowField::Priority => fields.priority_conflict,
            RowField::Tags => fields.tags_conflict,
        };
        if field_conflicted {
            self.feedback = Some(
                "This Todo changed while the field was being edited. Review the current row before saving.".into(),
            );
            cx.notify();
            return;
        }
        let current_input = match field {
            RowField::Priority => &fields.priority,
            RowField::Tags => &fields.tags,
        };
        if current_input != source || source.read(cx).has_active_composition() {
            return;
        }

        let old_base = fields.base.clone();
        let revision = fields.revision;
        let tags = fields.tags.read(cx).value().to_string();
        let entered_priority = fields.priority.read(cx).value().trim().parse::<u16>().ok();
        let priority = match entered_priority {
            Some(priority) => priority.min(u16::from(u8::MAX)) as u8,
            None => fields.accepted_priority,
        };
        let displayed_priority = priority.to_string();
        if fields.priority.read(cx).value().as_str() != displayed_priority {
            fields.priority.update(cx, |input, cx| {
                input.set_value(displayed_priority, window, cx);
            });
        }

        let unchanged = match field {
            RowField::Priority => priority == old_base.priority,
            RowField::Tags => tags_from_input(&tags) == old_base.tags,
        };
        if unchanged {
            if let Some(fields) = self.rows.get_mut(key) {
                fields.accepted_priority = priority;
            }
            return;
        }

        let desired = match field {
            RowField::Priority => CheckedTodoListEdit::Priority(priority),
            RowField::Tags => CheckedTodoListEdit::Tags(tags),
        };

        let authority = self.receipt();
        let Some(basis) = self.owner.edit_basis(&self.snapshot, &old_base.id) else {
            self.feedback = Some("Todo changed; refresh the list before editing it.".into());
            cx.notify();
            return;
        };
        if basis.entry() != &old_base {
            self.feedback = Some("Todo changed; refresh the list before editing it.".into());
            cx.notify();
            return;
        }
        let Some(request) = self.reserve(authority, PendingKind::Write) else {
            return;
        };
        let event = Event::Edit {
            request: request.clone(),
            id: old_base.id,
            basis,
            desired,
            revision,
        };
        self.dispatch(event, window, cx);
    }

    fn render_error(&self, cx: &Context<Self>) -> AnyElement {
        let status = self
            .snapshot
            .status
            .clone()
            .unwrap_or_else(|| "The checked Todo list is unavailable.".into());
        let theme = cx.theme();
        div()
            .id("todo-quick-add-list-error")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                Label::new("Todos are read-only because loading failed").text_color(theme.danger),
            )
            .child(Label::new(status))
            .into_any_element()
    }
}

fn tags_from_input(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Render for TodoQuickAddList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let latest = self.owner.snapshot();
        if !Arc::ptr_eq(&self.snapshot, &latest) {
            self.snapshot = latest;
            self.clear_review = None;
        }
        self.sync_rows(window, cx);

        if self.snapshot.status.is_some() || !self.snapshot.actionable {
            return self.render_error(cx);
        }

        let authority = self.receipt();
        let current = self.current(window, cx);
        let busy = self.busy();
        let dialog_open = window.has_active_dialog(cx);
        let blocked = !current || busy || dialog_open;
        let can_clear = self.clear_is_writable();
        let review = self
            .clear_review
            .clone()
            .filter(|review| authority.matches(&review.authority));
        let review_active = review.is_some();
        let filter_value = self.filter.read(cx).value();
        let indices = quick_add_filtered_indices(&self.snapshot.entries, &filter_value);
        let theme = cx.theme();
        let list = cx.entity().downgrade();

        let clear_authority = authority.clone();
        let clear = Button::new("todo-quick-add-clear-completed")
            .label("Clear Completed")
            .small()
            .disabled(blocked || !can_clear || review.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.authority_current(&clear_authority, window, cx) {
                    view.begin_clear_review(window, cx);
                }
            }));

        let mut body = div()
            .id("todo-quick-add-management")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .when_some(self.feedback.clone(), |body, feedback| {
                body.child(Label::new(feedback).text_color(theme.danger))
            })
            .child(div().flex().items_center().child(clear));

        if let Some(review) = review.clone() {
            let confirm_list = list.clone();
            let confirm_review = review.clone();
            let confirm = Button::new("todo-quick-add-clear-confirm")
                .label("Confirm")
                .small()
                .disabled(blocked)
                .on_click(move |_, window, cx| {
                    let _ = confirm_list.update(cx, |view, cx| {
                        view.confirm_clear(&confirm_review, window, cx);
                    });
                });
            let cancel_list = list.clone();
            let cancel_review = review.clone();
            let cancel = Button::new("todo-quick-add-clear-cancel")
                .label("Cancel")
                .small()
                .disabled(blocked)
                .on_click(move |_, window, cx| {
                    let _ = cancel_list.update(cx, |view, cx| {
                        view.cancel_clear(&cancel_review, window, cx);
                    });
                });
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(Label::new("Clear completed todos?"))
                    .child(confirm)
                    .child(cancel),
            );
        }

        body = body
            .child(div().w_full().h(px(1.0)).bg(theme.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(Label::new("Filter").w(px(44.0)))
                    .child(
                        Input::new(&self.filter)
                            .aria_label("Filter Todos")
                            .small()
                            .min_w(px(72.0))
                            .w(px(240.0))
                            .max_w(px(240.0))
                            .disabled(blocked),
                    ),
            )
            .child(
                Label::new("Todo list")
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD),
            );

        let mut rows = div()
            .id("todo-quick-add-list-rows")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .min_w(px(340.0));
        let mut occurrences = HashMap::<String, usize>::new();
        for index in indices {
            let Some(entry) = self.snapshot.entries.get(index) else {
                continue;
            };
            let occurrence = occurrences.entry(entry.id.clone()).or_default();
            let key = RowKey {
                id: entry.id.clone(),
                occurrence: *occurrence,
            };
            *occurrence += 1;
            let Some(fields) = self.rows.get(&key) else {
                continue;
            };
            let row_authority = authority.clone();
            let row_entry = entry.clone();
            let row_id = entry.id.clone();
            let toggle_list = list.clone();
            let writable = self.row_is_writable(index, entry);
            let row_blocked = blocked || review_active;
            let done = Checkbox::new(SharedString::from(format!(
                "todo-quick-add-done-{}-{}",
                row_id, key.occurrence
            )))
            .accessibility_label(format!("{} done", entry.text))
            .checked(entry.done)
            .disabled(row_blocked || !writable)
            .on_change(move |state, _, window, cx| {
                let _ = toggle_list.update(cx, |view, cx| {
                    view.begin_toggle(
                        &row_authority,
                        index,
                        &row_entry,
                        state == CheckboxState::Checked,
                        window,
                        cx,
                    );
                });
            })
            .child(CheckboxIndicator::new().checked(entry.done));

            let remove_authority = authority.clone();
            let remove_entry = entry.clone();
            let remove = Button::new(SharedString::from(format!(
                "todo-quick-add-remove-{}-{}",
                row_id, key.occurrence
            )))
            .label("Remove")
            .small()
            .disabled(row_blocked || !writable)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.begin_remove(&remove_authority, index, &remove_entry, window, cx);
            }));

            rows = rows.child(
                div()
                    .id(SharedString::from(format!(
                        "todo-quick-add-row-{}-{}",
                        entry.id, key.occurrence
                    )))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .min_w(px(340.0))
                    .child(done)
                    .child(
                        Label::new(entry.text.replace('\n', " "))
                            .flex_1()
                            .min_w(px(90.0)),
                    )
                    .child(
                        Input::new(&fields.priority)
                            .aria_label(format!("{} priority", entry.text))
                            .small()
                            .w(px(42.0))
                            .disabled(row_blocked || !writable),
                    )
                    .child(
                        Input::new(&fields.tags)
                            .aria_label(format!("{} tags", entry.text))
                            .small()
                            .w(px(112.0))
                            .disabled(row_blocked || !writable),
                    )
                    .child(remove),
            );
        }

        body.child(
            div()
                .id("todo-quick-add-list-scroll")
                .min_w(px(0.0))
                .max_h(px(88.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .child(rows),
        )
        .into_any_element()
    }
}
